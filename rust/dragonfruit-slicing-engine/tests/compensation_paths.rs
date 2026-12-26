//! Shrinkage compensation and bottom tolerance through the engine's encoder
//! paths: streamed runs, parallel-encoded runs, raw masks, 3DAA, and the
//! payloads that refuse a bottom tolerance.

use dragonfruit_slicing_engine::encoders::registry::register_runtime_encoder;
use dragonfruit_slicing_engine::encoders::{FormatEncoder, RawMaskStreamEncoder, RleStreamEncoder};
use dragonfruit_slicing_engine::engine::slice_with_progress_v3;
use dragonfruit_slicing_engine::rle::{expand_rle_to_mask, RleBlockSpec, RleRun};
use dragonfruit_slicing_engine::types::SliceJobV3;
use dragonfruit_slicing_engine::SlicerV3Error;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Once};

const W: u32 = 201;
const H: u32 = 201;

static CAPTURED: Mutex<BTreeMap<(&'static str, u32), Vec<u8>>> = Mutex::new(BTreeMap::new());
static REGISTER: Once = Once::new();

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Runs,
    Parallel,
    RawMask,
    Png,
    Blocks,
}

struct CaptureEncoder {
    format: &'static str,
    kind: Kind,
}

struct CaptureSink {
    format: &'static str,
    kind: Kind,
}

fn store(format: &'static str, layer: u32, mask: Vec<u8>) {
    CAPTURED.lock().unwrap().insert((format, layer), mask);
}

impl RleStreamEncoder for CaptureSink {
    fn consume_rle_layer(&mut self, layer_index: u32, runs: Vec<RleRun>) -> Result<(), SlicerV3Error> {
        store(self.format, layer_index, expand_rle_to_mask(&runs, (W * H) as usize));
        Ok(())
    }

    fn finalize_to_bytes(self: Box<Self>) -> Result<Vec<u8>, SlicerV3Error> {
        Ok(Vec::new())
    }

    fn parallel_encode_fn(
        &self,
    ) -> Option<Arc<dyn Fn(u32, &[RleRun]) -> Result<Vec<u8>, SlicerV3Error> + Send + Sync>> {
        if self.kind != Kind::Parallel {
            return None;
        }
        Some(Arc::new(|_, runs| Ok(expand_rle_to_mask(runs, (W * H) as usize))))
    }

    fn store_encoded_layer(&mut self, layer_index: u32, bytes: Vec<u8>) {
        store(self.format, layer_index, bytes);
    }

    fn rle_blocks(&self, _job: &SliceJobV3) -> Option<Vec<RleBlockSpec>> {
        (self.kind == Kind::Blocks).then(|| vec![RleBlockSpec { start_col: 0, width: W }])
    }
}

impl RawMaskStreamEncoder for CaptureSink {
    fn consume_raw_mask_layer(&mut self, layer_index: u32, raw_mask: Vec<u8>) -> Result<(), SlicerV3Error> {
        store(self.format, layer_index, raw_mask);
        Ok(())
    }

    fn finalize_to_bytes(self: Box<Self>) -> Result<Vec<u8>, SlicerV3Error> {
        Ok(Vec::new())
    }
}

impl FormatEncoder for CaptureEncoder {
    fn output_format(&self) -> &'static str {
        self.format
    }

    fn requires_png_layers(&self) -> bool {
        self.kind == Kind::Png
    }

    fn requires_raw_mask_layers(&self) -> bool {
        self.kind == Kind::RawMask
    }

    fn create_rle_stream_encoder(
        &self,
        _job: &SliceJobV3,
    ) -> Result<Option<Box<dyn RleStreamEncoder>>, SlicerV3Error> {
        Ok(match self.kind {
            Kind::Runs | Kind::Parallel | Kind::Blocks => {
                Some(Box::new(CaptureSink { format: self.format, kind: self.kind }))
            }
            Kind::RawMask | Kind::Png => None,
        })
    }

    fn create_raw_mask_stream_encoder(
        &self,
        _job: &SliceJobV3,
    ) -> Result<Option<Box<dyn RawMaskStreamEncoder>>, SlicerV3Error> {
        Ok((self.kind == Kind::RawMask)
            .then(|| Box::new(CaptureSink { format: self.format, kind: self.kind }) as Box<dyn RawMaskStreamEncoder>))
    }
}

fn register() {
    REGISTER.call_once(|| {
        for (format, kind) in [
            (".caprle", Kind::Runs),
            (".caprle3d", Kind::Runs),
            (".capscale", Kind::Runs),
            (".capscaleref", Kind::Runs),
            (".capz", Kind::Runs),
            (".capzref", Kind::Runs),
            (".cappar", Kind::Parallel),
            (".capraw", Kind::RawMask),
            (".cappng", Kind::Png),
            (".capblk", Kind::Blocks),
        ] {
            register_runtime_encoder(Box::new(CaptureEncoder { format, kind })).unwrap();
        }
    });
}

fn push_box(out: &mut Vec<f32>, x0: f32, y0: f32, z0: f32, x1: f32, y1: f32, z1: f32) {
    let v = [
        [x0, y0, z0], [x1, y0, z0], [x1, y1, z0], [x0, y1, z0],
        [x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1],
    ];
    let faces = [
        [0usize, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4],
        [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7],
    ];
    for f in faces {
        for i in f {
            out.extend_from_slice(&v[i]);
        }
    }
}

/// 20 × 20 mm plate at 10 px/mm, a 10 × 10 × 2 mm box in the middle.
fn job(format: &str) -> SliceJobV3 {
    let mut triangles = Vec::new();
    push_box(&mut triangles, -5.0, -5.0, 0.0, 5.0, 5.0, 2.0);
    SliceJobV3 {
        output_format: format.to_string(),
        source_width_px: W,
        source_height_px: H,
        width_px: W,
        height_px: H,
        x_packing_mode: "none".to_string(),
        build_width_mm: 20.0,
        build_depth_mm: 20.0,
        layer_height_mm: 0.1,
        total_layers: 20,
        anti_aliasing_level: "Off".to_string(),
        anti_aliasing_mode: "Coverage".to_string(),
        png_compression_strategy: "fastest".to_string(),
        triangles_xyz: triangles,
        metadata_json: "{}".to_string(),
        ..Default::default()
    }
}

fn layer(format: &'static str, index: u32) -> Vec<u8> {
    CAPTURED.lock().unwrap().get(&(format, index)).cloned().expect("layer captured")
}

/// Lit pixels (≥ 128) along the middle row and the middle column.
fn extent(mask: &[u8]) -> (usize, usize) {
    let mid = (H / 2) as usize;
    let row = mask[mid * W as usize..(mid + 1) * W as usize].iter().filter(|&&v| v >= 128).count();
    let col = (0..H as usize).filter(|&y| mask[y * W as usize + (W / 2) as usize] >= 128).count();
    (row, col)
}

fn assert_bottom_shrinks_by_three_px(format: &'static str) {
    let normal = extent(&layer(format, 5));
    for index in 0..3 {
        let bottom = extent(&layer(format, index));
        assert_eq!(bottom, (normal.0 - 6, normal.1 - 6), "{format} layer {index}");
    }
    assert_eq!(extent(&layer(format, 3)), normal, "{format}: tolerance stops after its layers");
}

fn with_bottom_tolerance(mut j: SliceJobV3) -> SliceJobV3 {
    j.bottom_tolerance_mm = -0.3;
    j.bottom_tolerance_layers = 3;
    j
}

#[test]
fn bottom_tolerance_on_streamed_runs() {
    register();
    slice_with_progress_v3(&with_bottom_tolerance(job(".caprle")), None, None).unwrap();
    assert_bottom_shrinks_by_three_px(".caprle");
}

#[test]
fn bottom_tolerance_on_parallel_encoded_runs() {
    register();
    slice_with_progress_v3(&with_bottom_tolerance(job(".cappar")), None, None).unwrap();
    assert_bottom_shrinks_by_three_px(".cappar");
}

#[test]
fn bottom_tolerance_on_raw_masks() {
    register();
    slice_with_progress_v3(&with_bottom_tolerance(job(".capraw")), None, None).unwrap();
    assert_bottom_shrinks_by_three_px(".capraw");
}

#[test]
fn bottom_tolerance_on_3daa_output() {
    register();
    let mut j = with_bottom_tolerance(job(".caprle3d"));
    j.anti_aliasing_mode = "3DAA".to_string();
    slice_with_progress_v3(&j, None, None).unwrap();
    assert_bottom_shrinks_by_three_px(".caprle3d");
}

#[test]
fn bottom_tolerance_refuses_png_layers_and_column_blocks() {
    register();
    for format in [".cappng", ".capblk"] {
        let err = slice_with_progress_v3(&with_bottom_tolerance(job(format)), None, None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("bottom tolerance is not supported"), "{format}: {err}");
    }
}

#[test]
fn bottom_tolerance_refuses_multi_tank_jobs() {
    register();
    let mut j = with_bottom_tolerance(job(".caprle"));
    j.tank_count = 2;
    let err = slice_with_progress_v3(&j, None, None).unwrap_err().to_string();
    assert!(err.contains("multi-tank"), "{err}");
}

#[test]
fn scale_compensation_scales_x_about_the_plate_centre() {
    register();
    let mut j = job(".capscale");
    j.scale_compensation_pct.x = 5.0;
    slice_with_progress_v3(&j, None, None).unwrap();
    let mask = layer(".capscale", 5);
    let (row, col) = extent(&mask);
    // 10 mm × 1.05 = 10.5 mm at 10 px/mm; Y stays at 10 mm.
    assert!((104..=106).contains(&row), "row {row}");
    assert!((99..=101).contains(&col), "col {col}");
    slice_with_progress_v3(&job(".capscaleref"), None, None).unwrap();
    let reference = layer(".capscaleref", 5);
    assert!(
        (row_centre(&mask) - row_centre(&reference)).abs() <= 0.5,
        "scaled about the plate centre: {} vs {}",
        row_centre(&mask),
        row_centre(&reference)
    );
}

fn row_centre(mask: &[u8]) -> f32 {
    let mid = (H / 2) as usize * W as usize;
    let lit: Vec<usize> = (0..W as usize).filter(|&x| mask[mid + x] >= 128).collect();
    (lit[0] + lit[lit.len() - 1]) as f32 / 2.0
}

#[test]
fn z_scale_needs_and_fills_the_extra_layers() {
    register();
    let mut j = job(".capz");
    j.scale_compensation_pct.z = 5.0;
    let err = slice_with_progress_v3(&j, None, None).unwrap_err().to_string();
    assert!(err.contains("needs 21 layers"), "{err}");
    j.total_layers = 21;
    slice_with_progress_v3(&j, None, None).unwrap();
    assert!(layer(".capz", 20).iter().any(|&v| v > 0), "the scaled top reaches 2.1 mm");

    let mut unscaled = job(".capzref");
    unscaled.total_layers = 21;
    slice_with_progress_v3(&unscaled, None, None).unwrap();
    assert!(layer(".capzref", 20).iter().all(|&v| v == 0));
}
