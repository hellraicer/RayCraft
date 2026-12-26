// SPDX-License-Identifier: AGPL-3.0-only
// Own code (R7-2, 2026-12-25), not from Encrust: measures free-spanning ceilings of a hollow body
// so that the lattice is only built where a ceiling really needs it.

use crate::pockets::{raster, Grid};
use dragonfruit_mesh_repair::IndexedMesh;
use std::collections::VecDeque;

/// One free-spanning ceiling patch (8-connected unsupported pixels of one layer).
#[derive(Debug, Clone)]
pub struct Ceiling {
    pub z_mm: f64,
    pub area_mm2: f64,
    /// 2 x the largest distance from a pixel of the patch to material in the layer below.
    pub span_mm: f64,
}

/// Ceilings of `hollow` (inside `source`) at raster pitch `px` and the 2D footprint of those
/// wider than `min_span_mm`, grown by `grow_mm`, as boxes `[x0, y0, x1, y1]` (mm).
#[derive(Debug, Clone, Default)]
pub struct CeilingReport {
    pub max_span_mm: f64,
    pub max_span_z_mm: f64,
    pub wide: Vec<Ceiling>,
    pub footprint_boxes: Vec<[f64; 4]>,
    pub footprint_mm2: f64,
}

/// Support rule as the checks: a ceiling pixel is held if the same or a 4-neighbouring pixel in
/// the layer below is material (45 deg at cubic pixels).
pub fn measure_ceilings(hollow: &IndexedMesh, source: &IndexedMesh, px: f64, min_span_mm: f64, grow_mm: f64) -> CeilingReport {
    let bb = source.bbox();
    let pad = 2.0 * px;
    let lo = [bb.min.x as f64 - pad, bb.min.y as f64 - pad, bb.min.z as f64 - pad];
    let n = [
        (((bb.max.x - bb.min.x) as f64 + 2.0 * pad) / px).ceil() as usize,
        (((bb.max.y - bb.min.y) as f64 + 2.0 * pad) / px).ceil() as usize,
        (((bb.max.z - bb.min.z) as f64 + 2.0 * pad) / px).ceil() as usize,
    ];
    let g = Grid { lo, px, n };
    let solid = raster(hollow, &g);
    let src = raster(source, &g);
    let [nx, ny, nz] = n;
    let plane = nx * ny;
    let mut rep = CeilingReport::default();
    let mut foot = vec![false; plane];
    for k in 1..nz {
        let cur = &solid[k * plane..(k + 1) * plane];
        let below = &solid[(k - 1) * plane..k * plane];
        let src_below = &src[(k - 1) * plane..k * plane];
        let mut unsup = vec![false; plane];
        let mut any = false;
        for y in 0..ny {
            for x in 0..nx {
                let j = x + nx * y;
                if !cur[j] || below[j] || !src_below[j] {
                    continue;
                }
                let held = (x > 0 && below[j - 1]) || (x + 1 < nx && below[j + 1]) || (y > 0 && below[j - nx]) || (y + 1 < ny && below[j + nx]);
                if !held {
                    unsup[j] = true;
                    any = true;
                }
            }
        }
        if !any {
            continue;
        }
        let z = lo[2] + (k as f64 + 0.5) * px;
        let d2 = edt2_layer(below, nx, ny);
        for c in components8(&unsup, nx, ny) {
            let span = 2.0 * c.iter().map(|&j| d2[j]).fold(0.0, f64::max).sqrt() * px;
            if span > rep.max_span_mm {
                rep.max_span_mm = span;
                rep.max_span_z_mm = z;
            }
            if span > min_span_mm {
                rep.wide.push(Ceiling { z_mm: z, area_mm2: c.len() as f64 * px * px, span_mm: span });
                for &j in &c {
                    foot[j] = true;
                }
            }
        }
    }
    if rep.wide.is_empty() {
        return rep;
    }
    // Grow the footprint by grow_mm (Euclidean), then x-runs as boxes.
    let not_foot: Vec<bool> = foot.clone();
    let d2 = edt2_layer(&not_foot, nx, ny);
    let r2 = (grow_mm / px).powi(2);
    for y in 0..ny {
        let mut x = 0;
        while x < nx {
            if d2[x + nx * y] > r2 {
                x += 1;
                continue;
            }
            let x0 = x;
            while x < nx && d2[x + nx * y] <= r2 {
                x += 1;
            }
            rep.footprint_mm2 += (x - x0) as f64 * px * px;
            rep.footprint_boxes.push([lo[0] + x0 as f64 * px, lo[1] + y as f64 * px, lo[0] + x as f64 * px, lo[1] + (y + 1) as f64 * px]);
        }
    }
    rep
}
fn edt2_layer(target: &[bool], nx: usize, ny: usize) -> Vec<f64> {
    const INF: f64 = 1e18;
    let n = nx.max(ny);
    let mut g = vec![INF; nx * ny];
    let (mut f, mut d) = (vec![0.0; n], vec![0.0; n]);
    let (mut v, mut z): (Vec<usize>, Vec<f64>) = (Vec::new(), Vec::new());
    let mut dt1 = |f: &[f64], d: &mut [f64]| {
        v.clear();
        z.clear();
        for q in 0..f.len() {
            if f[q] >= INF {
                continue;
            }
            let qf = q as f64;
            loop {
                let Some(&p) = v.last() else {
                    v.push(q);
                    z.push(f64::NEG_INFINITY);
                    break;
                };
                let pf = p as f64;
                let s = ((f[q] + qf * qf) - (f[p] + pf * pf)) / (2.0 * (qf - pf));
                if s <= z[z.len() - 1] {
                    v.pop();
                    z.pop();
                } else {
                    v.push(q);
                    z.push(s);
                    break;
                }
            }
        }
        if v.is_empty() {
            d.fill(INF);
            return;
        }
        let mut k = 0;
        for q in 0..d.len() {
            while k + 1 < v.len() && z[k + 1] < q as f64 {
                k += 1;
            }
            let p = v[k] as f64;
            d[q] = (q as f64 - p).powi(2) + f[v[k]];
        }
    };
    for y in 0..ny {
        for x in 0..nx {
            f[x] = if target[x + nx * y] { 0.0 } else { INF };
        }
        dt1(&f[..nx], &mut d[..nx]);
        g[nx * y..nx * y + nx].copy_from_slice(&d[..nx]);
    }
    for x in 0..nx {
        for y in 0..ny {
            f[y] = g[x + nx * y];
        }
        dt1(&f[..ny], &mut d[..ny]);
        for y in 0..ny {
            g[x + nx * y] = d[y];
        }
    }
    g
}

/// 8-connected components of `mask` in one layer: (label per pixel, pixel lists).
fn components8(mask: &[bool], nx: usize, ny: usize) -> Vec<Vec<usize>> {
    let mut seen = vec![false; mask.len()];
    let mut comps = Vec::new();
    let mut q = VecDeque::new();
    for s in 0..mask.len() {
        if !mask[s] || seen[s] {
            continue;
        }
        seen[s] = true;
        q.push_back(s);
        let mut c = Vec::new();
        while let Some(i) = q.pop_front() {
            c.push(i);
            let (x, y) = ((i % nx) as isize, (i / nx) as isize);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (xx, yy) = (x + dx, y + dy);
                    if xx < 0 || yy < 0 || xx >= nx as isize || yy >= ny as isize {
                        continue;
                    }
                    let j = xx as usize + nx * yy as usize;
                    if mask[j] && !seen[j] {
                        seen[j] = true;
                        q.push_back(j);
                    }
                }
            }
        }
        comps.push(c);
    }
    comps
}
