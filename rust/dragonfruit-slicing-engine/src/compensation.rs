//! Dimensional compensation applied by the slice entry points: material
//! shrinkage scale on the mesh and bottom tolerance on the first layers.

use crate::engine::SlicerV3Error;
use crate::geometry::{flat_xyz_bounds, scale_flat_xyz_inplace};
use crate::raster::recompute_layer_stats_from_rle;
use crate::rle::{emit_row, emit_zero_rows, RleAccum, RleRun};
use crate::types::{BottomToleranceTaperV3, LayerAreaStatsV3, SliceJobV3};
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// Largest accepted shrinkage compensation per axis, in percent.
pub const SCALE_COMPENSATION_PCT_LIMIT: f32 = 5.0;
/// Largest accepted bottom tolerance magnitude, in millimetres.
pub const BOTTOM_TOLERANCE_MM_LIMIT: f32 = 1.0;

const PLATE_EPSILON_MM: f32 = 1e-3;

/// Rejects compensation values outside their limits or not finite.
pub fn validate_compensation(job: &SliceJobV3) -> Result<(), SlicerV3Error> {
    let pct = job.scale_compensation_pct;
    for (axis, value) in [("x", pct.x), ("y", pct.y), ("z", pct.z)] {
        if !value.is_finite() || value.abs() > SCALE_COMPENSATION_PCT_LIMIT {
            return Err(SlicerV3Error::InvalidCompensation(format!(
                "scale compensation {axis} = {value} % is outside ±{SCALE_COMPENSATION_PCT_LIMIT} %"
            )));
        }
    }
    let tolerance = job.bottom_tolerance_mm;
    if !tolerance.is_finite() || tolerance.abs() > BOTTOM_TOLERANCE_MM_LIMIT {
        return Err(SlicerV3Error::InvalidCompensation(format!(
            "bottom tolerance {tolerance} mm is outside ±{BOTTOM_TOLERANCE_MM_LIMIT} mm"
        )));
    }
    for (i, zone) in job.bottom_tolerance_zones.iter().enumerate() {
        let value = zone.tolerance_mm;
        if !value.is_finite() || value.abs() > BOTTOM_TOLERANCE_MM_LIMIT {
            return Err(SlicerV3Error::InvalidCompensation(format!(
                "bottom tolerance zone {} = {value} mm is outside ±{BOTTOM_TOLERANCE_MM_LIMIT} mm",
                i + 1
            )));
        }
        let corners = [zone.x_min_mm, zone.y_min_mm, zone.x_max_mm, zone.y_max_mm];
        if corners.iter().any(|c| !c.is_finite())
            || zone.x_min_mm >= zone.x_max_mm
            || zone.y_min_mm >= zone.y_max_mm
        {
            return Err(SlicerV3Error::InvalidCompensation(format!(
                "bottom tolerance zone {} has an empty or invalid rectangle",
                i + 1
            )));
        }
    }
    Ok(())
}

/// Share of the bottom tolerance on `layer` (0-based) of `layers`.
///
/// Linear follows PrusaSlicer `SLAPrint::Steps::apply_printer_corrections`
/// (`src/libslic3r/SLAPrintSteps.cpp`, commit e45e1e9):
/// `efc(i) = (n - i) * start / n` with `n = max(1, faded_layers - 1)`, applied
/// to layers `0..faded_layers`. Here `faded_layers` is `layers` (bottom plus
/// transition layers), so the first layer gets the full value and the last 0.
pub fn bottom_tolerance_taper_factor(taper: BottomToleranceTaperV3, layers: u32, layer: u32) -> f32 {
    if layer >= layers {
        return 0.0;
    }
    match taper {
        BottomToleranceTaperV3::Flat => 1.0,
        BottomToleranceTaperV3::Linear => {
            let n = layers.saturating_sub(1).max(1);
            (n.saturating_sub(layer)) as f32 / n as f32
        }
    }
}

/// The job with its mesh scaled by the shrinkage compensation, or `None` when
/// the compensation is zero. The returned job carries zero compensation, so
/// slicing it again cannot scale twice.
pub fn scaled_job(job: &SliceJobV3) -> Result<Option<SliceJobV3>, SlicerV3Error> {
    if job.scale_compensation_pct.is_zero() {
        return Ok(None);
    }
    let factors = job.scale_compensation_pct.factors();
    let mut scaled = job.clone();
    scaled.scale_compensation_pct = Default::default();
    scale_flat_xyz_inplace(&mut scaled.triangles_xyz, factors);
    // Zones follow the parts they hold.
    for zone in scaled.bottom_tolerance_zones.iter_mut() {
        zone.x_min_mm *= factors[0];
        zone.x_max_mm *= factors[0];
        zone.y_min_mm *= factors[1];
        zone.y_max_mm *= factors[1];
    }
    if let (Some(before), Some(after)) = (
        flat_xyz_bounds(&job.triangles_xyz),
        flat_xyz_bounds(&scaled.triangles_xyz),
    ) {
        check_scaled_bounds(job, &before, &after)?;
    }
    Ok(Some(scaled))
}

fn check_scaled_bounds(
    job: &SliceJobV3,
    before: &[f32; 6],
    after: &[f32; 6],
) -> Result<(), SlicerV3Error> {
    let half_w = job.build_width_mm * 0.5 + PLATE_EPSILON_MM;
    let half_d = job.build_depth_mm * 0.5 + PLATE_EPSILON_MM;
    let on_plate =
        |b: &[f32; 6]| b[0] >= -half_w && b[3] <= half_w && b[1] >= -half_d && b[4] <= half_d;
    if on_plate(before) && !on_plate(after) {
        return Err(SlicerV3Error::InvalidCompensation(format!(
            "scale compensation moves the model past the build plate edge \
             (X {:.3} to {:.3} mm, Y {:.3} to {:.3} mm, plate ±{:.3} × ±{:.3} mm); \
             move it towards the centre or lower the compensation",
            after[0],
            after[3],
            after[1],
            after[4],
            job.build_width_mm * 0.5,
            job.build_depth_mm * 0.5,
        )));
    }
    let layers_for = |z: f32| (z / job.layer_height_mm - 1e-4).ceil().max(0.0) as u64;
    let needed = layers_for(after[5]);
    let total = job.total_layers as u64;
    if needed > total && layers_for(before[5]) <= total {
        return Err(SlicerV3Error::InvalidCompensation(format!(
            "the scaled model is {:.3} mm tall and needs {needed} layers, the job has {total}",
            after[5]
        )));
    }
    Ok(())
}

/// Encoder for one layer's runs, as the RLE stream encoders hand it out.
pub type RleEncodeFn =
    Arc<dyn Fn(u32, &[RleRun]) -> Result<Vec<u8>, SlicerV3Error> + Send + Sync>;

/// One structuring element: an ellipse with radii in pixels.
#[derive(Debug, Clone, PartialEq)]
struct Kernel {
    grow: bool,
    radius_x: usize,
    radius_y: usize,
    half_widths: Vec<usize>,
}

impl Kernel {
    /// The element for `tolerance_mm`, or `None` when it rounds to no pixel.
    fn for_mm(tolerance_mm: f32, px_per_mm_x: f32, px_per_mm_y: f32) -> Option<Arc<Self>> {
        if tolerance_mm == 0.0 {
            return None;
        }
        let radius_x = (tolerance_mm.abs() * px_per_mm_x).round() as usize;
        let radius_y = (tolerance_mm.abs() * px_per_mm_y).round() as usize;
        if radius_x == 0 && radius_y == 0 {
            return None;
        }
        Some(Self::with_radii(tolerance_mm > 0.0, radius_x, radius_y))
    }

    fn with_radii(grow: bool, radius_x: usize, radius_y: usize) -> Arc<Self> {
        Arc::new(Self {
            grow,
            radius_x,
            radius_y,
            half_widths: ellipse_half_widths(radius_x, radius_y),
        })
    }

    /// The element of a tapered layer: `tolerance_mm × steps / n` rounded to
    /// pixels in f64 from the decimal values, so a value that lands on half a
    /// pixel rounds up as written (0.22 mm × 5/6 × 30 px/mm = 5.5 → 6 px, where
    /// f32 gave 5.4999995 → 5). Linear only; Flat keeps `for_mm` unchanged.
    fn for_tapered(tolerance_mm: f32, steps: u32, n: u32, pitch: (f64, f64)) -> Option<Arc<Self>> {
        if tolerance_mm == 0.0 || steps == 0 {
            return None;
        }
        // The value as entered (the UI keeps 0.01 mm): undo the f32 storage error.
        let mm = decimal(tolerance_mm, 1e6).abs() * steps as f64 / n.max(1) as f64;
        let to_px = |px_per_mm: f64| (mm * px_per_mm + 1e-9).round() as usize;
        let (radius_x, radius_y) = (to_px(pitch.0), to_px(pitch.1));
        if radius_x == 0 && radius_y == 0 {
            return None;
        }
        Some(Self::with_radii(tolerance_mm > 0.0, radius_x, radius_y))
    }
}

/// `value` rounded to `1 / scale`, in f64.
fn decimal(value: f32, scale: f64) -> f64 {
    (value as f64 * scale).round() / scale
}

/// Elements for each layer of a value: the taper scales the millimetres before
/// they are rounded to pixels. Flat keeps the value unscaled.
///
/// Only the first `stored` layers get an entry (the job's layer count): a
/// bottom layer count far above the print, as a broken profile can send, must
/// not allocate one entry per nonexistent layer. The taper still runs over all
/// `layers`, so its slope does not depend on the print's height.
fn layer_kernels(
    tolerance_mm: f32,
    taper: BottomToleranceTaperV3,
    layers: u32,
    stored: u32,
    pitch: TaperPitch,
) -> Vec<Option<Arc<Kernel>>> {
    let stored = stored.min(layers);
    let mut out: Vec<Option<Arc<Kernel>>> = Vec::with_capacity(stored as usize);
    for layer in 0..stored {
        let kernel = match taper {
            BottomToleranceTaperV3::Flat => Kernel::for_mm(tolerance_mm, pitch.x, pitch.y),
            BottomToleranceTaperV3::Linear => {
                let n = layers.saturating_sub(1).max(1);
                Kernel::for_tapered(tolerance_mm, n.saturating_sub(layer), n, (pitch.x_exact, pitch.y_exact))
            }
        };
        // Share equal elements between layers.
        let shared = match (&kernel, out.last()) {
            (Some(k), Some(Some(prev))) if **prev == **k => Some(Arc::clone(prev)),
            _ => kernel,
        };
        out.push(shared);
    }
    out
}

/// Pixels per millimetre: `x`/`y` as the projection computes them (f32), and
/// `x_exact`/`y_exact` from the decimal plate size in f64 for the taper.
#[derive(Debug, Clone, Copy)]
struct TaperPitch {
    x: f32,
    y: f32,
    x_exact: f64,
    y_exact: f64,
}

impl TaperPitch {
    fn of(width: usize, height: usize, build_width_mm: f32, build_depth_mm: f32) -> Self {
        Self {
            // Same pitch as the projection in `geometry::project_triangles_inplace`.
            x: width.saturating_sub(1) as f32 / build_width_mm,
            y: height.saturating_sub(1) as f32 / build_depth_mm,
            x_exact: width.saturating_sub(1) as f64 / decimal(build_width_mm, 1e4),
            y_exact: height.saturating_sub(1) as f64 / decimal(build_depth_mm, 1e4),
        }
    }
}

/// A calibration zone in pixels, `x0..=x1`, `y0..=y1`, with its elements.
struct ZonePx {
    /// 1-based position in the job's zone list, for messages.
    number: usize,
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
    kernels: Vec<Option<Arc<Kernel>>>,
}

/// Bottom tolerance for one job: a grey-preserving erosion (or dilation) of the
/// final layer image with an elliptical element whose radii come from the
/// per-axis pixel pitch. The radius can fall over the layers (taper), and plate
/// zones can carry their own value (foot calibration print).
///
/// When shrinking, a connected structure that would vanish completely is kept
/// at full size and reported, and structures cut apart are reported.
pub struct BottomTolerance {
    layers: u32,
    tolerance_mm: f32,
    /// Element of the job value per layer, `None` where it changes nothing.
    base: Vec<Option<Arc<Kernel>>>,
    zones: Vec<ZonePx>,
    largest_mm: f32,
    width: usize,
    height: usize,
    pixel_area_mm2: f64,
    stats: Mutex<BTreeMap<u32, LayerAreaStatsV3>>,
    findings: Mutex<BTreeMap<u32, (u32, u32)>>,
}

impl BottomTolerance {
    /// The job's bottom tolerance, or `None` when it changes no pixel.
    pub fn from_job(job: &SliceJobV3) -> Option<Arc<Self>> {
        let tolerance_mm = job.bottom_tolerance_mm;
        let any_zone = job.bottom_tolerance_zones.iter().any(|z| z.tolerance_mm != 0.0);
        if (tolerance_mm == 0.0 && !any_zone) || job.bottom_tolerance_layers == 0 {
            return None;
        }
        let layers = job.bottom_tolerance_layers;
        let taper = job.bottom_tolerance_taper;
        let width = job.effective_render_width_px() as usize;
        let height = job.source_height_px as usize;
        let pitch = TaperPitch::of(width, height, job.build_width_mm, job.build_depth_mm);
        // Never more entries than the print has layers (`total_layers > 0` is validated).
        let stored = job.total_layers.max(1);
        let base = layer_kernels(tolerance_mm, taper, layers, stored, pitch);
        let zones: Vec<ZonePx> = job
            .bottom_tolerance_zones
            .iter()
            .enumerate()
            .filter_map(|(i, zone)| {
                let (x0, x1, y0, y1) = zone_pixels(job, zone, width, height)?;
                Some(ZonePx {
                    number: i + 1,
                    x0,
                    x1,
                    y0,
                    y1,
                    kernels: layer_kernels(zone.tolerance_mm, taper, layers, stored, pitch),
                })
            })
            .collect();
        let active = base.iter().any(Option::is_some)
            || zones.iter().any(|z| z.kernels.iter().any(Option::is_some));
        if !active {
            return None;
        }
        let largest_mm = job
            .bottom_tolerance_zones
            .iter()
            .map(|z| z.tolerance_mm.abs())
            .fold(tolerance_mm.abs(), f32::max);
        Some(Arc::new(Self {
            layers,
            tolerance_mm,
            base,
            zones,
            largest_mm,
            width,
            height,
            pixel_area_mm2: ((job.build_width_mm as f64) / (width.max(1) as f64))
                * ((job.build_depth_mm as f64) / (height.max(1) as f64)),
            stats: Mutex::new(BTreeMap::new()),
            findings: Mutex::new(BTreeMap::new()),
        }))
    }

    #[inline]
    pub fn applies(&self, layer: u32) -> bool {
        layer < self.layers
    }

    /// Radii of the job value's element on the first layer in pixels, `(x, y)`.
    pub fn radii_px(&self) -> (usize, usize) {
        self.layer_radii_px(0)
    }

    /// Radii of the job value's element on `layer` in pixels, `(x, y)`.
    pub fn layer_radii_px(&self, layer: u32) -> (usize, usize) {
        match self.base.get(layer as usize) {
            Some(Some(k)) => (k.radius_x, k.radius_y),
            _ => (0, 0),
        }
    }

    /// Radii of zone `zone` (in job order, zones off the plate skipped) on `layer`.
    pub fn zone_radii_px(&self, zone: usize, layer: u32) -> (usize, usize) {
        match self.zones.get(zone).and_then(|z| z.kernels.get(layer as usize)) {
            Some(Some(k)) => (k.radius_x, k.radius_y),
            _ => (0, 0),
        }
    }

    /// Whether any element changes pixels on `layer`.
    fn changes(&self, layer: u32) -> bool {
        let i = layer as usize;
        self.applies(layer)
            && (matches!(self.base.get(i), Some(Some(_)))
                || !self.zones.is_empty())
    }

    /// Adjusts a full-layer run stream; layers above the tolerance pass through.
    pub fn adjust_runs(&self, layer: u32, runs: Vec<RleRun>) -> Result<Vec<RleRun>, SlicerV3Error> {
        if !self.changes(layer) {
            return Ok(runs);
        }
        let total: u64 = runs.iter().map(|r| r.length as u64).sum();
        if total != (self.width as u64) * (self.height as u64) {
            return Err(SlicerV3Error::InvalidCompensation(format!(
                "bottom tolerance expected {}x{} pixels in layer {}, got {total}",
                self.width,
                self.height,
                layer + 1
            )));
        }
        let Some(bounds) = runs_nonzero_bounds(&runs, self.width) else {
            self.record_stats(layer, &runs);
            return Ok(runs);
        };
        let region = self.region_for(layer, bounds);
        let src = decode_region(&runs, self.width, region);
        let dst = self.filter_layer(layer, &src, region)?;
        let out = encode_with_region(&dst, region, self.width, self.height);
        self.record_stats(layer, &out);
        Ok(out)
    }

    /// Adjusts a dense `width × height` layer mask in place.
    pub fn adjust_mask(&self, layer: u32, mask: &mut [u8]) -> Result<(), SlicerV3Error> {
        if !self.changes(layer) {
            return Ok(());
        }
        if mask.len() != self.width * self.height {
            return Err(SlicerV3Error::InvalidCompensation(format!(
                "bottom tolerance expected {}x{} pixels in layer {}, got {}",
                self.width,
                self.height,
                layer + 1,
                mask.len()
            )));
        }
        let Some(bounds) = mask_nonzero_bounds(mask, self.width) else {
            return Ok(());
        };
        let region = self.region_for(layer, bounds);
        let (x0, y0, rw, rh) = region;
        let mut src = vec![0u8; rw * rh];
        for row in 0..rh {
            let at = (y0 + row) * self.width + x0;
            src[row * rw..(row + 1) * rw].copy_from_slice(&mask[at..at + rw]);
        }
        let dst = self.filter_layer(layer, &src, region)?;
        for row in 0..rh {
            let at = (y0 + row) * self.width + x0;
            mask[at..at + rw].copy_from_slice(&dst[row * rw..(row + 1) * rw]);
        }
        let runs = encode_with_region(&dst, region, self.width, self.height);
        self.record_stats(layer, &runs);
        Ok(())
    }

    /// Wraps a parallel layer encoder so tolerance layers are adjusted first.
    pub fn wrap_encode_fn(self: &Arc<Self>, inner: RleEncodeFn) -> RleEncodeFn {
        let tolerance = Arc::clone(self);
        Arc::new(move |layer, runs| {
            if tolerance.changes(layer) {
                let adjusted = tolerance.adjust_runs(layer, runs.to_vec())?;
                inner(layer, &adjusted)
            } else {
                inner(layer, runs)
            }
        })
    }

    /// Replaces the area stats of the adjusted layers.
    pub fn patch_area_stats(&self, stats: &mut [LayerAreaStatsV3]) {
        for (layer, layer_stats) in self.stats.lock().unwrap().iter() {
            if let Some(slot) = stats.get_mut(*layer as usize) {
                *slot = layer_stats.clone();
            }
        }
    }

    /// Human-readable findings about fine structures, empty when none.
    pub fn warnings(&self) -> Vec<String> {
        let findings = self.findings.lock().unwrap();
        let limit = 2.0 * self.largest_mm;
        let label = if self.zones.is_empty() {
            format!("{:+.2} mm", self.tolerance_mm)
        } else {
            "(calibration zones)".to_string()
        };
        let summary = |pick: fn(&(u32, u32)) -> u32| {
            let layers: Vec<String> = findings
                .iter()
                .filter(|(_, f)| pick(f) > 0)
                .map(|(layer, _)| (layer + 1).to_string())
                .collect();
            let most = findings.values().map(pick).max().unwrap_or(0);
            (most, layers.join(", "))
        };
        let mut out = Vec::new();
        let (kept, kept_layers) = summary(|f| f.0);
        if kept > 0 {
            out.push(format!(
                "Bottom tolerance {label}: up to {kept} structure(s) per layer narrower than \
                 {limit:.2} mm would have vanished and were kept at full size (layers {kept_layers})."
            ));
        }
        let (split, split_layers) = summary(|f| f.1);
        if split > 0 {
            out.push(format!(
                "Bottom tolerance {label}: up to {split} structure(s) per layer were cut apart \
                 where they are narrower than {limit:.2} mm (layers {split_layers})."
            ));
        }
        out
    }

    fn record_stats(&self, layer: u32, runs: &[RleRun]) {
        let stats =
            recompute_layer_stats_from_rle(runs, self.width, self.height, self.pixel_area_mm2, true);
        self.stats.lock().unwrap().insert(layer, stats);
    }

    /// `(x0, y0, width, height)` of the pixels the filters can change: the
    /// nonzero bounds, widened by the largest growing element on the layer.
    fn region_for(&self, layer: u32, (x0, x1, y0, y1): (usize, usize, usize, usize)) -> (usize, usize, usize, usize) {
        let i = layer as usize;
        let (mut gx, mut gy) = (0usize, 0usize);
        let mut grows = false;
        let base = self.base.get(i).and_then(|k| k.as_ref());
        for kernel in base.into_iter().chain(self.zones.iter().filter_map(|z| z.kernels.get(i).and_then(|k| k.as_ref()))) {
            if kernel.grow {
                grows = true;
                gx = gx.max(kernel.radius_x);
                gy = gy.max(kernel.radius_y);
            }
        }
        if grows {
            let gx0 = x0.saturating_sub(gx);
            let gy0 = y0.saturating_sub(gy);
            let gx1 = (x1 + gx).min(self.width - 1);
            let gy1 = (y1 + gy).min(self.height - 1);
            (gx0, gy0, gx1 - gx0 + 1, gy1 - gy0 + 1)
        } else {
            (x0, y0, x1 - x0 + 1, y1 - y0 + 1)
        }
    }

    /// The job value over the region, then each zone with its own value over
    /// its rectangle (taken from the unfiltered source).
    ///
    /// A zone must hold its calibration cube alone: one connected structure that
    /// does not reach the zone's edge. Anything else in the 2 mm margin (another
    /// part, supports, a raft) would be corrected with the zone's test value, so
    /// the job is refused with `foot-calibration-zone-occupied`.
    fn filter_layer(
        &self,
        layer: u32,
        src: &[u8],
        region: (usize, usize, usize, usize),
    ) -> Result<Vec<u8>, SlicerV3Error> {
        let (rx0, ry0, rw, rh) = region;
        let i = layer as usize;
        let mut dst = match self.base.get(i).and_then(|k| k.as_ref()) {
            Some(kernel) => self.filter_with(layer, kernel, src, rw, rh),
            None => src.to_vec(),
        };
        for zone in &self.zones {
            let x0 = zone.x0.max(rx0);
            let y0 = zone.y0.max(ry0);
            let x1 = zone.x1.min(rx0 + rw - 1);
            let y1 = zone.y1.min(ry0 + rh - 1);
            if x0 > x1 || y0 > y1 {
                continue;
            }
            let (sw, sh) = (x1 - x0 + 1, y1 - y0 + 1);
            let mut sub = vec![0u8; sw * sh];
            for row in 0..sh {
                let at = (y0 - ry0 + row) * rw + (x0 - rx0);
                sub[row * sw..(row + 1) * sw].copy_from_slice(&src[at..at + sw]);
            }
            // Edges clipped by the region lie where the layer is empty anyway.
            let edges = (x0 == zone.x0, x1 == zone.x1, y0 == zone.y0, y1 == zone.y1);
            if !zone_holds_one_structure(&sub, sw, sh, edges) {
                return Err(SlicerV3Error::InvalidCompensation(format!(
                    "foot-calibration-zone-occupied: calibration zone {} on layer {}: something other than its \
                     calibration cube lies within 2 mm of the cube (another part, supports or a raft). \
                     Move other parts away and print the calibration cubes without supports or raft.",
                    zone.number,
                    layer + 1
                )));
            }
            let out = match zone.kernels.get(i).and_then(|k| k.as_ref()) {
                Some(kernel) => self.filter_with(layer, kernel, &sub, sw, sh),
                None => sub,
            };
            for row in 0..sh {
                let at = (y0 - ry0 + row) * rw + (x0 - rx0);
                dst[at..at + sw].copy_from_slice(&out[row * sw..(row + 1) * sw]);
            }
        }
        Ok(dst)
    }

    fn filter_with(&self, layer: u32, kernel: &Kernel, src: &[u8], rw: usize, rh: usize) -> Vec<u8> {
        let mut dst = if kernel.grow {
            morph_region::<true>(src, rw, rh, &kernel.half_widths)
        } else {
            morph_region::<false>(src, rw, rh, &kernel.half_widths)
        };
        if !kernel.grow {
            let (kept, split) = keep_vanished_structures(src, &mut dst, rw, rh);
            if kept > 0 || split > 0 {
                let mut findings = self.findings.lock().unwrap();
                let entry = findings.entry(layer).or_insert((0, 0));
                entry.0 += kept;
                entry.1 += split;
            }
        }
        dst
    }
}

/// Whether a zone's pixels are empty or one 8-connected structure that keeps
/// off the zone's real edges `(left, right, top, bottom)`.
fn zone_holds_one_structure(sub: &[u8], sw: usize, sh: usize, (left, right, top, bottom): (bool, bool, bool, bool)) -> bool {
    let touches = (top && sub[..sw].iter().any(|&v| v != 0))
        || (bottom && sub[(sh - 1) * sw..].iter().any(|&v| v != 0))
        || (0..sh).any(|y| (left && sub[y * sw] != 0) || (right && sub[y * sw + sw - 1] != 0));
    if touches {
        return false;
    }
    let spans = row_spans(sub, sw, sh);
    let roots = span_components(&spans);
    roots.iter().all(|&r| r == roots.first().copied().unwrap_or(r))
}

/// Pixel rectangle of a zone, with the projection of
/// `geometry::project_triangles_inplace` (mirroring included), or `None` when
/// it misses the image.
fn zone_pixels(
    job: &SliceJobV3,
    zone: &crate::types::BottomToleranceZoneV3,
    width: usize,
    height: usize,
) -> Option<(usize, usize, usize, usize)> {
    let max_px_x = width.saturating_sub(1) as f32;
    let max_px_y = height.saturating_sub(1) as f32;
    let min_x_mm = -job.build_width_mm * 0.5;
    let min_y_mm = -job.build_depth_mm * 0.5;
    let px_x = |mm: f32| {
        let t = (mm - min_x_mm) / job.build_width_mm;
        if job.mirror_x { (1.0 - t) * max_px_x } else { t * max_px_x }
    };
    let px_y = |mm: f32| {
        let t = (mm - min_y_mm) / job.build_depth_mm;
        if job.mirror_y { t * max_px_y } else { (1.0 - t) * max_px_y }
    };
    let (ax, bx) = (px_x(zone.x_min_mm), px_x(zone.x_max_mm));
    let (ay, by) = (px_y(zone.y_min_mm), px_y(zone.y_max_mm));
    let (lo_x, hi_x) = (ax.min(bx).floor(), ax.max(bx).ceil());
    let (lo_y, hi_y) = (ay.min(by).floor(), ay.max(by).ceil());
    if hi_x < 0.0 || hi_y < 0.0 || lo_x > max_px_x || lo_y > max_px_y {
        return None;
    }
    Some((
        lo_x.max(0.0) as usize,
        hi_x.min(max_px_x) as usize,
        lo_y.max(0.0) as usize,
        hi_y.min(max_px_y) as usize,
    ))
}

/// Half-width of the element per row offset `0..=radius_y`, for an ellipse
/// with semi-axes `radius + 0.5` so the axis end points are included.
fn ellipse_half_widths(radius_x: usize, radius_y: usize) -> Vec<usize> {
    let ax = radius_x as f64 + 0.5;
    let ay = radius_y as f64 + 0.5;
    (0..=radius_y)
        .map(|dy| {
            let t = dy as f64 / ay;
            let w = ax * (1.0 - t * t).max(0.0).sqrt();
            (w.floor() as usize).min(radius_x)
        })
        .collect()
}

/// Min (`GROW = false`) or max (`GROW = true`) filter over the element.
/// Pixels outside the region count as void.
fn morph_region<const GROW: bool>(src: &[u8], rw: usize, rh: usize, half_widths: &[usize]) -> Vec<u8> {
    let ry = half_widths.len() - 1;
    let identity = if GROW { 0u8 } else { 255u8 };
    let mut dst = vec![0u8; rw * rh];
    dst.par_chunks_mut(rw).enumerate().for_each(|(y, out)| {
        let mut acc = vec![identity; rw];
        let mut row = vec![0u8; rw];
        let mut scratch = WindowScratch::default();
        for dy in -(ry as isize)..=(ry as isize) {
            let sy = y as isize + dy;
            if sy < 0 || sy >= rh as isize {
                if GROW {
                    continue;
                }
                acc.fill(0);
                break;
            }
            let src_row = &src[sy as usize * rw..(sy as usize + 1) * rw];
            window_filter::<GROW>(src_row, half_widths[dy.unsigned_abs()], &mut row, &mut scratch);
            for (a, &v) in acc.iter_mut().zip(row.iter()) {
                *a = if GROW { (*a).max(v) } else { (*a).min(v) };
            }
        }
        out.copy_from_slice(&acc);
    });
    dst
}

#[derive(Default)]
struct WindowScratch {
    padded: Vec<u8>,
    prefix: Vec<u8>,
    suffix: Vec<u8>,
}

/// Sliding min/max over `[x - w, x + w]` with void outside the row
/// (van Herk / Gil-Werman, constant work per pixel).
fn window_filter<const GROW: bool>(src: &[u8], w: usize, out: &mut [u8], s: &mut WindowScratch) {
    if w == 0 {
        out.copy_from_slice(src);
        return;
    }
    let n = src.len();
    let k = 2 * w + 1;
    let len = n + 2 * w;
    s.padded.clear();
    s.padded.resize(len, 0);
    s.padded[w..w + n].copy_from_slice(src);
    s.prefix.resize(len, 0);
    s.suffix.resize(len, 0);
    let op = |a: u8, b: u8| if GROW { a.max(b) } else { a.min(b) };
    for i in 0..len {
        s.prefix[i] = if i % k == 0 { s.padded[i] } else { op(s.prefix[i - 1], s.padded[i]) };
    }
    for i in (0..len).rev() {
        s.suffix[i] = if i + 1 == len || (i + 1) % k == 0 {
            s.padded[i]
        } else {
            op(s.suffix[i + 1], s.padded[i])
        };
    }
    for (x, o) in out.iter_mut().enumerate() {
        *o = op(s.suffix[x], s.prefix[x + 2 * w]);
    }
}

/// Nonzero row spans of a region, `(row, x_start, x_end_exclusive)`.
fn row_spans(buf: &[u8], rw: usize, rh: usize) -> Vec<(usize, usize, usize)> {
    let mut spans = Vec::new();
    for y in 0..rh {
        let row = &buf[y * rw..(y + 1) * rw];
        let mut x = 0;
        while x < rw {
            if row[x] == 0 {
                x += 1;
                continue;
            }
            let start = x;
            while x < rw && row[x] != 0 {
                x += 1;
            }
            spans.push((y, start, x));
        }
    }
    spans
}

fn find(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// 8-connected components over row spans; returns the root of every span.
fn span_components(spans: &[(usize, usize, usize)]) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..spans.len()).collect();
    let mut prev_start = 0;
    let mut cur_start = 0;
    while cur_start < spans.len() {
        let row = spans[cur_start].0;
        let mut cur_end = cur_start;
        while cur_end < spans.len() && spans[cur_end].0 == row {
            cur_end += 1;
        }
        if prev_start < cur_start && spans[prev_start].0 + 1 == row {
            let mut p = prev_start;
            for c in cur_start..cur_end {
                let (_, cx0, cx1) = spans[c];
                while p < cur_start && spans[p].2 + 1 <= cx0 {
                    p += 1;
                }
                let mut q = p;
                while q < cur_start && spans[q].1 <= cx1 {
                    let a = find(&mut parent, q);
                    let b = find(&mut parent, c);
                    if a != b {
                        parent[a.max(b)] = a.min(b);
                    }
                    q += 1;
                }
            }
        }
        prev_start = cur_start;
        cur_start = cur_end;
    }
    (0..spans.len()).map(|i| find(&mut parent, i)).collect()
}

/// Restores structures the erosion removed completely and counts structures
/// it cut into several pieces. Returns `(kept, split)`.
fn keep_vanished_structures(src: &[u8], dst: &mut [u8], rw: usize, rh: usize) -> (u32, u32) {
    let spans = row_spans(src, rw, rh);
    if spans.is_empty() {
        return (0, 0);
    }
    let roots = span_components(&spans);
    let mut survived: BTreeMap<usize, bool> = BTreeMap::new();
    for (i, &(y, x0, x1)) in spans.iter().enumerate() {
        let alive = dst[y * rw + x0..y * rw + x1].iter().any(|&v| v != 0);
        let entry = survived.entry(roots[i]).or_insert(false);
        *entry |= alive;
    }
    let mut kept = 0u32;
    for (i, &(y, x0, x1)) in spans.iter().enumerate() {
        if !survived[&roots[i]] {
            dst[y * rw + x0..y * rw + x1].copy_from_slice(&src[y * rw + x0..y * rw + x1]);
        }
    }
    for alive in survived.values() {
        if !alive {
            kept += 1;
        }
    }

    // Each eroded piece belongs to the source structure it lies in.
    let pieces = row_spans(dst, rw, rh);
    let piece_roots = span_components(&pieces);
    let mut first_span_of_row = vec![usize::MAX; rh];
    for (i, &(y, _, _)) in spans.iter().enumerate().rev() {
        first_span_of_row[y] = i;
    }
    let mut piece_owner: BTreeMap<usize, usize> = BTreeMap::new();
    for (i, &(y, x0, _)) in pieces.iter().enumerate() {
        if piece_owner.contains_key(&piece_roots[i]) {
            continue;
        }
        let mut s = first_span_of_row[y];
        while s < spans.len() && spans[s].0 == y && spans[s].2 <= x0 {
            s += 1;
        }
        if s < spans.len() && spans[s].0 == y {
            piece_owner.insert(piece_roots[i], roots[s]);
        }
    }
    let mut pieces_per_structure: BTreeMap<usize, u32> = BTreeMap::new();
    for owner in piece_owner.values() {
        *pieces_per_structure.entry(*owner).or_insert(0) += 1;
    }
    let split = pieces_per_structure.values().filter(|&&n| n > 1).count() as u32;
    (kept, split)
}

/// `(x0, x1, y0, y1)` inclusive bounds of nonzero pixels in a run stream.
fn runs_nonzero_bounds(runs: &[RleRun], width: usize) -> Option<(usize, usize, usize, usize)> {
    let mut pos = 0usize;
    let mut b: Option<(usize, usize, usize, usize)> = None;
    for run in runs {
        let len = run.length as usize;
        if run.value != 0 && len > 0 {
            let (r0, c0) = (pos / width, pos % width);
            let end = pos + len - 1;
            let (r1, c1) = (end / width, end % width);
            let (lo, hi) = if r1 > r0 { (0, width - 1) } else { (c0, c1) };
            b = Some(match b {
                None => (lo, hi, r0, r1),
                Some((x0, x1, y0, y1)) => (x0.min(lo), x1.max(hi), y0.min(r0), y1.max(r1)),
            });
        }
        pos += len;
    }
    b
}

fn mask_nonzero_bounds(mask: &[u8], width: usize) -> Option<(usize, usize, usize, usize)> {
    let mut b: Option<(usize, usize, usize, usize)> = None;
    for (y, row) in mask.chunks_exact(width).enumerate() {
        let Some(first) = row.iter().position(|&v| v != 0) else {
            continue;
        };
        let last = row.iter().rposition(|&v| v != 0).unwrap_or(first);
        b = Some(match b {
            None => (first, last, y, y),
            Some((x0, x1, y0, _)) => (x0.min(first), x1.max(last), y0, y),
        });
    }
    b
}

fn decode_region(runs: &[RleRun], width: usize, (x0, y0, rw, rh): (usize, usize, usize, usize)) -> Vec<u8> {
    let mut out = vec![0u8; rw * rh];
    let mut pos = 0usize;
    for run in runs {
        let len = run.length as usize;
        if run.value != 0 {
            let mut p = pos;
            let end = pos + len;
            while p < end {
                let row = p / width;
                let row_end = end.min((row + 1) * width);
                if row >= y0 && row < y0 + rh {
                    let a = (p % width).max(x0);
                    let b = ((row_end - 1) % width + 1).min(x0 + rw);
                    if b > a {
                        let base = (row - y0) * rw;
                        out[base + a - x0..base + b - x0].fill(run.value);
                    }
                }
                p = row_end;
            }
        }
        pos += len;
    }
    out
}

fn encode_with_region(
    region_buf: &[u8],
    (x0, y0, rw, rh): (usize, usize, usize, usize),
    width: usize,
    height: usize,
) -> Vec<RleRun> {
    let mut acc = RleAccum::new();
    emit_zero_rows(&mut acc, y0, width);
    for row in region_buf.chunks_exact(rw) {
        acc.push_run(x0 as u32, 0);
        emit_row(&mut acc, row);
        acc.push_run((width - x0 - rw) as u32, 0);
    }
    emit_zero_rows(&mut acc, height - y0 - rh, width);
    acc.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rle::expand_rle_to_mask;

    fn job(width: u32, height: u32, build_w: f32, build_d: f32, tolerance: f32) -> SliceJobV3 {
        SliceJobV3 {
            source_width_px: width,
            source_height_px: height,
            width_px: width,
            height_px: height,
            build_width_mm: build_w,
            build_depth_mm: build_d,
            layer_height_mm: 0.05,
            total_layers: 10,
            bottom_tolerance_mm: tolerance,
            bottom_tolerance_layers: 2,
            ..Default::default()
        }
    }

    fn runs_of(mask: &[u8]) -> Vec<RleRun> {
        let mut acc = RleAccum::new();
        emit_row(&mut acc, mask);
        acc.finish()
    }

    fn rect(mask: &mut [u8], width: usize, x0: usize, x1: usize, y0: usize, y1: usize, v: u8) {
        for y in y0..y1 {
            mask[y * width + x0..y * width + x1].fill(v);
        }
    }

    #[test]
    fn zero_tolerance_builds_nothing() {
        assert!(BottomTolerance::from_job(&job(100, 100, 10.0, 10.0, 0.0)).is_none());
    }

    #[test]
    fn radii_follow_the_pitch_of_each_axis() {
        // 0.1 mm/px across, 0.2 mm/px down (pitch from width - 1).
        let bt = BottomTolerance::from_job(&job(101, 51, 10.0, 10.0, -0.4)).unwrap();
        assert_eq!(bt.radii_px(), (4, 2));
    }

    #[test]
    fn shrink_moves_every_edge_inward_and_keeps_grey() {
        let (w, h) = (101usize, 101usize);
        let bt = BottomTolerance::from_job(&job(w as u32, h as u32, 10.0, 10.0, -0.3)).unwrap();
        let mut mask = vec![0u8; w * h];
        rect(&mut mask, w, 20, 80, 20, 80, 255);
        // A grey edge column on the left.
        for y in 20..80 {
            mask[y * w + 19] = 128;
        }
        let out = expand_rle_to_mask(&bt.adjust_runs(0, runs_of(&mask)).unwrap(), w * h);
        let row = &out[50 * w..51 * w];
        assert_eq!(row[22], 128, "grey edge shifted by three pixels");
        assert_eq!(row[21], 0);
        assert_eq!(row[23], 255);
        assert_eq!(row[76], 255);
        assert_eq!(row[77], 0);
        let col: Vec<u8> = (0..h).map(|y| out[y * w + 50]).collect();
        assert_eq!(col[23], 255);
        assert_eq!(col[22], 0);
        assert_eq!(col[76], 255);
        assert_eq!(col[77], 0);
    }

    #[test]
    fn holes_grow_when_the_outline_shrinks() {
        let (w, h) = (101usize, 101usize);
        let bt = BottomTolerance::from_job(&job(w as u32, h as u32, 10.0, 10.0, -0.2)).unwrap();
        let mut mask = vec![0u8; w * h];
        rect(&mut mask, w, 10, 90, 10, 90, 255);
        rect(&mut mask, w, 40, 60, 40, 60, 0);
        let out = expand_rle_to_mask(&bt.adjust_runs(1, runs_of(&mask)).unwrap(), w * h);
        let row = &out[50 * w..51 * w];
        assert_eq!(row[37], 255);
        assert_eq!(row[38], 0, "hole edge moved outward by two pixels");
        assert_eq!(row[61], 0);
        assert_eq!(row[62], 255);
    }

    #[test]
    fn layers_above_the_tolerance_pass_through() {
        let (w, h) = (41usize, 41usize);
        let bt = BottomTolerance::from_job(&job(w as u32, h as u32, 4.0, 4.0, -0.3)).unwrap();
        let mut mask = vec![0u8; w * h];
        rect(&mut mask, w, 5, 35, 5, 35, 255);
        let runs = runs_of(&mask);
        assert_eq!(bt.adjust_runs(2, runs.clone()).unwrap(), runs);
    }

    #[test]
    fn grow_moves_edges_outward() {
        let (w, h) = (101usize, 101usize);
        let bt = BottomTolerance::from_job(&job(w as u32, h as u32, 10.0, 10.0, 0.2)).unwrap();
        let mut mask = vec![0u8; w * h];
        rect(&mut mask, w, 40, 60, 40, 60, 255);
        let mut dense = mask.clone();
        bt.adjust_mask(0, &mut dense).unwrap();
        let row = &dense[50 * w..51 * w];
        assert_eq!(row[38], 255);
        assert_eq!(row[37], 0);
        assert_eq!(row[61], 255);
        assert_eq!(row[62], 0);
    }

    #[test]
    fn a_structure_that_would_vanish_is_kept_and_reported() {
        let (w, h) = (101usize, 101usize);
        let bt = BottomTolerance::from_job(&job(w as u32, h as u32, 10.0, 10.0, -0.3)).unwrap();
        let mut mask = vec![0u8; w * h];
        rect(&mut mask, w, 10, 50, 10, 50, 255);
        // A 0.4 mm pillar: narrower than 2 × 0.3 mm.
        rect(&mut mask, w, 70, 74, 70, 74, 255);
        let out = expand_rle_to_mask(&bt.adjust_runs(0, runs_of(&mask)).unwrap(), w * h);
        assert_eq!(out[72 * w + 72], 255);
        assert_eq!(out[70 * w + 70], 255, "kept at full size");
        assert_eq!(out[12 * w + 12], 0, "large part still shrinks");
        let warnings = bt.warnings();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("up to 1 structure"), "{warnings:?}");
    }

    #[test]
    fn a_thin_bridge_cut_apart_is_reported() {
        let (w, h) = (101usize, 101usize);
        let bt = BottomTolerance::from_job(&job(w as u32, h as u32, 10.0, 10.0, -0.3)).unwrap();
        let mut mask = vec![0u8; w * h];
        rect(&mut mask, w, 10, 40, 10, 40, 255);
        rect(&mut mask, w, 60, 90, 10, 40, 255);
        rect(&mut mask, w, 40, 60, 24, 27, 255);
        bt.adjust_runs(0, runs_of(&mask)).unwrap();
        let warnings = bt.warnings();
        assert!(warnings.iter().any(|w| w.contains("cut apart")), "{warnings:?}");
    }

    #[test]
    fn dense_and_run_paths_agree() {
        let (w, h) = (64usize, 48usize);
        let bt = BottomTolerance::from_job(&job(w as u32, h as u32, 6.3, 4.7, -0.25)).unwrap();
        let mut mask = vec![0u8; w * h];
        rect(&mut mask, w, 5, 50, 4, 40, 255);
        rect(&mut mask, w, 20, 30, 10, 20, 0);
        for y in 4..40 {
            mask[y * w + 50] = 90;
        }
        let from_runs = expand_rle_to_mask(&bt.adjust_runs(0, runs_of(&mask)).unwrap(), w * h);
        let mut dense = mask.clone();
        bt.adjust_mask(0, &mut dense).unwrap();
        assert_eq!(from_runs, dense);
    }

    /// Saturn 4 Ultra 16K: 15120 × 6230 px on 211.68 × 118.37 mm, 4 + 3 layers.
    fn saturn_job(tolerance: f32, taper: BottomToleranceTaperV3) -> SliceJobV3 {
        let mut j = job(15120, 6230, 211.68, 118.37, tolerance);
        j.bottom_tolerance_layers = 7;
        j.bottom_tolerance_taper = taper;
        j
    }

    #[test]
    fn taper_factor_follows_prusaslicer() {
        use BottomToleranceTaperV3::*;
        let lin: Vec<f32> = (0..8).map(|i| bottom_tolerance_taper_factor(Linear, 7, i)).collect();
        let want = [1.0, 5.0 / 6.0, 4.0 / 6.0, 0.5, 2.0 / 6.0, 1.0 / 6.0, 0.0, 0.0];
        for (got, want) in lin.iter().zip(want) {
            assert!((got - want).abs() < 1e-6, "{lin:?}");
        }
        assert_eq!(bottom_tolerance_taper_factor(Linear, 1, 0), 1.0);
        assert_eq!(bottom_tolerance_taper_factor(Flat, 7, 6), 1.0);
        assert_eq!(bottom_tolerance_taper_factor(Flat, 7, 7), 0.0);
    }

    #[test]
    fn flat_radius_is_the_same_on_every_layer() {
        let bt = BottomTolerance::from_job(&saturn_job(-0.15, BottomToleranceTaperV3::Flat)).unwrap();
        for layer in 0..7 {
            assert_eq!(bt.layer_radii_px(layer), (11, 8), "layer {layer}");
        }
        assert_eq!(bt.layer_radii_px(7), (0, 0));
    }

    #[test]
    fn linear_radius_per_layer_on_a_16k_panel() {
        // 71.42 px/mm across, 52.62 px/mm down; 0.15 mm × (6 - i) / 6, rounded.
        let bt = BottomTolerance::from_job(&saturn_job(-0.15, BottomToleranceTaperV3::Linear)).unwrap();
        let radii: Vec<(usize, usize)> = (0..8).map(|l| bt.layer_radii_px(l)).collect();
        assert_eq!(
            radii,
            vec![(11, 8), (9, 7), (7, 5), (5, 4), (4, 3), (2, 1), (0, 0), (0, 0)]
        );
    }

    #[test]
    fn linear_last_layer_passes_through() {
        let (w, h) = (101usize, 101usize);
        let mut j = job(w as u32, h as u32, 10.0, 10.0, -0.3);
        j.bottom_tolerance_layers = 4;
        j.bottom_tolerance_taper = BottomToleranceTaperV3::Linear;
        let bt = BottomTolerance::from_job(&j).unwrap();
        assert_eq!(bt.layer_radii_px(0), (3, 3));
        assert_eq!(bt.layer_radii_px(1), (2, 2));
        assert_eq!(bt.layer_radii_px(2), (1, 1));
        assert_eq!(bt.layer_radii_px(3), (0, 0));
        let mut mask = vec![0u8; w * h];
        rect(&mut mask, w, 20, 80, 20, 80, 255);
        let runs = runs_of(&mask);
        assert_eq!(bt.adjust_runs(3, runs.clone()).unwrap(), runs);
        let out = expand_rle_to_mask(&bt.adjust_runs(1, runs).unwrap(), w * h);
        assert_eq!(out[50 * w + 21], 0);
        assert_eq!(out[50 * w + 22], 255, "layer 1 moves the edge by two pixels");
    }

    #[test]
    fn zones_carry_their_own_value_and_leave_neighbours_alone() {
        // 0.1 mm per pixel, plate centre at pixel 50.
        let (w, h) = (101usize, 101usize);
        let mut j = job(w as u32, h as u32, 10.0, 10.0, 0.0);
        j.bottom_tolerance_layers = 2;
        // Left zone x -5..0 mm (px 0..50) at -0.3; right zone x 0..5 at -0.1.
        j.bottom_tolerance_zones = vec![
            crate::types::BottomToleranceZoneV3 { x_min_mm: -5.0, y_min_mm: -5.0, x_max_mm: -0.2, y_max_mm: 5.0, tolerance_mm: -0.3 },
            crate::types::BottomToleranceZoneV3 { x_min_mm: 0.2, y_min_mm: -5.0, x_max_mm: 5.0, y_max_mm: 5.0, tolerance_mm: -0.1 },
        ];
        let bt = BottomTolerance::from_job(&j).unwrap();
        assert_eq!(bt.zone_radii_px(0, 0), (3, 3));
        assert_eq!(bt.zone_radii_px(1, 0), (1, 1));
        let mut mask = vec![0u8; w * h];
        rect(&mut mask, w, 10, 40, 30, 70, 255);
        rect(&mut mask, w, 60, 90, 30, 70, 255);
        let out = expand_rle_to_mask(&bt.adjust_runs(0, runs_of(&mask)).unwrap(), w * h);
        let row = &out[50 * w..51 * w];
        assert_eq!((row[12], row[13]), (0, 255), "left part shrinks by 3 px");
        assert_eq!((row[36], row[37]), (255, 0));
        assert_eq!((row[60], row[61]), (0, 255), "right part shrinks by 1 px");
        assert_eq!((row[88], row[89]), (255, 0));
        // Above the tolerance layers both stay as sliced.
        let runs = runs_of(&mask);
        assert_eq!(bt.adjust_runs(2, runs.clone()).unwrap(), runs);
    }

    #[test]
    fn a_zero_zone_keeps_its_part_while_the_job_value_shrinks_the_rest() {
        let (w, h) = (101usize, 101usize);
        let mut j = job(w as u32, h as u32, 10.0, 10.0, -0.2);
        j.bottom_tolerance_zones = vec![crate::types::BottomToleranceZoneV3 {
            x_min_mm: 0.2, y_min_mm: -5.0, x_max_mm: 5.0, y_max_mm: 5.0, tolerance_mm: 0.0,
        }];
        let bt = BottomTolerance::from_job(&j).unwrap();
        let mut mask = vec![0u8; w * h];
        rect(&mut mask, w, 10, 40, 30, 70, 255);
        rect(&mut mask, w, 60, 90, 30, 70, 255);
        let out = expand_rle_to_mask(&bt.adjust_runs(0, runs_of(&mask)).unwrap(), w * h);
        let row = &out[50 * w..51 * w];
        assert_eq!((row[11], row[12]), (0, 255));
        assert_eq!((row[59], row[60]), (0, 255), "zone at 0 stays as sliced");
        assert_eq!((row[89], row[90]), (255, 0));
    }

    #[test]
    fn zone_pixels_follow_the_mirror() {
        let mut j = job(101, 101, 10.0, 10.0, 0.0);
        let zone = crate::types::BottomToleranceZoneV3 { x_min_mm: 1.0, y_min_mm: 1.0, x_max_mm: 2.0, y_max_mm: 2.0, tolerance_mm: -0.1 };
        assert_eq!(zone_pixels(&j, &zone, 101, 101), Some((60, 70, 30, 40)));
        j.mirror_x = true;
        assert_eq!(zone_pixels(&j, &zone, 101, 101), Some((30, 40, 30, 40)));
        j.mirror_y = true;
        assert_eq!(zone_pixels(&j, &zone, 101, 101), Some((30, 40, 60, 70)));
    }

    #[test]
    fn validation_rejects_bad_zones() {
        let mut j = job(10, 10, 1.0, 1.0, 0.0);
        j.bottom_tolerance_zones = vec![crate::types::BottomToleranceZoneV3 {
            x_min_mm: 0.0, y_min_mm: 0.0, x_max_mm: 1.0, y_max_mm: 1.0, tolerance_mm: -1.5,
        }];
        assert!(validate_compensation(&j).is_err());
        j.bottom_tolerance_zones[0].tolerance_mm = -0.1;
        assert!(validate_compensation(&j).is_ok());
        j.bottom_tolerance_zones[0].x_max_mm = -1.0;
        assert!(validate_compensation(&j).is_err());
    }

    #[test]
    fn scaled_job_scales_about_the_plate_centre_and_floor() {
        let mut j = job(100, 100, 100.0, 100.0, 0.0);
        j.total_layers = 400;
        j.scale_compensation_pct.x = 1.0;
        j.scale_compensation_pct.z = -1.0;
        j.triangles_xyz = vec![10.0, -20.0, 0.0, 30.0, 0.0, 10.0, 0.0, 0.0, 20.0];
        let scaled = scaled_job(&j).unwrap().unwrap();
        assert!(scaled.scale_compensation_pct.is_zero());
        let t = &scaled.triangles_xyz;
        assert!((t[0] - 10.1).abs() < 1e-5 && t[1] == -20.0 && t[2] == 0.0);
        assert!((t[3] - 30.3).abs() < 1e-5 && (t[5] - 9.9).abs() < 1e-5);
    }

    #[test]
    fn scaled_job_refuses_to_leave_the_plate() {
        let mut j = job(100, 100, 100.0, 100.0, 0.0);
        j.total_layers = 400;
        j.scale_compensation_pct.x = 2.0;
        j.triangles_xyz = vec![49.5, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        let err = scaled_job(&j).unwrap_err().to_string();
        assert!(err.contains("build plate edge"), "{err}");
    }

    #[test]
    fn scaled_job_refuses_a_layer_count_that_cuts_the_top() {
        let mut j = job(100, 100, 100.0, 100.0, 0.0);
        j.total_layers = 200; // 10 mm at 0.05 mm
        j.scale_compensation_pct.z = 1.0;
        j.triangles_xyz = vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 10.0];
        let err = scaled_job(&j).unwrap_err().to_string();
        assert!(err.contains("needs 202 layers"), "{err}");
    }

    #[test]
    fn validation_rejects_out_of_range_values() {
        let mut j = job(10, 10, 1.0, 1.0, 0.0);
        j.scale_compensation_pct.y = 7.0;
        assert!(validate_compensation(&j).is_err());
        j.scale_compensation_pct.y = f32::NAN;
        assert!(validate_compensation(&j).is_err());
        j.scale_compensation_pct.y = 0.25;
        j.bottom_tolerance_mm = -1.5;
        assert!(validate_compensation(&j).is_err());
        j.bottom_tolerance_mm = -0.15;
        assert!(validate_compensation(&j).is_ok());
    }

    /// R8-5 (finding 6): 0.22 mm × 5/6 × 30 px/mm is 5.5 px and rounds to 6;
    /// f32 gave 5.4999995 → 5. Flat stays on the f32 path.
    #[test]
    fn linear_rounds_a_half_pixel_up_as_written() {
        let mut j = job(301, 301, 10.0, 10.0, -0.22);
        j.bottom_tolerance_layers = 7;
        j.bottom_tolerance_taper = BottomToleranceTaperV3::Linear;
        let bt = BottomTolerance::from_job(&j).unwrap();
        let radii: Vec<(usize, usize)> = (0..7).map(|l| bt.layer_radii_px(l)).collect();
        // 6.6, 5.5, 4.4, 3.3, 2.2, 1.1, 0 px
        assert_eq!(radii, vec![(7, 7), (6, 6), (4, 4), (3, 3), (2, 2), (1, 1), (0, 0)]);
        j.bottom_tolerance_taper = BottomToleranceTaperV3::Flat;
        let flat = BottomTolerance::from_job(&j).unwrap();
        assert_eq!(flat.layer_radii_px(1), (7, 7));
    }

    /// R8-5 (finding 7): a bottom layer count far above the print allocates
    /// only the print's layers, and the taper keeps its slope.
    #[test]
    fn a_huge_bottom_layer_count_costs_only_the_print_layers() {
        for taper in [BottomToleranceTaperV3::Flat, BottomToleranceTaperV3::Linear] {
            let mut j = job(101, 101, 10.0, 10.0, -0.3);
            j.bottom_tolerance_layers = u32::MAX;
            j.bottom_tolerance_taper = taper;
            j.bottom_tolerance_zones = vec![crate::types::BottomToleranceZoneV3 {
                x_min_mm: 0.2, y_min_mm: -5.0, x_max_mm: 5.0, y_max_mm: 5.0, tolerance_mm: -0.1,
            }];
            let started = std::time::Instant::now();
            let bt = BottomTolerance::from_job(&j).unwrap();
            assert!(started.elapsed().as_secs_f32() < 1.0, "{taper:?}");
            assert_eq!(bt.base.len(), 10);
            assert_eq!(bt.zones[0].kernels.len(), 10);
            assert_eq!(bt.layer_radii_px(0), (3, 3), "{taper:?}");
            assert!(bt.applies(10_000));
        }
        // Normal counts keep one entry per bottom layer.
        let mut j = job(101, 101, 10.0, 10.0, -0.3);
        j.bottom_tolerance_layers = 4;
        assert_eq!(BottomTolerance::from_job(&j).unwrap().base.len(), 4);
    }

    fn zone_job(zones: Vec<crate::types::BottomToleranceZoneV3>) -> SliceJobV3 {
        let mut j = job(101, 101, 10.0, 10.0, 0.0);
        j.bottom_tolerance_layers = 2;
        j.bottom_tolerance_zones = zones;
        j
    }

    /// Zone x -3..3 mm, y -3..3 mm (px 20..80); the cube is px 35..65.
    fn calibration_zone() -> crate::types::BottomToleranceZoneV3 {
        crate::types::BottomToleranceZoneV3 { x_min_mm: -3.0, y_min_mm: -3.0, x_max_mm: 3.0, y_max_mm: 3.0, tolerance_mm: -0.1 }
    }

    /// R8-5 (finding 5): another part in a zone's margin is refused, not
    /// corrected with the zone's test value.
    #[test]
    fn a_zone_refuses_anything_beside_its_cube() {
        let (w, h) = (101usize, 101usize);
        let bt = BottomTolerance::from_job(&zone_job(vec![calibration_zone()])).unwrap();
        let mut alone = vec![0u8; w * h];
        rect(&mut alone, w, 35, 65, 35, 65, 255);
        assert!(bt.adjust_runs(0, runs_of(&alone)).is_ok(), "the cube alone is fine");

        // A part reaching into the margin from outside the zone.
        let mut crossing = alone.clone();
        rect(&mut crossing, w, 75, 95, 40, 60, 255);
        let err = bt.adjust_runs(0, runs_of(&crossing)).unwrap_err().to_string();
        assert!(err.contains("foot-calibration-zone-occupied") && err.contains("zone 1"), "{err}");

        // A support tip inside the margin, not touching the cube.
        let mut tip = alone.clone();
        rect(&mut tip, w, 24, 27, 24, 27, 255);
        let err = bt.adjust_mask(1, &mut tip.clone()).unwrap_err().to_string();
        assert!(err.contains("foot-calibration-zone-occupied") && err.contains("layer 2"), "{err}");

        // A part outside the zone stays allowed.
        let mut outside = alone.clone();
        rect(&mut outside, w, 85, 95, 40, 60, 255);
        assert!(bt.adjust_runs(0, runs_of(&outside)).is_ok());
        // Above the tolerance layers nothing is checked.
        assert!(bt.adjust_runs(2, runs_of(&crossing)).is_ok());
    }
}
