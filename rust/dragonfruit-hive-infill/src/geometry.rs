// SPDX-License-Identifier: AGPL-3.0-only
// Ported from Encrust d50c72f (crates/core-geometry/src/primitives.rs: prism/extrude, cylinder/
// revolve, segments_for), © Encrust contributors, AGPL-3.0-only. Changed 2026-12-24 (R7-2):
// DragonFruit types, convex fan only, two-ring revolve, own orthonormal basis. See NOTICE.md.

use dragonfruit_mesh_repair::{IndexedMesh, Vec3};

const MOST_SEGMENTS: f32 = 4096.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub fn from_angle(a: f32) -> Self {
        Self { x: a.cos(), y: a.sin() }
    }
    pub fn add(self, o: Self) -> Self {
        Self { x: self.x + o.x, y: self.y + o.y }
    }
    pub fn scale(self, s: f32) -> Self {
        Self { x: self.x * s, y: self.y * s }
    }
}

/// A convex outline (anticlockwise) stood up from `bottom` to `top`, closed and wound outward.
pub fn prism_mesh(outline: &[Vec2], bottom: f32, top: f32) -> IndexedMesh {
    let n = outline.len() as u32;
    let mut positions: Vec<Vec3> = outline.iter().map(|p| Vec3::new(p.x, p.y, bottom)).collect();
    positions.extend(outline.iter().map(|p| Vec3::new(p.x, p.y, top)));
    let mut triangles = Vec::new();
    for c in 1..n.saturating_sub(1) {
        let (a, b, cc) = (0, c, c + 1);
        triangles.push([a + n, b + n, cc + n]);
        triangles.push([a, cc, b]);
    }
    for from in 0..n {
        let to = (from + 1) % n;
        triangles.push([from, to, to + n]);
        triangles.push([from, to + n, from + n]);
    }
    IndexedMesh { positions, triangles }
}

/// A round bar from `from` to `to`, closed and wound outward.
pub fn cylinder_mesh(from: Vec3, to: Vec3, radius: f32, segments: usize) -> IndexedMesh {
    let d = to.sub(from);
    let length = d.dot(d).sqrt();
    if length <= 0.0 {
        return IndexedMesh::default();
    }
    let axis = d.scale(1.0 / length);
    let helper = if axis.x.abs() < 0.9 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::new(0.0, 1.0, 0.0) };
    let side = {
        let s = helper.sub(axis.scale(helper.dot(axis)));
        s.scale(1.0 / s.dot(s).sqrt())
    };
    let up = axis.cross(side);
    let count = segments as u32;
    let mut positions = Vec::with_capacity(2 * segments + 2);
    for centre in [from, to] {
        for step in 0..segments {
            let a = std::f32::consts::TAU * step as f32 / segments as f32;
            positions.push(centre.add(side.scale(a.cos() * radius)).add(up.scale(a.sin() * radius)));
        }
    }
    let (low, high) = (positions.len() as u32, positions.len() as u32 + 1);
    positions.push(from);
    positions.push(to);
    let mut triangles = Vec::with_capacity(4 * segments);
    for step in 0..count {
        let next = (step + 1) % count;
        triangles.push([step, next, count + next]);
        triangles.push([step, count + next, count + step]);
        triangles.push([low, next, step]);
        triangles.push([high, count + step, count + next]);
    }
    IndexedMesh { positions, triangles }
}

/// Sides a circle of `radius` needs to stay within `tolerance` of the true circle.
pub fn segments_for(radius: f32, tolerance: f32) -> usize {
    if radius <= tolerance {
        return 3;
    }
    let step = 2.0 * (1.0 - tolerance / radius).acos();
    ((std::f32::consts::TAU / step).ceil().clamp(3.0, MOST_SEGMENTS) as usize).max(3)
}

/// Signed volume (mm³, positive for outward winding).
pub fn signed_volume(m: &IndexedMesh) -> f64 {
    m.triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| m.positions[i as usize]);
            let (a, b, c) = (
                [a.x as f64, a.y as f64, a.z as f64],
                [b.x as f64, b.y as f64, b.z as f64],
                [c.x as f64, c.y as f64, c.z as f64],
            );
            (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                + a[2] * (b[0] * c[1] - b[1] * c[0]))
                / 6.0
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prism_and_cylinder_are_wound_outward_with_their_volume() {
        let sq = [Vec2 { x: 0.0, y: 0.0 }, Vec2 { x: 2.0, y: 0.0 }, Vec2 { x: 2.0, y: 2.0 }, Vec2 { x: 0.0, y: 2.0 }];
        let v = signed_volume(&prism_mesh(&sq, 1.0, 4.0));
        assert!((v - 12.0).abs() < 1e-6, "prism {v}");
        let c = cylinder_mesh(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 5.0, 0.0), 1.0, 256);
        let v = signed_volume(&c);
        assert!((v - 5.0 * std::f64::consts::PI).abs() < 0.01, "cylinder {v}");
    }
}
