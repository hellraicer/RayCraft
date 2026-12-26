// SPDX-License-Identifier: AGPL-3.0-only
// Ported from Encrust d50c72f (crates/core-volume/src/infill.rs, infill/hive.rs),
// © Encrust contributors, AGPL-3.0-only. Changed 2026-12-24 (R7-2): DragonFruit types, f32,
// Hive only, no signed-distance path. See NOTICE.md.

use crate::geometry::{cylinder_mesh, prism_mesh, segments_for, Vec2};
use dragonfruit_mesh_repair::{IndexedMesh, Vec3};

/// How far a round hole may sag off the true circle, in millimetres.
pub const ROUND_TOLERANCE_MM: f32 = 0.02;

/// A crossing hole's diameter, first row and row spacing as shares of the cell.
const HOLE_SHARE: f32 = 0.4;
const FIRST_ROW_SHARE: f32 = 0.6;
const ROW_SPACING_SHARE: f32 = 1.25;

/// The three directions from a cell to its neighbours, each the normal of two of its sides.
const NORMALS: [Vec2; 3] = [
    Vec2 { x: 1.0, y: 0.0 },
    Vec2 { x: 0.5, y: 0.866_025_4 },
    Vec2 { x: -0.5, y: 0.866_025_4 },
];

/// Hexagonal cells standing on the cavity floor, joined by round crossing holes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HiveSettings {
    /// Across one hexagon's corners, mm (Encrust default 8).
    pub cell_mm: f32,
    /// Share of a plane of cells left solid, 0..1 (Encrust default 0.25).
    pub density: f32,
}

impl Default for HiveSettings {
    fn default() -> Self {
        Self {
            cell_mm: 8.0,
            density: 0.25,
        }
    }
}

impl HiveSettings {
    /// Settings with a given wall instead of a density (Encrust `StoredInfill` conversion).
    pub fn with_wall_mm(cell_mm: f32, wall_mm: f32) -> Self {
        let mut s = Self {
            cell_mm,
            density: 0.25,
        };
        let opening = s.opening_mm();
        s.density = 1.0 - (opening / (opening + wall_mm)).powi(2);
        s
    }

    /// The wall between two cells, mm.
    pub fn wall_mm(&self) -> f32 {
        self.opening_mm() * wall_share(self.density)
    }

    /// Across a cell's opening between two of its walls, mm.
    pub fn opening_mm(&self) -> f32 {
        self.cell_mm * 3.0f32.sqrt() / 2.0
    }

    pub fn hole_mm(&self) -> f32 {
        self.cell_mm * HOLE_SHARE
    }

    pub fn is_valid(&self) -> bool {
        self.cell_mm.is_finite() && self.cell_mm > 0.0 && self.density.is_finite() && self.density > 0.0 && self.density < 1.0
    }
}

/// The wall as a share of the opening that leaves `density` of a plane of cells solid.
fn wall_share(density: f32) -> f32 {
    1.0 / (1.0 - density).sqrt() - 1.0
}

/// Heights of the crossing holes: a first row over the cavity floor and one every spacing above.
#[derive(Clone, Copy, Debug)]
pub struct Rows {
    pub first: f32,
    pub spacing: f32,
}

impl Rows {
    pub fn new(settings: &HiveSettings, floor_mm: f32) -> Self {
        Self {
            first: floor_mm + settings.cell_mm * FIRST_ROW_SHARE,
            spacing: settings.cell_mm * ROW_SPACING_SHARE,
        }
    }

    /// Every row from `low` to `high`.
    pub fn between(self, low: f32, high: f32) -> impl Iterator<Item = f32> {
        let first = ((low - self.first) / self.spacing).ceil().max(0.0) as usize;
        (first..)
            .map(move |row| self.first + row as f32 * self.spacing)
            .take_while(move |z| *z <= high)
    }
}

/// A round bar from `from` to `to`.
pub struct Bar {
    pub from: Vec3,
    pub to: Vec3,
    pub radius: f32,
}

/// Hexagonal cells on a triangular lattice anchored at the origin.
pub struct HiveCells {
    pitch: f32,
    inradius: f32,
    circumradius: f32,
    hole_radius: f32,
    rows: Rows,
}

/// Cells (disjoint prisms) and three groups of crossing holes, no two of a group crossing.
pub struct HiveShapes {
    pub cells: IndexedMesh,
    pub cell_count: usize,
    pub holes: Vec<IndexedMesh>,
    pub bar_count: usize,
}

impl HiveCells {
    pub fn new(settings: &HiveSettings, rows: Rows) -> Self {
        let inradius = settings.cell_mm * 3.0f32.sqrt() / 4.0;
        Self {
            pitch: 2.0 * inradius + settings.wall_mm(),
            inradius,
            circumradius: settings.cell_mm / 2.0,
            hole_radius: settings.hole_mm() / 2.0,
            rows,
        }
    }

    /// The centre of every cell whose hexagon reaches into the box `lo..hi` (xy).
    fn centres(&self, lo: Vec2, hi: Vec2) -> Vec<Vec2> {
        let (across, up) = (self.pitch, self.pitch * NORMALS[1].y);
        let rows = (lo.y / up).floor() as i32 - 1..=(hi.y / up).ceil() as i32 + 1;
        rows.flat_map(|row| {
            let shift = row as f32 * across / 2.0;
            let first = ((lo.x - shift) / across).floor() as i32 - 1;
            let last = ((hi.x - shift) / across).ceil() as i32 + 1;
            (first..=last).map(move |column| Vec2 {
                x: column as f32 * across + shift,
                y: row as f32 * up,
            })
        })
        .collect()
    }

    /// Upper estimate of the cells and crossing holes [`Self::shapes`] makes over `lo..hi`, in f64 so
    /// nothing overflows; NaN for a broken box (R8-6 change).
    pub fn size_over(&self, lo: Vec3, hi: Vec3) -> (f64, f64) {
        let (across, up) = (self.pitch as f64, (self.pitch * NORMALS[1].y) as f64);
        // `f64::max` drops NaN, so keep it explicitly.
        let count = |a: f32, b: f32, step: f64| {
            let n = (b - a) as f64 / step;
            if n.is_nan() { f64::NAN } else { n.max(0.0) }
        };
        let rows = count(lo.y, hi.y, up) + 4.0;
        let columns = count(lo.x, hi.x, across) + 4.0;
        let cells = rows * columns;
        let levels = count(lo.z, hi.z, self.rows.spacing as f64) + 1.0;
        (cells, cells * 3.0 * levels)
    }

    /// Shapes over the box `lo..hi`, which they reach past on every side.
    pub fn shapes(&self, lo: Vec3, hi: Vec3) -> HiveShapes {
        self.shapes_where(lo, hi, |_| true)
    }

    /// As [`Self::shapes`], leaving out the crossing holes for which `keep` is false
    /// (R7-2 change, 2026-12-24: holes overlapping a clearance would leave hanging wall tips).
    pub fn shapes_where(&self, lo: Vec3, hi: Vec3, keep: impl Fn(&Bar) -> bool) -> HiveShapes {
        let centres = self.centres(Vec2 { x: lo.x, y: lo.y }, Vec2 { x: hi.x, y: hi.y });
        let (bottom, top) = (lo.z, hi.z);
        let hexagon: [Vec2; 6] = std::array::from_fn(|step| {
            Vec2::from_angle(std::f32::consts::FRAC_PI_6 * (2 * step + 1) as f32).scale(self.circumradius)
        });
        let mut cells = IndexedMesh::default();
        for centre in &centres {
            append(&mut cells, &prism_mesh(&hexagon.map(|at| at.add(*centre)), bottom, top));
        }

        // Each hole reaches half an inradius into the cells either side, so none of its faces
        // lies on a wall's.
        let reach = self.inradius / 2.0;
        let (near, far) = (self.inradius - reach, self.pitch - self.inradius + reach);
        let rows: Vec<f32> = self
            .rows
            .between(bottom - self.hole_radius, top + self.hole_radius)
            .collect();
        let segments = segments_for(self.hole_radius, ROUND_TOLERANCE_MM);
        let mut bar_count = 0;
        let holes = NORMALS
            .iter()
            .map(|normal| {
                let mut group = IndexedMesh::default();
                for centre in &centres {
                    for z in &rows {
                        let at = |r: f32| {
                            let p = centre.add(normal.scale(r));
                            Vec3::new(p.x, p.y, *z)
                        };
                        let bar = Bar {
                            from: at(near),
                            to: at(far),
                            radius: self.hole_radius,
                        };
                        if !keep(&bar) {
                            continue;
                        }
                        append(&mut group, &cylinder_mesh(bar.from, bar.to, bar.radius, segments));
                        bar_count += 1;
                    }
                }
                group
            })
            .collect();
        HiveShapes {
            cells,
            cell_count: centres.len(),
            holes,
            bar_count,
        }
    }
}

pub(crate) fn append(into: &mut IndexedMesh, part: &IndexedMesh) {
    let base = into.positions.len() as u32;
    into.positions.extend_from_slice(&part.positions);
    into.triangles
        .extend(part.triangles.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_hive_wall_is_encrusts_1_07_mm() {
        // opening 8·√3/2 = 6.928, share 1/√0.75 − 1 = 0.1547 → 1.072 mm
        let w = HiveSettings::default().wall_mm();
        assert!((w - 1.0718).abs() < 1e-3, "wall {w}");
        let back = HiveSettings::with_wall_mm(8.0, w);
        assert!((back.density - 0.25).abs() < 1e-4, "density {}", back.density);
    }

    #[test]
    fn rows_start_at_0_6_cell_and_repeat_every_1_25_cell() {
        let rows = Rows::new(&HiveSettings::default(), 10.0);
        let zs: Vec<f32> = rows.between(0.0, 40.0).collect();
        assert_eq!(zs, vec![14.8, 24.8, 34.8]);
    }
}
