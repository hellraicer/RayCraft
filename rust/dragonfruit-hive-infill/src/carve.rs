// SPDX-License-Identifier: AGPL-3.0-only
// Walls = cavity − cells − each hole group follows Encrust d50c72f carve.rs `carved_whole`
// (© Encrust contributors). Everything else here is own code (R7-2, 2026-12-24): manifold-csg
// instead of core-csg, clearances in front of drain holes / opening, filling cut-off pockets,
// result = outer body − kept void. See NOTICE.md.

use std::collections::HashMap;
use std::time::Instant;

use dragonfruit_mesh_repair::{IndexedMesh, Vec3};
use manifold_csg::Manifold;

use crate::geometry::{cylinder_mesh, prism_mesh, segments_for, signed_volume, Vec2};
use crate::hive::{HiveCells, HiveSettings, Rows, ROUND_TOLERANCE_MM};

/// Closed shells the cuts leave below this volume are dropped (mm³; they were ~1e-8 mm³ slivers).
const SLIVER_MM3: f64 = 1e-6;

/// A region that must stay void (no cell wall in front of a hole or an opening).
#[derive(Debug, Clone)]
pub enum Clearance {
    Cylinder {
        start: [f32; 3],
        direction: [f32; 3],
        radius_mm: f32,
        length_mm: f32,
    },
    Box { min: [f32; 3], max: [f32; 3] },
}

#[derive(Debug, Clone)]
pub struct HiveOptions {
    pub settings: HiveSettings,
    pub clearances: Vec<Clearance>,
    /// Fill void pieces that reach no clearance (or, without clearances, all but the largest).
    pub fill_pockets: bool,
    /// Own addition: build walls only inside these xy boxes `[x0, y0, x1, y1]` (full cavity height),
    /// e.g. the grown footprint of the wide ceilings from `measure_ceilings`. Empty = everywhere.
    pub region: Vec<[f64; 4]>,
}

impl Default for HiveOptions {
    fn default() -> Self {
        Self {
            settings: HiveSettings::default(),
            clearances: Vec::new(),
            fill_pockets: true,
            region: Vec::new(),
        }
    }
}

#[derive(Debug)]
pub enum HiveError {
    BadSettings(HiveSettings),
    NoCavity,
    Rejected { what: &'static str, detail: String },
    /// More cells or crossing holes than [`MAX_CELLS`] / [`MAX_BARS`] (estimates, may be NaN).
    TooBig { cells: f64, bars: f64 },
}

/// Most cells and crossing holes one hive may have (R8-6). A 150 mm model at 12 mm cells has
/// about 400 cells and 12 000 holes.
pub const MAX_CELLS: usize = 20_000;
pub const MAX_BARS: usize = 400_000;

#[derive(Debug, Clone, Default)]
pub struct HiveReport {
    pub cells: usize,
    pub bars: usize,
    pub wall_mm: f32,
    pub cavity_volume_mm3: f64,
    pub void_volume_mm3: f64,
    pub void_pieces: usize,
    pub filled_pockets: usize,
    pub filled_pocket_volume_mm3: f64,
    pub largest_filled_pocket_mm3: f64,
    pub dropped_sliver_shells: usize,
    pub ms: f64,
}

pub struct HiveOutcome {
    pub mesh: IndexedMesh,
    pub report: HiveReport,
}

/// Stands a hive in every cavity of a closed hollow body (outer shell + inward cavity shells).
pub fn apply_hive(hollow: &IndexedMesh, options: &HiveOptions) -> Result<HiveOutcome, HiveError> {
    apply_hive_cut(hollow, options, None).map(|(out, _)| out)
}

/// [`apply_hive`], and with `cut` also the result minus `cut` from the same Manifold run (R8-6
/// Runde 4). Punching the float32 mesh afterwards reads its nearly coinciding faces back and
/// leaves hairline slits between the cell walls and the shell (trapped pockets in the slice).
pub fn apply_hive_cut(hollow: &IndexedMesh, options: &HiveOptions, cut: Option<&Manifold>) -> Result<(HiveOutcome, Option<Manifold>), HiveError> {
    let t0 = Instant::now();
    let s = options.settings;
    if !s.is_valid() {
        return Err(HiveError::BadSettings(s));
    }
    let (outer, cavity) = split_shells(hollow);
    if cavity.triangles.is_empty() {
        return Err(HiveError::NoCavity);
    }
    let outer_m = to_manifold(&outer, "outer shell")?;
    let cavity_m = to_manifold(&cavity, "cavity")?;
    let bb = cavity.bbox();
    let reach = s.cell_mm + s.wall_mm();
    let pad = Vec3::new(reach, reach, reach);
    let lattice = HiveCells::new(&s, Rows::new(&s, bb.min.z));
    // Own change (R8-6): bound the lattice before building it (huge or broken boxes, tiny cells).
    let (cells, bars) = lattice.size_over(bb.min.sub(pad), bb.max.add(pad));
    if !(cells <= MAX_CELLS as f64 && bars <= MAX_BARS as f64) {
        return Err(HiveError::TooBig { cells, bars });
    }
    // Own change: no crossing hole overlapping a clearance (would leave a hanging wall tip = island).
    // R8-6: only where the hole goes through the wall; its ends in the cells cut nothing.
    let shapes = lattice.shapes_where(bb.min.sub(pad), bb.max.add(pad), |bar| {
        !options.clearances.iter().any(|c| bar_near_clearance(bar, c, CLEARANCE_HOLE_MARGIN_MM, s.wall_mm()))
            && !arch_meets_ceiling(bar, &cavity_m, s.wall_mm())
    });

    let mut walls = cavity_m.difference(&to_manifold(&shapes.cells, "cells")?);
    for group in &shapes.holes {
        walls = walls.difference(&to_manifold(group, "crossing holes")?);
    }
    let clear = clearance_solid(&options.clearances)?;
    if let Some(c) = &clear {
        walls = walls.difference(c);
    }
    if !options.region.is_empty() {
        let (z0, z1) = (bb.min.z as f64 - 1.0, bb.max.z as f64 + 1.0);
        let boxes: Vec<Manifold> = options
            .region
            .iter()
            .map(|r| Manifold::cube(r[2] - r[0], r[3] - r[1], z1 - z0, false).translate(r[0], r[1], z0))
            .collect();
        walls = walls.intersection(&Manifold::batch_union(&boxes));
    }
    let void = cavity_m.difference(&walls);
    let pieces = void.decompose();
    let mut report = HiveReport {
        cells: shapes.cell_count,
        bars: shapes.bar_count,
        wall_mm: s.wall_mm(),
        cavity_volume_mm3: cavity_m.volume(),
        void_pieces: pieces.len(),
        ..HiveReport::default()
    };
    let kept = if options.fill_pockets {
        let keep_flags = pockets_to_keep(&pieces, clear.as_ref());
        let mut kept = Vec::new();
        for (piece, keep) in pieces.into_iter().zip(keep_flags) {
            if keep {
                kept.push(piece);
            } else {
                let v = piece.volume();
                report.filled_pockets += 1;
                report.filled_pocket_volume_mm3 += v;
                report.largest_filled_pocket_mm3 = report.largest_filled_pocket_mm3.max(v);
            }
        }
        Manifold::compose(&kept)
    } else {
        void
    };
    report.void_volume_mm3 = kept.volume();
    let result = outer_m.difference(&kept);
    let cut_result = cut.map(|c| result.difference(c));
    report.ms = t0.elapsed().as_secs_f64() * 1000.0;
    let (mesh, dropped) = remove_sliver_shells(&from_manifold(&result));
    report.dropped_sliver_shells = dropped;
    Ok((HiveOutcome { mesh, report }, cut_result))
}

/// Crossing holes closer than this to a clearance are left out (mm, on top of both radii).
pub const CLEARANCE_HOLE_MARGIN_MM: f32 = 0.5;

/// Solid wall a crossing hole keeps between its arch and the ceiling (mm). Own rule (R8-2 v2),
/// after Encrust's "every hole is an arch rather than a slot", applied at the ceiling as well.
pub const ARCH_CEILING_MARGIN_MM: f32 = 1.0;

/// Whether the ceiling of `cavity` comes down into the hole of `bar`, or closer than
/// `ARCH_CEILING_MARGIN_MM` above it, where the bar crosses its wall (print frame, z up).
fn arch_meets_ceiling(bar: &crate::hive::Bar, cavity: &Manifold, wall_mm: f32) -> bool {
    let mid = Vec3::new((bar.from.x + bar.to.x) * 0.5, (bar.from.y + bar.to.y) * 0.5, (bar.from.z + bar.to.z) * 0.5);
    let (dx, dy) = (bar.to.x - bar.from.x, bar.to.y - bar.from.y);
    let len = (dx * dx + dy * dy).sqrt();
    if len <= 0.0 {
        return false;
    }
    let (nx, ny) = (dx / len, dy / len);
    let (r, half) = (bar.radius as f64, wall_mm as f64 * 0.5);
    let (lo, hi) = (mid.z as f64 - r, mid.z as f64 + r + ARCH_CEILING_MARGIN_MM as f64);
    // Both faces of the wall and its middle, seven points across the hole each.
    [-half, 0.0, half].iter().any(|&across| {
        (0..7).any(|i| {
            let along = -r + 2.0 * r * i as f64 / 6.0;
            let x = mid.x as f64 + nx as f64 * across - ny as f64 * along;
            let y = mid.y as f64 + ny as f64 * across + nx as f64 * along;
            cavity.ray_cast([x, y, lo], [x, y, hi]).iter().any(|h| h.normal[2] > 0.2)
        })
    })
}

/// Whether the hole `bar` cuts through its wall (the disc of the bar's radius across the middle
/// `wall_mm` of the bar, which is centred on the wall) comes closer than `margin` to `c`.
/// R8-6: the bar's ends inside the cells cut nothing; testing them took out every crossing hole
/// of a cell with a drain hole in its middle, which cut the cell off (see the R8-6 protocol).
fn bar_near_clearance(bar: &crate::hive::Bar, c: &Clearance, margin: f32, wall_mm: f32) -> bool {
    let axis = [bar.to.x - bar.from.x, bar.to.y - bar.from.y, bar.to.z - bar.from.z];
    let len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    if len <= 0.0 {
        return false;
    }
    let a = [axis[0] / len, axis[1] / len, axis[2] / len];
    // Two unit vectors across the bar, spanning its disc.
    let helper = if a[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
    let cross = |x: [f32; 3], y: [f32; 3]| [x[1] * y[2] - x[2] * y[1], x[2] * y[0] - x[0] * y[2], x[0] * y[1] - x[1] * y[0]];
    let unit = |x: [f32; 3]| {
        let n = (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt();
        [x[0] / n, x[1] / n, x[2] / n]
    };
    let u = unit(cross(a, helper));
    let w = cross(a, u);
    let half = (0.5 * wall_mm).min(0.5 * len);
    let mid = [bar.from.x + axis[0] * 0.5, bar.from.y + axis[1] * 0.5, bar.from.z + axis[2] * 0.5];
    let (along, around, rings) = (8, 24, 4);
    (0..=along).any(|i| {
        let s = -half + 2.0 * half * i as f32 / along as f32;
        (0..=rings).any(|k| {
            let rr = bar.radius * k as f32 / rings as f32;
            (0..if k == 0 { 1 } else { around }).any(|j| {
                let phi = std::f32::consts::TAU * j as f32 / around as f32;
                let (cu, cw) = (rr * phi.cos(), rr * phi.sin());
                let q = [
                    mid[0] + a[0] * s + u[0] * cu + w[0] * cw,
                    mid[1] + a[1] * s + u[1] * cu + w[1] * cw,
                    mid[2] + a[2] * s + u[2] * cu + w[2] * cw,
                ];
                point_near_clearance(q, c, margin)
            })
        })
    })
}

/// Whether `q` is inside `c` grown by `margin`.
fn point_near_clearance(q: [f32; 3], c: &Clearance, margin: f32) -> bool {
    match c {
        Clearance::Cylinder { start, direction, radius_mm, length_mm } => {
            let l = (direction[0] * direction[0] + direction[1] * direction[1] + direction[2] * direction[2]).sqrt();
            if l <= 0.0 {
                return false;
            }
            let d = [direction[0] / l, direction[1] / l, direction[2] / l];
            let r = [q[0] - start[0], q[1] - start[1], q[2] - start[2]];
            let along = r[0] * d[0] + r[1] * d[1] + r[2] * d[2];
            let radial = ((r[0] - d[0] * along).powi(2) + (r[1] - d[1] * along).powi(2) + (r[2] - d[2] * along).powi(2)).sqrt();
            // Distance to the solid cylinder: past its radius, past an end cap, or both.
            let beyond = (along - along.clamp(0.0, *length_mm)).abs();
            let out = (radial - radius_mm).max(0.0);
            (out * out + beyond * beyond).sqrt() < margin
        }
        Clearance::Box { min, max } => {
            let e: Vec<f32> = (0..3).map(|k| (min[k] - q[k]).max(q[k] - max[k]).max(0.0)).collect();
            (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt() < margin
        }
    }
}
fn pockets_to_keep(pieces: &[Manifold], clear: Option<&Manifold>) -> Vec<bool> {
    match clear {
        Some(c) => pieces
            .iter()
            .map(|p| p.intersection(c).volume() > 1e-6)
            .collect(),
        None => {
            let largest = pieces
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.volume().total_cmp(&b.1.volume()))
                .map(|(i, _)| i);
            (0..pieces.len()).map(|i| Some(i) == largest).collect()
        }
    }
}

fn clearance_solid(clearances: &[Clearance]) -> Result<Option<Manifold>, HiveError> {
    let mut all: Option<Manifold> = None;
    for c in clearances {
        let mesh = match c {
            Clearance::Cylinder {
                start,
                direction,
                radius_mm,
                length_mm,
            } => {
                let d = Vec3::new(direction[0], direction[1], direction[2]);
                let len = d.dot(d).sqrt();
                if len <= 0.0 || *length_mm <= 0.0 {
                    continue;
                }
                let from = Vec3::new(start[0], start[1], start[2]);
                let to = from.add(d.scale(length_mm / len));
                cylinder_mesh(from, to, *radius_mm, segments_for(*radius_mm, ROUND_TOLERANCE_MM))
            }
            Clearance::Box { min, max } => {
                let outline = [
                    Vec2 { x: min[0], y: min[1] },
                    Vec2 { x: max[0], y: min[1] },
                    Vec2 { x: max[0], y: max[1] },
                    Vec2 { x: min[0], y: max[1] },
                ];
                prism_mesh(&outline, min[2], max[2])
            }
        };
        let m = to_manifold(&mesh, "clearance")?;
        all = Some(match all {
            Some(a) => a.union(&m),
            None => m,
        });
    }
    Ok(all)
}

/// Removes closed shells whose |volume| is below SLIVER_MM3 (filling micro voids, dropping slivers).
pub fn remove_sliver_shells(mesh: &IndexedMesh) -> (IndexedMesh, usize) {
    let mut out = IndexedMesh::default();
    let mut dropped = 0;
    for shell in shells_of(mesh) {
        if signed_volume(&shell).abs() < SLIVER_MM3 {
            dropped += 1;
        } else {
            crate::hive::append(&mut out, &shell);
        }
    }
    (out, dropped)
}

/// Splits a hollow body into its outer shells and its cavity shells, the latter wound outward.
fn split_shells(mesh: &IndexedMesh) -> (IndexedMesh, IndexedMesh) {
    let (mut outer, mut cavity) = (IndexedMesh::default(), IndexedMesh::default());
    for shell in shells_of(mesh) {
        if signed_volume(&shell) >= 0.0 {
            crate::hive::append(&mut outer, &shell);
        } else {
            let flipped = IndexedMesh {
                positions: shell.positions.clone(),
                triangles: shell.triangles.iter().map(|t| [t[0], t[2], t[1]]).collect(),
            };
            crate::hive::append(&mut cavity, &flipped);
        }
    }
    (outer, cavity)
}

/// Shells of a mesh, welded by exact position, in a fixed order.
pub(crate) fn shells_of(mesh: &IndexedMesh) -> Vec<IndexedMesh> {
    // Weld by exact position so seams with duplicated vertices stay one shell.
    let mut ids: HashMap<[u32; 3], u32> = HashMap::new();
    let weld: Vec<u32> = mesh
        .positions
        .iter()
        .map(|p| {
            let key = [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
            let next = ids.len() as u32;
            *ids.entry(key).or_insert(next)
        })
        .collect();
    let mut parent: Vec<u32> = (0..ids.len() as u32).collect();
    fn find(p: &mut [u32], mut i: u32) -> u32 {
        while p[i as usize] != i {
            p[i as usize] = p[p[i as usize] as usize];
            i = p[i as usize];
        }
        i
    }
    for t in &mesh.triangles {
        let a = find(&mut parent, weld[t[0] as usize]);
        for &v in &t[1..] {
            let b = find(&mut parent, weld[v as usize]);
            if a != b {
                parent[b as usize] = a;
            }
        }
    }
    let mut shells: HashMap<u32, (IndexedMesh, HashMap<u32, u32>)> = HashMap::new();
    for t in &mesh.triangles {
        let root = find(&mut parent, weld[t[0] as usize]);
        let (shell, local) = shells.entry(root).or_default();
        let tri = t.map(|v| {
            let w = weld[v as usize];
            *local.entry(w).or_insert_with(|| {
                shell.positions.push(mesh.positions[v as usize]);
                shell.positions.len() as u32 - 1
            })
        });
        shell.triangles.push(tri);
    }
    let mut roots: Vec<u32> = shells.keys().copied().collect();
    roots.sort_unstable();
    roots
        .into_iter()
        .filter_map(|root| shells.remove(&root).map(|(shell, _)| shell))
        .collect()
}

pub(crate) fn to_manifold(mesh: &IndexedMesh, what: &'static str) -> Result<Manifold, HiveError> {
    let pos: Vec<f32> = mesh.positions.iter().flat_map(|v| [v.x, v.y, v.z]).collect();
    let idx: Vec<u32> = mesh.triangles.iter().flat_map(|t| *t).collect();
    Manifold::from_mesh_f32(&pos, 3, &idx).map_err(|e| HiveError::Rejected {
        what,
        detail: format!("{e:?}"),
    })
}

pub(crate) fn from_manifold(m: &Manifold) -> IndexedMesh {
    let (vp, np, ti) = m.to_mesh_f32();
    IndexedMesh {
        positions: vp.chunks_exact(np).map(|c| Vec3::new(c[0], c[1], c[2])).collect(),
        triangles: ti.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(lo: f32, hi: f32, inward: bool) -> IndexedMesh {
        let sq = [Vec2 { x: lo, y: lo }, Vec2 { x: hi, y: lo }, Vec2 { x: hi, y: hi }, Vec2 { x: lo, y: hi }];
        let mut m = prism_mesh(&sq, lo, hi);
        if inward {
            m.triangles = m.triangles.iter().map(|t| [t[0], t[2], t[1]]).collect();
        }
        m
    }

    #[test]
    fn a_hive_in_a_box_cavity_keeps_one_void_and_fills_the_density_asked_for() {
        let mut hollow = cube(0.0, 44.0, false);
        crate::hive::append(&mut hollow, &cube(2.0, 42.0, true));
        let hole = Clearance::Cylinder { start: [-1.0, 22.0, 5.0], direction: [1.0, 0.0, 0.0], radius_mm: 2.5, length_mm: 12.0 };
        let out = apply_hive(&hollow, &HiveOptions { clearances: vec![hole], ..HiveOptions::default() }).expect("box carves");
        let r = &out.report;
        assert_eq!(r.void_pieces - r.filled_pockets, 1, "{r:?}");
        let lattice_share = 1.0 - r.void_volume_mm3 / r.cavity_volume_mm3;
        // 25 % of a plane, less the crossing holes, plus filled rim slivers.
        assert!((0.15..0.40).contains(&lattice_share), "lattice share {lattice_share} {r:?}");
        let v = signed_volume(&out.mesh);
        assert!((v - (44f64.powi(3) - r.void_volume_mm3)).abs() < 1.0, "body {v}");
    }

    #[test]
    fn a_crossing_hole_under_the_ceiling_is_left_out() {
        let cavity = to_manifold(&cube(2.0, 42.0, false), "cavity").expect("cavity");
        let bar = |z: f32| crate::hive::Bar { from: Vec3::new(10.0, 20.0, z), to: Vec3::new(16.0, 20.0, z), radius: 2.4 };
        assert!(!arch_meets_ceiling(&bar(20.0), &cavity, 0.8), "arch 19.6 mm under the ceiling stays");
        assert!(arch_meets_ceiling(&bar(39.0), &cavity, 0.8), "arch 0.6 mm under the ceiling goes");
        assert!(arch_meets_ceiling(&bar(41.0), &cavity, 0.8), "arch cut by the ceiling goes");
    }

    #[test]
    fn nothing_is_left_inside_a_clearance() {
        let mut hollow = cube(0.0, 44.0, false);
        crate::hive::append(&mut hollow, &cube(2.0, 42.0, true));
        for (start, dir) in [([-1.0, 22.0, 5.0], [1.0, 0.0, 0.0]), ([21.0, 45.0, 4.0], [0.0, -1.0, 0.0]), ([13.0, 13.0, 45.0], [0.0, 0.0, -1.0])] {
            let hole = Clearance::Cylinder { start, direction: dir, radius_mm: 2.5, length_mm: 30.0 };
            let out = apply_hive(&hollow, &HiveOptions { clearances: vec![hole.clone()], ..HiveOptions::default() }).expect("box carves");
            let body = to_manifold(&out.mesh, "body").expect("body");
            let clear = clearance_solid(&[hole]).expect("clear").expect("some");
            let inner = to_manifold(&cube(2.0, 42.0, false), "inner").expect("inner");
            let left = body.intersection(&clear).intersection(&inner).volume();
            // Coplanar boolean seams leave ~1e-6 mm3; a wall stub would be > 1e-2.
            assert!(left < 1e-5,"dir {dir:?}: {left} mm3 inside clearance, clear volume {}", clear.volume());
        }
    }
}