// SPDX-License-Identifier: AGPL-3.0-only
// Own code (R8-2, 2026-12-25), not from Encrust: the hive step of the app's hollowing, run on the
// result of `hollow_voxel` in the print frame, with an optional hole punch and its clean-up.

use serde::{Deserialize, Serialize};

use dragonfruit_mesh_repair::{
    punch_cylinders, HolePunchOptions, HolePunchReport, HolePunchSpec, HollowMode, HollowOptions, HollowOutcome, IndexedMesh, Vec3,
};

use crate::pockets::finish_open_body;
use crate::{measure_ceilings, Clearance, HiveOptions, HiveSettings};

pub const DEFAULT_CELL_MM: f32 = 12.0;
pub const DEFAULT_WALL_MM: f32 = 0.8;
/// Extra radius of the wall-free zone around a hole (mm).
const CLEARANCE_MARGIN_MM: f32 = 1.0;
/// Raster pitch for measuring ceilings and closing pockets (mm), coarser on big models so the
/// raster stays near `RASTER_MAX_VOXELS` (150 mm cube: 0.3 mm).
const RASTER_PX_MM: f64 = 0.1;
const RASTER_MAX_VOXELS: f64 = 1.25e8;
/// R8-6: the 0.1 mm floor is meant for the default 12 mm cell in world mm. The request comes in
/// model mm (world / scale), so the floor follows the cell: a model scaled up 10x gets 0.01.
const RASTER_PX_PER_CELL: f64 = 1.0 / 120.0;
/// R8-6: a drain hole must be at least this many raster pixels across, or the pocket check
/// cannot see through it and would fill the whole cavity.
const MIN_HOLE_PX: f64 = 4.0;
/// R8-6: bounds of a hive request in model mm (the app sends world mm divided by the scale).
const MIN_CELL_MM: f32 = 0.05;
const MAX_CELL_MM: f32 = 1000.0;
const MIN_WALL_MM: f32 = 0.005;
/// R8-6: the punch clean-up may drop splinters, never a real part: a dropped solid larger than
/// this share of one cell's prism (cell² · wall) makes the step fall back to no hive.
const MAX_DROPPED_CELL_SHARE: f64 = 1.0;

fn raster_px(mesh: &IndexedMesh, cell_mm: f32) -> f64 {
    let bb = mesh.bbox();
    let d = bb.max.sub(bb.min);
    let volume = d.x as f64 * d.y as f64 * d.z as f64;
    RASTER_PX_MM.min(cell_mm as f64 * RASTER_PX_PER_CELL).max((volume / RASTER_MAX_VOXELS).cbrt())
}

/// The `hive` member of the hollow options JSON. Absent = no hive.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HiveRequest {
    pub cell_mm: f32,
    pub wall_mm: f32,
    /// Holes to punch into the result, in the source mesh's local space, as `punch_cylinders`
    /// takes them. Each keeps a clearance free of cell walls.
    pub punches: Option<HolePunchOptions>,
    /// R8-6: also measure the widest ceiling left in the result (test runs; costs a raster).
    pub diagnostics: bool,
}

impl HiveRequest {
    /// Finite, positive and in range, with a wall thinner than a cell's opening (R8-6).
    pub fn check(&self) -> Result<(), String> {
        let (cell, wall) = (self.cell_mm, self.wall_mm);
        if !(cell.is_finite() && (MIN_CELL_MM..=MAX_CELL_MM).contains(&cell)) {
            return Err(format!("hive cell {cell} mm is outside {MIN_CELL_MM}..{MAX_CELL_MM} mm"));
        }
        let opening = cell * 3.0f32.sqrt() / 2.0;
        if !(wall.is_finite() && wall >= MIN_WALL_MM && wall < opening) {
            return Err(format!("hive wall {wall} mm is outside {MIN_WALL_MM}..{opening} mm"));
        }
        Ok(())
    }
}

impl Default for HiveRequest {
    fn default() -> Self {
        Self { cell_mm: DEFAULT_CELL_MM, wall_mm: DEFAULT_WALL_MM, punches: None, diagnostics: false }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HiveStatus {
    Applied,
    /// No unsupported ceiling wider than one cell: hollowed without hive.
    NotNeeded,
    /// Open-face shell: hive is not allowed, hollowed without it.
    BlockedOpenFace,
    /// Not the cavity mode: hollowed without hive.
    BlockedMode,
    /// The hive could not be built: hollowed without it.
    Failed,
    /// R8-6: the hive would fill more than [`MAX_FILLED_SHARE`] of the cavity as pockets (cells cut
    /// off from every hole): hollowed without it.
    FilledTooMuch,
    /// R8-6: the holes could not be punched into the hive body; the result has no holes. An error.
    PunchRefused,
}

/// R8-6: most of the cavity the hive step may fill as cut-off pockets. All 93 checked hive cases
/// and the 21 built cases of the hole matrix fill 0.0 (below 0.001, see the R8-6 protocol); a hole
/// cut off from its cells filled 0.64 (mf, side hole 5 mm) to 0.74 (mf, floor hole, before R8-6).
pub const MAX_FILLED_SHARE: f64 = 0.15;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HiveStageReport {
    pub status: HiveStatus,
    pub cell_mm: f32,
    pub wall_mm: f32,
    pub max_span_mm: f64,
    pub cells: usize,
    pub filled_pockets: usize,
    pub closed_pocket_voxels: usize,
    pub dropped_solid_shells: usize,
    pub dropped_void_shells: usize,
    pub largest_dropped_solid_mm3: f64,
    /// R8-6: cavity of the plain hollow, what the hive step filled as pockets, its share of the
    /// cavity, the result's resin and the void left in it (mm³, share 0..1).
    pub cavity_mm3: f64,
    pub filled_mm3: f64,
    pub filled_share: f64,
    pub resin_mm3: f64,
    pub remaining_void_mm3: f64,
    /// R8-6: widest unsupported ceiling left in the result (mm), only with `diagnostics`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub residual_span_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub punch: Option<HolePunchReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// What [`hive_stage`] made.
pub struct HiveStageOutcome {
    pub mesh: IndexedMesh,
    /// The body before the punch, when there were punches: the source to punch changed holes into.
    pub pre_punch: Option<IndexedMesh>,
    pub report: HiveStageReport,
}

fn rotate(mesh: &IndexedMesh, q: [f32; 4]) -> IndexedMesh {
    let mut out = mesh.clone();
    for p in &mut out.positions {
        *p = p.rotate_by_quat(q);
    }
    out
}

fn is_identity(q: [f32; 4]) -> bool {
    q[0] == 0.0 && q[1] == 0.0 && q[2] == 0.0
}

fn conj(q: [f32; 4]) -> [f32; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

/// Wall-free cylinders in front of the punches, from the frame `bbox_of` is in into the print frame.
fn clearances(punches: &HolePunchOptions, bbox_of: &IndexedMesh, q: [f32; 4], cell_mm: f32) -> Vec<Clearance> {
    let bb = bbox_of.bbox();
    let size = bb.max.sub(bb.min);
    let diag = (size.x * size.x + size.y * size.y + size.z * size.z).sqrt();
    punches
        .punches
        .iter()
        .filter(|p| p.radius_mm > 0.0)
        .map(|p| {
            let c = p.center_norm;
            let start = Vec3::new(bb.min.x + size.x * c[0], bb.min.y + size.y * c[1], bb.min.z + size.z * c[2]);
            let d = p.direction.unwrap_or([0.0, 0.0, -1.0]);
            let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let dir = if len > 1e-9 { Vec3::new(d[0] / len, d[1] / len, d[2] / len) } else { Vec3::new(0.0, 0.0, -1.0) };
            let (start, dir) = if is_identity(q) { (start, dir) } else { (start.rotate_by_quat(q), dir.rotate_by_quat(q)) };
            let radius = p.radius_mm.max(p.radius_y_mm.unwrap_or(p.radius_mm));
            Clearance::Cylinder {
                start: [start.x, start.y, start.z],
                direction: [dir.x, dir.y, dir.z],
                radius_mm: radius + CLEARANCE_MARGIN_MM,
                length_mm: p.length_mm.unwrap_or(diag) + cell_mm,
            }
        })
        .collect()
}

/// Stands a hive under the unsupported ceilings wider than one cell of a cavity hollow, then
/// punches `request.punches` and drops what the punch leaves cut off (raster pockets, splinters).
/// `hollowed` is the result of `hollow_voxel` on `solid`, both unrotated; `rotation_quat` turns
/// them into the print frame. Not for open-face shells or the infill mode: then, and whenever the
/// hive is not needed or fails, the result is `hollowed` punched as `punch_cylinders` punches it.
/// The report always carries the resin and the void left (R8-6).
pub fn hive_stage(
    hollowed: IndexedMesh,
    solid: &IndexedMesh,
    mode: HollowMode,
    rotation_quat: [f32; 4],
    request: &HiveRequest,
) -> HiveStageOutcome {
    let solid_mm3 = crate::geometry::signed_volume(solid);
    let cavity_mm3 = solid_mm3 - crate::geometry::signed_volume(&hollowed);
    let mut out = hive_stage_inner(hollowed, solid, mode, rotation_quat, request, cavity_mm3);
    let r = &mut out.report;
    r.cavity_mm3 = cavity_mm3;
    // Never below 0: closing pockets can round the filled volume a hair under zero.
    r.filled_share = if cavity_mm3 > 0.0 { (r.filled_mm3 / cavity_mm3).max(0.0) } else { 0.0 };
    r.resin_mm3 = crate::geometry::signed_volume(&out.mesh);
    r.remaining_void_mm3 = solid_mm3 - r.resin_mm3;
    if request.diagnostics {
        let q = rotation_quat;
        let to_print = |m: &IndexedMesh| if is_identity(q) { m.clone() } else { rotate(m, q) };
        let solid_p = to_print(solid);
        let cell = request.cell_mm as f64;
        let px = raster_px(&solid_p, request.cell_mm);
        r.residual_span_mm = Some(measure_ceilings(&to_print(&out.mesh), &solid_p, px, cell, cell + r.wall_mm as f64).max_span_mm);
    }
    out
}

#[cfg(test)]
thread_local! {
    /// Test hook: makes every punch of this thread come back uncut, as a refused punch does.
    static REFUSE_PUNCHES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Punches `punches` into `mesh`: the result, its report and whether the punch was refused (no
/// hole cut, the triangle count unchanged).
fn punch_checked(mesh: &IndexedMesh, punches: &HolePunchOptions) -> (IndexedMesh, HolePunchReport, bool) {
    #[allow(unused_mut)]
    let mut out = punch_cylinders(mesh.clone(), punches);
    #[cfg(test)]
    if REFUSE_PUNCHES.with(|f| f.get()) {
        out.mesh = mesh.clone();
        out.report.output_triangle_count = out.report.source_triangle_count;
    }
    let refused = out.report.output_triangle_count == out.report.source_triangle_count;
    (out.mesh, out.report, refused)
}


/// Volume a punch must remove to count as cut (mm³); a hole of 0.6 mm through 0.8 mm is ~0.2.
const PUNCH_MIN_REMOVED_MM3: f64 = 1e-3;

/// The cylinders `punch_cylinders` cuts for `punches` into `local` (same centre, axis, length,
/// radii and segments), turned into print space, as one Manifold. None when no cylinder is valid.
fn punch_cutters(punches: &HolePunchOptions, local: &IndexedMesh, to_print: &dyn Fn(&IndexedMesh) -> IndexedMesh) -> Option<manifold_csg::Manifold> {
    #[cfg(test)]
    if REFUSE_PUNCHES.with(|f| f.get()) {
        return None;
    }
    let bb = local.bbox();
    let d = bb.max.sub(bb.min);
    let mut all: Option<manifold_csg::Manifold> = None;
    for p in &punches.punches {
        if p.radius_mm <= 0.0 {
            continue;
        }
        let c = p.center_norm;
        let center = Vec3::new(bb.min.x + d.x * c[0], bb.min.y + d.y * c[1], bb.min.z + d.z * c[2]);
        let (axis, len) = hole_axis(p, &bb.min, &bb.max);
        if len <= 1e-4 {
            continue;
        }
        let r = p.radius_mm.max(0.02);
        let ry = p.radius_y_mm.unwrap_or(p.radius_mm).max(0.02);
        let segs = ((std::f32::consts::TAU * r.max(ry) / 0.7).ceil() as usize).clamp(16, 80);
        let cyl = to_print(&cylinder(center, axis, r, ry, len, segs));
        let Ok(m) = crate::carve::to_manifold(&cyl, "punch") else { continue };
        if m.is_empty() {
            continue;
        }
        all = Some(match all {
            Some(a) => a.union(&m),
            None => m,
        });
    }
    all
}

fn unit(v: Vec3) -> Option<Vec3> {
    let n = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
    (n > 1e-6).then(|| Vec3::new(v.x / n, v.y / n, v.z / n))
}

/// Axis and length of a punch as mesh-repair's `hole_axis_and_length` (tolerance 0.02 mm).
fn hole_axis(p: &HolePunchSpec, lo: &Vec3, hi: &Vec3) -> (Vec3, f32) {
    const TOL: f32 = 0.02;
    let d = hi.sub(*lo);
    if let Some(axis) = p.direction.and_then(|v| unit(Vec3::new(v[0], v[1], v[2]))) {
        let diag = (d.x * d.x + d.y * d.y + d.z * d.z).sqrt();
        return (axis, p.length_mm.unwrap_or(diag).max(TOL * 2.0));
    }
    let c = p.center_norm.map(|v| v.clamp(0.0, 1.0));
    let ctr = Vec3::new(lo.x + d.x * c[0], lo.y + d.y * c[1], lo.z + d.z * c[2]);
    let sides = [
        (ctr.x - lo.x, Vec3::new(-1.0, 0.0, 0.0)),
        (hi.x - ctr.x, Vec3::new(1.0, 0.0, 0.0)),
        (ctr.y - lo.y, Vec3::new(0.0, -1.0, 0.0)),
        (hi.y - ctr.y, Vec3::new(0.0, 1.0, 0.0)),
        (ctr.z - lo.z, Vec3::new(0.0, 0.0, -1.0)),
        (hi.z - ctr.z, Vec3::new(0.0, 0.0, 1.0)),
    ];
    sides
        .iter()
        .copied()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(l, axis)| (axis, l.max(TOL * 2.0)))
        .unwrap_or((Vec3::new(0.0, 0.0, -1.0), TOL * 2.0))
}

/// mesh-repair's `build_cylinder_mesh`: closed cylinder from `origin` along `axis`.
fn cylinder(origin: Vec3, axis: Vec3, r: f32, ry: f32, len: f32, segments: usize) -> IndexedMesh {
    let axis = unit(axis).unwrap_or(Vec3::new(0.0, 0.0, -1.0));
    let helper = if axis.z.abs() < 0.95 { Vec3::new(0.0, 0.0, 1.0) } else { Vec3::new(0.0, 1.0, 0.0) };
    let u = unit(helper.cross(axis)).unwrap_or(Vec3::new(1.0, 0.0, 0.0));
    let v = unit(axis.cross(u)).unwrap_or(Vec3::new(0.0, 1.0, 0.0));
    let segs = segments.max(8);
    let top = origin.add(axis.scale(len));
    let mut positions = vec![origin, top];
    let mut triangles = Vec::with_capacity(segs * 4);
    for i in 0..segs {
        let th = i as f32 / segs as f32 * std::f32::consts::TAU;
        let radial = u.scale(th.cos() * r).add(v.scale(th.sin() * ry));
        positions.push(origin.add(radial));
        positions.push(top.add(radial));
    }
    for i in 0..segs as u32 {
        let n = (i + 1) % segs as u32;
        let (bi, bn) = (2 + i * 2, 2 + n * 2);
        triangles.push([0, bn, bi]);
        triangles.push([1, bi + 1, bn + 1]);
        triangles.push([bi, bn, bn + 1]);
        triangles.push([bi, bn + 1, bi + 1]);
    }
    IndexedMesh { positions, triangles }
}

fn hive_stage_inner(
    hollowed: IndexedMesh,
    solid: &IndexedMesh,
    mode: HollowMode,
    rotation_quat: [f32; 4],
    request: &HiveRequest,
    cavity_mm3: f64,
) -> HiveStageOutcome {
    let settings = HiveSettings::with_wall_mm(request.cell_mm, request.wall_mm);
    let mut report = HiveStageReport {
        status: HiveStatus::Failed,
        cell_mm: settings.cell_mm,
        wall_mm: settings.wall_mm(),
        max_span_mm: 0.0,
        cells: 0,
        filled_pockets: 0,
        closed_pocket_voxels: 0,
        dropped_solid_shells: 0,
        dropped_void_shells: 0,
        largest_dropped_solid_mm3: 0.0,
        cavity_mm3: 0.0,
        filled_mm3: 0.0,
        filled_share: 0.0,
        resin_mm3: 0.0,
        remaining_void_mm3: 0.0,
        residual_span_mm: None,
        punch: None,
        error: None,
    };
    // R8-6: filling more than a small share of the cavity means cells were cut off from the holes.
    let too_much = |filled: f64| cavity_mm3 > 0.0 && !(filled <= MAX_FILLED_SHARE * cavity_mm3);
    let punches = request.punches.clone().unwrap_or_default();
    let plain = |mesh: IndexedMesh, mut report: HiveStageReport| {
        if punches.punches.is_empty() {
            return HiveStageOutcome { mesh, pre_punch: None, report };
        }
        let (punched, punch_report, refused) = punch_checked(&mesh, &punches);
        report.punch = Some(punch_report);
        if refused {
            // R8-6: the same check as after the hive: a body without its drain holes is no result.
            let why = report.error.take().unwrap_or_else(|| format!("{:?}", report.status));
            report.status = HiveStatus::PunchRefused;
            report.error = Some(format!("the holes could not be punched into the hollowed body (without hive: {why})"));
        }
        HiveStageOutcome { mesh: punched, pre_punch: Some(mesh), report }
    };
    match mode {
        HollowMode::Cavity => {}
        HollowMode::ShellOpenFace => {
            report.status = HiveStatus::BlockedOpenFace;
            return plain(hollowed, report);
        }
        HollowMode::Infill => {
            report.status = HiveStatus::BlockedMode;
            return plain(hollowed, report);
        }
    }
    if let Err(e) = request.check() {
        report.error = Some(e);
        return plain(hollowed, report);
    }
    if !settings.is_valid() {
        report.error = Some(format!("invalid hive settings {settings:?}"));
        return plain(hollowed, report);
    }
    let q = rotation_quat;
    let to_print = |m: &IndexedMesh| if is_identity(q) { m.clone() } else { rotate(m, q) };
    let from_print = |m: IndexedMesh| if is_identity(q) { m } else { rotate(&m, conj(q)) };
    let hollow_p = to_print(&hollowed);
    let solid_p = to_print(solid);
    let cell = settings.cell_mm as f64;
    let px = raster_px(&solid_p, settings.cell_mm);
    let min_hole_mm = punches
        .punches
        .iter()
        .filter(|p| p.radius_mm > 0.0)
        .map(|p| 2.0 * p.radius_mm.min(p.radius_y_mm.unwrap_or(p.radius_mm)) as f64)
        .fold(f64::INFINITY, f64::min);
    if min_hole_mm < MIN_HOLE_PX * px {
        report.error = Some(format!("hole {min_hole_mm:.3} mm is under {MIN_HOLE_PX} raster pixels of {px:.3} mm"));
        return plain(hollowed, report);
    }
    if !punches.punches.is_empty() {
        // Only the largest body survives the punch clean-up: refuse models of several parts.
        let parts = crate::carve::to_manifold(&hollowed, "hollowed")
            .map(|m| m.decompose().iter().filter(|p| p.volume() > 0.0).count());
        match parts {
            Ok(1) => {}
            Ok(n) => {
                report.error = Some(format!("the hollowed model has {n} parts; the hive keeps only one"));
                return plain(hollowed, report);
            }
            Err(e) => {
                report.error = Some(format!("{e:?}"));
                return plain(hollowed, report);
            }
        }
    }
    let ceil = measure_ceilings(&hollow_p, &solid_p, px, cell, cell + settings.wall_mm() as f64);
    report.max_span_mm = ceil.max_span_mm;
    if ceil.max_span_mm <= cell {
        report.status = HiveStatus::NotNeeded;
        return plain(hollowed, report);
    }
    let options = HiveOptions {
        settings,
        clearances: clearances(&punches, &hollowed, q, settings.cell_mm),
        fill_pockets: true,
        region: ceil.footprint_boxes.clone(),
    };
    // R8-6 Runde 4: the holes are cut in the hive's own Manifold run (see apply_hive_cut).
    let cutters = if punches.punches.is_empty() { None } else { punch_cutters(&punches, &hollowed, &to_print) };
    let (hived, cut) = match crate::carve::apply_hive_cut(&hollow_p, &options, cutters.as_ref()) {
        Ok((out, cut)) => {
            report.cells = out.report.cells;
            report.filled_pockets = out.report.filled_pockets;
            report.filled_mm3 = out.report.filled_pocket_volume_mm3;
            (from_print(out.mesh), cut)
        }
        Err(e) => {
            report.error = Some(format!("{e:?}"));
            return plain(hollowed, report);
        }
    };
    let filled_too_much = |mut report: HiveStageReport, hollowed: IndexedMesh| {
        report.status = HiveStatus::FilledTooMuch;
        report.error = Some(format!(
            "the hive would fill {:.0} mm³ of the {cavity_mm3:.0} mm³ cavity as cut-off pockets (limit {:.0} %)",
            report.filled_mm3,
            MAX_FILLED_SHARE * 100.0
        ));
        report.punch = None;
        plain(hollowed, report)
    };
    if too_much(report.filled_mm3) {
        return filled_too_much(report, hollowed);
    }
    if punches.punches.is_empty() {
        report.status = HiveStatus::Applied;
        return HiveStageOutcome { mesh: hived, pre_punch: None, report };
    }
    let source_triangle_count = hived.triangle_count();
    let refused_report = HolePunchReport {
        source_triangle_count,
        output_triangle_count: source_triangle_count,
        removed_triangle_count: 0,
        punch_count: punches.punches.len(),
    };
    // A punch that removes nothing (no valid cylinder, or none meets the body) cuts no hole.
    let uncut_mm3 = crate::geometry::signed_volume(&hived);
    let cut = cut.filter(|m| !m.is_empty() && m.volume() < uncut_mm3 - PUNCH_MIN_REMOVED_MM3);
    let Some(cut) = cut else {
        // R8-6: no holes were cut; reported as an error, never as applied.
        report.punch = Some(refused_report);
        report.status = HiveStatus::PunchRefused;
        report.error = Some("the holes could not be punched into the hive body".into());
        return HiveStageOutcome { mesh: hived.clone(), pre_punch: Some(hived), report };
    };
    let body = match finish_open_body(cut, &solid_p, px) {
        Ok(body) => body,
        // R8-6: a body with pockets left is no result: hollow without hive and say so.
        Err(e) => {
            report.error = Some(format!("{e:?}"));
            return plain(hollowed, report);
        }
    };
    report.closed_pocket_voxels = body.pockets.pocket_voxels;
    if body.pockets.pocket_voxels > 0 {
        report.filled_mm3 += body.added_mm3;
    }
    if too_much(report.filled_mm3) {
        return filled_too_much(report, hollowed);
    }
    report.dropped_solid_shells = body.dropped_solid;
    report.dropped_void_shells = body.dropped_void;
    report.largest_dropped_solid_mm3 = body.largest_dropped_mm3;
    let largest = body.largest_dropped_mm3;
    let cell = settings.cell_mm as f64;
    let drop_limit = MAX_DROPPED_CELL_SHARE * cell * cell * settings.wall_mm() as f64;
    if !(largest <= drop_limit) {
        report.error = Some(format!("the clean-up would drop a part of {largest:.1} mm³ (limit {drop_limit:.1} mm³)"));
        return plain(hollowed, report);
    }
    let output_triangle_count = body.mesh.triangle_count();
    report.punch = Some(HolePunchReport {
        source_triangle_count,
        output_triangle_count,
        removed_triangle_count: source_triangle_count.saturating_sub(output_triangle_count),
        punch_count: punches.punches.len(),
    });
    report.status = HiveStatus::Applied;
    HiveStageOutcome { mesh: from_print(body.mesh), pre_punch: Some(hived), report }
}

/// What [`hive_after_hollow`] made: the hollow with the hive mesh in place of its own, the body
/// before the punch when the hive step punched, and the hive step's report when one was asked for.
pub struct HiveAfterHollow {
    pub outcome: HollowOutcome,
    pub pre_punch: Option<IndexedMesh>,
    pub report: Option<HiveStageReport>,
}

/// The hive step as the app runs it after a hollow (`mesh_hollow_staged`, session apply) and as
/// `raycraft-hive` runs it: nothing when `request` is `None`, else [`hive_stage`] on the hollowed
/// mesh with `source` (the unhollowed soup's mesh) and the hollow's mode and rotation.
pub fn hive_after_hollow(
    outcome: HollowOutcome,
    source: &IndexedMesh,
    options: &HollowOptions,
    request: Option<&HiveRequest>,
) -> HiveAfterHollow {
    let Some(request) = request else {
        return HiveAfterHollow { outcome, pre_punch: None, report: None };
    };
    let mut outcome = outcome;
    let mesh = std::mem::take(&mut outcome.mesh);
    let staged = hive_stage(mesh, source, options.mode, options.rotation_quat, request);
    outcome.mesh = staged.mesh;
    HiveAfterHollow { outcome, pre_punch: staged.pre_punch, report: Some(staged.report) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apply_hive;
    use manifold_csg::Manifold;

    fn hollow_box(outer: f64, wall: f64) -> (IndexedMesh, IndexedMesh) {
        let solid = Manifold::cube(outer, outer, outer, false);
        let inner = Manifold::cube(outer - 2.0 * wall, outer - 2.0 * wall, outer - 2.0 * wall, false).translate(wall, wall, wall);
        (crate::carve::from_manifold(&solid.difference(&inner)), crate::carve::from_manifold(&solid))
    }

    #[test]
    fn the_cutters_cut_what_punch_cylinders_cuts_with_and_without_direction_and_turned() {
        // R8-6 Runde 4: the hive cuts its holes itself; they must be the holes punch_cylinders makes.
        let (hollowed, _) = hollow_box(30.0, 2.0);
        let spec = |c: [f32; 3], r: f32, ry: Option<f32>, d: Option<[f32; 3]>, l: Option<f32>| HolePunchSpec {
            center_norm: c,
            radius_mm: r,
            radius_y_mm: ry,
            direction: d,
            length_mm: l,
        };
        let punches = HolePunchOptions {
            punches: vec![
                spec([0.5, 0.5, 0.0], 1.5, None, Some([0.0, 0.0, 1.0]), Some(8.0)),
                spec([0.0, 0.3, 0.6], 2.5, Some(1.5), None, None),
                spec([0.7, 1.0, 0.4], 1.0, None, Some([0.3, -1.0, 0.2]), Some(5.0)),
            ],
        };
        let want = crate::geometry::signed_volume(&punch_cylinders(hollowed.clone(), &punches).mesh);
        let q = [0.0, 0.38268343, 0.0, 0.9238795]; // 45 degrees about y
        for turn in [None, Some(q)] {
            let to_print = |m: &IndexedMesh| match turn { Some(q) => rotate(m, q), None => m.clone() };
            let body = crate::carve::to_manifold(&to_print(&hollowed), "body").expect("body");
            let cut = punch_cutters(&punches, &hollowed, &to_print).expect("cutters");
            let got = body.difference(&cut).volume();
            assert!((got - want).abs() < 0.05, "turn {turn:?}: {got} mm³ against {want} mm³");
            assert!(got < body.volume() - 10.0, "the holes cut something");
        }
    }

    #[test]
    fn an_open_face_shell_gets_no_hive_and_says_so() {
        let (hollowed, solid) = hollow_box(40.0, 2.0);
        let HiveStageOutcome { mesh: out, report: r, .. } =
            hive_stage(hollowed.clone(), &solid, HollowMode::ShellOpenFace, [0.0, 0.0, 0.0, 1.0], &HiveRequest::default());
        assert_eq!(r.status, HiveStatus::BlockedOpenFace);
        assert_eq!(out.positions, hollowed.positions);
        assert_eq!(out.triangles, hollowed.triangles);
    }

    #[test]
    fn a_wide_ceiling_gets_a_hive_and_a_narrow_one_does_not() {
        let (hollowed, solid) = hollow_box(40.0, 2.0);
        let HiveStageOutcome { mesh: out, report: r, .. } =
            hive_stage(hollowed.clone(), &solid, HollowMode::Cavity, [0.0, 0.0, 0.0, 1.0], &HiveRequest::default());
        assert_eq!(r.status, HiveStatus::Applied, "{r:?}");
        assert!(crate::geometry::signed_volume(&out) > crate::geometry::signed_volume(&hollowed));
        let (narrow, narrow_solid) = hollow_box(14.0, 2.0);
        let r = hive_stage(narrow, &narrow_solid, HollowMode::Cavity, [0.0, 0.0, 0.0, 1.0], &HiveRequest::default()).report;
        assert_eq!(r.status, HiveStatus::NotNeeded, "{r:?}");
    }

    fn top_hole(radius_mm: f32) -> HolePunchOptions {
        HolePunchOptions {
            punches: vec![dragonfruit_mesh_repair::HolePunchSpec {
                center_norm: [0.5, 0.5, 1.0],
                radius_mm,
                radius_y_mm: None,
                direction: Some([0.0, 0.0, -1.0]),
                length_mm: Some(4.0),
            }],
        }
    }

    #[test]
    fn broken_or_out_of_range_cell_and_wall_values_fail_without_touching_the_hollow() {
        let (hollowed, solid) = hollow_box(40.0, 2.0);
        let bad = [
            (f32::NAN, 0.8), (f32::INFINITY, 0.8), (-12.0, 0.8), (0.0, 0.8), (0.01, 0.001), (5000.0, 0.8),
            (12.0, f32::NAN), (12.0, -0.8), (12.0, 0.0), (12.0, 0.001), (12.0, 10.4), (12.0, f32::INFINITY),
        ];
        for (cell_mm, wall_mm) in bad {
            let request = HiveRequest { cell_mm, wall_mm, ..HiveRequest::default() };
            assert!(request.check().is_err(), "{cell_mm} {wall_mm}");
            let HiveStageOutcome { mesh, report: r, .. } =
                hive_stage(hollowed.clone(), &solid, HollowMode::Cavity, [0.0, 0.0, 0.0, 1.0], &request);
            assert_eq!(r.status, HiveStatus::Failed, "{cell_mm} {wall_mm}");
            assert!(r.error.is_some());
            assert_eq!(mesh.positions, hollowed.positions);
        }
        assert!(HiveRequest::default().check().is_ok());
    }

    #[test]
    fn a_lattice_too_big_for_its_box_is_refused_before_it_is_built() {
        let s = HiveSettings::with_wall_mm(0.05, 0.005);
        let cells = crate::hive::HiveCells::new(&s, crate::hive::Rows::new(&s, 0.0));
        let (n, _) = cells.size_over(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 100.0));
        assert!(n > crate::carve::MAX_CELLS as f64);
        let (n, b) = cells.size_over(Vec3::new(f32::NAN, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0));
        assert!(n.is_nan() && b.is_nan());
        let (hollowed, _) = hollow_box(40.0, 2.0);
        let options = HiveOptions { settings: s, ..HiveOptions::default() };
        assert!(matches!(apply_hive(&hollowed, &options), Err(crate::HiveError::TooBig { .. })));
    }

    #[test]
    fn a_hole_under_four_raster_pixels_gets_no_hive_but_its_hole() {
        let (hollowed, solid) = hollow_box(40.0, 2.0);
        let request = HiveRequest { punches: Some(top_hole(0.15)), ..HiveRequest::default() };
        let out = hive_stage(hollowed.clone(), &solid, HollowMode::Cavity, [0.0, 0.0, 0.0, 1.0], &request);
        assert_eq!(out.report.status, HiveStatus::Failed, "{:?}", out.report);
        assert!(out.report.punch.is_some(), "the hole is still punched");
        assert_eq!(out.pre_punch.expect("pre-punch").positions, hollowed.positions);
    }

    #[test]
    fn a_model_of_two_parts_keeps_both_and_gets_no_hive() {
        let (a, a_solid) = hollow_box(40.0, 2.0);
        let (b, b_solid) = hollow_box(40.0, 2.0);
        let shift = |m: &IndexedMesh| {
            let mut m = m.clone();
            for p in &mut m.positions {
                p.x += 60.0;
            }
            m
        };
        let (mut hollowed, mut solid) = (a, a_solid);
        crate::hive::append(&mut hollowed, &shift(&b));
        crate::hive::append(&mut solid, &shift(&b_solid));
        // The hole on the first box (x 20 of 0..100): the middle of the pair is the gap between them.
        let mut hole = top_hole(2.0);
        hole.punches[0].center_norm = [0.2, 0.5, 1.0];
        let request = HiveRequest { punches: Some(hole), ..HiveRequest::default() };
        let out = hive_stage(hollowed.clone(), &solid, HollowMode::Cavity, [0.0, 0.0, 0.0, 1.0], &request);
        assert_eq!(out.report.status, HiveStatus::Failed, "{:?}", out.report);
        assert!(out.report.error.as_deref().unwrap_or("").contains("2 parts"), "{:?}", out.report.error);
        let parts = crate::carve::to_manifold(&out.mesh, "out").expect("manifold").decompose();
        assert_eq!(parts.iter().filter(|p| p.volume() > 0.0).count(), 2);
    }

    #[test]
    fn a_punched_hive_reports_applied_only_when_the_clean_up_passed() {
        let (hollowed, solid) = hollow_box(40.0, 2.0);
        let request = HiveRequest { punches: Some(top_hole(2.0)), ..HiveRequest::default() };
        let out = hive_stage(hollowed, &solid, HollowMode::Cavity, [0.0, 0.0, 0.0, 1.0], &request);
        assert_eq!(out.report.status, HiveStatus::Applied, "{:?}", out.report);
        assert!(out.report.error.is_none());
        let cell = out.report.cell_mm as f64;
        assert!(out.report.largest_dropped_solid_mm3 <= cell * cell * out.report.wall_mm as f64);
        let solid_mm3 = crate::geometry::signed_volume(&solid);
        assert!((out.report.resin_mm3 + out.report.remaining_void_mm3 - solid_mm3).abs() < 1e-6 * solid_mm3);
    }

    fn centred(m: &IndexedMesh, by: f32) -> IndexedMesh {
        let mut m = m.clone();
        for p in &mut m.positions {
            p.x -= by;
            p.y -= by;
        }
        m
    }

    fn floor_hole(center_norm: [f32; 3], radius_mm: f32) -> HolePunchOptions {
        HolePunchOptions {
            punches: vec![dragonfruit_mesh_repair::HolePunchSpec {
                center_norm,
                radius_mm,
                radius_y_mm: None,
                direction: Some([0.0, 0.0, 1.0]),
                length_mm: Some(8.0),
            }],
        }
    }

    #[test]
    fn a_floor_hole_in_the_middle_of_a_cell_keeps_the_cells_joined_and_fills_little() {
        // Centred on the origin, a lattice centre: the hole's clearance runs up the middle of a cell.
        let (hollowed, solid) = hollow_box(40.0, 2.0);
        let (hollowed, solid) = (centred(&hollowed, 20.0), centred(&solid, 20.0));
        let without = hive_stage(hollowed.clone(), &solid, HollowMode::Cavity, [0.0, 0.0, 0.0, 1.0], &HiveRequest::default());
        let request = HiveRequest { punches: Some(floor_hole([0.5, 0.5, 0.0], 1.5)), ..HiveRequest::default() };
        let with = hive_stage(hollowed, &solid, HollowMode::Cavity, [0.0, 0.0, 0.0, 1.0], &request);
        assert_eq!(with.report.status, HiveStatus::Applied, "{:?}", with.report);
        assert!(with.report.filled_share < 0.05, "{:?}", with.report);
        assert!(
            with.report.resin_mm3 < without.report.resin_mm3 * 1.1,
            "{} mm³ with the hole, {} mm³ without",
            with.report.resin_mm3,
            without.report.resin_mm3
        );
    }

    #[test]
    fn a_hole_reaching_only_one_of_two_cavities_gets_no_hive_and_says_why() {
        let solid = Manifold::cube(40.0, 40.0, 40.0, false);
        let left = Manifold::cube(36.0, 17.0, 36.0, false).translate(2.0, 2.0, 2.0);
        let right = Manifold::cube(36.0, 17.0, 36.0, false).translate(2.0, 21.0, 2.0);
        let hollowed = crate::carve::from_manifold(&solid.difference(&left).difference(&right));
        let solid = crate::carve::from_manifold(&solid);
        let request = HiveRequest { punches: Some(floor_hole([0.5, 0.25, 0.0], 1.5)), ..HiveRequest::default() };
        let out = hive_stage(hollowed.clone(), &solid, HollowMode::Cavity, [0.0, 0.0, 0.0, 1.0], &request);
        assert_eq!(out.report.status, HiveStatus::FilledTooMuch, "{:?}", out.report);
        assert!(out.report.error.is_some());
        assert!(out.report.punch.is_some(), "still punched, without hive");
        let plain = crate::geometry::signed_volume(&hollowed);
        assert!(out.report.resin_mm3 < plain, "{} mm³ punched, {plain} mm³ hollowed", out.report.resin_mm3);
    }

    /// Runs `f` with every punch of this thread refused (test hook in `punch_checked`).
    fn with_refused_punches<T>(f: impl FnOnce() -> T) -> T {
        super::REFUSE_PUNCHES.with(|r| r.set(true));
        let out = f();
        super::REFUSE_PUNCHES.with(|r| r.set(false));
        out
    }

    #[test]
    fn a_refused_punch_after_the_fill_limit_is_an_error_not_a_body_without_holes() {
        let solid = Manifold::cube(40.0, 40.0, 40.0, false);
        let left = Manifold::cube(36.0, 17.0, 36.0, false).translate(2.0, 2.0, 2.0);
        let right = Manifold::cube(36.0, 17.0, 36.0, false).translate(2.0, 21.0, 2.0);
        let hollowed = crate::carve::from_manifold(&solid.difference(&left).difference(&right));
        let solid = crate::carve::from_manifold(&solid);
        let request = HiveRequest { punches: Some(floor_hole([0.5, 0.25, 0.0], 1.5)), ..HiveRequest::default() };
        let out = with_refused_punches(|| hive_stage(hollowed.clone(), &solid, HollowMode::Cavity, [0.0, 0.0, 0.0, 1.0], &request));
        assert_eq!(out.report.status, HiveStatus::PunchRefused, "{:?}", out.report);
        let error = out.report.error.as_deref().unwrap_or("");
        assert!(error.contains("could not be punched") && error.contains("cut-off pockets"), "{error}");
        assert_eq!(out.mesh.triangles, hollowed.triangles, "nothing was cut");
    }

    #[test]
    fn a_refused_punch_is_an_error_on_every_path() {
        let (hollowed, solid) = hollow_box(40.0, 2.0);
        let request = HiveRequest { punches: Some(top_hole(2.0)), ..HiveRequest::default() };
        for mode in [HollowMode::Cavity, HollowMode::ShellOpenFace, HollowMode::Infill] {
            let out = with_refused_punches(|| hive_stage(hollowed.clone(), &solid, mode, [0.0, 0.0, 0.0, 1.0], &request));
            assert_eq!(out.report.status, HiveStatus::PunchRefused, "{mode:?} {:?}", out.report);
            assert!(out.report.error.is_some());
        }
        let (narrow, narrow_solid) = hollow_box(14.0, 2.0);
        let out = with_refused_punches(|| hive_stage(narrow, &narrow_solid, HollowMode::Cavity, [0.0, 0.0, 0.0, 1.0], &request));
        assert_eq!(out.report.status, HiveStatus::PunchRefused, "not needed, then refused: {:?}", out.report);
        let out = hive_stage(hollowed, &solid, HollowMode::Cavity, [0.0, 0.0, 0.0, 1.0], &request);
        assert_eq!(out.report.status, HiveStatus::Applied, "the hook is off again: {:?}", out.report);
    }
}
