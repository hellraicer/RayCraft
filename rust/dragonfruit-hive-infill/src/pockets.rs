// SPDX-License-Identifier: AGPL-3.0-only
// Own code (R7-2, 2026-12-24), not from Encrust: closes cavity parts that a voxel raster sees as
// cut off from the outside (slits thinner than one voxel), and keeps only the main body.

//! Raster (even-odd at voxel centres, half-open rule, fixed edge direction) and pocket closing.

use dragonfruit_mesh_repair::IndexedMesh;
use std::collections::VecDeque;

pub(crate) struct Grid {
    pub lo: [f64; 3],
    pub px: f64,
    pub n: [usize; 3],
}

impl Grid {
    pub fn idx(&self, x: usize, y: usize, z: usize) -> usize {
        x + self.n[0] * (y + self.n[1] * z)
    }
    pub fn len(&self) -> usize {
        self.n[0] * self.n[1] * self.n[2]
    }
}

pub(crate) fn raster(mesh: &IndexedMesh, g: &Grid) -> Vec<bool> {
    let [nx, ny, nz] = g.n;
    let mut out = vec![false; g.len()];
    let tris: Vec<[[f64; 3]; 3]> = mesh
        .triangles
        .iter()
        .map(|t| t.map(|i| {
            let p = mesh.positions[i as usize];
            [p.x as f64, p.y as f64, p.z as f64]
        }))
        .collect();
    let mut buckets: Vec<Vec<u32>> = vec![Vec::new(); nz];
    for (ti, t) in tris.iter().enumerate() {
        let zmin = t.iter().map(|p| p[2]).fold(f64::MAX, f64::min);
        let zmax = t.iter().map(|p| p[2]).fold(f64::MIN, f64::max);
        let k0 = (((zmin - g.lo[2]) / g.px - 0.5).floor().max(0.0)) as usize;
        let k1 = ((((zmax - g.lo[2]) / g.px - 0.5).ceil()).max(0.0) as usize).min(nz.saturating_sub(1));
        for b in buckets.iter_mut().take(k1 + 1).skip(k0) {
            b.push(ti as u32);
        }
    }
    let mut rows: Vec<Vec<f64>> = vec![Vec::new(); ny];
    for (k, bucket) in buckets.iter().enumerate() {
        let zc = g.lo[2] + (k as f64 + 0.5) * g.px;
        for r in rows.iter_mut() {
            r.clear();
        }
        for &ti in bucket {
            let t = &tris[ti as usize];
            let mut pts = [[0.0f64; 2]; 2];
            let mut m = 0;
            for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                // Feste Kantenrichtung: Nachbardreiecke erhalten bitgleiche Schnittpunkte.
                let (pa, pb) = if t[a] <= t[b] { (t[a], t[b]) } else { (t[b], t[a]) };
                if (pa[2] < zc) != (pb[2] < zc) && m < 2 {
                    let f = (zc - pa[2]) / (pb[2] - pa[2]);
                    pts[m] = [pa[0] + (pb[0] - pa[0]) * f, pa[1] + (pb[1] - pa[1]) * f];
                    m += 1;
                }
            }
            if m != 2 {
                continue;
            }
            let (a, b) = (pts[0], pts[1]);
            let ya = (a[1] - g.lo[1]) / g.px - 0.5;
            let yb = (b[1] - g.lo[1]) / g.px - 0.5;
            let (lo, hi) = (ya.min(yb), ya.max(yb));
            let j0 = lo.ceil().max(0.0) as usize;
            let j1 = (hi.ceil().max(0.0) as usize).min(ny);
            for j in j0..j1 {
                let f = (j as f64 - ya) / (yb - ya);
                rows[j].push(a[0] + (b[0] - a[0]) * f);
            }
        }
        for (j, xs) in rows.iter_mut().enumerate() {
            if xs.len() < 2 {
                continue;
            }
            xs.sort_by(|p, q| p.total_cmp(q));
            for pair in xs.chunks_exact(2) {
                let i0 = (((pair[0] - g.lo[0]) / g.px - 0.5).ceil().max(0.0) as usize).min(nx);
                let i1 = (((pair[1] - g.lo[0]) / g.px - 0.5).ceil().max(0.0) as usize).min(nx);
                let base = g.idx(0, j, k);
                for v in &mut out[base + i0..base + i1] {
                    *v = true;
                }
            }
        }
    }
    out
}

/// What [`close_raster_pockets`] did.
#[derive(Debug, Clone, Default)]
pub struct PocketReport {
    /// Void voxels not 6-connected to the outside of the bounding box.
    pub pocket_voxels: usize,
    pub pocket_mm3: f64,
    /// Voxels filled (pockets grown by one voxel, 26-neighbourhood).
    pub filled_voxels: usize,
    pub boxes: usize,
    /// Rounds that found pockets (at most three).
    pub rounds: usize,
}

/// Fills every void that a raster of pitch `px` sees as cut off from the outside (through the
/// drain holes / opening), grown by one voxel so that slits thinner than a voxel close too.
/// Only meaningful for an open hollow body (holes punched). The added material stays inside
/// `limit` (normally the source model).
pub fn close_raster_pockets(mesh: &IndexedMesh, limit: &IndexedMesh, px: f64) -> Result<(IndexedMesh, PocketReport), crate::HiveError> {
    // Growing a pocket can leave a new one-voxel tip next to it: repeat, at most three rounds.
    let mut cur = mesh.clone();
    let mut total = PocketReport::default();
    let mut clean = false;
    for _ in 0..3 {
        let (next, r) = close_once(&cur, limit, px)?;
        cur = next;
        if r.pocket_voxels == 0 {
            clean = true;
            break;
        }
        total.rounds += 1;
        total.pocket_voxels += r.pocket_voxels;
        total.pocket_mm3 += r.pocket_mm3;
        total.filled_voxels += r.filled_voxels;
        total.boxes += r.boxes;
    }
    // R8-6: the third round found pockets, so check its result once more instead of trusting it.
    if !clean {
        let (_, r) = close_once(&cur, limit, px)?;
        if r.pocket_voxels > 0 {
            return Err(crate::HiveError::Rejected {
                what: "pockets",
                detail: format!("{} pocket voxels left after three rounds", r.pocket_voxels),
            });
        }
    }
    Ok((cur, total))
}

fn close_once(mesh: &IndexedMesh, limit: &IndexedMesh, px: f64) -> Result<(IndexedMesh, PocketReport), crate::HiveError> {
    let (report, add) = pocket_add(mesh, limit, px)?;
    let Some(add) = add else { return Ok((mesh.clone(), report)) };
    let body = crate::carve::to_manifold(mesh, "body")?;
    Ok((crate::carve::from_manifold(&body.union(&add)), report))
}

/// The fill `close_once` would add, as a Manifold (None when no pocket voxel was found).
fn pocket_add(mesh: &IndexedMesh, limit: &IndexedMesh, px: f64) -> Result<(PocketReport, Option<manifold_csg::Manifold>), crate::HiveError> {
    let bb = mesh.bbox();
    let pad = 2.0 * px;
    let lo = [bb.min.x as f64 - pad, bb.min.y as f64 - pad, bb.min.z as f64 - pad];
    let n = [
        (((bb.max.x - bb.min.x) as f64 + 2.0 * pad) / px).ceil() as usize,
        (((bb.max.y - bb.min.y) as f64 + 2.0 * pad) / px).ceil() as usize,
        (((bb.max.z - bb.min.z) as f64 + 2.0 * pad) / px).ceil() as usize,
    ];
    let g = Grid { lo, px, n };
    let solid = raster(mesh, &g);
    let [nx, ny, nz] = n;
    let mut reached = vec![false; g.len()];
    let mut q = VecDeque::new();
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                if x == 0 || y == 0 || z == 0 || x + 1 == nx || y + 1 == ny || z + 1 == nz {
                    let i = g.idx(x, y, z);
                    if !solid[i] {
                        reached[i] = true;
                        q.push_back(i);
                    }
                }
            }
        }
    }
    while let Some(i) = q.pop_front() {
        let (x, y, z) = (i % nx, (i / nx) % ny, i / (nx * ny));
        let mut visit = |j: usize| {
            if !solid[j] && !reached[j] {
                reached[j] = true;
                q.push_back(j);
            }
        };
        if x + 1 < nx { visit(i + 1); }
        if x > 0 { visit(i - 1); }
        if y + 1 < ny { visit(i + nx); }
        if y > 0 { visit(i - nx); }
        if z + 1 < nz { visit(i + nx * ny); }
        if z > 0 { visit(i - nx * ny); }
    }
    let mut report = PocketReport::default();
    let mut fill = vec![false; g.len()];
    for z in 1..nz - 1 {
        for y in 1..ny - 1 {
            for x in 1..nx - 1 {
                let i = g.idx(x, y, z);
                if solid[i] || reached[i] {
                    continue;
                }
                report.pocket_voxels += 1;
                for dz in 0..3 {
                    for dy in 0..3 {
                        for dx in 0..3 {
                            fill[g.idx(x + dx - 1, y + dy - 1, z + dz - 1)] = true;
                        }
                    }
                }
            }
        }
    }
    report.pocket_mm3 = report.pocket_voxels as f64 * px * px * px;
    if report.pocket_voxels == 0 {
        return Ok((report, None));
    }
    // x-runs of the fill set as boxes, a hair larger so neighbours overlap instead of touching.
    let eps = px * 1e-3;
    let mut boxes = Vec::new();
    for z in 0..nz {
        for y in 0..ny {
            let mut x = 0;
            while x < nx {
                if !fill[g.idx(x, y, z)] {
                    x += 1;
                    continue;
                }
                let x0 = x;
                while x < nx && fill[g.idx(x, y, z)] {
                    x += 1;
                }
                report.filled_voxels += x - x0;
                let a = [lo[0] + x0 as f64 * px - eps, lo[1] + y as f64 * px - eps, lo[2] + z as f64 * px - eps];
                let size = [(x - x0) as f64 * px + 2.0 * eps, px + 2.0 * eps, px + 2.0 * eps];
                boxes.push(manifold_csg::Manifold::cube(size[0], size[1], size[2], false).translate(a[0], a[1], a[2]));
            }
        }
    }
    report.boxes = boxes.len();
    let add = manifold_csg::Manifold::batch_union(&boxes).intersection(&crate::carve::to_manifold(limit, "limit")?);
    Ok((report, Some(add)))
}

/// An open hollow body finished as [`close_raster_pockets`] and [`keep_main_body`] finish it.
pub struct OpenBody {
    pub mesh: IndexedMesh,
    pub pockets: PocketReport,
    /// Volume the pocket closing added (mm³).
    pub added_mm3: f64,
    pub dropped_solid: usize,
    pub dropped_void: usize,
    pub largest_dropped_mm3: f64,
}

/// [`close_raster_pockets`] then [`keep_main_body`] on a body still held by Manifold (R8-6 Runde 4):
/// the fill is added and the parts are split there, and the mesh is written out once at the end.
pub fn finish_open_body(body: manifold_csg::Manifold, limit: &IndexedMesh, px: f64) -> Result<OpenBody, crate::HiveError> {
    let before = body.volume();
    let mut m = body;
    let mut cur = crate::carve::from_manifold(&m);
    let mut total = PocketReport::default();
    let mut clean = false;
    for round in 0..4 {
        let (r, add) = pocket_add(&cur, limit, px)?;
        let Some(add) = add else {
            clean = true;
            break;
        };
        // Three rounds as close_raster_pockets; the fourth only checks the third's result.
        if round == 3 {
            break;
        }
        total.rounds += 1;
        total.pocket_voxels += r.pocket_voxels;
        total.pocket_mm3 += r.pocket_mm3;
        total.filled_voxels += r.filled_voxels;
        total.boxes += r.boxes;
        m = m.union(&add);
        cur = crate::carve::from_manifold(&m);
    }
    if !clean {
        return Err(crate::HiveError::Rejected { what: "pockets", detail: "pocket voxels left after three rounds".into() });
    }
    let added_mm3 = m.volume() - before;
    let parts = m.decompose();
    let vols: Vec<f64> = parts.iter().map(|p| p.volume()).collect();
    let main = vols.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(i, _)| i);
    let others = |i: usize, v: f64| Some(i) != main && v > 0.0;
    let dropped_solid = vols.iter().enumerate().filter(|(i, v)| others(*i, **v)).count();
    let dropped_void = vols.iter().filter(|v| **v < 0.0).count();
    let largest_dropped_mm3 = vols.iter().enumerate().filter(|(i, v)| others(*i, **v)).map(|(_, v)| *v).fold(0.0, f64::max);
    let mesh = match main {
        Some(i) if dropped_solid + dropped_void > 0 => crate::carve::from_manifold(&parts[i]),
        _ => cur,
    };
    Ok(OpenBody { mesh, pockets: total, added_mm3, dropped_solid, dropped_void, largest_dropped_mm3 })
}

/// Keeps the largest closed shell with positive volume and drops everything else: loose solid
/// splinters (islands) and closed void shells (trapped pockets). Only for an open hollow body.
/// Also returns the largest dropped solid volume (mm³), so callers can refuse to drop real parts.
pub fn keep_main_body(mesh: &IndexedMesh) -> (IndexedMesh, usize, usize, f64) {
    // Manifold's decomposition also separates shells that touch the main one only along an edge.
    if let Ok(m) = crate::carve::to_manifold(mesh, "body") {
        let parts = m.decompose();
        let vols: Vec<f64> = parts.iter().map(|p| p.volume()).collect();
        if let Some(main) = vols.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(i, _)| i) {
            let solid = vols.iter().enumerate().filter(|(i, v)| *i != main && **v > 0.0).count();
            let void = vols.iter().filter(|v| **v < 0.0).count();
            let largest = vols.iter().enumerate().filter(|(i, v)| *i != main && **v > 0.0).map(|(_, v)| *v).fold(0.0, f64::max);
            if solid + void == 0 {
                return (mesh.clone(), 0, 0, 0.0);
            }
            return (crate::carve::from_manifold(&parts[main]), solid, void, largest);
        }
    }
    let shells = crate::carve::shells_of(mesh);
    let vols: Vec<f64> = shells.iter().map(crate::geometry::signed_volume).collect();
    let main = vols.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(i, _)| i);
    let (mut dropped_solid, mut dropped_void, mut largest) = (0, 0, 0.0f64);
    let mut out = IndexedMesh::default();
    for (i, s) in shells.iter().enumerate() {
        if Some(i) == main {
            crate::hive::append(&mut out, s);
        } else if vols[i] > 0.0 {
            dropped_solid += 1;
            largest = largest.max(vols[i]);
        } else {
            dropped_void += 1;
        }
    }
    (out, dropped_solid, dropped_void, largest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use manifold_csg::Manifold;

    fn bx(a: [f64; 3], b: [f64; 3]) -> Manifold {
        Manifold::cube(b[0] - a[0], b[1] - a[1], b[2] - a[2], false).translate(a[0], a[1], a[2])
    }

    #[test]
    fn a_chamber_behind_a_slit_thinner_than_a_voxel_is_filled_and_the_open_one_is_not() {
        let body = bx([0.0; 3], [20.0; 3])
            .difference(&bx([2.0, 2.0, 2.0], [10.0, 18.0, 18.0]))
            .difference(&bx([10.5, 2.0, 2.0], [18.0, 18.0, 18.0]))
            .difference(&bx([9.9, 9.0, 2.0], [10.6, 9.02, 18.0]))
            .difference(&bx([-1.0, 8.0, 8.0], [3.0, 12.0, 12.0]));
        let mesh = crate::carve::from_manifold(&body);
        let limit = crate::carve::from_manifold(&bx([0.0; 3], [20.0; 3]));
        let (out, r) = close_raster_pockets(&mesh, &limit, 0.1).expect("close");
        let added = crate::geometry::signed_volume(&out) - body.volume();
        let chamber_b = 7.5 * 16.0 * 16.0;
        assert!((added - chamber_b).abs() < 0.1 * chamber_b, "added {added} {r:?}");
        let (again, r2) = close_raster_pockets(&out, &limit, 0.1).expect("again");
        assert_eq!(r2.pocket_voxels, 0, "{r2:?}");
        assert!((crate::geometry::signed_volume(&again) - crate::geometry::signed_volume(&out)).abs() < 1e-6);
    }
}
