mod goo_layout;
mod goo_metadata;
mod goo_preview;
mod goo_types;
mod goo_encoder;
mod goo_v5;
mod goo_v5_rle;

use crate::encoders::FormatEncoder;
use crate::encoders::RawMaskStreamEncoder;
use crate::encoders::RleStreamEncoder;
use crate::engine::SlicerV3Error;
use crate::types::{LayerAreaStatsV3, RenderedLayersV3, SliceJobV3};
use crossbeam_channel::bounded;
use goo_layout::{
    build_goo_container_bytes, build_goo_container_bytes_with_progress,
    encode_goo_rle_from_runs, encode_single_goo_empty_layer,
    encode_single_goo_layer_from_raw_mask, prepare_layers_for_goo_with_progress,
};
use goo_metadata::{
    parse_goo_format_version_hint_from_job, parse_goo_v5_settings_from_job,
    parse_threshold_from_job, parse_timing_model_from_job, GooFormatVersion,
};
use goo_v5::{build_goo_v5_container_bytes, build_goo_v5_container_bytes_with_progress};
use goo_v5_rle::{decode_panel_binary, decode_panel_vuf, encode_panel_from_mask_window, encode_panel_from_runs};
use std::path::Path;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;

pub struct GooPluginEncoder;

fn choose_goo_encode_threads() -> usize {
    let hw = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let env = std::env::var("DF_V3_GOO_ENCODE_THREADS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|v| *v >= 1)
        .unwrap_or(hw);
    env.clamp(1, hw)
}

fn cap_goo_encode_workers_for_mask_bytes(requested: usize, expected_pixels: usize) -> usize {
    let bytes_per_mask = expected_pixels;
    let mut capped = requested.max(1);

    // Optional override: memory budget for in-flight Goo raw masks (MB).
    // Example: 1024 means allow about 1 GB worth of queued/working masks.
    let budget_override = std::env::var("DF_V3_MAX_GOO_INFLIGHT_MB")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|v| *v >= 64)
        .map(|mb| mb.saturating_mul(1024 * 1024));

    if let Some(budget_bytes) = budget_override {
        let allowed = (budget_bytes / bytes_per_mask.max(1)).max(1);
        capped = capped.min(allowed);
    }

    // Each encoder worker can hold a full raw mask plus encoded output buffers.
    // Be conservative for massive layers to prevent allocation failures.
    if budget_override.is_none() {
        if bytes_per_mask >= 48 * 1024 * 1024 {
            capped = capped.min(2);
        } else if bytes_per_mask >= 24 * 1024 * 1024 {
            capped = capped.min(4);
        } else if bytes_per_mask >= 12 * 1024 * 1024 {
            capped = capped.min(8);
        }
    }

    capped.max(1)
}

fn choose_goo_encode_queue_depth(worker_count: usize, expected_pixels: usize) -> usize {
    let bytes_per_mask = expected_pixels;
    if let Some(budget_bytes) = std::env::var("DF_V3_MAX_GOO_INFLIGHT_MB")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|v| *v >= 64)
        .map(|mb| mb.saturating_mul(1024 * 1024))
    {
        let allowed = (budget_bytes / bytes_per_mask.max(1)).max(1);
        return allowed.min((worker_count.saturating_mul(2)).max(1));
    }

    if bytes_per_mask >= 48 * 1024 * 1024 {
        1
    } else if bytes_per_mask >= 24 * 1024 * 1024 {
        2
    } else if bytes_per_mask >= 12 * 1024 * 1024 {
        3
    } else {
        (worker_count.saturating_mul(3)).clamp(3, 24)
    }
}

struct GooRawMaskStreamingEncoder {
    job: SliceJobV3,
    work_tx: Option<crossbeam_channel::Sender<(u32, Vec<u8>)>>,
    result_rx: mpsc::Receiver<Result<goo_types::GooPreparedLayer, SlicerV3Error>>,
    workers: Vec<thread::JoinHandle<()>>,
    consumed_layers: u32,
}

impl RawMaskStreamEncoder for GooRawMaskStreamingEncoder {
    fn consume_raw_mask_layer(
        &mut self,
        layer_index: u32,
        raw_mask: Vec<u8>,
    ) -> Result<(), SlicerV3Error> {
        let Some(ref tx) = self.work_tx else {
            return Err(SlicerV3Error::MissingRenderedLayerPayload(
                "Goo streaming encoder no longer accepts layers after finalize".to_string(),
            ));
        };

        tx.send((layer_index, raw_mask)).map_err(|_| {
            SlicerV3Error::MissingRenderedLayerPayload(
                "Goo streaming worker channel closed unexpectedly".to_string(),
            )
        })?;
        self.consumed_layers = self.consumed_layers.saturating_add(1);
        Ok(())
    }

    fn finalize_to_bytes(mut self: Box<Self>) -> Result<Vec<u8>, SlicerV3Error> {
        if self.consumed_layers == 0 {
            return Err(SlicerV3Error::MissingRenderedLayerPayload(
                "no rendered layers were provided for Goo encoding".to_string(),
            ));
        }

        // Close producer channel and let workers drain outstanding tasks.
        let _ = self.work_tx.take();

        while let Some(handle) = self.workers.pop() {
            if handle.join().is_err() {
                return Err(SlicerV3Error::UnsupportedOutput(
                    "Goo streaming worker panicked".to_string(),
                ));
            }
        }

        let expected_layers = self.consumed_layers as usize;
        let mut ordered: Vec<Option<goo_types::GooPreparedLayer>> =
            Vec::with_capacity(expected_layers);
        ordered.resize_with(expected_layers, || None);

        for _ in 0..expected_layers {
            let msg = self.result_rx.recv().map_err(|_| {
                SlicerV3Error::MissingRenderedLayerPayload(
                    "Goo streaming worker results ended unexpectedly".to_string(),
                )
            })?;

            let prepared = msg?;
            if prepared.index >= expected_layers {
                return Err(SlicerV3Error::MissingRenderedLayerPayload(format!(
                    "Goo worker emitted out-of-range layer index {} (expected < {})",
                    prepared.index, expected_layers
                )));
            }
            let index = prepared.index;
            if ordered[index].is_some() {
                return Err(SlicerV3Error::MissingRenderedLayerPayload(format!(
                    "Goo worker emitted duplicate layer index {}",
                    index
                )));
            }
            ordered[index] = Some(prepared);
        }

        let mut prepared = Vec::with_capacity(expected_layers);
        for (index, layer) in ordered.into_iter().enumerate() {
            let Some(layer) = layer else {
                return Err(SlicerV3Error::MissingRenderedLayerPayload(format!(
                    "Goo layer {} missing from streaming worker output",
                    index
                )));
            };
            prepared.push(layer);
        }

        build_goo_container_bytes(&self.job, &prepared)
    }
}

/// Sequential RLE streaming encoder: receives `Vec<RleRun>` per layer (already
/// rasterized by `rasterize_layer_rle`), converts directly to Goo RLE, and
/// assembles the container in `finalize_to_bytes` — zero pixel-buffer overhead.
struct GooRleStreamingEncoder {
    job: SliceJobV3,
    is_anti_aliased: bool,
    threshold: u8,
    layer_height_mm: f32,
    bottom_layer_count: u32,
    total_pixels: usize,
    prepared: Vec<goo_types::GooPreparedLayer>,
}

impl GooRleStreamingEncoder {
    fn prepared_layer(&self, layer_index: u32, encoded: Vec<u8>) -> goo_types::GooPreparedLayer {
        goo_types::GooPreparedLayer {
            index: layer_index as usize,
            position_z_mm: (layer_index as f32 + 1.0) * self.layer_height_mm,
            is_bottom: layer_index < self.bottom_layer_count,
            encoded,
        }
    }
}

impl RleStreamEncoder for GooRleStreamingEncoder {
    fn consume_rle_layer(
        &mut self,
        layer_index: u32,
        runs: Vec<crate::rle::RleRun>,
    ) -> Result<(), SlicerV3Error> {
        let encoded = encode_goo_rle_from_runs(
            &runs,
            self.is_anti_aliased,
            self.threshold,
            self.total_pixels,
        );
        let layer = self.prepared_layer(layer_index, encoded);
        self.prepared.push(layer);
        Ok(())
    }

    fn finalize_to_bytes(mut self: Box<Self>) -> Result<Vec<u8>, SlicerV3Error> {
        if self.prepared.is_empty() {
            return Err(SlicerV3Error::MissingRenderedLayerPayload(
                "no rendered layers were provided for Goo RLE encoding".to_string(),
            ));
        }
        self.prepared.sort_unstable_by_key(|p| p.index);
        build_goo_container_bytes(&self.job, &self.prepared)
    }

    fn parallel_encode_fn(
        &self,
    ) -> Option<
        Arc<dyn Fn(u32, &[crate::rle::RleRun]) -> Result<Vec<u8>, SlicerV3Error> + Send + Sync>,
    > {
        let is_anti_aliased = self.is_anti_aliased;
        let threshold = self.threshold;
        let total_pixels = self.total_pixels;

        Some(Arc::new(
            move |_layer_index: u32, runs: &[crate::rle::RleRun]| {
                Ok(encode_goo_rle_from_runs(
                    runs,
                    is_anti_aliased,
                    threshold,
                    total_pixels,
                ))
            },
        ))
    }

    fn store_encoded_layer(&mut self, layer_index: u32, bytes: Vec<u8>) {
        let layer = self.prepared_layer(layer_index, bytes);
        self.prepared.push(layer);
    }
}

// ── GOO V5.1 block-partitioned streaming encoder ─────────────────────────────

/// Streaming encoder for the V5.1 container: declares the two half-screen
/// column blocks via `rle_blocks`, encodes each panel with the configured
/// grammar (VUF default, binary selectable via `goo.v5RleMode`), and
/// assembles the little-endian container in `finalize_to_bytes`.
struct GooV5RleStreamingEncoder {
    job: SliceJobV3,
    settings: goo_types::GooV5Settings,
    threshold: u8,
    is_anti_aliased: bool,
    blocks: Vec<crate::rle::RleBlockSpec>,
    full_width: usize,
    height: usize,
    /// encoded[layer][block] — framed panel blocks, left then right.
    encoded: Vec<Vec<Option<Vec<u8>>>>,
}

impl GooV5RleStreamingEncoder {
    fn new(job: &SliceJobV3) -> Self {
        let full_width = job.source_width_px;
        let half = full_width / 2;
        Self {
            job: job.clone(),
            settings: parse_goo_v5_settings_from_job(job),
            threshold: parse_threshold_from_job(job),
            is_anti_aliased: job.produces_grayscale_output(),
            blocks: vec![
                crate::rle::make_rle_block(0, half),
                crate::rle::make_rle_block(half, full_width - half),
            ],
            full_width: full_width as usize,
            height: job.source_height_px as usize,
            encoded: Vec::new(),
        }
    }

    fn store(&mut self, layer: usize, block: usize, bytes: Vec<u8>) {
        if self.encoded.len() <= layer {
            self.encoded
                .resize_with(layer + 1, || vec![None; goo_types::GOO_V5_PARTITION_COUNT]);
        }
        self.encoded[layer][block] = Some(bytes);
    }

    fn block_pixels(&self, block: usize) -> usize {
        self.blocks
            .get(block)
            .map(|spec| spec.width as usize)
            .unwrap_or(0)
            * self.height
    }
}

impl RleStreamEncoder for GooV5RleStreamingEncoder {
    fn consume_rle_layer(
        &mut self,
        layer_index: u32,
        runs: Vec<crate::rle::RleRun>,
    ) -> Result<(), SlicerV3Error> {
        // Whole-layer fallback (e.g. the 3DAA pipeline delivers full-width
        // streams): split at the seam and encode both panels.
        let specs = self.blocks.clone();
        for (block_index, spec) in specs.iter().enumerate() {
            let crop_right = (self.full_width as u32)
                .saturating_sub(spec.start_col)
                .saturating_sub(spec.width);
            let window =
                crate::rle::crop_rle_columns(&runs, self.full_width as u32, spec.start_col, crop_right);
            let bytes = encode_panel_from_runs(
                &window,
                &self.settings,
                self.threshold,
                self.is_anti_aliased,
                self.block_pixels(block_index),
            );
            self.store(layer_index as usize, block_index, bytes);
        }
        Ok(())
    }

    fn finalize_to_bytes(self: Box<Self>) -> Result<Vec<u8>, SlicerV3Error> {
        if self.encoded.is_empty() {
            return Err(SlicerV3Error::MissingRenderedLayerPayload(
                "no rendered layers were provided for Goo V5 encoding".to_string(),
            ));
        }
        let job = self.job;
        let mut prepared = Vec::with_capacity(self.encoded.len());
        for (index, blocks) in self.encoded.into_iter().enumerate() {
            let mut layer_blocks = Vec::with_capacity(blocks.len());
            for (block_index, block) in blocks.into_iter().enumerate() {
                let Some(block) = block else {
                    return Err(SlicerV3Error::MissingRenderedLayerPayload(format!(
                        "Goo V5 layer {index} block {block_index} missing from streaming output"
                    )));
                };
                layer_blocks.push(block);
            }
            prepared.push(goo_types::GooV5PreparedLayer {
                index,
                blocks: layer_blocks,
            });
        }
        build_goo_v5_container_bytes(&job, &prepared)
    }

    fn rle_blocks(&self, _job: &SliceJobV3) -> Option<Vec<crate::rle::RleBlockSpec>> {
        Some(self.blocks.clone())
    }

    fn consume_rle_block(
        &mut self,
        layer_index: u32,
        block_index: u32,
        runs: Vec<crate::rle::RleRun>,
    ) -> Result<(), SlicerV3Error> {
        let bytes = encode_panel_from_runs(
            &runs,
            &self.settings,
            self.threshold,
            self.is_anti_aliased,
            self.block_pixels(block_index as usize),
        );
        self.store(layer_index as usize, block_index as usize, bytes);
        Ok(())
    }

    fn parallel_encode_block_fn(
        &self,
    ) -> Option<
        Arc<dyn Fn(u32, u32, &[crate::rle::RleRun]) -> Result<Vec<u8>, SlicerV3Error> + Send + Sync>,
    > {
        let settings = self.settings.clone();
        let threshold = self.threshold;
        let is_anti_aliased = self.is_anti_aliased;
        let height = self.height;
        let widths: Vec<usize> = self.blocks.iter().map(|b| b.width as usize).collect();

        Some(Arc::new(
            move |_layer_index: u32, block_index: u32, runs: &[crate::rle::RleRun]| {
                let pixels = widths.get(block_index as usize).copied().unwrap_or(0) * height;
                Ok(encode_panel_from_runs(
                    runs,
                    &settings,
                    threshold,
                    is_anti_aliased,
                    pixels,
                ))
            },
        ))
    }

    fn store_encoded_block(&mut self, layer_index: u32, block_index: u32, bytes: Vec<u8>) {
        self.store(layer_index as usize, block_index as usize, bytes);
    }
}

/// Raw-mask batch fallback for V5.1: split each full-width mask at the seam
/// and encode both panels per layer.
fn encode_goo_v5_container_from_raw_masks(
    job: &SliceJobV3,
    raw_masks: &[Vec<u8>],
    on_progress: Option<&dyn Fn(u32, u32)>,
) -> Result<Vec<u8>, SlicerV3Error> {
    let settings = parse_goo_v5_settings_from_job(job);
    let threshold = parse_threshold_from_job(job);
    let is_anti_aliased = job.produces_grayscale_output();
    let full_width = job.source_width_px as usize;
    let height = job.source_height_px as usize;
    let half = full_width / 2;
    let windows = [(0usize, half), (half, full_width - half)];

    let total_prepare = raw_masks.len() as u32;
    let total_progress = total_prepare.saturating_add(1).max(1);

    let mut prepared = Vec::with_capacity(raw_masks.len());
    for (index, mask) in raw_masks.iter().enumerate() {
        let blocks = windows
            .iter()
            .map(|&(start_col, window_width)| {
                encode_panel_from_mask_window(
                    mask,
                    full_width,
                    height,
                    start_col,
                    window_width,
                    &settings,
                    threshold,
                    is_anti_aliased,
                )
            })
            .collect();
        prepared.push(goo_types::GooV5PreparedLayer { index, blocks });
        if let Some(progress) = on_progress {
            progress(index as u32 + 1, total_progress);
        }
    }

    let bytes = build_goo_v5_container_bytes_with_progress(job, &prepared, None)?;
    if let Some(progress) = on_progress {
        progress(total_progress, total_progress);
    }
    Ok(bytes)
}

pub fn create_plugin_encoder() -> Vec<Box<dyn FormatEncoder>> {
    vec![Box::new(GooPluginEncoder)]
}

// Parsing and layout logic live in `goo_metadata.rs` and `goo_layout.rs`.

impl FormatEncoder for GooPluginEncoder {
    fn output_format(&self) -> &'static str {
        ".goo"
    }

    fn requires_png_layers(&self) -> bool {
        false
    }

    fn requires_raw_mask_layers(&self) -> bool {
        true
    }

    fn create_raw_mask_stream_encoder(
        &self,
        job: &SliceJobV3,
    ) -> Result<Option<Box<dyn RawMaskStreamEncoder>>, SlicerV3Error> {
        // V5.1 jobs stream through the block-partitioned RLE encoder; batch
        // raw-mask callers fall back to `encode_container_from_rendered_layers`.
        if parse_goo_format_version_hint_from_job(job) == Some(GooFormatVersion::V51) {
            return Ok(None);
        }

        let timing = parse_timing_model_from_job(job);
        let threshold = parse_threshold_from_job(job);
        let expected_pixels =
            (job.source_width_px as usize).saturating_mul(job.source_height_px as usize);

        let worker_count =
            cap_goo_encode_workers_for_mask_bytes(choose_goo_encode_threads(), expected_pixels);
        let queue_depth = choose_goo_encode_queue_depth(worker_count, expected_pixels);
        let (work_tx, work_rx) = bounded::<(u32, Vec<u8>)>(queue_depth);
        let (result_tx, result_rx) =
            mpsc::channel::<Result<goo_types::GooPreparedLayer, SlicerV3Error>>();
        let mut workers = Vec::with_capacity(worker_count);

        for _ in 0..worker_count {
            let work_rx = work_rx.clone();
            let result_tx = result_tx.clone();
            let worker_threshold = threshold;
            let worker_is_anti_aliased = job.produces_grayscale_output();
            let worker_layer_height_mm = job.layer_height_mm;
            let worker_bottom_layer_count = timing.bottom_layer_count;
            let worker_expected_pixels = expected_pixels;

            let handle = thread::spawn(move || loop {
                let task = work_rx.recv();

                let Ok((layer_index, raw_mask)) = task else {
                    break;
                };

                if raw_mask.is_empty() {
                    let prepared = encode_single_goo_empty_layer(
                        layer_index as usize,
                        worker_expected_pixels,
                        worker_layer_height_mm,
                        worker_bottom_layer_count,
                    );
                    crate::pipeline::return_mask_to_pool(raw_mask);

                    if result_tx.send(Ok(prepared)).is_err() {
                        break;
                    }
                    continue;
                }

                if raw_mask.len() != worker_expected_pixels {
                    let len = raw_mask.len();
                    crate::pipeline::return_mask_to_pool(raw_mask);
                    let _ =
                        result_tx.send(Err(SlicerV3Error::MissingRenderedLayerPayload(format!(
                            "Goo layer {layer_index} size mismatch: expected {} bytes, got {}",
                            worker_expected_pixels, len
                        ))));
                    continue;
                }

                let prepared = encode_single_goo_layer_from_raw_mask(
                    layer_index as usize,
                    &raw_mask,
                    worker_is_anti_aliased,
                    worker_threshold,
                    worker_layer_height_mm,
                    worker_bottom_layer_count,
                );
                crate::pipeline::return_mask_to_pool(raw_mask);

                if result_tx.send(Ok(prepared)).is_err() {
                    break;
                }
            });

            workers.push(handle);
        }
        drop(result_tx);

        Ok(Some(Box::new(GooRawMaskStreamingEncoder {
            job: job.clone(),
            work_tx: Some(work_tx),
            result_rx,
            workers,
            consumed_layers: 0,
        })))
    }

    fn create_rle_stream_encoder(
        &self,
        job: &SliceJobV3,
    ) -> Result<Option<Box<dyn RleStreamEncoder>>, SlicerV3Error> {
        if parse_goo_format_version_hint_from_job(job) == Some(GooFormatVersion::V51) {
            return Ok(Some(Box::new(GooV5RleStreamingEncoder::new(job))));
        }

        let timing = parse_timing_model_from_job(job);
        let threshold = parse_threshold_from_job(job);
        let is_anti_aliased = job.produces_grayscale_output();
        let total_pixels =
            (job.source_width_px as usize).saturating_mul(job.source_height_px as usize);
        Ok(Some(Box::new(GooRleStreamingEncoder {
            job: job.clone(),
            is_anti_aliased,
            threshold,
            layer_height_mm: job.layer_height_mm,
            bottom_layer_count: timing.bottom_layer_count,
            total_pixels,
            prepared: Vec::with_capacity(job.total_layers as usize),
        })))
    }

    fn estimate_encode_progress_units(&self, rendered_layers: &RenderedLayersV3) -> u32 {
        let layers = rendered_layers
            .raw_mask_layers
            .as_ref()
            .map(|v| v.len() as u32)
            .unwrap_or(0);
        layers.saturating_mul(2).saturating_add(1).max(1)
    }

    fn encode_container_from_rendered_layers_with_progress(
        &self,
        job: &SliceJobV3,
        rendered_layers: &RenderedLayersV3,
        _layer_area_stats: &[LayerAreaStatsV3],
        on_progress: Option<&dyn Fn(u32, u32)>,
    ) -> Result<Vec<u8>, SlicerV3Error> {
        let Some(raw_masks) = rendered_layers.raw_mask_layers.as_ref() else {
            return Err(SlicerV3Error::MissingRenderedLayerPayload(
                "raw mask layers are required for Goo encoding".to_string(),
            ));
        };

        if raw_masks.is_empty() {
            return Err(SlicerV3Error::MissingRenderedLayerPayload(
                "no rendered layers were provided for Goo encoding".to_string(),
            ));
        }

        let expected_pixels =
            (job.source_width_px as usize).saturating_mul(job.source_height_px as usize);
        for (idx, layer) in raw_masks.iter().enumerate() {
            if layer.len() != expected_pixels {
                return Err(SlicerV3Error::MissingRenderedLayerPayload(format!(
                    "Goo layer {idx} size mismatch: expected {expected_pixels} bytes, got {}",
                    layer.len()
                )));
            }
        }

        if parse_goo_format_version_hint_from_job(job) == Some(GooFormatVersion::V51) {
            return encode_goo_v5_container_from_raw_masks(job, raw_masks, on_progress);
        }

        let timing = parse_timing_model_from_job(job);
        let threshold = parse_threshold_from_job(job);
        let is_anti_aliased = job.produces_grayscale_output();

        let total_prepare = raw_masks.len() as u32;
        let total_layout = raw_masks.len() as u32;
        let total_progress = total_prepare
            .saturating_add(total_layout)
            .saturating_add(1)
            .max(1);

        let prepare_progress = on_progress.map(|progress| {
            move |done: u32, total: u32| {
                let safe_total = total.max(1);
                let mapped = ((done.min(safe_total) as u64) * (total_prepare as u64)
                    / (safe_total as u64)) as u32;
                progress(mapped, total_progress);
            }
        });

        let prepared = prepare_layers_for_goo_with_progress(
            raw_masks,
            is_anti_aliased,
            threshold,
            job.layer_height_mm,
            timing.bottom_layer_count,
            prepare_progress.as_ref().map(|cb| cb as &dyn Fn(u32, u32)),
        );

        let encoded_bytes: usize = prepared.iter().map(|l| l.encoded.len()).sum();
        if encoded_bytes == 0 {
            return Err(SlicerV3Error::UnsupportedOutput(
                "Goo encoding produced empty payload".to_string(),
            ));
        }

        let layout_progress = on_progress.map(|progress| {
            move |done: u32, total: u32| {
                let safe_total = total.max(1);
                let mapped = ((done.min(safe_total) as u64) * (total_layout as u64)
                    / (safe_total as u64)) as u32;
                progress(total_prepare.saturating_add(mapped), total_progress);
            }
        });

        let bytes = build_goo_container_bytes_with_progress(
            job,
            &prepared,
            layout_progress.as_ref().map(|cb| cb as &dyn Fn(u32, u32)),
        )?;

        if let Some(progress) = on_progress {
            progress(total_progress, total_progress);
        }

        Ok(bytes)
    }

    fn encode_container_from_rendered_layers(
        &self,
        job: &SliceJobV3,
        rendered_layers: &RenderedLayersV3,
        layer_area_stats: &[LayerAreaStatsV3],
    ) -> Result<Vec<u8>, SlicerV3Error> {
        self.encode_container_from_rendered_layers_with_progress(
            job,
            rendered_layers,
            layer_area_stats,
            None,
        )
    }

    fn encode_container_to_path(
        &self,
        job: &SliceJobV3,
        rendered_layers: &RenderedLayersV3,
        layer_area_stats: &[LayerAreaStatsV3],
        output_path: &Path,
    ) -> Result<(), SlicerV3Error> {
        let bytes =
            self.encode_container_from_rendered_layers(job, rendered_layers, layer_area_stats)?;
        std::fs::write(output_path, bytes)?;
        Ok(())
    }

    fn read_layer_preview_png(
        &self,
        path: &Path,
        layer_number: u32,
    ) -> Result<Vec<u8>, SlicerV3Error> {
        self::read_layer_preview_png(path, layer_number).map_err(SlicerV3Error::LayerPreview)
    }
}

/// Reads a single layer preview PNG from a Goo binary file.
/// `layer_number` is 1-based.
pub fn read_layer_preview_png(path: &Path, layer_number: u32) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};

    if layer_number == 0 {
        return Err("Layer number must be >= 1".to_string());
    }

    let mut file =
        std::fs::File::open(path).map_err(|e| format!("Failed opening Goo file: {e}"))?;

    // Validate the 8-byte file magic that follows the 4-byte version string.
    let mut head = [0u8; 12];
    file.read_exact(&mut head)
        .map_err(|e| format!("Goo header read failed: {e}"))?;
    if head[4..12] != goo_types::GOO_FILE_MAGIC {
        return Err("Goo file magic mismatch".to_string());
    }

    // Version dispatch: V5.1 uses the LE DRAM-table layout.
    if &head[0..4] == goo_types::GOO_V5_MAGIC {
        return read_goo_v5_layer_preview_png(&mut file, layer_number);
    }

    // Fixed post-preview numeric block: LayerCount, ResolutionX, ResolutionY.
    file.seek(SeekFrom::Start(goo_types::GOO_LAYER_COUNT_OFFSET))
        .map_err(|e| format!("Goo header seek failed: {e}"))?;

    let mut block = [0u8; 8];
    file.read_exact(&mut block)
        .map_err(|e| format!("Goo layer count read failed: {e}"))?;
    let layer_count = u32::from_be_bytes(block[0..4].try_into().unwrap());
    let width_px = u16::from_be_bytes(block[4..6].try_into().unwrap()) as u32;
    let height_px = u16::from_be_bytes(block[6..8].try_into().unwrap()) as u32;

    if width_px == 0 || height_px == 0 {
        return Err(format!(
            "Goo file reports invalid dimensions {width_px}×{height_px}"
        ));
    }
    if layer_number > layer_count {
        return Err(format!(
            "Layer {layer_number} out of range (file has {layer_count} layers)"
        ));
    }

    file.seek(SeekFrom::Start(goo_types::GOO_LAYER_DEF_ADDRESS_OFFSET))
        .map_err(|e| format!("Goo layer def address seek failed: {e}"))?;
    let mut addr = [0u8; 4];
    file.read_exact(&mut addr)
        .map_err(|e| format!("Goo layer def address read failed: {e}"))?;
    let mut record_offset = u32::from_be_bytes(addr) as u64;

    // Layer records are stored inline (no offset table): each is a fixed
    // 70-byte definition ending in DataLength, then the RLE payload, then a
    // trailing CRLF. Walk records up to the requested layer.
    let layer_index = layer_number - 1;
    let mut def = [0u8; goo_types::GOO_LAYER_DEF_SIZE];
    for _ in 0..layer_index {
        file.seek(SeekFrom::Start(record_offset))
            .map_err(|e| format!("Goo layer def seek failed: {e}"))?;
        file.read_exact(&mut def)
            .map_err(|e| format!("Goo layer def read failed: {e}"))?;
        let data_len = u32::from_be_bytes(def[66..70].try_into().unwrap()) as u64;
        record_offset += goo_types::GOO_LAYER_DEF_SIZE as u64 + data_len + 2;
    }

    file.seek(SeekFrom::Start(record_offset))
        .map_err(|e| format!("Goo layer def seek failed: {e}"))?;
    file.read_exact(&mut def)
        .map_err(|e| format!("Goo layer def read failed: {e}"))?;
    let data_len = u32::from_be_bytes(def[66..70].try_into().unwrap()) as usize;

    let mut rle_bytes = vec![0u8; data_len];
    file.read_exact(&mut rle_bytes)
        .map_err(|e| format!("Goo layer RLE read failed: {e}"))?;

    let expected_pixels = width_px as usize * height_px as usize;
    let pixels = decode_goo_rle(&rle_bytes, expected_pixels)?;
    encode_pixels_as_grayscale_png(width_px, height_px, &pixels)
}

/// Reads a single layer preview from a GOO V5.1 file and returns it as a
/// grayscale PNG. The caller has already validated the 12-byte header and
/// positioned the cursor at byte 12.
fn read_goo_v5_layer_preview_png(
    file: &mut std::fs::File,
    layer_number: u32,
) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};

    // ── Numeric block (LE, at GOO_V5_PARAMS_OFFSET = 195 310) ──────────
    file.seek(SeekFrom::Start(goo_types::GOO_V5_PARAMS_OFFSET as u64))
        .map_err(|e| format!("Goo V5 params seek failed: {e}"))?;

    let mut block = [0u8; 8];
    file.read_exact(&mut block)
        .map_err(|e| format!("Goo V5 params read failed: {e}"))?;
    let layer_count = u32::from_le_bytes(block[0..4].try_into().unwrap());
    let width_px = u16::from_le_bytes(block[4..6].try_into().unwrap()) as u32;
    let height_px = u16::from_le_bytes(block[6..8].try_into().unwrap()) as u32;

    if width_px == 0 || height_px == 0 {
        return Err(format!(
            "Goo V5 file reports invalid dimensions {width_px}×{height_px}"
        ));
    }
    if layer_number > layer_count {
        return Err(format!(
            "Layer {layer_number} out of range (file has {layer_count} layers)"
        ));
    }

    // ── Preamble: pixel_bit_width ──────────────────────────────────────
    file.seek(SeekFrom::Start(
        goo_types::GOO_V5_PREAMBLE_OFFSET as u64 + 14,
    ))
    .map_err(|e| format!("Goo V5 preamble seek failed: {e}"))?;
    let mut pixel_bit_width = [0u8; 1];
    file.read_exact(&mut pixel_bit_width)
        .map_err(|e| format!("Goo V5 preamble read failed: {e}"))?;
    let pixel_bit_width = pixel_bit_width[0];

    // ── Compute structural offsets ─────────────────────────────────────
    let l = layer_count as u64;
    let ldt_start = goo_types::GOO_V5_LDT_START as u64; // 195 493
    let t1_end = ldt_start + l * 8;
    let defs_base = ldt_start + l * 24 + goo_types::GOO_V5_RDT_PAD_SIZE as u64;
    let rle_start = defs_base + l * (goo_types::GOO_V5_LAYER_DEF_SIZE as u64);

    let total_blocks = (l * 2) as usize; // 2 panels per layer

    // ── Read T2 / IEDT block sizes ─────────────────────────────────────
    file.seek(SeekFrom::Start(t1_end))
        .map_err(|e| format!("Goo V5 IEDT seek failed: {e}"))?;
    let mut t2_buf = vec![0u8; total_blocks * 8];
    file.read_exact(&mut t2_buf)
        .map_err(|e| format!("Goo V5 IEDT read failed: {e}"))?;

    let mut block_sizes = Vec::with_capacity(total_blocks);
    for entry in t2_buf.chunks_exact(8) {
        let page_size =
            u32::from_le_bytes(entry[4..8].try_into().unwrap());
        block_sizes.push((page_size >> 8) as usize);
    }

    // ── Locate target layer's two panels ───────────────────────────────
    let layer_index = (layer_number - 1) as usize;
    let first_block = layer_index * 2;
    let panel_offset: usize = block_sizes[..first_block].iter().sum();
    let left_size = block_sizes[first_block];
    let right_size = block_sizes[first_block + 1];
    let total_read = left_size + right_size;

    file.seek(SeekFrom::Start(rle_start + panel_offset as u64))
        .map_err(|e| format!("Goo V5 RLE seek failed: {e}"))?;
    let mut rle_buf = vec![0u8; total_read];
    file.read_exact(&mut rle_buf)
        .map_err(|e| format!("Goo V5 RLE read failed: {e}"))?;

    let left_block = &rle_buf[..left_size];
    let right_block = &rle_buf[left_size..];

    // ── Decode panels ──────────────────────────────────────────────────
    let half_width = (width_px as usize) / 2;
    let panel_pixels = half_width * (height_px as usize);
    let max_level: u8 = if pixel_bit_width >= 8 {
        255
    } else {
        (1u16 << pixel_bit_width) as u8 - 1
    };

    let decode_panels = |left: &[u8], right: &[u8]| -> Result<(Vec<u8>, Vec<u8>), String> {
        // Try VUF first (default / superset); fall back to binary.
        match decode_panel_vuf(left, panel_pixels, max_level) {
            Ok(lp) => match decode_panel_vuf(right, panel_pixels, max_level) {
                Ok(rp) => return Ok((lp, rp)),
                Err(_) => {}
            },
            Err(_) => {}
        }
        // Binary fallback
        let lp = decode_panel_binary(left, panel_pixels)?;
        let rp = decode_panel_binary(right, panel_pixels)?;
        Ok((lp, rp))
    };

    let (left_pixels, right_pixels) = decode_panels(left_block, right_block)
        .map_err(|e| format!("Goo V5 layer {layer_number} panel decode failed: {e}"))?;

    // ── Interleave half-screen panels into full-width pixel buffer ─────
    let full_pixels = (width_px as usize) * (height_px as usize);
    let mut stacked = Vec::with_capacity(full_pixels);
    for row in 0..(height_px as usize) {
        let r0 = row * half_width;
        let r1 = (row + 1) * half_width;
        stacked.extend_from_slice(&left_pixels[r0..r1]);
        stacked.extend_from_slice(&right_pixels[r0..r1]);
    }

    encode_pixels_as_grayscale_png(width_px, height_px, &stacked)
}

/// Decodes Goo run-length encoded layer data (0x55 magic + chunks +
/// one's-complement checksum) into a flat grayscale pixel buffer.
fn decode_goo_rle(data: &[u8], expected_pixels: usize) -> Result<Vec<u8>, String> {
    if data.len() < 2 || data[0] != goo_types::GOO_LAYER_MAGIC {
        return Err("Goo layer RLE missing 0x55 magic".to_string());
    }

    let payload = &data[1..data.len() - 1];
    let sum: u8 = payload.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    if !sum != data[data.len() - 1] {
        return Err(format!(
            "Goo layer RLE checksum mismatch: expected {:#04x}, got {:#04x}",
            !sum,
            data[data.len() - 1]
        ));
    }

    let mut pixels = Vec::with_capacity(expected_pixels);
    let mut previous_color: u8 = 0;
    let mut i = 0usize;

    while i < payload.len() && pixels.len() < expected_pixels {
        let byte0 = payload[i];
        i += 1;
        let chunk_type = byte0 >> 6;

        if chunk_type == 0b10 {
            // Difference chunk: bits [3:0] hold the delta from the previous
            // pixel, bit 5 the sign, bit 4 an extended one-byte stride.
            let diff = byte0 & 0x0F;
            let color = if byte0 & 0x20 != 0 {
                previous_color.wrapping_sub(diff)
            } else {
                previous_color.wrapping_add(diff)
            };
            let stride = if byte0 & 0x10 != 0 {
                if i >= payload.len() {
                    break;
                }
                let s = payload[i] as u32;
                i += 1;
                s
            } else {
                1
            };

            let remaining = expected_pixels - pixels.len();
            for _ in 0..(stride as usize).min(remaining) {
                pixels.push(color);
            }
            previous_color = color;
            continue;
        }

        // Gray chunks carry the color byte immediately after the chunk byte,
        // before any extended run-length bytes.
        let color = match chunk_type {
            0b00 => 0x00,
            0b11 => 0xFF,
            _ => {
                if i >= payload.len() {
                    break;
                }
                let c = payload[i];
                i += 1;
                c
            }
        };

        let stride_bits = (byte0 >> 4) & 0x3;
        let ext_len = stride_bits as usize;
        if i + ext_len > payload.len() {
            break;
        }
        let mut run_len = (byte0 & 0x0F) as u32;
        for k in 0..ext_len {
            run_len |= (payload[i + k] as u32) << (4 + 8 * (ext_len - 1 - k));
        }
        i += ext_len;

        let remaining = expected_pixels - pixels.len();
        for _ in 0..(run_len as usize).min(remaining) {
            pixels.push(color);
        }
        previous_color = color;
    }

    pixels.resize(expected_pixels, 0);
    Ok(pixels)
}

/// Encodes a flat grayscale pixel buffer as an 8-bit grayscale PNG.
fn encode_pixels_as_grayscale_png(
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| format!("Goo PNG header write failed: {e}"))?;
    writer
        .write_image_data(pixels)
        .map_err(|e| format!("Goo PNG data write failed: {e}"))?;
    drop(writer);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::goo_layout::{encode_single_goo_layer_from_raw_mask, goo_rle_encode};
    use super::goo_metadata::{parse_threshold_from_metadata, parse_timing_model_from_metadata};
    use super::goo_types::{
        GOO_FILE_MAGIC, GOO_FILE_VERSION, GOO_HEADER_SIZE, GOO_LAYER_COUNT_OFFSET,
        GOO_LAYER_DEF_ADDRESS_OFFSET, GOO_LAYER_DEF_SIZE,
    };
    use super::{build_goo_container_bytes, decode_goo_rle, read_layer_preview_png};
    use crate::types::SliceJobV3;

    fn make_test_job() -> SliceJobV3 {
        SliceJobV3 {
            output_format: ".goo".to_string(),
            source_width_px: 4,
            source_height_px: 4,
            width_px: 4,
            height_px: 4,
            build_width_mm: 10.0,
            build_depth_mm: 20.0,
            layer_height_mm: 0.05,
            total_layers: 2,
            anti_aliasing_level: "Off".to_string(),
            metadata_json: "{}".to_string(),
            ..Default::default()
        }
    }

    fn make_prepared_layers(job: &SliceJobV3, bottom_layer_count: u32) -> Vec<super::goo_types::GooPreparedLayer> {
        let pixels = (job.source_width_px * job.source_height_px) as usize;
        let mask = vec![255u8; pixels];
        (0..2)
            .map(|index| {
                encode_single_goo_layer_from_raw_mask(
                    index,
                    &mask,
                    false,
                    127,
                    job.layer_height_mm,
                    bottom_layer_count,
                )
            })
            .collect()
    }

    #[test]
    fn header_aa_level_follows_the_job_pixels() {
        use super::goo_metadata::parse_goo_build_model_from_job;
        // R9-5 (B2): binary layers say 1, not the old fixed 8.
        let off = make_test_job();
        assert!(!off.produces_grayscale_output());
        assert_eq!(parse_goo_build_model_from_job(&off).anti_aliasing_level, 1);
        let mut aa = make_test_job();
        aa.anti_aliasing_level = "8x".to_string();
        assert!(aa.produces_grayscale_output());
        assert_eq!(parse_goo_build_model_from_job(&aa).anti_aliasing_level, 8);
        // An explicit value in the metadata still wins.
        let mut explicit = make_test_job();
        explicit.metadata_json = r#"{ "goo": { "antiAliasingLevel": 4 } }"#.to_string();
        assert_eq!(parse_goo_build_model_from_job(&explicit).anti_aliasing_level, 4);
    }

    #[test]
    fn metadata_threshold_defaults_when_missing_or_invalid() {
        assert_eq!(parse_threshold_from_metadata("{}"), 127);
        assert_eq!(parse_threshold_from_metadata("not-json"), 127);
    }

    #[test]
    fn metadata_threshold_reads_supported_paths() {
        let direct = r#"{ "goo": { "binaryThreshold": 180 } }"#;
        let nested = r#"{ "export": { "goo": { "binaryThreshold": 200 } } }"#;
        let material = r#"{ "material": { "binaryThreshold": 90 } }"#;

        assert_eq!(parse_threshold_from_metadata(direct), 180);
        assert_eq!(parse_threshold_from_metadata(nested), 200);
        assert_eq!(parse_threshold_from_metadata(material), 90);
    }

    #[test]
    fn metadata_timing_prefers_goo_over_material() {
        let meta = r#"{
            "material": {
                "liftDistanceMm": 4.0,
                "liftSpeedMmMin": 40.0,
                "retractSpeedMmMin": 120.0,
                "bottomLayerCount": 4
            },
            "goo": {
                "liftDistanceMm": 7.5,
                "liftSpeedMmMin": 65.0,
                "retractSpeedMmMin": 190.0,
                "bottomLayerCount": 8
            }
        }"#;

        let timing = parse_timing_model_from_metadata(meta);
        assert!((timing.lift_distance_mm - 7.5).abs() < f32::EPSILON);
        assert!((timing.lift_speed_mm_min - 65.0).abs() < f32::EPSILON);
        assert!((timing.retract_speed_mm_min - 190.0).abs() < f32::EPSILON);
        assert_eq!(timing.bottom_layer_count, 8);
    }

    #[test]
    fn metadata_timing_reads_wait_times_from_goo_namespace() {
        // Wait times live under `goo.*` with every other GOO field. Nothing
        // writes GOO fields under `ctb.*`: that lookup was a leftover from
        // sharing the CTB plugin's code layout, and it is gone.
        let meta = r#"{
            "goo": {
                "waitTimeBeforeCureSec": 1.5,
                "waitTimeAfterCureSec": 0.5,
                "bottomWaitTimeAfterLiftSec": 2.0
            }
        }"#;

        let timing = parse_timing_model_from_metadata(meta);
        assert!((timing.wait_time_before_cure_sec - 1.5).abs() < f32::EPSILON);
        assert!((timing.wait_time_after_cure_sec - 0.5).abs() < f32::EPSILON);
        assert!((timing.bottom_wait_time_after_lift_sec - 2.0).abs() < f32::EPSILON);
        assert_eq!(timing.delay_mode, 1);
    }

    #[test]
    fn metadata_timing_simple_mode_zeroes_two_stage_fields() {
        let meta = r#"{
            "printer": {
                "settingsMode": "simple"
            },
            "goo": {
                "liftDistanceMm": 6.0,
                "liftSpeedMmMin": 60.0,
                "retractDistanceMm": 4.0,
                "retractSpeedMmMin": 150.0,
                "liftDistance2Mm": 2.5,
                "liftSpeed2MmMin": 75.0,
                "retractDistance2Mm": 1.25,
                "retractSpeed2MmMin": 110.0,
                "bottomRetractDistance2Mm": 0.8,
                "bottomRetractSpeed2MmMin": 90.0
            }
        }"#;

        let timing = parse_timing_model_from_metadata(meta);
        assert!((timing.lift_distance2_mm - 0.0).abs() < f32::EPSILON);
        assert!((timing.lift_speed2_mm_min - 0.0).abs() < f32::EPSILON);
        assert!((timing.retract_distance2_mm - 0.0).abs() < f32::EPSILON);
        assert!((timing.retract_speed2_mm_min - 0.0).abs() < f32::EPSILON);
        assert!((timing.bottom_retract_distance2_mm - 0.0).abs() < f32::EPSILON);
        assert!((timing.bottom_retract_speed2_mm_min - 0.0).abs() < f32::EPSILON);
    }

    #[test]
    fn metadata_timing_tilting_mode_overrides_motion() {
        let meta = r#"{
            "printer": {
                "settingsMode": "tilting"
            },
            "material": {
                "layerHeightMm": 0.1,
                "liftDistanceMm": 6.0,
                "liftSpeedMmMin": 80.0,
                "retractSpeedMmMin": 200.0
            }
        }"#;

        let timing = parse_timing_model_from_metadata(meta);
        assert!((timing.lift_speed_mm_min - 60.0).abs() < f32::EPSILON);
        assert!((timing.bottom_lift_speed_mm_min - 60.0).abs() < f32::EPSILON);
        assert!((timing.retract_speed_mm_min - 150.0).abs() < f32::EPSILON);
        assert!((timing.bottom_retract_speed_mm_min - 150.0).abs() < f32::EPSILON);
        assert!((timing.lift_distance_mm - 0.1).abs() < f32::EPSILON);
        assert!((timing.bottom_lift_distance_mm - 0.1).abs() < f32::EPSILON);
    }

    #[test]
    fn metadata_pwm_percent_maps_to_byte_range() {
        let meta = r#"{ "goo": { "projectorPwmPercent": 50.0 } }"#;
        let timing = parse_timing_model_from_metadata(meta);
        assert_eq!(timing.light_pwm, 128);
        // Bottom PWM inherits the normal percentage when unset.
        assert_eq!(timing.bottom_light_pwm, 128);

        let full = parse_timing_model_from_metadata("{}");
        assert_eq!(full.light_pwm, 255);
        assert_eq!(full.bottom_light_pwm, 255);
        assert_eq!(full.delay_mode, 0);
    }

    #[test]
    fn container_header_is_exact_size_and_versioned() {
        let job = make_test_job();
        let prepared = make_prepared_layers(&job, 1);

        let bytes = build_goo_container_bytes(&job, &prepared).expect("container should build");

        assert_eq!(&bytes[0..4], GOO_FILE_VERSION);
        assert_eq!(&bytes[4..12], &GOO_FILE_MAGIC);

        let layer_count_off = GOO_LAYER_COUNT_OFFSET as usize;
        let layer_count =
            u32::from_be_bytes(bytes[layer_count_off..layer_count_off + 4].try_into().unwrap());
        assert_eq!(layer_count, 2);

        let addr_off = GOO_LAYER_DEF_ADDRESS_OFFSET as usize;
        let layer_def_address =
            u32::from_be_bytes(bytes[addr_off..addr_off + 4].try_into().unwrap());
        assert_eq!(layer_def_address, GOO_HEADER_SIZE);

        // Footer: three padding bytes then the file magic.
        let len = bytes.len();
        assert_eq!(&bytes[len - 8..], &GOO_FILE_MAGIC);
        assert_eq!(&bytes[len - 11..len - 8], &[0u8, 0, 0]);
    }

    #[test]
    fn container_layer_defs_use_bottom_then_normal_timing() {
        let mut job = make_test_job();
        job.metadata_json = r#"{
            "material": {
                "normalExposureSec": 2.0,
                "bottomExposureSec": 20.0,
                "bottomLayerCount": 1
            }
        }"#
        .to_string();

        let prepared = make_prepared_layers(&job, 1);
        let layer0_len = prepared[0].encoded.len();

        let bytes = build_goo_container_bytes(&job, &prepared).expect("container should build");

        // ExposureTime sits at layer def offset +10 (Pause 2 + PausePositionZ 4 + PositionZ 4).
        let def0 = GOO_HEADER_SIZE as usize;
        let exposure0 =
            f32::from_be_bytes(bytes[def0 + 10..def0 + 14].try_into().unwrap());
        assert!((exposure0 - 20.0).abs() < f32::EPSILON);

        let def1 = def0 + GOO_LAYER_DEF_SIZE + layer0_len + 2;
        let exposure1 =
            f32::from_be_bytes(bytes[def1 + 10..def1 + 14].try_into().unwrap());
        assert!((exposure1 - 2.0).abs() < f32::EPSILON);

        // DataLength is the final field of each definition, followed by the
        // RLE payload and a trailing CRLF.
        let data_len0 =
            u32::from_be_bytes(bytes[def0 + 66..def0 + 70].try_into().unwrap()) as usize;
        assert_eq!(data_len0, layer0_len);
        assert_eq!(
            &bytes[def0 + GOO_LAYER_DEF_SIZE + data_len0..def0 + GOO_LAYER_DEF_SIZE + data_len0 + 2],
            &[0x0D, 0x0A]
        );
    }

    #[test]
    fn goo_rle_roundtrip_through_decoder() {
        let mut pixels = vec![0x80u8; 20];
        pixels.extend_from_slice(&[0x00; 5]);
        pixels.extend_from_slice(&[0xFF; 7]);
        pixels.extend_from_slice(&[0x42; 300]);

        let encoded = goo_rle_encode(&pixels);
        let decoded = decode_goo_rle(&encoded, pixels.len()).expect("decode should succeed");
        assert_eq!(decoded, pixels);
    }

    #[test]
    fn goo_rle_decoder_rejects_bad_checksum() {
        let mut encoded = goo_rle_encode(&[0xFF; 16]);
        let last = encoded.len() - 1;
        encoded[last] ^= 0xFF;
        assert!(decode_goo_rle(&encoded, 16).is_err());
    }

    // ── GOO V5.1 ──────────────────────────────────────────────────────────

    use super::goo_metadata::{parse_goo_format_version_hint, GooFormatVersion};
    use super::goo_types::{
        GooV5PreparedLayer, GOO_V5_FOOTER_BLOB_SIZE, GOO_V5_LDT_MARKER,
        GOO_V5_LDT_START, GOO_V5_MAGIC, GOO_V5_PARAMS_OFFSET, GOO_V5_PREAMBLE_OFFSET,
    };
    use super::goo_v5::{build_goo_v5_container_bytes, write_goo_v5_t2};
    use super::goo_v5_rle::{decode_panel_binary, decode_panel_vuf, encode_panel_from_mask_window};

    fn u32_le(bytes: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
    }

    fn f32_le(bytes: &[u8], offset: usize) -> f32 {
        f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
    }

    fn make_v5_test_job() -> SliceJobV3 {
        let mut job = make_test_job();
        job.format_version = Some("v5.1".to_string());
        job.metadata_json = r#"{
            "material": {
                "normalExposureSec": 2.0,
                "bottomExposureSec": 20.0,
                "bottomLayerCount": 1
            }
        }"#
        .to_string();
        job
    }

    fn make_v5_prepared(job: &SliceJobV3, masks: &[Vec<u8>]) -> Vec<GooV5PreparedLayer> {
        let settings = super::goo_metadata::parse_goo_v5_settings_from_job(job);
        let full_width = job.source_width_px as usize;
        let height = job.source_height_px as usize;
        let half = full_width / 2;
        masks
            .iter()
            .enumerate()
            .map(|(index, mask)| GooV5PreparedLayer {
                index,
                blocks: [(0usize, half), (half, full_width - half)]
                    .iter()
                    .map(|&(start, w)| {
                        encode_panel_from_mask_window(
                            mask, full_width, height, start, w, &settings, 127, false,
                        )
                    })
                    .collect(),
            })
            .collect()
    }

    #[test]
    fn goo_v5_hint_parses_supported_tokens() {
        assert_eq!(
            parse_goo_format_version_hint(Some("v5.1")),
            Some(GooFormatVersion::V51)
        );
        assert_eq!(
            parse_goo_format_version_hint(Some("V5")),
            Some(GooFormatVersion::V51)
        );
        assert_eq!(
            parse_goo_format_version_hint(Some("goo-v5.1")),
            Some(GooFormatVersion::V51)
        );
        assert_eq!(
            parse_goo_format_version_hint(Some("v1.2")),
            Some(GooFormatVersion::V12)
        );
        assert_eq!(parse_goo_format_version_hint(None), None);
        assert_eq!(parse_goo_format_version_hint(Some("unknown")), None);
    }

    #[test]
    fn goo_v5_container_layout_tables_and_md5() {
        let job = make_v5_test_job();
        // Layer 0: solid white. Layer 1: white band crossing the seam.
        let mask0 = vec![255u8; 16];
        let mut mask1 = vec![0u8; 16];
        for row in 0..4 {
            mask1[row * 4 + 1] = 255;
            mask1[row * 4 + 2] = 255;
        }
        let prepared = make_v5_prepared(&job, &[mask0.clone(), mask1.clone()]);
        let bytes = build_goo_v5_container_bytes(&job, &prepared).expect("container");

        // Optional dump for external reference-decoder validation.
        if let Ok(path) = std::env::var("GOO_V5_TEST_DUMP") {
            let _ = std::fs::write(path, &bytes);
        }

        // Header + identity strings (§16 — printer-validated).
        assert_eq!(&bytes[0..4], GOO_V5_MAGIC);
        assert_eq!(u32_le(&bytes, 4), 7);
        assert_eq!(&bytes[8..12], b"DLP\0");
        assert_eq!(&bytes[12..28], b"ELEGOO SatelLite");
        assert_eq!(&bytes[92..108], b"ELEGOO Jupiter 2");
        assert_eq!(&bytes[124..140], b"ELEGOO Jupiter 2");
        assert_eq!(&bytes[156..163], b"Normal\0");

        // Printer parameters.
        let params = GOO_V5_PARAMS_OFFSET as usize;
        assert_eq!(u32_le(&bytes, params), 2); // layer count
        assert_eq!(
            u16::from_le_bytes(bytes[params + 4..params + 6].try_into().unwrap()),
            4
        ); // resolution X
        assert_eq!(u32_le(&bytes, 195_470), GOO_V5_PREAMBLE_OFFSET); // offset of layer content

        // Preamble (§4.1).
        let pre = GOO_V5_PREAMBLE_OFFSET as usize;
        let ldt_start = GOO_V5_LDT_START as usize;
        let l = 2usize;
        let iedt = ldt_start + l * 8;
        let rdt_marker = ldt_start + l * 24 + 1;
        let defs_base = ldt_start + l * 24 + 14;
        assert_eq!(bytes[pre], 2); // PartitionCount
        assert_eq!(u32_le(&bytes, pre + 1), GOO_V5_LDT_MARKER);
        assert_eq!(u32_le(&bytes, pre + 5), iedt as u32);
        assert_eq!(u32_le(&bytes, pre + 9), rdt_marker as u32);
        assert_eq!(bytes[pre + 14], 8); // PixelBitWidth (VUF default)
        assert_eq!(bytes[pre + 15], 0xA1); // LDT magic

        // T1: [offset_to_def][66] per layer.
        assert_eq!(u32_le(&bytes, ldt_start), defs_base as u32);
        assert_eq!(u32_le(&bytes, ldt_start + 4), 66);
        assert_eq!(u32_le(&bytes, ldt_start + 8), (defs_base + 66) as u32);

        // T2: addr0 formula, page_size = block_bytes × 256, −162 after block 0.
        let block_sizes: Vec<usize> = prepared
            .iter()
            .flat_map(|p| p.blocks.iter().map(|b| b.len()))
            .collect();
        let addr0: u64 = 0x3A2 + 50_049_024 + 23_040 * 2;
        assert_eq!(u32_le(&bytes, iedt), addr0 as u32);
        assert_eq!(u32_le(&bytes, iedt + 4), (block_sizes[0] * 256) as u32);
        let addr1 = addr0 + (block_sizes[0] as u64) * 256 - 162;
        assert_eq!(u32_le(&bytes, iedt + 8), (addr1 & 0xFFFF_FFFF) as u32);

        // RDT pad: 00 A3 count=1 [end_of_rle][blob size].
        let pad = ldt_start + l * 24;
        let total_rle: usize = block_sizes.iter().sum();
        let end_of_rle = defs_base + l * 66 + total_rle;
        assert_eq!(bytes[pad], 0);
        assert_eq!(bytes[pad + 1], 0xA3);
        assert_eq!(u32_le(&bytes, pad + 2), 1);
        assert_eq!(u32_le(&bytes, pad + 6), end_of_rle as u32);
        assert_eq!(u32_le(&bytes, pad + 10), GOO_V5_FOOTER_BLOB_SIZE as u32);

        // Layer defs: bottom layer uses bottom exposure, CRLF-terminated.
        assert!((f32_le(&bytes, defs_base + 6) - 0.05).abs() < 1e-6); // position Z
        assert!((f32_le(&bytes, defs_base + 10) - 20.0).abs() < f32::EPSILON);
        assert_eq!(&bytes[defs_base + 64..defs_base + 66], &[0x0D, 0x0A]);
        assert!((f32_le(&bytes, defs_base + 66 + 10) - 2.0).abs() < f32::EPSILON);

        // Decode every panel via the T2 sizes and reassemble the layers.
        let rle_start = defs_base + l * 66;
        let mut pos = rle_start;
        let mut panels = Vec::new();
        for size in &block_sizes {
            panels.push(decode_panel_vuf(&bytes[pos..pos + size], 8, 255).expect("panel"));
            pos += size;
        }
        assert_eq!(pos, end_of_rle);
        for (layer, mask) in [(0usize, &mask0), (1usize, &mask1)] {
            let (left, right) = (&panels[layer * 2], &panels[layer * 2 + 1]);
            let mut stacked = Vec::with_capacity(16);
            for row in 0..4 {
                stacked.extend_from_slice(&left[row * 2..row * 2 + 2]);
                stacked.extend_from_slice(&right[row * 2..row * 2 + 2]);
            }
            let expected: Vec<u8> = mask
                .iter()
                .map(|&p| if p > 127 { 255 } else { 0 })
                .collect();
            assert_eq!(stacked, expected, "layer {layer} reassembly");
        }

        // Footer: profile blob + trailing lowercase MD5 over everything else.
        let blob_start = bytes.len() - 32 - GOO_V5_FOOTER_BLOB_SIZE;
        assert_eq!(blob_start, end_of_rle);
        assert_eq!(bytes[blob_start], 0x66);
        assert_eq!(&bytes[blob_start + 1..blob_start + 8], b"Normal\0");
        assert!((f32_le(&bytes, bytes.len() - 42) - 1.15).abs() < f32::EPSILON);
        assert_eq!(u32_le(&bytes, bytes.len() - 38), 0);
        assert_eq!(&bytes[bytes.len() - 34..bytes.len() - 32], &[0x0D, 0x0A]);

        use md5::{Digest, Md5};
        let digest = Md5::digest(&bytes[..bytes.len() - 32]);
        let mut hex = String::new();
        for byte in digest {
            use std::fmt::Write;
            let _ = write!(hex, "{:02x}", byte);
        }
        assert_eq!(&bytes[bytes.len() - 32..], hex.as_bytes());
    }

    #[test]
    fn goo_v5_binary_mode_selectable_via_metadata() {
        let mut job = make_v5_test_job();
        job.metadata_json = r#"{ "goo": { "v5RleMode": "binary" } }"#.to_string();

        let mut mask = vec![0u8; 16];
        mask[5] = 255;
        mask[6] = 255;
        let prepared = make_v5_prepared(&job, &[mask]);
        let bytes = build_goo_v5_container_bytes(&job, &prepared).expect("container");

        // PixelBitWidth defaults to 3 on the binary path.
        assert_eq!(bytes[GOO_V5_PREAMBLE_OFFSET as usize + 14], 3);

        // The panels decode with the binary grammar.
        let l = 1usize;
        let defs_base = GOO_V5_LDT_START as usize + l * 24 + 14;
        let iedt = GOO_V5_LDT_START as usize + l * 8;
        let size0 = (u32_le(&bytes, iedt + 4) / 256) as usize;
        let rle_start = defs_base + l * 66;
        // mask[5] = row 1, col 1 → left-panel index row 1 × 2 + 1 = 3.
        let left = decode_panel_binary(&bytes[rle_start..rle_start + size0], 8).expect("panel");
        assert_eq!(left, vec![0, 0, 0, 255, 0, 0, 0, 0]);
    }

    #[test]
    fn goo_v5_t2_wrap_carries_into_page_size() {
        // Cumulative addresses crossing 2³² must keep clean low-32 addresses
        // while the wrap count rides in page_size (spec §5.1).
        let layer_count = 4u32;
        let sizes = vec![10_000_000usize; 8];
        let mut t2 = Vec::new();
        write_goo_v5_t2(&mut t2, &sizes, layer_count);
        assert_eq!(t2.len(), 8 * 8);

        let addr0: u128 = 0x3A2 + 50_049_024 + 23_040 * (layer_count as u128);
        let mut full: u128 = addr0;
        let mut saw_wrap = false;
        for (i, &size) in sizes.iter().enumerate() {
            let base = (size as u128) * 256;
            let addr = u32_le(&t2, i * 8);
            let page_size = u32_le(&t2, i * 8 + 4);
            assert_eq!(addr, (full & 0xFFFF_FFFF) as u32, "entry {i} addr");
            let wraps = (full >> 32) as u32;
            if wraps > 0 {
                saw_wrap = true;
            }
            assert_eq!(
                page_size,
                ((base as u64 + wraps as u64) & 0xFFFF_FFFF) as u32,
                "entry {i} page_size"
            );
            full += base;
            if i == 0 {
                full -= 162;
            }
        }
        assert!(saw_wrap, "test sizes should force at least one 2^32 wrap");
    }

    // ── V5.1 read_layer_preview_png round-trip tests ─────────────────────

    /// Decode a grayscale PNG payload into (width, height, pixels).
    fn decode_png_to_pixels(png_bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
        let decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
        let mut reader = decoder
            .read_info()
            .map_err(|e| format!("PNG read_info: {e}"))?;
        let mut buf = vec![0u8; reader.output_buffer_size()];
        let info = reader
            .next_frame(&mut buf)
            .map_err(|e| format!("PNG next_frame: {e}"))?;
        let pixels = buf[..info.buffer_size()].to_vec();
        Ok((info.width, info.height, pixels))
    }

    #[test]
    fn goo_v5_read_layer_preview_png_vuf_round_trip() {
        let job = make_v5_test_job();
        // Layer 0: solid white. Layer 1: white band crossing the seam.
        let mask0 = vec![255u8; 16];
        let mut mask1 = vec![0u8; 16];
        for row in 0..4 {
            mask1[row * 4 + 1] = 255;
            mask1[row * 4 + 2] = 255;
        }
        let prepared = make_v5_prepared(&job, &[mask0.clone(), mask1.clone()]);
        let bytes = build_goo_v5_container_bytes(&job, &prepared).expect("container");

        let dir = std::env::temp_dir();
        let path = dir.join("goo_v5_preview_test_vuf.goo");
        std::fs::write(&path, &bytes).expect("write");

        // Layer 1
        let png1 = read_layer_preview_png(&path, 1).expect("layer 1 preview");
        let (w, h, pixels) = decode_png_to_pixels(&png1).expect("decode png");
        assert_eq!(w, 4);
        assert_eq!(h, 4);
        let expected: Vec<u8> = mask0.iter().map(|&p| if p > 127 { 255 } else { 0 }).collect();
        assert_eq!(pixels, expected, "layer 1 (solid white)");

        // Layer 2
        let png2 = read_layer_preview_png(&path, 2).expect("layer 2 preview");
        let (w2, h2, pixels2) = decode_png_to_pixels(&png2).expect("decode png");
        assert_eq!(w2, 4);
        assert_eq!(h2, 4);
        let expected2: Vec<u8> = mask1.iter().map(|&p| if p > 127 { 255 } else { 0 }).collect();
        assert_eq!(pixels2, expected2, "layer 2 (cross-seam band)");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn goo_v5_read_layer_preview_png_binary_round_trip() {
        let mut job = make_v5_test_job();
        job.metadata_json = r#"{
            "material": {
                "normalExposureSec": 2.0,
                "bottomExposureSec": 20.0,
                "bottomLayerCount": 1
            },
            "goo": { "v5RleMode": "binary" }
        }"#
        .to_string();

        let mut mask = vec![0u8; 16];
        mask[5] = 255;
        mask[6] = 255;
        let prepared = make_v5_prepared(&job, &[mask.clone()]);
        let bytes = build_goo_v5_container_bytes(&job, &prepared).expect("container");

        let dir = std::env::temp_dir();
        let path = dir.join("goo_v5_preview_test_binary.goo");
        std::fs::write(&path, &bytes).expect("write");

        let png = read_layer_preview_png(&path, 1).expect("binary layer preview");
        let (w, h, pixels) = decode_png_to_pixels(&png).expect("decode png");
        assert_eq!(w, 4);
        assert_eq!(h, 4);
        let expected: Vec<u8> =
            mask.iter().map(|&p| if p > 127 { 255 } else { 0 }).collect();
        assert_eq!(pixels, expected, "binary-mode layer 1");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn goo_v5_read_layer_preview_png_version_dispatch() {
        // Build both a V1.2 and V5.1 file with the same simple mask; both
        // should produce the same pixel output when decoded via
        // read_layer_preview_png.
        let pixels = (4 * 4) as usize;
        let mask = vec![255u8; pixels];
        let dir = std::env::temp_dir();

        // ── V1.2 ──────────────────────────────────────────────────────
        let job_v12 = make_test_job();
        let prepared_v12 = make_prepared_layers(&job_v12, 1);
        let bytes_v12 = build_goo_container_bytes(&job_v12, &prepared_v12).expect("v12");
        let path_v12 = dir.join("goo_preview_dispatch_v12.goo");
        std::fs::write(&path_v12, &bytes_v12).expect("write v12");

        let png_v12 = read_layer_preview_png(&path_v12, 1).expect("v12 layer 1");
        let (w12, h12, px12) = decode_png_to_pixels(&png_v12).expect("v12 png");
        assert_eq!((w12, h12), (4, 4));
        assert!(px12.iter().all(|&p| p == 255), "v12 all white");

        // ── V5.1 ──────────────────────────────────────────────────────
        let job_v51 = make_v5_test_job();
        let prepared_v51 = make_v5_prepared(&job_v51, &[mask.clone()]);
        let bytes_v51 = build_goo_v5_container_bytes(&job_v51, &prepared_v51).expect("v51");
        let path_v51 = dir.join("goo_preview_dispatch_v51.goo");
        std::fs::write(&path_v51, &bytes_v51).expect("write v51");

        let png_v51 = read_layer_preview_png(&path_v51, 1).expect("v51 layer 1");
        let (w51, h51, px51) = decode_png_to_pixels(&png_v51).expect("v51 png");
        assert_eq!((w51, h51), (4, 4));
        assert!(px51.iter().all(|&p| p == 255), "v51 all white");

        // Both versions produce the identical pixel buffer.
        assert_eq!(px12, px51);

        let _ = std::fs::remove_file(&path_v12);
        let _ = std::fs::remove_file(&path_v51);
    }

    #[test]
    fn goo_v5_read_layer_preview_png_error_cases() {
        let job = make_v5_test_job();
        let mask = vec![0u8; 16];
        let prepared = make_v5_prepared(&job, &[mask]);
        let bytes = build_goo_v5_container_bytes(&job, &prepared).expect("container");

        let dir = std::env::temp_dir();
        let path = dir.join("goo_v5_preview_errors.goo");
        std::fs::write(&path, &bytes).expect("write");

        // Layer 0
        assert!(read_layer_preview_png(&path, 0).is_err());

        // Out-of-range layer
        assert!(read_layer_preview_png(&path, 99).is_err());

        let _ = std::fs::remove_file(&path);

        // Non-existent file
        let bad = dir.join("goo_v5_nonexistent.goo");
        assert!(read_layer_preview_png(&bad, 1).is_err());
    }

    #[test]
    fn goo_v5_read_layer_preview_png_empty_layer() {
        // All-black layer: the encoder emits a single black run per panel.
        let job = make_v5_test_job();
        let mask = vec![0u8; 16];
        let prepared = make_v5_prepared(&job, &[mask.clone()]);
        let bytes = build_goo_v5_container_bytes(&job, &prepared).expect("container");

        let dir = std::env::temp_dir();
        let path = dir.join("goo_v5_preview_empty.goo");
        std::fs::write(&path, &bytes).expect("write");

        let png = read_layer_preview_png(&path, 1).expect("empty layer");
        let (w, h, pixels) = decode_png_to_pixels(&png).expect("decode png");
        assert_eq!((w, h), (4, 4));
        assert!(pixels.iter().all(|&p| p == 0), "all-black layer");

        let _ = std::fs::remove_file(&path);
    }

    // ── Hellraicer: transition layers (T+1) and GOO V3.0 header ───────────

    use super::goo_encoder::{
        compute_print_time_seconds, compute_print_time_seconds_v30, layer_exposure_sec,
        transition_layer_exposure_sec,
    };
    use super::goo_metadata::{
        metadata_is_tilting_mode, parse_build_model_from_metadata,
        parse_timing_model_from_metadata_versioned,
    };

    const HDR: usize = GOO_LAYER_COUNT_OFFSET as usize; // 195310

    fn be_f32(bytes: &[u8], off: usize) -> f32 {
        f32::from_be_bytes(bytes[off..off + 4].try_into().unwrap())
    }

    fn fixed_str(bytes: &[u8], off: usize, len: usize) -> String {
        let raw = &bytes[off..off + len];
        let end = raw.iter().position(|&b| b == 0).unwrap_or(len);
        String::from_utf8_lossy(&raw[..end]).to_string()
    }

    /// Exposure time of every layer definition, walking the layer records.
    fn layer_exposures(bytes: &[u8], layers: usize) -> Vec<f32> {
        let mut off = GOO_HEADER_SIZE as usize;
        let mut out = Vec::new();
        for _ in 0..layers {
            out.push(be_f32(bytes, off + 10));
            let len = u32::from_be_bytes(bytes[off + 66..off + 70].try_into().unwrap()) as usize;
            off += GOO_LAYER_DEF_SIZE + len + 2;
        }
        out
    }

    fn prepared(job: &SliceJobV3, layers: usize, bottom: u32) -> Vec<super::goo_types::GooPreparedLayer> {
        let mask = vec![255u8; (job.source_width_px * job.source_height_px) as usize];
        (0..layers)
            .map(|i| encode_single_goo_layer_from_raw_mask(i, &mask, false, 127, job.layer_height_mm, bottom))
            .collect()
    }

    const SATURN16K_META: &str = r#"{
        "printer": { "name": "Saturn 4 Ultra 16K · GOO", "formatVersion": "v3.0" },
        "export": { "goo": { "settingsMode": "tilting" } },
        "goo": {
            "normalExposureSec": 2.05, "bottomExposureSec": 10.0, "bottomLayerCount": 4,
            "transitionLayerCount": 3, "layerHeightMm": 0.05,
            "liftDistanceMm": 6.0, "liftSpeedMmMin": 60.0,
            "liftDistance2Mm": 2.0, "liftSpeed2MmMin": 90.0,
            "waitTimeBeforeCureSec": 3.0
        }
    }"#;

    #[test]
    fn goo_transition_layers_step_by_t_plus_one() {
        let e = |k| transition_layer_exposure_sec(10.0, 2.05, 3, k);
        assert!((e(1) - 8.0125).abs() < 1e-4);
        assert!((e(2) - 6.025).abs() < 1e-4);
        assert!((e(3) - 4.0375).abs() < 1e-4);
        assert_eq!(e(0), 2.05);
        assert_eq!(e(4), 2.05);
        assert_eq!(transition_layer_exposure_sec(10.0, 2.05, 0, 1), 2.05);
        // CHITUBOX reference (24 s / 1.74 s / T=6).
        let expected = [20.82, 17.64, 14.46, 11.28, 8.10, 4.92];
        for (i, want) in expected.iter().enumerate() {
            let got = transition_layer_exposure_sec(24.0, 1.74, 6, i as u32 + 1);
            assert!((got - want).abs() < 1e-3, "k={} got {got}", i + 1);
        }
    }

    #[test]
    fn goo_layer_records_carry_t_plus_one_transition_exposures() {
        for version in [None, Some("v3.0")] {
            let mut job = make_test_job();
            job.format_version = version.map(str::to_string);
            job.metadata_json = SATURN16K_META.to_string();
            let layers = prepared(&job, 9, 4);
            let bytes = build_goo_container_bytes(&job, &layers).expect("container");
            let exp = layer_exposures(&bytes, 9);
            let want = [10.0, 10.0, 10.0, 10.0, 8.0125, 6.025, 4.0375, 2.05, 2.05];
            for (i, (g, w)) in exp.iter().zip(want).enumerate() {
                assert!((g - w).abs() < 1e-4, "{version:?} layer {i}: {g} != {w}");
            }
            // TransitionLayerCount is the last header field.
            let t = u16::from_be_bytes(bytes[GOO_HEADER_SIZE as usize - 2..GOO_HEADER_SIZE as usize].try_into().unwrap());
            assert_eq!(t, 3);
        }
    }

    #[test]
    fn goo_transition_count_found_in_every_namespace_the_app_uses() {
        for meta in [
            r#"{"goo":{"transitionLayerCount":3}}"#,
            r#"{"export":{"goo":{"transitionLayerCount":3}}}"#,
            r#"{"material":{"transitionLayerCount":3}}"#,
            r#"{"ctb":{"transitionLayerCount":3}}"#,
            r#"{"export":{"ctb":{"transitionLayerCount":3}}}"#,
        ] {
            assert_eq!(parse_timing_model_from_metadata(meta).transition_layer_count, 3, "{meta}");
        }
        // The GOO value wins over a CTB leftover.
        let both = r#"{"goo":{"transitionLayerCount":2},"ctb":{"transitionLayerCount":5}}"#;
        assert_eq!(parse_timing_model_from_metadata(both).transition_layer_count, 2);
    }

    /// Header bytes 12..44 (field [2]): "RayCraft" then zero padding, nothing else.
    fn assert_raycraft_slicer_name(bytes: &[u8]) {
        let field = &bytes[12..44];
        assert_eq!(&field[..8], b"RayCraft");
        assert!(field[8..].iter().all(|&b| b == 0), "slicer name must be zero padded");
    }

    #[test]
    fn goo_v30_header_matches_chitubox_conventions() {
        let mut job = make_test_job();
        job.format_version = Some("v3.0".to_string());
        job.metadata_json = SATURN16K_META.to_string();
        let layers = prepared(&job, 9, 4);
        let bytes = build_goo_container_bytes(&job, &layers).expect("container");

        assert_eq!(&bytes[0..4], b"V3.0");
        assert_eq!(bytes.len() > GOO_HEADER_SIZE as usize, true);
        assert_raycraft_slicer_name(&bytes);
        assert_eq!(fixed_str(&bytes, 92, 32), "ELEGOO Saturn 4 Ultra 16K");
        assert_eq!(fixed_str(&bytes, 124, 32), "ELEGOO Saturn 4 Ultra 16K");
        // V3.0 header mirror flags default to CHITUBOX's fixed 1/0.
        assert_eq!(bytes[HDR + 8], 1);
        assert_eq!(bytes[HDR + 9], 0);
        // DelayMode 1, waits before cure 3 s for bottom and normal.
        assert_eq!(bytes[HDR + 30], 1);
        assert!((be_f32(&bytes, HDR + 35 + 8) - 3.0).abs() < 1e-6, "bottom wait before cure");
        assert!((be_f32(&bytes, HDR + 35 + 20) - 3.0).abs() < 1e-6, "wait before cure");
        // 8 first-stage lift/retract fields = 0.05, 8 second-stage fields = 0.
        for i in 0..8 {
            assert!((be_f32(&bytes, HDR + 67 + i * 4) - 0.05).abs() < 1e-6, "first stage {i}");
        }
        for i in 8..16 {
            assert_eq!(be_f32(&bytes, HDR + 67 + i * 4), 0.0, "second stage {i}");
        }
        // PerLayerSettings 0.
        assert_eq!(bytes[HDR + 135], 0);
        // Print time: exposures + 3 s wait + 2.449 s tilt per layer + 283.85 s once.
        let exposures: f32 = [10.0f32, 10.0, 10.0, 10.0, 8.0125, 6.025, 4.0375, 2.05, 2.05].iter().sum();
        let want = (exposures + 9.0 * (3.0 + 2.449) + 283.85).round() as u32;
        let print_time = u32::from_be_bytes(bytes[HDR + 136..HDR + 140].try_into().unwrap());
        assert_eq!(print_time, want);
        // Layer definitions repeat PositionZ in PausePositionZ, Pause stays 0.
        let first = GOO_HEADER_SIZE as usize;
        assert_eq!(&bytes[first..first + 2], &[0, 0]);
        assert_eq!(be_f32(&bytes, first + 2), be_f32(&bytes, first + 6));
        assert!(be_f32(&bytes, first + 2) > 0.0);
    }

    #[test]
    fn goo_v30_print_time_matches_both_chitubox_references() {
        // model_full.stl: 600 layers, 4 x 10 s, T=3, 2.05 s, 3 s wait -> 4827 s.
        let full = r#"{"printer":{"formatVersion":"v3.0"},"export":{"goo":{"settingsMode":"tilting"}},
            "goo":{"normalExposureSec":2.05,"bottomExposureSec":10.0,"bottomLayerCount":4,
            "transitionLayerCount":3,"waitTimeBeforeCureSec":3.0}}"#;
        let t = parse_timing_model_from_metadata_versioned(full, true);
        assert_eq!(compute_print_time_seconds_v30(600, &t), 4827);
        // Cones file: 200 layers, 6 x 24 s, T=6, 1.74 s, 3 s wait -> 1922 s.
        let cones = r#"{"export":{"goo":{"settingsMode":"tilting"}},
            "goo":{"normalExposureSec":1.74,"bottomExposureSec":24.0,"bottomLayerCount":6,
            "transitionLayerCount":6,"waitTimeBeforeCureSec":3.0}}"#;
        let t = parse_timing_model_from_metadata_versioned(cones, true);
        assert_eq!(compute_print_time_seconds_v30(200, &t), 1922);
    }

    fn header_print_time(bytes: &[u8]) -> u32 {
        u32::from_be_bytes(bytes[HDR + 136..HDR + 140].try_into().unwrap())
    }

    #[test]
    fn goo_v30_print_time_uses_tilt_formula_only_in_tilting_mode() {
        // 16K tilting: value pinned, same as before the mode check.
        let mut job = make_test_job();
        job.format_version = Some("v3.0".to_string());
        job.metadata_json = SATURN16K_META.to_string();
        let tilting = build_goo_container_bytes(&job, &prepared(&job, 9, 4)).expect("container");
        let t = parse_timing_model_from_metadata_versioned(SATURN16K_META, true);
        assert_eq!(header_print_time(&tilting), compute_print_time_seconds_v30(9, &t));
        assert_eq!(header_print_time(&tilting), 395);

        // Same job in twostage / simple: lift and retract travel, no tilt cycle.
        for mode in ["twostage", "simple"] {
            let meta = SATURN16K_META.replace("\"tilting\"", &format!("\"{mode}\""));
            assert!(!metadata_is_tilting_mode(&meta));
            job.metadata_json = meta.clone();
            let bytes = build_goo_container_bytes(&job, &prepared(&job, 9, 4)).expect("container");
            let timing = parse_timing_model_from_metadata_versioned(&meta, true);
            let want = compute_print_time_seconds(9, &timing, true);
            assert_eq!(header_print_time(&bytes), want, "{mode}");
            assert_ne!(want, compute_print_time_seconds_v30(9, &timing), "{mode}");
        }
    }

    #[test]
    fn goo_settings_mode_lookup_order() {
        assert!(metadata_is_tilting_mode(r#"{"export":{"goo":{"settingsMode":" Tilting "}}}"#));
        assert!(metadata_is_tilting_mode(r#"{"printer":{"mode":"tilting"}}"#));
        // `goo` wins over `export.goo`, `settingsMode` over `mode`.
        assert!(!metadata_is_tilting_mode(
            r#"{"goo":{"settingsMode":"twostage"},"export":{"goo":{"settingsMode":"tilting"}}}"#
        ));
        assert!(!metadata_is_tilting_mode(r#"{"goo":{"settingsMode":"simple","mode":"tilting"}}"#));
        assert!(!metadata_is_tilting_mode("{}"));
        assert!(!metadata_is_tilting_mode("kein json"));
    }

    #[test]
    fn goo_v30_header_mirror_flags_do_not_follow_pixel_mirroring() {
        let mut job = make_test_job();
        job.format_version = Some("v3.0".to_string());
        job.mirror_y = true;
        job.metadata_json = r#"{"goo":{"headerMirrorX":true}}"#.to_string();
        let bytes = build_goo_container_bytes(&job, &prepared(&job, 2, 1)).expect("container");
        assert_eq!((bytes[HDR + 8], bytes[HDR + 9]), (1, 0));
        // Legacy key still accepted, header key wins.
        let both = r#"{"goo":{"mirrorY":true,"headerMirrorY":false}}"#;
        let build = parse_build_model_from_metadata(both);
        assert_eq!((build.mirror_x, build.mirror_y), (false, false));
    }

    #[test]
    fn goo_v30_header_mirror_flags_are_chitubox_1_0_whatever_the_profile() {
        // CHITUBOX writes 1/0 in all six V3.0 reference files, independent of the
        // pixel orientation; the profile's pixel flags do not reach the header.
        for (mx, my) in [(true, false), (false, true), (false, false), (true, true)] {
            let profile = format!(
                r#"{{"printer":{{"formatVersion":"v3.0","mirrorX":{mx},"mirrorY":{my}}}}}"#
            );
            let build = parse_build_model_from_metadata(&profile);
            assert_eq!((build.mirror_x, build.mirror_y), (true, false), "{mx}/{my}");

            let mut job = make_test_job();
            job.format_version = Some("v3.0".to_string());
            job.mirror_x = mx;
            job.mirror_y = my;
            job.metadata_json = profile.clone();
            let bytes = build_goo_container_bytes(&job, &prepared(&job, 2, 1)).expect("container");
            assert_eq!((bytes[HDR + 8], bytes[HDR + 9]), (1, 0), "{mx}/{my}");
        }
        assert_eq!(
            (parse_build_model_from_metadata("{}").mirror_x, parse_build_model_from_metadata("{}").mirror_y),
            (false, false),
            "V1.2 keeps 0/0"
        );

        // V1.2 ignores the profile flags.
        let legacy = r#"{"printer":{"mirrorX":true,"mirrorY":true}}"#;
        let build = parse_build_model_from_metadata(legacy);
        assert_eq!((build.mirror_x, build.mirror_y), (false, false));

        // Explicit goo.headerMirrorX/Y and goo.mirrorX/Y still win in V3.0.
        let explicit = r#"{"printer":{"formatVersion":"v3.0"},"goo":{"headerMirrorX":false,"headerMirrorY":true}}"#;
        let build = parse_build_model_from_metadata(explicit);
        assert_eq!((build.mirror_x, build.mirror_y), (false, true));
        let older = r#"{"printer":{"formatVersion":"v3.0"},"goo":{"mirrorX":false}}"#;
        assert!(!parse_build_model_from_metadata(older).mirror_x);
    }

    /// Saturn 3 Ultra job as the app builds it: lift 3+4 mm, retract speeds, no
    /// retract heights.
    const TWOSTAGE_NO_RETRACT: &str = r#"{"printer":{"formatVersion":"v3.0"},
        "export":{"goo":{"settingsMode":"twostage"}},
        "goo":{"liftDistanceMm":3,"liftSpeedMmMin":90,"liftDistance2Mm":4,"liftSpeed2MmMin":320,
        "retractSpeedMmMin":320,"retractSpeed2MmMin":90,
        "bottomLiftDistanceMm":3,"bottomLiftSpeedMmMin":90,"bottomLiftDistance2Mm":4,
        "bottomLiftSpeed2MmMin":320,"bottomRetractSpeedMmMin":320,"bottomRetractSpeed2MmMin":90}}"#;

    fn retracts(t: &super::goo_types::GooTimingModel) -> [f32; 4] {
        [t.retract_distance_mm, t.retract_distance2_mm, t.bottom_retract_distance_mm, t.bottom_retract_distance2_mm]
    }

    #[test]
    fn goo_v30_twostage_retract_defaults_to_chitubox_split() {
        let t = parse_timing_model_from_metadata_versioned(TWOSTAGE_NO_RETRACT, true);
        assert_eq!(retracts(&t), [5.5, 1.5, 5.5, 1.5]);
        assert_eq!(t.retract_distance_mm + t.retract_distance2_mm, t.lift_distance_mm + t.lift_distance2_mm);
        assert_eq!(
            t.bottom_retract_distance_mm + t.bottom_retract_distance2_mm,
            t.bottom_lift_distance_mm + t.bottom_lift_distance2_mm
        );
        // Header bytes follow.
        let mut job = make_test_job();
        job.format_version = Some("v3.0".to_string());
        job.metadata_json = TWOSTAGE_NO_RETRACT.to_string();
        let bytes = build_goo_container_bytes(&job, &prepared(&job, 2, 1)).expect("container");
        assert_eq!(be_f32(&bytes, HDR + 67 + 4 * 4), 5.5, "BottomRetractHeight");
        assert_eq!(be_f32(&bytes, HDR + 67 + 6 * 4), 5.5, "RetractHeight");
        assert_eq!(be_f32(&bytes, HDR + 67 + 12 * 4), 1.5, "BottomRetractHeight2");
        assert_eq!(be_f32(&bytes, HDR + 67 + 14 * 4), 1.5, "RetractHeight2");

        // No second retract speed, or lift total not above 1.5 mm: retract 2 = 0.
        let no_speed2 = TWOSTAGE_NO_RETRACT.replace(r#""retractSpeed2MmMin":90"#, r#""retractSpeed2MmMin":0"#);
        let t = parse_timing_model_from_metadata_versioned(&no_speed2, true);
        assert_eq!(retracts(&t), [7.0, 0.0, 5.5, 1.5], "normal and bottom resolved separately");
        let short = r#"{"export":{"goo":{"settingsMode":"twostage"}},
            "goo":{"liftDistanceMm":1,"liftDistance2Mm":0.5,"retractSpeed2MmMin":90}}"#;
        let t = parse_timing_model_from_metadata_versioned(short, true);
        assert_eq!((t.retract_distance_mm, t.retract_distance2_mm), (1.5, 0.0));
    }

    #[test]
    fn goo_v30_twostage_explicit_retract_heights_win() {
        let both = TWOSTAGE_NO_RETRACT.replace(
            r#""retractSpeedMmMin":320"#,
            r#""retractSpeedMmMin":320,"retractDistanceMm":3,"retractDistance2Mm":2,"bottomRetractDistanceMm":4,"bottomRetractDistance2Mm":0"#,
        );
        let t = parse_timing_model_from_metadata_versioned(&both, true);
        assert_eq!(retracts(&t), [3.0, 2.0, 4.0, 0.0]);
        // Only the second height given: the first takes the rest of the lift.
        let r2_only = TWOSTAGE_NO_RETRACT.replace(r#""retractSpeedMmMin":320"#, r#""retractSpeedMmMin":320,"retractDistance2Mm":2"#);
        let t = parse_timing_model_from_metadata_versioned(&r2_only, true);
        assert_eq!((t.retract_distance_mm, t.retract_distance2_mm), (5.0, 2.0));
        // Only the first height given: kept, no second stage added.
        let r1_only = TWOSTAGE_NO_RETRACT.replace(r#""retractSpeedMmMin":320"#, r#""retractSpeedMmMin":320,"retractDistanceMm":6"#);
        let t = parse_timing_model_from_metadata_versioned(&r1_only, true);
        assert_eq!((t.retract_distance_mm, t.retract_distance2_mm), (6.0, 0.0));
    }

    #[test]
    fn goo_v12_twostage_retract_total_equals_lift_total() {
        // V1.2 two-stage (Saturn 4, Mars 5 profiles): same rule as V3.0.
        let v12 = TWOSTAGE_NO_RETRACT.replace(r#""formatVersion":"v3.0""#, r#""formatVersion":"v1.2""#);
        let t = parse_timing_model_from_metadata_versioned(&v12, false);
        assert_eq!(retracts(&t), [5.5, 1.5, 5.5, 1.5]);
        // Mars 5 as CHITUBOX: lift 2+3, form retract 2 = 2 mm -> 3+2.
        let m5 = r#"{"printer":{"formatVersion":"v1.2"},"export":{"goo":{"settingsMode":"twostage"}},
            "goo":{"liftDistanceMm":2,"liftDistance2Mm":3,"retractSpeed2MmMin":75,"retractDistance2Mm":2,
            "bottomLiftDistanceMm":2,"bottomLiftDistance2Mm":3,"bottomRetractSpeed2MmMin":75,"bottomRetractDistance2Mm":2}}"#;
        let t = parse_timing_model_from_metadata_versioned(m5, false);
        assert_eq!(retracts(&t), [3.0, 2.0, 3.0, 2.0]);
        // Header bytes of a V1.2 container follow.
        let mut job = make_test_job();
        job.format_version = Some("v1.2".to_string());
        job.metadata_json = m5.to_string();
        let bytes = build_goo_container_bytes(&job, &prepared(&job, 2, 1)).expect("container");
        assert_eq!(&bytes[0..4], b"V1.2");
        assert_eq!(be_f32(&bytes, HDR + 67 + 4 * 4), 3.0, "BottomRetractHeight");
        assert_eq!(be_f32(&bytes, HDR + 67 + 6 * 4), 3.0, "RetractHeight");
        assert_eq!(be_f32(&bytes, HDR + 67 + 12 * 4), 2.0, "BottomRetractHeight2");
        assert_eq!(be_f32(&bytes, HDR + 67 + 14 * 4), 2.0, "RetractHeight2");
        // Explicit second height without a second retract speed, or above the lift: capped.
        let no_speed2 = m5.replace(r#""retractSpeed2MmMin":75"#, r#""retractSpeed2MmMin":0"#)
            .replace(r#""bottomRetractDistance2Mm":2"#, r#""bottomRetractDistance2Mm":9"#);
        let t = parse_timing_model_from_metadata_versioned(&no_speed2, false);
        assert_eq!((t.retract_distance_mm, t.retract_distance2_mm), (5.0, 0.0));
        assert_eq!(t.bottom_retract_distance2_mm, 5.0);
    }

    /// Jupiter 2 job with the CHITUBOX reference values (lift 4.5@60 + 4.5@280,
    /// retract speeds 280/60, form retract 2 = 4.5), bottom and normal.
    const JUPITER2_CHITUBOX: &str = r#"{"printer":{"formatVersion":"v5.1"},
        "export":{"goo":{"settingsMode":"twostage"}},
        "goo":{"liftDistanceMm":4.5,"liftSpeedMmMin":60,"liftDistance2Mm":4.5,"liftSpeed2MmMin":280,
        "retractSpeedMmMin":280,"retractSpeed2MmMin":60,"retractDistance2Mm":4.5,
        "bottomLiftDistanceMm":4.5,"bottomLiftSpeedMmMin":60,"bottomLiftDistance2Mm":4.5,
        "bottomLiftSpeed2MmMin":280,"bottomRetractSpeedMmMin":280,"bottomRetractSpeed2MmMin":60,
        "bottomRetractDistance2Mm":4.5}}"#;

    fn v51_job(meta: &str) -> SliceJobV3 {
        let mut job = make_test_job();
        job.format_version = Some("v5.1".to_string());
        job.layer_height_mm = 0.05;
        job.metadata_json = meta.to_string();
        job
    }

    #[test]
    fn goo_v51_twostage_retract_is_lift_minus_layer_height() {
        // CHITUBOX reference: retract 4.45@280 + 4.5@60, bottom and normal.
        let t = super::goo_metadata::parse_timing_model_from_job(&v51_job(JUPITER2_CHITUBOX));
        assert_eq!(retracts(&t), [4.45, 4.5, 4.45, 4.5]);
        assert_eq!((t.retract_speed_mm_min, t.retract_speed2_mm_min), (280.0, 60.0));
        assert_eq!((t.lift_distance_mm, t.lift_distance2_mm), (4.5, 4.5), "lift unchanged");
        // App defaults (lift 1+4 / 3+4, form retract 2 = 1.5): 3.45+1.5 / 5.45+1.5.
        let app = TWOSTAGE_NO_RETRACT
            .replace(r#""formatVersion":"v3.0""#, r#""formatVersion":"v5.1""#)
            .replace(r#""liftDistanceMm":3"#, r#""liftDistanceMm":1"#)
            .replace(r#""retractSpeedMmMin":320"#, r#""retractSpeedMmMin":320,"retractDistance2Mm":1.5,"bottomRetractDistance2Mm":1.5"#);
        let t = super::goo_metadata::parse_timing_model_from_job(&v51_job(&app));
        let r = retracts(&t);
        assert!((r[0] - 3.45).abs() < 1e-5 && r[1] == 1.5, "{r:?}");
        assert!((r[2] - 5.45).abs() < 1e-5 && r[3] == 1.5, "{r:?}");
        // No form value: default 1.5.
        let t = super::goo_metadata::parse_timing_model_from_job(&v51_job(
            &TWOSTAGE_NO_RETRACT.replace(r#""formatVersion":"v3.0""#, r#""formatVersion":"v5.1""#),
        ));
        let r = retracts(&t);
        assert!((r[0] - 5.45).abs() < 1e-5 && r[1] == 1.5 && (r[2] - 5.45).abs() < 1e-5 && r[3] == 1.5, "{r:?}");
        // Explicit retract 1 wins (with and without retract 2).
        let r1 = JUPITER2_CHITUBOX.replace(r#""retractDistance2Mm":4.5"#, r#""retractDistance2Mm":4.5,"retractDistanceMm":2"#);
        let t = super::goo_metadata::parse_timing_model_from_job(&v51_job(&r1));
        assert_eq!((t.retract_distance_mm, t.retract_distance2_mm), (2.0, 4.5));
        let r1_only = r1.replace(r#""retractDistance2Mm":4.5,"#, "");
        let t = super::goo_metadata::parse_timing_model_from_job(&v51_job(&r1_only));
        assert_eq!((t.retract_distance_mm, t.retract_distance2_mm), (2.0, 0.0));
    }

    #[test]
    fn goo_v51_twostage_retract_guards() {
        let total = |t: &super::goo_types::GooTimingModel| {
            (t.retract_distance_mm + t.retract_distance2_mm, t.lift_distance_mm + t.lift_distance2_mm)
        };
        // Retract 2 above the retract total: capped, retract 1 = 0.
        let big = JUPITER2_CHITUBOX.replace(r#""retractDistance2Mm":4.5"#, r#""retractDistance2Mm":20"#);
        let t = super::goo_metadata::parse_timing_model_from_job(&v51_job(&big));
        assert_eq!((t.retract_distance_mm, t.retract_distance2_mm), (0.0, 8.95));
        // Second retract speed 0: retract 2 = 0, retract 1 = whole retract.
        let no_speed2 = JUPITER2_CHITUBOX.replace(r#""retractSpeed2MmMin":60"#, r#""retractSpeed2MmMin":0"#);
        let t = super::goo_metadata::parse_timing_model_from_job(&v51_job(&no_speed2));
        assert_eq!((t.retract_distance_mm, t.retract_distance2_mm), (8.95, 0.0));
        assert_eq!(t.bottom_retract_distance2_mm, 4.5, "bottom resolved separately");
        // First retract speed 0: the whole retract at speed 2, no travel at 0.
        let no_speed1 = JUPITER2_CHITUBOX
            .replace(r#""retractSpeedMmMin":280"#, r#""retractSpeedMmMin":0"#)
            .replace(r#""bottomRetractSpeedMmMin":280"#, r#""bottomRetractSpeedMmMin":0"#);
        let t = super::goo_metadata::parse_timing_model_from_job(&v51_job(&no_speed1));
        assert_eq!((t.retract_distance_mm, t.retract_distance2_mm), (0.0, 8.95));
        // Explicit retract 1 above the lift: capped to the lift, retract 2 to the rest.
        let r1_big = JUPITER2_CHITUBOX.replace(r#""retractDistance2Mm":4.5"#, r#""retractDistance2Mm":4.5,"retractDistanceMm":30"#);
        let t = super::goo_metadata::parse_timing_model_from_job(&v51_job(&r1_big));
        assert_eq!((t.retract_distance_mm, t.retract_distance2_mm), (9.0, 0.0));
        let r1_part = JUPITER2_CHITUBOX.replace(r#""retractDistance2Mm":4.5"#, r#""retractDistance2Mm":4.5,"retractDistanceMm":7"#);
        let t = super::goo_metadata::parse_timing_model_from_job(&v51_job(&r1_part));
        assert_eq!((t.retract_distance_mm, t.retract_distance2_mm), (7.0, 2.0));
        // Lift below the layer height: nothing negative.
        let tiny = r#"{"printer":{"formatVersion":"v5.1"},"export":{"goo":{"settingsMode":"twostage"}},
            "goo":{"liftDistanceMm":0.02,"retractSpeedMmMin":100,"retractSpeed2MmMin":60,"retractDistance2Mm":1.5}}"#;
        let t = super::goo_metadata::parse_timing_model_from_job(&v51_job(tiny));
        assert_eq!((t.retract_distance_mm, t.retract_distance2_mm), (0.0, 0.0));
        // Never more retract than lift, in any of the cases above.
        for meta in [JUPITER2_CHITUBOX, &big, &no_speed2, &no_speed1, &r1_big, &r1_part, tiny] {
            let t = super::goo_metadata::parse_timing_model_from_job(&v51_job(meta));
            let (r, l) = total(&t);
            assert!(r <= l + 1e-6 && t.retract_distance_mm >= 0.0 && t.retract_distance2_mm >= 0.0, "{meta}");
        }
    }

    #[test]
    fn goo_twostage_print_time_counts_second_stage() {
        // Saturn 3 Ultra V3.0 twostage: lift 3@90 + 4@320, retract 5.5@320 + 1.5@90.
        let t = parse_timing_model_from_metadata_versioned(TWOSTAGE_NO_RETRACT, true);
        let first = 3.0 / 1.5 + 5.5 / (320.0 / 60.0);
        let second = 4.0 / (320.0 / 60.0) + 1.5 / 1.5;
        assert_eq!(compute_print_time_seconds(100, &t, false), (100.0f32 * first).round() as u32);
        assert_eq!(compute_print_time_seconds(100, &t, true), (100.0f32 * (first + second)).round() as u32);
        // Header of a V3.0 twostage container counts both stages.
        let mut job = make_test_job();
        job.format_version = Some("v3.0".to_string());
        job.metadata_json = TWOSTAGE_NO_RETRACT.to_string();
        let bytes = build_goo_container_bytes(&job, &prepared(&job, 9, 0)).expect("container");
        assert_eq!(header_print_time(&bytes), compute_print_time_seconds(9, &t, true));
        // Simple: no second stage, both variants equal.
        let simple = TWOSTAGE_NO_RETRACT.replace("twostage", "simple");
        let t = parse_timing_model_from_metadata_versioned(&simple, true);
        assert_eq!(compute_print_time_seconds(100, &t, true), compute_print_time_seconds(100, &t, false));
        // V1.2 tilting keeps the first stage only (second-stage lift stays in the model).
        let tilting = TWOSTAGE_NO_RETRACT.replace(r#""formatVersion":"v3.0""#, r#""formatVersion":"v1.2""#).replace("twostage", "tilting");
        let t = parse_timing_model_from_metadata_versioned(&tilting, false);
        let mut job = make_test_job();
        job.metadata_json = tilting.clone();
        let bytes = build_goo_container_bytes(&job, &prepared(&job, 9, 0)).expect("container");
        assert_eq!(header_print_time(&bytes), compute_print_time_seconds(9, &t, false));
    }

    #[test]
    fn goo_twostage_retract_unchanged_for_tilting_and_simple() {
        // V3.0 tilting: CHITUBOX 0.05 values, second stage 0.
        let tilting = TWOSTAGE_NO_RETRACT.replace("twostage", "tilting");
        let t = parse_timing_model_from_metadata_versioned(&tilting, true);
        assert_eq!(retracts(&t), [0.05, 0.0, 0.05, 0.0]);
        // V3.0 simple: no second stage, first stage = first lift stage.
        let simple = TWOSTAGE_NO_RETRACT.replace("twostage", "simple");
        let t = parse_timing_model_from_metadata_versioned(&simple, true);
        assert_eq!(retracts(&t), [3.0, 0.0, 3.0, 0.0]);
    }

    #[test]
    fn goo_legacy_header_unchanged_without_v30() {
        let mut job = make_test_job();
        job.metadata_json = r#"{
            "printer": { "name": "Saturn 4" },
            "export": { "goo": { "settingsMode": "tilting" } },
            "goo": { "normalExposureSec": 2.0, "bottomExposureSec": 20.0, "bottomLayerCount": 1, "layerHeightMm": 0.05 }
        }"#.to_string();
        let bytes = build_goo_container_bytes(&job, &prepared(&job, 2, 1)).expect("container");
        assert_eq!(&bytes[0..4], GOO_FILE_VERSION);
        assert_eq!(&bytes[0..4], b"V1.2");
        assert_eq!(fixed_str(&bytes, 92, 32), "Saturn 4");
        assert_raycraft_slicer_name(&bytes);
        assert_eq!(fixed_str(&bytes, 124, 32), "DLP");
        assert_eq!(bytes[HDR + 135], 1, "PerLayerSettings");
        assert_eq!(be_f32(&bytes, GOO_HEADER_SIZE as usize + 2), 0.0, "PausePositionZ");
        // Legacy tilting keeps 60/150 mm/min and layer-height travel.
        assert!((be_f32(&bytes, HDR + 67 + 4) - 60.0).abs() < 1e-6);
        assert!((be_f32(&bytes, HDR + 67 + 8) - 0.05).abs() < 1e-6);
        assert!((be_f32(&bytes, HDR + 67 + 28) - 150.0).abs() < 1e-6);
    }

    #[test]
    fn goo_v30_timing_only_when_requested() {
        let legacy = parse_timing_model_from_metadata_versioned(SATURN16K_META, false);
        assert_eq!(legacy.lift_speed_mm_min, 60.0);
        assert_eq!(legacy.bottom_wait_time_before_cure_sec, 0.0);
        let v30 = parse_timing_model_from_metadata_versioned(SATURN16K_META, true);
        assert_eq!(v30.lift_speed_mm_min, 0.05);
        assert_eq!(v30.bottom_wait_time_before_cure_sec, 3.0);
        assert_eq!(v30.lift_distance2_mm, 0.0);
        // Exposure helper and print time agree.
        assert_eq!(layer_exposure_sec(0, &v30), 10.0);
        assert!((layer_exposure_sec(4, &v30) - 8.0125).abs() < 1e-4);
        assert_eq!(layer_exposure_sec(7, &v30), 2.05);
        assert_eq!(compute_print_time_seconds_v30(0, &v30), 0);
    }
}
