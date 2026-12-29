//! Athena plugin-owned encoder implementation for V3.
//!
//! This file is compiled by the V3 crate via a path-based module include,
//! which keeps encoder source ownership with the Athena plugin.

use crate::encoders::{FormatEncoder, RleStreamEncoder};
use crate::engine::SlicerV3Error;
use crate::types::{LayerAreaStatsV3, RenderedLayersV3, SliceJobV3};
use base64::engine::general_purpose;
use base64::Engine;
use serde_json::{json, Value};
use std::io::{Seek, Write};
use std::path::Path;
use std::sync::Arc;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

pub struct AthenaPluginEncoder;

pub fn create_plugin_encoder() -> Vec<Box<dyn FormatEncoder>> {
    vec![Box::new(AthenaPluginEncoder)]
}

fn normalize_container_compression_level(raw: u8) -> i32 {
    (raw.min(9)) as i32
}

fn select_preview_png(layer_pngs: &[Vec<u8>]) -> Option<&[u8]> {
    let first = layer_pngs.first()?;
    for candidate in layer_pngs.iter().skip(1) {
        if candidate.len() != first.len() || candidate != first {
            return Some(candidate.as_slice());
        }
    }
    Some(first.as_slice())
}

fn json_at<'a>(root: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut current = root;
    for key in path {
        current = current.get(*key)?;
    }
    Some(current)
}

fn json_string(root: &Value, path: &[&str], default: &str) -> String {
    json_at(root, path)
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .unwrap_or_else(|| default.to_string())
}

fn json_f64(root: &Value, path: &[&str], default: f64) -> f64 {
    json_at(root, path)
        .and_then(Value::as_f64)
        .unwrap_or(default)
}

fn json_u32(root: &Value, path: &[&str], default: u32) -> u32 {
    json_at(root, path)
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .unwrap_or(default)
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

fn round4(value: f64) -> f64 {
    (value * 10000.0).round() / 10000.0
}

fn should_force_full_res_gray3_output(job: &SliceJobV3) -> bool {
    if job.x_packing_mode != "gray3_div2" {
        return false;
    }

    if !(15000..=15400).contains(&job.source_width_px) {
        return false;
    }

    let metadata: Value = serde_json::from_str(&job.metadata_json).unwrap_or(Value::Null);
    let printer_name = json_string(&metadata, &["printer", "name"], "").to_lowercase();
    let printer_id = json_string(&metadata, &["printer", "id"], "").to_lowercase();
    let printer_bit_depth = json_at(&metadata, &["printer", "bitDepth", "bits"])
        .and_then(Value::as_u64)
        .unwrap_or(0);

    let printer_fingerprint = format!("{} {}", printer_name, printer_id);
    let is_athena2 = printer_fingerprint.contains("athena ii")
        || printer_fingerprint.contains("athena 2")
        || printer_fingerprint.contains("athena2");
    let is_16k = printer_fingerprint.contains("16k");
    let is_3bit = printer_bit_depth == 3
        || printer_fingerprint.contains("3-bit")
        || printer_fingerprint.contains("3bit")
        || printer_fingerprint.contains("16k3b");

    is_athena2 && is_16k && is_3bit
}

fn build_plate_json(
    total_solid_area: f64,
    layers_count: u32,
    x_min: f64,
    x_max: f64,
    y_min: f64,
    y_max: f64,
    z_max: f64,
) -> Value {
    json!({
      "PlateID": 0,
      "ProfileID": 0,
      "Profile": null,
      "CreatedDate": 0,
      "Path": "",
      "PrintTime": 0,
      "LayerHeight": 0,
      "LayerThickness": 0,
      "TotalSolidArea": total_solid_area,
      "LayersCount": layers_count,
      "LayerCount": layers_count,
      "Processed": true,
      "Feedback": false,
      "ReSliceNeeded": false,
      "MC": {
        "StartX": 0, "StartY": 0, "Width": 0, "Height": 0,
        "X": null, "Y": null, "MultiCureGap": 0, "Count": 0,
      },
      "Boundary": {
        "XMin": x_min,
        "XMax": x_max,
        "YMin": y_min,
        "YMax": y_max,
        "ZMin": 0.0,
        "ZMax": z_max,
      },
      "XMin": x_min,
      "XMax": x_max,
      "YMin": y_min,
      "YMax": y_max,
      "ZMin": 0.0,
      "ZMax": z_max,
    })
}

fn build_profile_json(job: &SliceJobV3, metadata: &Value) -> Value {
    let printer_name = json_string(metadata, &["printer", "name"], "Imported");
    let source_name = json_string(metadata, &["mode"], "dragonfruit_v3");

    let normal_exposure = json_f64(metadata, &["material", "normalExposureSec"], 0.0);
    let bottom_exposure = json_f64(
        metadata,
        &["material", "bottomExposureSec"],
        normal_exposure,
    );
    let bottom_layers = json_u32(metadata, &["material", "bottomLayerCount"], 0);

    let lift_height = json_f64(metadata, &["material", "liftDistanceMm"], 0.0);
    let lift_speed = json_f64(metadata, &["material", "liftSpeedMmMin"], 0.0);
    let retract_speed = json_f64(metadata, &["material", "retractSpeedMmMin"], 0.0);
    let depth_um = round1((job.layer_height_mm as f64) * 1000.0);

    json!({
      "ResinID": 0,
      "ProfileID": 0,
      "Title": format!("RayCraft — {}", printer_name),
      "Desc": format!("Imported from {} via RayCraft", source_name),
      "Depth": depth_um,
      "SupportDepth": depth_um,
      "CureTime": normal_exposure,
      "SupportCureTime": bottom_exposure,
      "SupportLayerNumber": bottom_layers,
      "LiftSpeed": lift_speed,
      "RetractSpeed": retract_speed,
      "WaitHeight": lift_height,
      "SupportWaitHeight": lift_height,
      "WaitBeforePrint": 0.0,
      "WaitAfterPrint": 0.4,
      "SupportWaitBeforePrint": 0.0,
      "SupportWaitAfterPrint": 1.0,
      "Type": 0,
      "ManufacturerLock": false,
      "CustomValues": {},
      "Updated": 0,
    })
}

fn build_options_json(job: &SliceJobV3) -> Value {
    let x_pixel_mm = round3((job.build_width_mm as f64) / (job.source_width_px.max(1) as f64));
    let y_pixel_mm = round3((job.build_depth_mm as f64) / (job.source_height_px.max(1) as f64));

    json!({
      "Type": "",
      "URL": "",
      "PWidth": job.source_width_px,
      "PHeight": job.source_height_px,
      "ScaleFactor": 0,
      "StartLayer": 0,
      "SupportDepth": round1((job.layer_height_mm as f64) * 1000.0),
      "Thickness": round1((job.layer_height_mm as f64) * 1000.0),
      "XOffset": (job.source_width_px / 2),
      "YOffset": (job.source_height_px / 2),
      "ZOffset": 0,
      "XPixelSize": x_pixel_mm,
      "YPixelSize": y_pixel_mm,
      "XRes": ((x_pixel_mm * 1000.0).round() as i64),
      "Mask": null,
      "AutoCenter": 0,
      "SliceFromZero": false,
      "DisableValidator": false,
      "PreviewGenerate": false,
      "Running": false,
      "Debug": false,
      "Boundary": {
        "XMin": 0.0, "XMax": 0.0, "YMin": 0.0, "YMax": 0.0,
        "ZMin": 0.0, "ZMax": 0.0,
      },
      "Area": {"PlateID": 0, "Layers": [], "Kill": false},
      "MC": {
        "StartX": 0, "StartY": 0, "Width": 0, "Height": 0,
        "X": null, "Y": null, "MultiCureGap": 0, "Count": 0,
      },
      "ImageMirror": 1,
      "DisplayController": 1,
      "PlateID": 0,
      "LayerID": 0,
      "LayerCount": 0,
      "UUID": "",
      "DynamicThickness": null,
      "SkipEmpty": 0,
    })
}

fn build_info_json(layer_area_stats: &[LayerAreaStatsV3]) -> Value {
    Value::Array(
        layer_area_stats
            .iter()
            .map(|s| {
                json!({
                    "TotalSolidArea": s.total_solid_area_mm2,
                    "LargestArea": s.largest_area_mm2,
                    "SmallestArea": s.smallest_area_mm2,
                    "MinX": s.min_x,
                    "MinY": s.min_y,
                    "MaxX": s.max_x,
                    "MaxY": s.max_y,
                    "AreaCount": s.area_count,
                })
            })
            .collect(),
    )
}

fn write_nanodlp_archive<W: Write + Seek>(
    writer: W,
    job: &SliceJobV3,
    layer_pngs: &[Vec<u8>],
    layer_area_stats: &[LayerAreaStatsV3],
    on_progress: Option<&dyn Fn(u32, u32)>,
) -> Result<(), SlicerV3Error> {
    let metadata: Value = serde_json::from_str(&job.metadata_json).unwrap_or(Value::Null);
    let layers_count = layer_pngs.len() as u32;

    // VoxelShift-compatible aggregate metric used by some NanoDLP UIs.
    let avg_layer_area_mm2 = if layer_area_stats.is_empty() {
        0.0
    } else {
        layer_area_stats
            .iter()
            .map(|s| s.total_solid_area_mm2)
            .sum::<f64>()
            / (layer_area_stats.len() as f64)
    };
    let total_solid_area =
        (avg_layer_area_mm2 * (job.layer_height_mm as f64) * (job.total_layers as f64)) / 1000.0;

    let mut pix_min_x = i32::MAX;
    let mut pix_min_y = i32::MAX;
    let mut pix_max_x = i32::MIN;
    let mut pix_max_y = i32::MIN;

    for stats in layer_area_stats.iter().filter(|s| s.area_count > 0) {
        pix_min_x = pix_min_x.min(stats.min_x);
        pix_min_y = pix_min_y.min(stats.min_y);
        pix_max_x = pix_max_x.max(stats.max_x);
        pix_max_y = pix_max_y.max(stats.max_y);
    }

    let half_w = (job.build_width_mm as f64) * 0.5;
    let half_h = (job.build_depth_mm as f64) * 0.5;
    let x_pixel_size_mm =
        (job.build_width_mm as f64) / (job.effective_render_width_px().max(1) as f64);
    let y_pixel_size_mm = (job.build_depth_mm as f64) / (job.source_height_px.max(1) as f64);

    let (x_min, x_max, y_min, y_max) = if pix_min_x == i32::MAX {
        (0.0, 0.0, 0.0, 0.0)
    } else {
        (
            (pix_min_x as f64 * x_pixel_size_mm) - half_w,
            ((pix_max_x as f64 + 1.0) * x_pixel_size_mm) - half_w,
            (pix_min_y as f64 * y_pixel_size_mm) - half_h,
            ((pix_max_y as f64 + 1.0) * y_pixel_size_mm) - half_h,
        )
    };

    let z_max = round4((job.total_layers as f64) * (job.layer_height_mm as f64));

    let plate_json = build_plate_json(
        total_solid_area,
        layers_count,
        x_min,
        x_max,
        y_min,
        y_max,
        z_max,
    );
    let profile_json = build_profile_json(job, &metadata);
    let options_json = build_options_json(job);
    let info_json = build_info_json(layer_area_stats);

    let mut zip = ZipWriter::new(writer);
    let meta_opt = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(i64::from(normalize_container_compression_level(
            job.container_compression_level,
        ))));

    // Layer PNGs use a lightweight fixed-Huffman deflate internally (fast to
    // produce, O(num_runs)).  The resulting bitstream is highly repetitive
    // (the same 13-bit distance-1 match pattern repeated thousands of times),
    // so a second ZIP deflate pass compresses it dramatically — matching the
    // approach used by mslicer's `FileOptions::DEFAULT`.
    let layer_opt = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(1));

    let meta_json = json!({
        "format_version": 3,
        "distro": "dragonfruit",
        "program": "DragonFruit",
        "engine": "v3",
        "layer_count": job.total_layers,
    });

    zip.start_file("meta.json", meta_opt)?;
    zip.write_all(serde_json::to_vec_pretty(&meta_json)?.as_slice())?;

    zip.start_file("slicer.json", meta_opt)?;
    zip.write_all(job.metadata_json.as_bytes())?;

    zip.start_file("plate.json", meta_opt)?;
    zip.write_all(serde_json::to_vec_pretty(&plate_json)?.as_slice())?;

    zip.start_file("profile.json", meta_opt)?;
    zip.write_all(serde_json::to_vec_pretty(&profile_json)?.as_slice())?;

    zip.start_file("options.json", meta_opt)?;
    zip.write_all(serde_json::to_vec_pretty(&options_json)?.as_slice())?;

    if !layer_area_stats.is_empty() {
        zip.start_file("info.json", meta_opt)?;
        zip.write_all(serde_json::to_vec_pretty(&info_json)?.as_slice())?;
    }

    for (idx, png) in layer_pngs.iter().enumerate() {
        let name = format!("{}.png", idx + 1);
        zip.start_file(name, layer_opt)?;
        zip.write_all(png)?;
        if let Some(progress) = on_progress {
            progress((idx as u32) + 1, layers_count.max(1));
        }
    }

    let captured_preview_png = job
        .export_thumbnail_png_base64
        .as_ref()
        .and_then(|encoded| general_purpose::STANDARD.decode(encoded).ok())
        .filter(|bytes| !bytes.is_empty());

    if let Some(preview_png) = captured_preview_png
        .as_deref()
        .or_else(|| select_preview_png(layer_pngs))
    {
        zip.start_file("3d.png", layer_opt)?;
        zip.write_all(preview_png)?;

        zip.start_file("3d.png.meta", meta_opt)?;
        zip.write_all(b"{}")?;
    }

    zip.finish()?;

    if let Some(progress) = on_progress {
        progress(layers_count.max(1), layers_count.max(1));
    }

    Ok(())
}

/// Streaming RLE encoder for the Athena NanoDLP format.
///
/// During the render pipeline, `consume_rle_layer` simply stores the raw RLE
/// runs for each layer.  All PNG encoding happens in `finalize_to_bytes` using
/// Streaming RLE encoder for the Athena NanoDLP format.
///
/// Encodes each layer's PNG **immediately** in `consume_rle_layer` using
/// libdeflate, then discards the raw RLE runs.  This bounds peak memory to
/// a single layer's pixel/filter buffer (~40 MB at 12 K) plus the growing
/// accumulated compressed PNGs — far lower than storing all raw RLE runs for
/// all 800 layers simultaneously (which can exceed 30 GB for complex prints).
///
/// PNG format is selected from the job's `x_packing_mode`:
/// - `rgb8_div3`: Truecolor (RGB) PNG, width = width_px, pHYs 3:1.
/// - other modes: 8-bit grayscale PNG at effective_render_width_px.
///
/// Layer PNGs are Stored (not Deflated) in the ZIP because they are already
/// deflate-compressed by libdeflate.
struct AthenaRleStreamEncoder {
    job: SliceJobV3,
    pngs: Vec<Vec<u8>>,
    area_stats: Vec<LayerAreaStatsV3>,
    binary_png: bool,
    force_full_res_gray3_output: bool,
}

/// Encode one layer's RLE runs to a PNG byte vector.
///
/// For `rgb8_div3` mode, encodes the RLE runs directly into a Truecolor PNG
/// using the custom fixed-Huffman deflate encoder — O(num_runs + height),
/// no pixel buffer materialised.
///
/// For other modes, expands RLE → flat pixels and delegates to libdeflate.
fn encode_layer_png(
    job: &SliceJobV3,
    runs: &[crate::rle::RleRun],
    binary_png: bool,
    force_full_res_gray3_output: bool,
) -> Result<Vec<u8>, SlicerV3Error> {
    let width = job.effective_render_width_px();
    let height = job.source_height_px;

    match job.x_packing_mode.as_str() {
        "rgb8_div3" => {
            // RLE runs are at physical resolution (source_width_px = 11520).
            // Pack every 3 adjacent grayscale sub-pixels into one RGB pixel,
            // preserving sub-pixel spatial accuracy.
            let logical_width = job.width_px;
            crate::encode::encode_truecolor_packed_png_from_rle(logical_width, height, runs, 3)
        }
        "gray3_div2" if !force_full_res_gray3_output => {
            // RLE runs are at physical resolution (source_width_px).
            // Average every 2 adjacent grayscale sub-pixels into one output
            // pixel, producing a half-width grayscale PNG.
            let logical_width = job.width_px;
            crate::encode::encode_grayscale_averaged_png_from_rle(logical_width, height, runs)
        }
        _ => {
            // Full-resolution grayscale path: stay on direct RLE->PNG encoding
            // to preserve the fast O(num_runs + height) behavior.
            crate::encode::encode_grayscale_png_from_rle(
                width,
                height,
                runs,
                &job.png_compression_strategy,
                binary_png,
            )
        }
    }
}

impl RleStreamEncoder for AthenaRleStreamEncoder {
    fn consume_rle_layer(
        &mut self,
        layer_index: u32,
        runs: Vec<crate::rle::RleRun>,
    ) -> Result<(), SlicerV3Error> {
        // Encode immediately so the raw runs can be dropped right away.
        let png = encode_layer_png(
            &self.job,
            &runs,
            self.binary_png,
            self.force_full_res_gray3_output,
        )?;
        self.pngs[layer_index as usize] = png;
        Ok(())
    }

    fn set_area_stats(&mut self, stats: Vec<LayerAreaStatsV3>) {
        self.area_stats = stats;
    }

    fn parallel_encode_fn(
        &self,
    ) -> Option<
        Arc<dyn Fn(u32, &[crate::rle::RleRun]) -> Result<Vec<u8>, SlicerV3Error> + Send + Sync>,
    > {
        let job = self.job.clone();
        let binary_png = self.binary_png;
        let force_full_res_gray3_output = self.force_full_res_gray3_output;
        Some(Arc::new(
            move |_layer_index: u32, runs: &[crate::rle::RleRun]| {
                encode_layer_png(&job, runs, binary_png, force_full_res_gray3_output)
            },
        ))
    }

    fn store_encoded_layer(&mut self, layer_index: u32, bytes: Vec<u8>) {
        self.pngs[layer_index as usize] = bytes;
    }

    fn finalize_to_bytes(self: Box<Self>) -> Result<Vec<u8>, SlicerV3Error> {
        let mut cursor = std::io::Cursor::new(Vec::<u8>::new());
        write_nanodlp_archive(&mut cursor, &self.job, &self.pngs, &self.area_stats, None)?;
        Ok(cursor.into_inner())
    }
}

impl FormatEncoder for AthenaPluginEncoder {
    fn output_format(&self) -> &'static str {
        ".nanodlp"
    }

    fn requires_area_stats(&self) -> bool {
        true
    }

    fn requires_png_layers(&self) -> bool {
        false
    }

    fn create_rle_stream_encoder(
        &self,
        job: &SliceJobV3,
    ) -> Result<Option<Box<dyn RleStreamEncoder>>, SlicerV3Error> {
        let binary_png = job.produces_binary_output();
        let force_full_res_gray3_output = should_force_full_res_gray3_output(job);
        Ok(Some(Box::new(AthenaRleStreamEncoder {
            job: job.clone(),
            pngs: vec![Vec::new(); job.total_layers as usize],
            area_stats: vec![LayerAreaStatsV3::default(); job.total_layers as usize],
            binary_png,
            force_full_res_gray3_output,
        })))
    }

    fn estimate_encode_progress_units(&self, rendered_layers: &RenderedLayersV3) -> u32 {
        rendered_layers
            .png_layers
            .as_ref()
            .map(|layers| layers.len() as u32)
            .unwrap_or(1)
            .max(1)
    }

    fn encode_container_from_rendered_layers_with_progress(
        &self,
        job: &SliceJobV3,
        rendered_layers: &RenderedLayersV3,
        layer_area_stats: &[LayerAreaStatsV3],
        on_progress: Option<&dyn Fn(u32, u32)>,
    ) -> Result<Vec<u8>, SlicerV3Error> {
        let Some(layer_pngs) = rendered_layers.png_layers.as_ref() else {
            return Err(SlicerV3Error::MissingRenderedLayerPayload(
                "png layers are required by Athena NanoDLP encoder".to_string(),
            ));
        };

        let mut cursor = std::io::Cursor::new(Vec::<u8>::new());
        write_nanodlp_archive(&mut cursor, job, layer_pngs, layer_area_stats, on_progress)?;
        Ok(cursor.into_inner())
    }

    fn encode_container(
        &self,
        job: &SliceJobV3,
        layer_pngs: &[Vec<u8>],
        layer_area_stats: &[LayerAreaStatsV3],
    ) -> Result<Vec<u8>, SlicerV3Error> {
        let mut cursor = std::io::Cursor::new(Vec::<u8>::new());
        write_nanodlp_archive(&mut cursor, job, layer_pngs, layer_area_stats, None)?;
        Ok(cursor.into_inner())
    }

    fn encode_container_to_path_with_progress(
        &self,
        job: &SliceJobV3,
        rendered_layers: &RenderedLayersV3,
        layer_area_stats: &[LayerAreaStatsV3],
        output_path: &Path,
        on_progress: Option<&dyn Fn(u32, u32)>,
    ) -> Result<(), SlicerV3Error> {
        let Some(layer_pngs) = rendered_layers.png_layers.as_ref() else {
            return Err(SlicerV3Error::MissingRenderedLayerPayload(
                "png layers are required by Athena NanoDLP encoder".to_string(),
            ));
        };

        let file = std::fs::File::create(output_path)?;
        let writer = std::io::BufWriter::new(file);
        write_nanodlp_archive(writer, job, layer_pngs, layer_area_stats, on_progress)
    }

    fn encode_container_to_path(
        &self,
        job: &SliceJobV3,
        rendered_layers: &RenderedLayersV3,
        layer_area_stats: &[LayerAreaStatsV3],
        output_path: &Path,
    ) -> Result<(), SlicerV3Error> {
        let Some(layer_pngs) = rendered_layers.png_layers.as_ref() else {
            return Err(SlicerV3Error::MissingRenderedLayerPayload(
                "png layers are required by Athena NanoDLP encoder".to_string(),
            ));
        };

        let file = std::fs::File::create(output_path)?;
        let writer = std::io::BufWriter::new(file);
        write_nanodlp_archive(writer, job, layer_pngs, layer_area_stats, None)
    }

    fn read_layer_preview_png(
        &self,
        path: &Path,
        layer_number: u32,
    ) -> Result<Vec<u8>, SlicerV3Error> {
        self::read_layer_preview_png(path, layer_number).map_err(SlicerV3Error::LayerPreview)
    }
}

/// Reads a single layer preview PNG from a NanoDLP archive (ZIP file).
/// `layer_number` is 1-based.
pub fn read_layer_preview_png(path: &Path, layer_number: u32) -> Result<Vec<u8>, String> {
    if layer_number == 0 {
        return Err("Layer number must be >= 1".to_string());
    }

    let file =
        std::fs::File::open(path).map_err(|e| format!("Failed opening NanoDLP archive: {e}"))?;
    let mut zip =
        zip::ZipArchive::new(file).map_err(|e| format!("Failed reading NanoDLP archive: {e}"))?;

    let entry_name = format!("{}.png", layer_number);
    let mut entry = zip
        .by_name(&entry_name)
        .map_err(|e| format!("Layer PNG {entry_name} not found in archive: {e}"))?;

    let mut png_bytes = Vec::with_capacity(entry.size() as usize);
    std::io::Read::read_to_end(&mut entry, &mut png_bytes)
        .map_err(|e| format!("Failed reading layer PNG bytes: {e}"))?;

    Ok(png_bytes)
}

#[cfg(test)]
mod current_behavior_tests {
    // R21 S5: these tests pin the NanoDLP output as it is written today
    // (beta.11). They describe behaviour, not correctness: fixed waits,
    // single lift stage and the plate placeholders are intentional pins.
    use super::*;
    use std::io::Read;

    fn job(total_layers: u32, layer_height_mm: f32, metadata: Value) -> SliceJobV3 {
        SliceJobV3 {
            output_format: ".nanodlp".to_string(),
            source_width_px: 100,
            source_height_px: 50,
            width_px: 100,
            height_px: 50,
            x_packing_mode: "none".to_string(),
            build_width_mm: 10.0,
            build_depth_mm: 5.0,
            layer_height_mm,
            total_layers,
            container_compression_level: 6,
            metadata_json: metadata.to_string(),
            ..SliceJobV3::default()
        }
    }

    fn material_metadata() -> Value {
        json!({
            "mode": "wasm_solid_slice_v0",
            "printer": {"name": "Athena 8K"},
            "material": {
                "layerHeightMm": 0.05,
                "normalExposureSec": 2.5,
                "bottomExposureSec": 28,
                "bottomLayerCount": 5,
                "liftDistanceMm": 6,
                "liftSpeedMmMin": 60,
                "retractSpeedMmMin": 150,
                // Not read today: second stage, bottom lift, waits, retract distance.
                "liftDistance2Mm": 4,
                "bottomLiftDistanceMm": 9,
                "waitAfterCureSec": 3,
                "waitBeforeCureSec": 2,
                "retractDistanceMm": 5
            }
        })
    }

    fn stats(area: f64, min_x: i32, max_x: i32, min_y: i32, max_y: i32, count: u32) -> LayerAreaStatsV3 {
        LayerAreaStatsV3 {
            total_solid_pixels: 0,
            total_solid_area_mm2: area,
            largest_area_mm2: area,
            smallest_area_mm2: area / 2.0,
            min_x,
            min_y,
            max_x,
            max_y,
            area_count: count,
        }
    }

    fn write(job: &SliceJobV3, pngs: &[Vec<u8>], stats: &[LayerAreaStatsV3]) -> Vec<u8> {
        let mut cursor = std::io::Cursor::new(Vec::<u8>::new());
        write_nanodlp_archive(&mut cursor, job, pngs, stats, None).expect("write archive");
        cursor.into_inner()
    }


    fn entry_ordered_names(bytes: &[u8]) -> Vec<String> {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip");
        (0..zip.len())
            .map(|i| zip.by_index(i).expect("entry").name().expect("name").to_string())
            .collect()
    }

    fn entry_bytes(bytes: &[u8], name: &str) -> Vec<u8> {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip");
        let mut entry = zip.by_name(name).expect("entry present");
        let mut out = Vec::new();
        entry.read_to_end(&mut out).expect("read entry");
        out
    }

    fn entry_json(bytes: &[u8], name: &str) -> Value {
        serde_json::from_slice(&entry_bytes(bytes, name)).expect("valid json")
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn png_size(png: &[u8]) -> (u32, u32, u8) {
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&png[12..16], b"IHDR");
        let w = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
        let h = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
        (w, h, png[25])
    }

    #[test]
    fn archive_entries_names_and_order() {
        let job = job(3, 0.05, material_metadata());
        let pngs = vec![vec![1u8; 4], vec![2u8; 5], vec![3u8; 6]];
        let st = vec![stats(10.0, 1, 2, 3, 4, 1); 3];
        let bytes = write(&job, &pngs, &st);
        assert_eq!(
            entry_ordered_names(&bytes),
            vec![
                "meta.json", "slicer.json", "plate.json", "profile.json", "options.json",
                "info.json", "1.png", "2.png", "3.png", "3d.png", "3d.png.meta",
            ]
        );
        // Layer files are stored 1-based, unchanged.
        assert_eq!(entry_bytes(&bytes, "1.png"), pngs[0]);
        assert_eq!(entry_bytes(&bytes, "3.png"), pngs[2]);
        // Preview = first layer that differs from layer 1; meta is "{}".
        assert_eq!(entry_bytes(&bytes, "3d.png"), pngs[1]);
        assert_eq!(entry_bytes(&bytes, "3d.png.meta"), b"{}".to_vec());
        // slicer.json is the job metadata, byte for byte.
        assert_eq!(entry_bytes(&bytes, "slicer.json"), job.metadata_json.as_bytes().to_vec());
        let meta = entry_json(&bytes, "meta.json");
        assert_eq!(
            meta,
            json!({"format_version": 3, "distro": "dragonfruit", "program": "DragonFruit",
                   "engine": "v3", "layer_count": 3})
        );
    }

    #[test]
    fn info_json_missing_without_stats_and_preview_from_thumbnail() {
        let mut job = job(2, 0.05, material_metadata());
        job.export_thumbnail_png_base64 = Some(general_purpose::STANDARD.encode([9u8, 8, 7]));
        let pngs = vec![vec![1u8; 4], vec![1u8; 4]];
        let bytes = write(&job, &pngs, &[]);
        let names = entry_ordered_names(&bytes);
        assert!(!names.iter().any(|n| n == "info.json"));
        assert_eq!(entry_bytes(&bytes, "3d.png"), vec![9u8, 8, 7]);
        // Identical layers and no thumbnail: preview = layer 1.
        let mut job2 = job.clone();
        job2.export_thumbnail_png_base64 = None;
        let bytes2 = write(&job2, &pngs, &[]);
        assert_eq!(entry_bytes(&bytes2, "3d.png"), pngs[0]);
        // No layers, no thumbnail: no preview entries.
        let bytes3 = write(&job2, &[], &[]);
        assert_eq!(
            entry_ordered_names(&bytes3),
            vec!["meta.json", "slicer.json", "plate.json", "profile.json", "options.json"]
        );
    }

    #[test]
    fn layer_count_follows_pngs_in_plate_and_total_layers_in_meta() {
        let job = job(5, 0.05, material_metadata());
        let pngs = vec![vec![1u8; 4], vec![2u8; 4]];
        let bytes = write(&job, &pngs, &[]);
        let plate = entry_json(&bytes, "plate.json");
        assert_eq!(plate["LayersCount"], json!(2));
        assert_eq!(plate["LayerCount"], json!(2));
        assert_eq!(entry_json(&bytes, "meta.json")["layer_count"], json!(5));
        // ZMax uses total_layers * layer height, rounded to 4 places.
        assert_eq!(plate["ZMax"], json!(0.25));
        assert_eq!(plate["Boundary"]["ZMax"], json!(0.25));
        assert_eq!(entry_json(&bytes, "options.json")["LayerCount"], json!(0));
    }

    #[test]
    fn plate_json_placeholders_and_boundary() {
        let job = job(2, 0.05, material_metadata());
        let st = vec![
            stats(100.0, 10, 19, 5, 14, 1),
            stats(300.0, 20, 29, 0, 9, 2),
            stats(0.0, 0, 99, 0, 49, 0), // area_count 0: ignored for the boundary
        ];
        let pngs = vec![vec![1u8; 4], vec![2u8; 4]];
        let bytes = write(&job, &pngs, &st);
        let plate = entry_json(&bytes, "plate.json");
        for (key, expected) in [
            ("PlateID", json!(0)),
            ("ProfileID", json!(0)),
            ("Profile", Value::Null),
            ("CreatedDate", json!(0)),
            ("Path", json!("")),
            ("PrintTime", json!(0)),
            ("LayerHeight", json!(0)),
            ("LayerThickness", json!(0)),
            ("Processed", json!(true)),
            ("Feedback", json!(false)),
            ("ReSliceNeeded", json!(false)),
        ] {
            assert_eq!(plate[key], expected, "plate.{key}");
        }
        assert_eq!(
            plate["MC"],
            json!({"StartX": 0, "StartY": 0, "Width": 0, "Height": 0,
                   "X": null, "Y": null, "MultiCureGap": 0, "Count": 0})
        );
        // Average area (100+300+0)/3 * layer height * total_layers / 1000.
        let expected_area = (400.0 / 3.0) * (0.05f32 as f64) * 2.0 / 1000.0;
        assert!(close(plate["TotalSolidArea"].as_f64().unwrap(), expected_area));
        // 0.1 mm per pixel, origin in the plate centre (5 mm / 2.5 mm).
        assert!(close(plate["XMin"].as_f64().unwrap(), 1.0 - 5.0));
        assert!(close(plate["XMax"].as_f64().unwrap(), 3.0 - 5.0));
        assert!(close(plate["YMin"].as_f64().unwrap(), 0.0 - 2.5));
        assert!(close(plate["YMax"].as_f64().unwrap(), 1.5 - 2.5));
        assert_eq!(plate["ZMin"], json!(0.0));
        assert_eq!(plate["Boundary"]["XMin"], plate["XMin"]);
        assert_eq!(plate["Boundary"]["YMax"], plate["YMax"]);
        let keys = plate.as_object().unwrap().len();
        assert_eq!(keys, 22);
    }

    #[test]
    fn plate_boundary_zero_without_solid_layers() {
        let job = job(1, 0.05, material_metadata());
        let bytes = write(&job, &[vec![1u8; 4]], &[stats(0.0, 3, 4, 5, 6, 0)]);
        let plate = entry_json(&bytes, "plate.json");
        for key in ["XMin", "XMax", "YMin", "YMax"] {
            assert_eq!(plate[key], json!(0.0), "{key}");
        }
    }

    #[test]
    fn profile_json_exposure_lift_speeds_and_fixed_waits() {
        let job = job(2, 0.05, material_metadata());
        let bytes = write(&job, &[vec![1u8; 4]], &[]);
        let profile = entry_json(&bytes, "profile.json");
        let expected = json!({
            "ResinID": 0,
            "ProfileID": 0,
            "Title": "RayCraft — Athena 8K",
            "Desc": "Imported from wasm_solid_slice_v0 via RayCraft",
            "Depth": 50.0,
            "SupportDepth": 50.0,
            "CureTime": 2.5,
            "SupportCureTime": 28.0,
            "SupportLayerNumber": 5,
            "LiftSpeed": 60.0,
            "RetractSpeed": 150.0,
            // Lift stage 1 only; liftDistance2Mm and bottomLiftDistanceMm are not read.
            "WaitHeight": 6.0,
            "SupportWaitHeight": 6.0,
            // Fixed values; material wait fields are not read.
            "WaitBeforePrint": 0.0,
            "WaitAfterPrint": 0.4,
            "SupportWaitBeforePrint": 0.0,
            "SupportWaitAfterPrint": 1.0,
            "Type": 0,
            "ManufacturerLock": false,
            "CustomValues": {},
            "Updated": 0,
        });
        assert_eq!(profile, expected);
    }

    #[test]
    fn profile_json_defaults_without_material() {
        let job = job(1, 0.05, json!({}));
        let bytes = write(&job, &[vec![1u8; 4]], &[]);
        let profile = entry_json(&bytes, "profile.json");
        assert_eq!(profile["Title"], json!("RayCraft — Imported"));
        assert_eq!(profile["Desc"], json!("Imported from dragonfruit_v3 via RayCraft"));
        assert_eq!(profile["CureTime"], json!(0.0));
        assert_eq!(profile["SupportCureTime"], json!(0.0));
        assert_eq!(profile["SupportLayerNumber"], json!(0));
        assert_eq!(profile["WaitHeight"], json!(0.0));
        assert_eq!(profile["LiftSpeed"], json!(0.0));
        assert_eq!(profile["RetractSpeed"], json!(0.0));
        assert_eq!(profile["WaitAfterPrint"], json!(0.4));
        assert_eq!(profile["SupportWaitAfterPrint"], json!(1.0));
        // Bottom exposure falls back to the normal exposure.
        let job2 = job_with_material(json!({"normalExposureSec": 3.0}));
        let p2 = entry_json(&write(&job2, &[vec![1u8; 4]], &[]), "profile.json");
        assert_eq!(p2["SupportCureTime"], json!(3.0));
        // Invalid metadata JSON is treated like an empty object.
        let mut job3 = job.clone();
        job3.metadata_json = "not json".to_string();
        let bytes3 = write(&job3, &[vec![1u8; 4]], &[]);
        assert_eq!(entry_json(&bytes3, "profile.json")["Title"], json!("RayCraft — Imported"));
        assert_eq!(entry_bytes(&bytes3, "slicer.json"), b"not json".to_vec());
    }

    fn job_with_material(material: Value) -> SliceJobV3 {
        job(1, 0.05, json!({"material": material}))
    }

    #[test]
    fn layer_height_from_job_not_from_material() {
        // Material says 0.05 mm, the job slices at 0.035 mm: the job wins.
        let job = job(4, 0.035, material_metadata());
        let bytes = write(&job, &[vec![1u8; 4]], &[]);
        let profile = entry_json(&bytes, "profile.json");
        assert_eq!(profile["Depth"], json!(35.0));
        assert_eq!(profile["SupportDepth"], json!(35.0));
        let options = entry_json(&bytes, "options.json");
        assert_eq!(options["Thickness"], json!(35.0));
        assert_eq!(options["SupportDepth"], json!(35.0));
        let plate = entry_json(&bytes, "plate.json");
        assert_eq!(plate["LayerHeight"], json!(0));
        assert_eq!(plate["ZMax"], json!(0.14));
    }

    #[test]
    fn options_json_image_dimensions_and_pixel_size() {
        let mut job = job(1, 0.05, material_metadata());
        job.source_width_px = 7680;
        job.source_height_px = 4320;
        job.width_px = 7680;
        job.height_px = 4320;
        job.build_width_mm = 218.88;
        job.build_depth_mm = 123.12;
        let bytes = write(&job, &[vec![1u8; 4]], &[]);
        let options = entry_json(&bytes, "options.json");
        assert_eq!(options["PWidth"], json!(7680));
        assert_eq!(options["PHeight"], json!(4320));
        assert_eq!(options["XOffset"], json!(3840));
        assert_eq!(options["YOffset"], json!(2160));
        assert_eq!(options["XPixelSize"], json!(0.029));
        assert_eq!(options["YPixelSize"], json!(0.029));
        assert_eq!(options["XRes"], json!(29));
        assert_eq!(options["ImageMirror"], json!(1));
        assert_eq!(options["DisplayController"], json!(1));
        assert_eq!(options["Mask"], Value::Null);
        assert_eq!(options["SkipEmpty"], json!(0));
        assert_eq!(options.as_object().unwrap().len(), 32);
    }

    #[test]
    fn info_json_per_layer_fields() {
        let job = job(2, 0.05, material_metadata());
        let st = vec![stats(12.5, 1, 2, 3, 4, 2), stats(0.0, 0, 0, 0, 0, 0)];
        let bytes = write(&job, &[vec![1u8; 4], vec![2u8; 4]], &st);
        let info = entry_json(&bytes, "info.json");
        assert_eq!(
            info,
            json!([
                {"TotalSolidArea": 12.5, "LargestArea": 12.5, "SmallestArea": 6.25,
                 "MinX": 1, "MinY": 3, "MaxX": 2, "MaxY": 4, "AreaCount": 2},
                {"TotalSolidArea": 0.0, "LargestArea": 0.0, "SmallestArea": 0.0,
                 "MinX": 0, "MinY": 0, "MaxX": 0, "MaxY": 0, "AreaCount": 0}
            ])
        );
    }

    #[test]
    fn layer_png_dimensions_per_packing_mode() {
        let runs = |len: u32| vec![crate::rle::RleRun { length: len, value: 255 }];

        let mut plain = job(1, 0.05, material_metadata());
        plain.source_width_px = 12;
        plain.source_height_px = 4;
        plain.width_px = 12;
        plain.height_px = 4;
        let png = encode_layer_png(&plain, &runs(48), true, false).expect("png");
        assert_eq!(png_size(&png), (12, 4, 0));

        let mut gray3 = plain.clone();
        gray3.x_packing_mode = "gray3_div2".to_string();
        gray3.width_px = 6;
        let png = encode_layer_png(&gray3, &runs(48), true, false).expect("png");
        assert_eq!(png_size(&png), (6, 4, 0));
        // Athena II 16K 3-bit: full width instead of half width.
        let png = encode_layer_png(&gray3, &runs(48), true, true).expect("png");
        assert_eq!(png_size(&png), (12, 4, 0));

        let mut rgb = plain.clone();
        rgb.x_packing_mode = "rgb8_div3".to_string();
        rgb.width_px = 4;
        let png = encode_layer_png(&rgb, &runs(48), true, false).expect("png");
        assert_eq!(png_size(&png), (4, 4, 2));
    }

    #[test]
    fn full_res_gray3_only_for_athena2_16k_3bit() {
        let mut j = job(
            1,
            0.05,
            json!({"printer": {"name": "Athena II 16K", "bitDepth": {"bits": 3}}}),
        );
        j.x_packing_mode = "gray3_div2".to_string();
        j.source_width_px = 15120;
        assert!(should_force_full_res_gray3_output(&j));
        let mut other = j.clone();
        other.metadata_json = json!({"printer": {"name": "Athena II 16K", "bitDepth": {"bits": 8}}}).to_string();
        assert!(!should_force_full_res_gray3_output(&other));
        let mut narrow = j.clone();
        narrow.source_width_px = 14000;
        assert!(!should_force_full_res_gray3_output(&narrow));
        let mut none = j.clone();
        none.x_packing_mode = "none".to_string();
        assert!(!should_force_full_res_gray3_output(&none));
    }
}
