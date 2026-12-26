use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::core::bvh::Bvh;
use crate::core::mesh::{Aabb, IndexedMesh, Vec3};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HollowMode {
    Cavity,
    Infill,
    ShellOpenFace,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InfillMode {
    Lattice,
    Pillar,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OpenFace {
    XMin,
    XMax,
    YMin,
    YMax,
    ZMin,
    ZMax,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DrainHoleSpec {
    /// Normalized position inside source bbox, each axis in [0, 1].
    pub center_norm: [f32; 3],
    /// Radius in millimeters.
    pub radius_mm: f32,
    /// Optional unit direction for a manual punch, in source-mesh local space.
    pub direction: Option<[f32; 3]>,
    /// Optional punch depth in millimeters.
    pub length_mm: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HollowOptions {
    pub mode: HollowMode,
    pub voxel_resolution: u16,
    pub shell_thickness_mm: f32,
    pub blocked_voxel_indices: Vec<usize>,
    pub infill_mode: InfillMode,
    pub infill_cell_mm: f32,
    pub infill_beam_radius_mm: f32,
    pub open_face: OpenFace,
    pub drain_holes: Vec<DrainHoleSpec>,
    pub preview_cavity_only: bool,
    pub smooth_internal_surfaces: bool,
    /// Number of voxel chamfer passes to run on internal cavity boundaries.
    /// 0 disables chamfering, 1-2 progressively bevel 90° steps toward ~45° ramps.
    pub internal_chamfer_passes: u8,
    /// When true, skip building the smoothed cavity mesh and just render
    /// spheres at removed-voxel centers for a near-instant preview that is
    /// sufficient for interactively adjusting hollowing parameters.
    pub preview_voxel_spheres: bool,
    /// Unit quaternion `[x, y, z, w]` to rotate the source mesh before
    /// voxelizing. The output mesh is inversely rotated so DragonFruit's
    /// unrotated mesh stays in sync with the rotated scene transform.
    /// Default identity `[0, 0, 0, 1]` means no rotation.
    #[serde(default = "default_rotation_quat")]
    pub rotation_quat: [f32; 4],
}

const fn default_rotation_quat() -> [f32; 4] {
    [0.0, 0.0, 0.0, 1.0]
}

impl Default for HollowOptions {
    fn default() -> Self {
        Self {
            mode: HollowMode::Cavity,
            voxel_resolution: 64,
            shell_thickness_mm: 2.0,
            blocked_voxel_indices: Vec::new(),
            infill_mode: InfillMode::Lattice,
            infill_cell_mm: 4.2426,
            infill_beam_radius_mm: 0.35,
            open_face: OpenFace::ZMax,
            drain_holes: Vec::new(),
            preview_cavity_only: false,
            smooth_internal_surfaces: true,
            internal_chamfer_passes: 2,
            preview_voxel_spheres: false,
            rotation_quat: [0.0, 0.0, 0.0, 1.0],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HollowReport {
    pub mode: HollowMode,
    pub voxel_resolution: u16,
    pub voxel_size_mm: f32,
    pub shell_thickness_mm: f32,
    pub source_triangle_count: usize,
    pub output_triangle_count: usize,
    pub grid_size: [usize; 3],
    pub occupied_voxels: usize,
    pub shell_voxels: usize,
    pub removed_voxels: usize,
    /// `ShellOpenFace` only: how the opening was cut, or why the model stayed
    /// closed. `None` for the other modes and without the manifold backend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_face: Option<OpenFaceReport>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OpenFaceStatus {
    /// The ceiling over the cavity was cut through; the rest of the face and
    /// the outer dimensions stay.
    OpenedThroughCeiling,
    /// The face was cut flat at the cut plane (the sides of an opening through
    /// the ceiling would have been thinner than the wall).
    OpenedFlatCut,
    /// The cavity does not come close enough to the face; hollowed closed.
    NoCavityAtFace,
    /// The opening could not be cut; hollowed closed.
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OpenFaceReport {
    pub status: OpenFaceStatus,
    /// Distance from the open face to the nearest point of the cavity (mm).
    pub cavity_depth_mm: f32,
    /// Largest cavity depth the opening may cut to (mm).
    pub reach_mm: f32,
    /// Depth of the cut plane below the open face (mm); 0 when nothing was cut.
    pub cut_depth_mm: f32,
    /// Message for the user.
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HolePunchSpec {
    /// Normalized position inside source bbox, each axis in [0, 1].
    pub center_norm: [f32; 3],
    /// Cylinder radius in millimeters (X axis).
    pub radius_mm: f32,
    /// Optional Y-axis radius for oval punches. Defaults to radius_mm.
    #[serde(default)]
    pub radius_y_mm: Option<f32>,
    /// Optional unit direction for the punch axis, in source-mesh local space.
    pub direction: Option<[f32; 3]>,
    /// Optional punch depth in millimeters.
    pub length_mm: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HolePunchOptions {
    pub punches: Vec<HolePunchSpec>,
}

impl Default for HolePunchOptions {
    fn default() -> Self {
        Self {
            punches: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HolePunchReport {
    pub source_triangle_count: usize,
    pub output_triangle_count: usize,
    pub removed_triangle_count: usize,
    pub punch_count: usize,
}

#[derive(Debug, Clone)]
pub struct HolePunchOutcome {
    pub mesh: IndexedMesh,
    pub report: HolePunchReport,
}

#[derive(Debug, Clone)]
pub struct HollowOutcome {
    pub mesh: IndexedMesh,
    /// Interior cavity surface mesh, extracted separately so the frontend can
    /// render it as the solid interior in "Interior View Mode".
    pub cavity_mesh: Option<IndexedMesh>,
    pub preview_infill_mesh: Option<IndexedMesh>,
    pub removed_voxel_centers: Vec<f32>,
    pub removed_voxel_indices: Vec<u32>,
    pub blocked_voxel_centers: Vec<f32>,
    pub blocked_voxel_indices: Vec<u32>,
    pub report: HollowReport,
}

#[derive(Debug, Clone)]
pub struct HollowSession {
    source_mesh: IndexedMesh,
    source_bbox: Aabb,
    grid: GridSpec,
    solid: Vec<bool>,
    dist: Vec<f32>,
    source_void_components: Vec<i32>,
    source_triangle_count: usize,
    occupied_voxels: usize,
    voxel_resolution: u16,
    /// The rotation quaternion used when building this session.
    /// Stored so callers can detect when a session rebuild is needed.
    rotation_quat: [f32; 4],
}

#[derive(Clone, Copy)]
struct TriangleCache {
    a: Vec3,
    b: Vec3,
    c: Vec3,
    min: Vec3,
    max: Vec3,
}

impl TriangleCache {
    fn from_points(a: Vec3, b: Vec3, c: Vec3) -> Self {
        let min = a.min(b).min(c);
        let max = a.max(b).max(c);
        Self { a, b, c, min, max }
    }
}

#[derive(Debug, Clone, Copy)]
struct GridSpec {
    nx: usize,
    ny: usize,
    nz: usize,
    voxel_mm: f32,
    min: Vec3,
}

impl GridSpec {
    #[inline]
    fn idx(&self, x: usize, y: usize, z: usize) -> usize {
        x + self.nx * (y + self.ny * z)
    }

    #[inline]
    fn in_bounds(&self, x: isize, y: isize, z: isize) -> bool {
        x >= 0
            && y >= 0
            && z >= 0
            && (x as usize) < self.nx
            && (y as usize) < self.ny
            && (z as usize) < self.nz
    }

    #[inline]
    fn center_world(&self, x: usize, y: usize, z: usize) -> Vec3 {
        Vec3::new(
            self.min.x + (x as f32 + 0.5) * self.voxel_mm,
            self.min.y + (y as f32 + 0.5) * self.voxel_mm,
            self.min.z + (z as f32 + 0.5) * self.voxel_mm,
        )
    }
}

const N6: [(isize, isize, isize); 6] = [
    (1, 0, 0),
    (-1, 0, 0),
    (0, 1, 0),
    (0, -1, 0),
    (0, 0, 1),
    (0, 0, -1),
];

const SQRT_2: f32 = std::f32::consts::SQRT_2;
const SQRT_3: f32 = 1.732_050_8_f32;

/// Forward-scan neighbour offsets for the two-pass closest-point propagation
/// in `build_shell_field` (z-outer, y-middle, x-inner ascending scan order).
/// The weights are the old chamfer steps; the propagation only uses the
/// offsets and measures true distances.
/// These 13 entries cover voxels with a smaller linear index — already
/// computed when the forward pass arrives at the current cell.
const SHELL_DIST_FORWARD: [((isize, isize, isize), f32); 13] = [
    // dz = -1: all nine (dx, dy) combinations
    ((-1, -1, -1), SQRT_3),
    ((0, -1, -1), SQRT_2),
    ((1, -1, -1), SQRT_3),
    ((-1, 0, -1), SQRT_2),
    ((0, 0, -1), 1.0_f32),
    ((1, 0, -1), SQRT_2),
    ((-1, 1, -1), SQRT_3),
    ((0, 1, -1), SQRT_2),
    ((1, 1, -1), SQRT_3),
    // dz = 0, dy = -1: three (dx) values
    ((-1, -1, 0), SQRT_2),
    ((0, -1, 0), 1.0_f32),
    ((1, -1, 0), SQRT_2),
    // dz = 0, dy = 0, dx = -1
    ((-1, 0, 0), 1.0_f32),
];

/// Complementary backward-scan mask for the second EDT pass.
const SHELL_DIST_BACKWARD: [((isize, isize, isize), f32); 13] = [
    // dz = +1: all nine combinations
    ((-1, -1, 1), SQRT_3),
    ((0, -1, 1), SQRT_2),
    ((1, -1, 1), SQRT_3),
    ((-1, 0, 1), SQRT_2),
    ((0, 0, 1), 1.0_f32),
    ((1, 0, 1), SQRT_2),
    ((-1, 1, 1), SQRT_3),
    ((0, 1, 1), SQRT_2),
    ((1, 1, 1), SQRT_3),
    // dz = 0, dy = +1
    ((-1, 1, 0), SQRT_2),
    ((0, 1, 0), 1.0_f32),
    ((1, 1, 0), SQRT_2),
    // dz = 0, dy = 0, dx = +1
    ((1, 0, 0), 1.0_f32),
];

/// Voxel classification and shell distance shared by `hollow_voxel` and
/// `HollowSession` (one implementation, so preview, apply and slice
/// preparation see the same field).
struct ShellField {
    solid: Vec<bool>,
    /// Euclidean distance from each solid voxel centre to the nearest point of
    /// the source surface, in voxel units (`f32::INFINITY` outside `solid`).
    dist: Vec<f32>,
    source_void_components: Vec<i32>,
    occupied_voxels: usize,
}

const NO_SEED: u32 = u32::MAX;

fn build_shell_field(mesh: &IndexedMesh, grid: &GridSpec) -> ShellField {
    let (nx, ny, nz, voxel_mm) = (grid.nx, grid.ny, grid.nz, grid.voxel_mm);
    let n = nx * ny * nz;
    let tri_cache: Vec<TriangleCache> = mesh
        .triangles
        .iter()
        .map(|tri| {
            TriangleCache::from_points(
                mesh.positions[tri[0] as usize],
                mesh.positions[tri[1] as usize],
                mesh.positions[tri[2] as usize],
            )
        })
        .collect();

    // Surface band: voxel centres within half a voxel diagonal of a triangle.
    // The nearest triangle of each band voxel is remembered, because its
    // closest point is what the distance is measured to — not the band voxel
    // centre, which can sit up to 0.87 voxel on either side of the surface.
    let mut surface = vec![false; n];
    let mut band_d = vec![f32::INFINITY; n];
    let mut band_tri = vec![NO_SEED; n];
    let voxel_diag_half = (3.0f32).sqrt() * voxel_mm * 0.5;
    for (ti, tri) in tri_cache.iter().enumerate() {
        let min_ix = (((tri.min.x - grid.min.x) / voxel_mm).floor() as isize - 1).max(0) as usize;
        let max_ix =
            (((tri.max.x - grid.min.x) / voxel_mm).ceil() as isize + 1).min(nx as isize - 1) as usize;
        let min_iy = (((tri.min.y - grid.min.y) / voxel_mm).floor() as isize - 1).max(0) as usize;
        let max_iy =
            (((tri.max.y - grid.min.y) / voxel_mm).ceil() as isize + 1).min(ny as isize - 1) as usize;
        let min_iz = (((tri.min.z - grid.min.z) / voxel_mm).floor() as isize - 1).max(0) as usize;
        let max_iz =
            (((tri.max.z - grid.min.z) / voxel_mm).ceil() as isize + 1).min(nz as isize - 1) as usize;

        for z in min_iz..=max_iz {
            for y in min_iy..=max_iy {
                for x in min_ix..=max_ix {
                    let p = grid.center_world(x, y, z);
                    let d = point_triangle_distance(p, tri.a, tri.b, tri.c);
                    if d <= voxel_diag_half {
                        let i = grid.idx(x, y, z);
                        surface[i] = true;
                        if d < band_d[i] {
                            band_d[i] = d;
                            band_tri[i] = ti as u32;
                        }
                    }
                }
            }
        }
    }
    drop(band_d);

    // Outside flood-fill through non-surface voxels.
    let mut outside = vec![false; n];
    let mut q = VecDeque::<(usize, usize, usize)>::new();
    let mut push_seed = |x: usize, y: usize, z: usize| {
        let i = grid.idx(x, y, z);
        if surface[i] || outside[i] {
            return;
        }
        outside[i] = true;
        q.push_back((x, y, z));
    };
    for x in 0..nx {
        for y in 0..ny {
            push_seed(x, y, 0);
            push_seed(x, y, nz - 1);
        }
    }
    for x in 0..nx {
        for z in 0..nz {
            push_seed(x, 0, z);
            push_seed(x, ny - 1, z);
        }
    }
    for y in 0..ny {
        for z in 0..nz {
            push_seed(0, y, z);
            push_seed(nx - 1, y, z);
        }
    }
    while let Some((x, y, z)) = q.pop_front() {
        for (dx, dy, dz) in N6 {
            let (nx_i, ny_i, nz_i) = (x as isize + dx, y as isize + dy, z as isize + dz);
            if !grid.in_bounds(nx_i, ny_i, nz_i) {
                continue;
            }
            let (ux, uy, uz) = (nx_i as usize, ny_i as usize, nz_i as usize);
            let i = grid.idx(ux, uy, uz);
            if surface[i] || outside[i] {
                continue;
            }
            outside[i] = true;
            q.push_back((ux, uy, uz));
        }
    }

    // Fill interior = !outside. This includes the surface layer itself.
    let mut solid: Vec<bool> = outside.iter().map(|o| !*o).collect();
    drop(outside);

    // Flood-fill alone treats sealed air pockets in already-hollow source
    // shells as "solid". Classify only the non-surface components with parity
    // so nested/smushed shells preserve their existing cavities without paying
    // for a parity test on every occupied voxel.
    refine_non_surface_solid_components_with_parity(grid, &surface, &mut solid, mesh);
    let source_void_components = label_void_components(grid, &solid);
    let occupied_voxels = solid.iter().filter(|v| **v).count();

    // Shell distance: closest-point propagation (vector distance transform).
    //
    // Earlier versions seeded every band voxel with distance 0 and summed
    // 26-neighbour chamfer weights (1, √2, √3). That had two systematic
    // errors: the zero level sat on band voxel centres, between −0.13 and
    // +0.87 voxel away from the real surface (walls came out up to ~0.9 voxel
    // too thick, or 0.13 voxel too thin), and the chamfer metric
    // overestimates Euclidean distance by up to 12.8 % (not "~2 %"), which
    // made walls up to 11 % too thin at concave outer edges and on oblique
    // faces. Here every band voxel carries the closest point on its nearest
    // triangle, each sweep hands that point on to neighbours, and the
    // distance is always measured from the voxel centre to an actual surface
    // point — so it never underestimates and is within a small fraction of
    // a voxel of the true distance. The minimum wall is still enforced on
    // the final cavity mesh (`enforce_minimum_cavity_wall`).
    let mut seed_points: Vec<Vec3> = Vec::new();
    let mut nearest = vec![NO_SEED; n];
    let mut d2 = vec![f32::INFINITY; n];
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                let i = grid.idx(x, y, z);
                if !(solid[i] && surface[i]) || band_tri[i] == NO_SEED {
                    continue;
                }
                let tri = &tri_cache[band_tri[i] as usize];
                let c = grid.center_world(x, y, z);
                let cp = crate::core::bvh::closest_point_on_triangle(c, tri.a, tri.b, tri.c);
                let delta = c.sub(cp);
                nearest[i] = seed_points.len() as u32;
                d2[i] = delta.dot(delta);
                seed_points.push(cp);
            }
        }
    }
    drop(band_tri);

    let relax = |x: usize,
                 y: usize,
                 z: usize,
                 offsets: &[((isize, isize, isize), f32); 13],
                 nearest: &mut [u32],
                 d2: &mut [f32]| {
        let i = grid.idx(x, y, z);
        if !solid[i] {
            return;
        }
        let c = grid.center_world(x, y, z);
        let mut best = d2[i];
        let mut best_seed = nearest[i];
        for &((dx, dy, dz), _) in offsets {
            let (nx_i, ny_i, nz_i) = (x as isize + dx, y as isize + dy, z as isize + dz);
            if !grid.in_bounds(nx_i, ny_i, nz_i) {
                continue;
            }
            let ni = grid.idx(nx_i as usize, ny_i as usize, nz_i as usize);
            let s = nearest[ni];
            if !solid[ni] || s == NO_SEED || s == best_seed {
                continue;
            }
            let delta = c.sub(seed_points[s as usize]);
            let cand = delta.dot(delta);
            if cand < best {
                best = cand;
                best_seed = s;
            }
        }
        d2[i] = best;
        nearest[i] = best_seed;
    };
    // Two forward/backward rounds: the second catches the few voxels whose
    // nearest point arrives only along a path the first scan order missed.
    for _ in 0..2 {
        for z in 0..nz {
            for y in 0..ny {
                for x in 0..nx {
                    relax(x, y, z, &SHELL_DIST_FORWARD, &mut nearest, &mut d2);
                }
            }
        }
        for z in (0..nz).rev() {
            for y in (0..ny).rev() {
                for x in (0..nx).rev() {
                    relax(x, y, z, &SHELL_DIST_BACKWARD, &mut nearest, &mut d2);
                }
            }
        }
    }

    let inv_voxel = 1.0 / voxel_mm;
    let dist: Vec<f32> = d2
        .iter()
        .zip(solid.iter())
        .map(|(&dd, &is_solid)| {
            if is_solid && dd.is_finite() {
                dd.sqrt() * inv_voxel
            } else {
                f32::INFINITY
            }
        })
        .collect();

    ShellField {
        solid,
        dist,
        source_void_components,
        occupied_voxels,
    }
}

pub fn hollow_voxel(mut mesh: IndexedMesh, options: &HollowOptions) -> HollowOutcome {
    // Apply rotation so the voxel grid aligns with the rotated model.
    let is_identity = options.rotation_quat[0] == 0.0
        && options.rotation_quat[1] == 0.0
        && options.rotation_quat[2] == 0.0;
    if !is_identity {
        for p in &mut mesh.positions {
            *p = p.rotate_by_quat(options.rotation_quat);
        }
    }

    let source_triangle_count = mesh.triangle_count();
    if source_triangle_count == 0 || mesh.positions.is_empty() {
        return HollowOutcome {
            mesh,
            cavity_mesh: None,
            preview_infill_mesh: None,
            removed_voxel_centers: Vec::new(),
            removed_voxel_indices: Vec::new(),
            blocked_voxel_centers: Vec::new(),
            blocked_voxel_indices: Vec::new(),
            report: HollowReport {
                mode: options.mode,
                voxel_resolution: options.voxel_resolution,
                voxel_size_mm: 0.0,
                shell_thickness_mm: options.shell_thickness_mm,
                source_triangle_count,
                output_triangle_count: source_triangle_count,
                grid_size: [0, 0, 0],
                occupied_voxels: 0,
                shell_voxels: 0,
                removed_voxels: 0,
                open_face: None,
            },
        };
    }

    // Open face: hollow closed first, then cut the opening (`open_hollow_face`).
    let requested_options = options;
    let closed_options = closed_options_for_open_face(options);
    let options = closed_options.as_ref().unwrap_or(options);

    let source_bbox = mesh.bbox();
    let diag = source_bbox.max.sub(source_bbox.min);
    let max_extent = diag.x.max(diag.y).max(diag.z).max(1e-3);
    let resolution = options.voxel_resolution.clamp(24, 192) as f32;
    let voxel_mm = (max_extent / resolution).max(0.05);
    let shell_voxels = (options.shell_thickness_mm.max(0.2) / voxel_mm).ceil() as i32;
    let shell_voxels = shell_voxels.max(1);
    // Same profile selection as `HollowSession::run`: from the exact shell
    // thickness in voxels, not the ceiling. The ceiling used to switch the
    // one-shot path (slice preparation) to a heavier smoothing profile than
    // the session path (panel apply), so the two produced different walls.
    let smoothing_profile = effective_internal_cavity_smoothing_profile(
        options.shell_thickness_mm,
        options.smooth_internal_surfaces,
        options.shell_thickness_mm.max(0.2) / voxel_mm,
    );

    // Pad by 1 voxel so outside flood-fill has a guaranteed margin.
    let padded_min = source_bbox.min.sub(Vec3::new(voxel_mm, voxel_mm, voxel_mm));
    let padded_max = source_bbox.max.add(Vec3::new(voxel_mm, voxel_mm, voxel_mm));
    let padded = Aabb {
        min: padded_min,
        max: padded_max,
    };

    let size = padded.max.sub(padded.min);
    let nx = ((size.x / voxel_mm).ceil() as usize).max(4);
    let ny = ((size.y / voxel_mm).ceil() as usize).max(4);
    let nz = ((size.z / voxel_mm).ceil() as usize).max(4);

    let grid = GridSpec {
        nx,
        ny,
        nz,
        voxel_mm,
        min: padded.min,
    };

    let ShellField {
        solid,
        dist,
        source_void_components,
        occupied_voxels,
    } = build_shell_field(&mesh, &grid);

    // Shell-membership threshold in voxel units (exact float, not ceiling-rounded).
    let shell_voxels_f = options.shell_thickness_mm.max(0.2) / voxel_mm;

    let mut keep = vec![false; nx * ny * nz];
    let mut kept_shell = 0usize;
    for i in 0..keep.len() {
        if solid[i] && dist[i] <= shell_voxels_f {
            keep[i] = true;
            kept_shell += 1;
        }
    }

    // Preserve separator voxels that sit between different source void
    // regions (outside or pre-existing enclosed cavities). This prevents the
    // generated cavity from "punching through" shell walls in multi-shell
    // source meshes when voxelization under-resolves nearby sheets.
    preserve_source_void_separators(&grid, &solid, &source_void_components, &mut keep);

    // Optional drain holes for cavity mode.
    if matches!(options.mode, HollowMode::Cavity) && !options.drain_holes.is_empty() {
        for hole in &options.drain_holes {
            apply_drain_hole_corridor(&grid, &mut keep, hole, &source_bbox, voxel_mm);
        }
    }

    // Shell-open-face mode removes the selected exterior face cap through at
    // least shell thickness depth.
    if matches!(options.mode, HollowMode::ShellOpenFace) {
        let depth = shell_voxels.max(1) as usize;
        for z in 0..nz {
            for y in 0..ny {
                for x in 0..nx {
                    let remove = match options.open_face {
                        OpenFace::XMin => x < depth,
                        OpenFace::XMax => x + depth >= nx,
                        OpenFace::YMin => y < depth,
                        OpenFace::YMax => y + depth >= ny,
                        OpenFace::ZMin => z < depth,
                        OpenFace::ZMax => z + depth >= nz,
                    };
                    if remove {
                        keep[grid.idx(x, y, z)] = false;
                    }
                }
            }
        }
    }

    // Optional voxel-level chamfering on cavity boundaries to turn hard
    // orthogonal internal steps into printable ~45° transitions.
    if options.internal_chamfer_passes > 0 && !options.smooth_internal_surfaces {
        let passes = effective_internal_cavity_chamfer_passes(
            options.shell_thickness_mm,
            shell_voxels_f,
            options.internal_chamfer_passes,
        );
        for _ in 0..passes {
            apply_internal_cavity_chamfer_pass(&grid, &solid, &mut keep, &dist, shell_voxels_f);
        }
        if passes > 0 {
            preserve_source_void_separators(&grid, &solid, &source_void_components, &mut keep);
        }
    }

    // In cavity mode, keep exactly one connected interior cavity.
    // Any disconnected pockets are filled back to solid instead of tunneling
    // between them, which preserves minimum shell thickness guarantees.
    if matches!(options.mode, HollowMode::Cavity) {
        retain_largest_connected_cavity_component(&grid, &solid, &mut keep);
    }

    for &blocked_index in &options.blocked_voxel_indices {
        if blocked_index < keep.len() && solid[blocked_index] {
            keep[blocked_index] = true;
        }
    }

    let removed_voxels = occupied_voxels.saturating_sub(keep.iter().filter(|v| **v).count());

    #[cfg_attr(not(feature = "manifold"), allow(unused_mut))]
    let mut open_face_report = None;
    let (mut out_mesh, cavity_mesh) = if options.preview_voxel_spheres {
        // Sphere preview: skip the expensive mesh building entirely.
        // The frontend will render spheres at removed_voxel_centers instead.
        (mesh.clone(), IndexedMesh::default())
    } else {
        let (out, cavity, cavity_wall_score) = build_hollow_output_mesh(
            &mesh,
            &source_bbox,
            &grid,
            &solid,
            &dist,
            &keep,
            options,
            shell_voxels_f,
            smoothing_profile,
        );
        #[cfg(not(feature = "manifold"))]
        let _ = cavity_wall_score;
        #[cfg(feature = "manifold")]
        let (out, cavity) = finalize_hollow_output_mesh_for_manifold(
            &mesh,
            &source_bbox,
            &grid,
            &solid,
            &dist,
            &keep,
            options,
            shell_voxels_f,
            smoothing_profile,
            out,
            cavity,
            cavity_wall_score,
        );
        #[cfg(feature = "manifold")]
        let (out, cavity) = if closed_options.is_some() && !options.preview_cavity_only {
            let (out, cavity, report) =
                open_hollow_face(&mesh, requested_options, voxel_mm, out, cavity);
            open_face_report = Some(report);
            (out, cavity)
        } else {
            (out, cavity)
        };
        (out, cavity)
    };
    let output_triangle_count = out_mesh.triangle_count();
    let mut maybe_cavity = if cavity_mesh.triangles.is_empty() {
        None
    } else {
        Some(cavity_mesh)
    };
    let mut preview_infill_mesh =
        if options.preview_cavity_only && matches!(options.mode, HollowMode::Infill) {
            let mesh = build_smooth_infill_mesh(
                &source_bbox,
                &grid,
                &solid,
                &keep,
                options.infill_mode,
                options.infill_cell_mm,
                options.infill_beam_radius_mm,
            );
            if mesh.triangles.is_empty() {
                None
            } else {
                Some(mesh)
            }
        } else {
            None
        };
    let mut removed_voxel_centers = collect_removed_voxel_centers(&grid, &solid, &keep);
    let removed_voxel_indices = collect_removed_voxel_indices(&grid, &solid, &keep);
    let (mut blocked_voxel_centers, accepted_blocked_voxel_indices) =
        collect_blocked_voxel_data(&grid, &solid, &options.blocked_voxel_indices);

    // Unrotate all outputs so DragonFruit's own (unrotated) geometry stays in
    // sync with what Rust produces.
    if !is_identity {
        let inv_quat = [
            -options.rotation_quat[0],
            -options.rotation_quat[1],
            -options.rotation_quat[2],
            options.rotation_quat[3],
        ];
        for p in &mut out_mesh.positions {
            *p = p.rotate_by_quat(inv_quat);
        }
        if let Some(ref mut cm) = maybe_cavity {
            for p in &mut cm.positions {
                *p = p.rotate_by_quat(inv_quat);
            }
        }
        if let Some(ref mut im) = preview_infill_mesh {
            for p in &mut im.positions {
                *p = p.rotate_by_quat(inv_quat);
            }
        }
        for chunk in removed_voxel_centers.chunks_exact_mut(3) {
            let v = Vec3::new(chunk[0], chunk[1], chunk[2]).rotate_by_quat(inv_quat);
            chunk[0] = v.x;
            chunk[1] = v.y;
            chunk[2] = v.z;
        }
        for chunk in blocked_voxel_centers.chunks_exact_mut(3) {
            let v = Vec3::new(chunk[0], chunk[1], chunk[2]).rotate_by_quat(inv_quat);
            chunk[0] = v.x;
            chunk[1] = v.y;
            chunk[2] = v.z;
        }
    }

    HollowOutcome {
        mesh: out_mesh,
        cavity_mesh: maybe_cavity,
        preview_infill_mesh,
        removed_voxel_centers,
        removed_voxel_indices,
        blocked_voxel_centers,
        blocked_voxel_indices: accepted_blocked_voxel_indices,
        report: HollowReport {
            mode: requested_options.mode,
            voxel_resolution: options.voxel_resolution,
            voxel_size_mm: voxel_mm,
            shell_thickness_mm: options.shell_thickness_mm,
            source_triangle_count,
            output_triangle_count,
            grid_size: [nx, ny, nz],
            occupied_voxels,
            shell_voxels: kept_shell,
            removed_voxels,
            open_face: open_face_report,
        },
    }
}

impl HollowSession {
    pub fn new(mesh: IndexedMesh, voxel_resolution: u16) -> Self {
        Self::with_rotation(mesh, voxel_resolution, [0.0, 0.0, 0.0, 1.0])
    }

    pub fn with_rotation(
        mut mesh: IndexedMesh,
        voxel_resolution: u16,
        rotation_quat: [f32; 4],
    ) -> Self {
        // Apply rotation to mesh positions so the voxel grid aligns with the
        // rotated model. The output will be unrotated before returning.
        let is_identity =
            rotation_quat[0] == 0.0 && rotation_quat[1] == 0.0 && rotation_quat[2] == 0.0;
        if !is_identity {
            for p in &mut mesh.positions {
                *p = p.rotate_by_quat(rotation_quat);
            }
        }

        let source_triangle_count = mesh.triangle_count();
        let source_bbox = mesh.bbox();
        let diag = source_bbox.max.sub(source_bbox.min);
        let max_extent = diag.x.max(diag.y).max(diag.z).max(1e-3);
        let resolution = voxel_resolution.clamp(24, 192) as f32;
        let voxel_mm = (max_extent / resolution).max(0.05);

        let padded_min = source_bbox.min.sub(Vec3::new(voxel_mm, voxel_mm, voxel_mm));
        let padded_max = source_bbox.max.add(Vec3::new(voxel_mm, voxel_mm, voxel_mm));
        let padded = Aabb {
            min: padded_min,
            max: padded_max,
        };

        let size = padded.max.sub(padded.min);
        let nx = ((size.x / voxel_mm).ceil() as usize).max(4);
        let ny = ((size.y / voxel_mm).ceil() as usize).max(4);
        let nz = ((size.z / voxel_mm).ceil() as usize).max(4);

        let grid = GridSpec {
            nx,
            ny,
            nz,
            voxel_mm,
            min: padded.min,
        };

        let ShellField {
            solid,
            dist,
            source_void_components,
            occupied_voxels,
        } = build_shell_field(&mesh, &grid);

        Self {
            source_mesh: mesh,
            source_bbox,
            grid,
            solid,
            dist,
            source_void_components,
            source_triangle_count,
            occupied_voxels,
            voxel_resolution,
            rotation_quat,
        }
    }

    pub fn voxel_resolution(&self) -> u16 {
        self.voxel_resolution
    }

    /// The rotation quaternion used when creating this session.
    pub fn rotation_quat(&self) -> [f32; 4] {
        self.rotation_quat
    }

    /// Recomputes the `keep` mask (which solid voxels remain material after
    /// hollowing) for `options`, plus the count of voxels retained by the
    /// initial shell-distance pass (`kept_shell`, reported as `shell_voxels`).
    ///
    /// This is the single source of truth for the keep mask: `run()` consumes
    /// it to build the output mesh, and `select_removed_voxels_in_polygon`
    /// consumes it so lasso selection sees the exact same cavity
    /// (`removed = solid && !keep`) the preview was built from. Keeping one
    /// implementation is what prevents projection/selection drift.
    fn compute_keep_mask(&self, options: &HollowOptions) -> (Vec<bool>, usize) {
        let shell_voxels = (options.shell_thickness_mm.max(0.2) / self.grid.voxel_mm).ceil() as i32;
        let shell_voxels = shell_voxels.max(1);
        let shell_voxels_f = options.shell_thickness_mm.max(0.2) / self.grid.voxel_mm;

        let mut keep = vec![false; self.solid.len()];
        let mut kept_shell = 0usize;
        for i in 0..keep.len() {
            if self.solid[i] && self.dist[i] <= shell_voxels_f {
                keep[i] = true;
                kept_shell += 1;
            }
        }

        preserve_source_void_separators(
            &self.grid,
            &self.solid,
            &self.source_void_components,
            &mut keep,
        );

        if matches!(options.mode, HollowMode::Cavity) && !options.drain_holes.is_empty() {
            for hole in &options.drain_holes {
                apply_drain_hole_corridor(
                    &self.grid,
                    &mut keep,
                    hole,
                    &self.source_bbox,
                    self.grid.voxel_mm,
                );
            }
        }

        if matches!(options.mode, HollowMode::ShellOpenFace) {
            let depth = shell_voxels.max(1) as usize;
            for z in 0..self.grid.nz {
                for y in 0..self.grid.ny {
                    for x in 0..self.grid.nx {
                        let remove = match options.open_face {
                            OpenFace::XMin => x < depth,
                            OpenFace::XMax => x + depth >= self.grid.nx,
                            OpenFace::YMin => y < depth,
                            OpenFace::YMax => y + depth >= self.grid.ny,
                            OpenFace::ZMin => z < depth,
                            OpenFace::ZMax => z + depth >= self.grid.nz,
                        };
                        if remove {
                            keep[self.grid.idx(x, y, z)] = false;
                        }
                    }
                }
            }
        }

        if options.internal_chamfer_passes > 0 && !options.smooth_internal_surfaces {
            let passes = effective_internal_cavity_chamfer_passes(
                options.shell_thickness_mm,
                shell_voxels_f,
                options.internal_chamfer_passes,
            );
            for _ in 0..passes {
                apply_internal_cavity_chamfer_pass(
                    &self.grid,
                    &self.solid,
                    &mut keep,
                    &self.dist,
                    shell_voxels_f,
                );
            }
            if passes > 0 {
                preserve_source_void_separators(
                    &self.grid,
                    &self.solid,
                    &self.source_void_components,
                    &mut keep,
                );
            }
        }

        if matches!(options.mode, HollowMode::Cavity) {
            retain_largest_connected_cavity_component(&self.grid, &self.solid, &mut keep);
        }

        for &blocked_index in &options.blocked_voxel_indices {
            if blocked_index < keep.len() && self.solid[blocked_index] {
                keep[blocked_index] = true;
            }
        }

        (keep, kept_shell)
    }

    /// Lasso selection over the FULL through-depth cavity, computed Rust-side
    /// so it is immune to the boundary filter and viewport cap that narrow the
    /// exported/rendered voxel subset. Returns the grid indices of every
    /// removed (cavity) voxel whose projected screen point falls inside
    /// `polygon` (container-pixel space). See the free `select_removed_voxels_in_polygon`
    /// for the projection math, which is a 1:1 port of the frontend loop.
    #[allow(clippy::too_many_arguments)]
    pub fn select_removed_voxels_in_polygon(
        &self,
        options: &HollowOptions,
        polygon: &[[f32; 2]],
        view_proj: &[f32; 16],
        rect_w: f32,
        rect_h: f32,
        geom_center: Vec3,
        scale: Vec3,
        model_quat: [f32; 4],
        position: Vec3,
    ) -> Vec<u32> {
        // Same cavity as `run` (closed for an open face, see there).
        let closed_options = closed_options_for_open_face(options);
        let options = closed_options.as_ref().unwrap_or(options);
        let (keep, _kept_shell) = self.compute_keep_mask(options);
        select_removed_voxels_in_polygon(
            &self.grid,
            &self.solid,
            &keep,
            self.rotation_quat,
            polygon,
            view_proj,
            rect_w,
            rect_h,
            geom_center,
            scale,
            model_quat,
            position,
        )
    }

    pub fn run(&self, options: &HollowOptions) -> HollowOutcome {
        // Open face: hollow closed first, then cut the opening (`open_hollow_face`).
        let requested_options = options;
        let closed_options = closed_options_for_open_face(options);
        let options = closed_options.as_ref().unwrap_or(options);
        let shell_voxels_f = options.shell_thickness_mm.max(0.2) / self.grid.voxel_mm;
        let smoothing_profile = effective_internal_cavity_smoothing_profile(
            options.shell_thickness_mm,
            options.smooth_internal_surfaces,
            shell_voxels_f,
        );

        let (keep, kept_shell) = self.compute_keep_mask(options);

        let removed_voxels = self
            .occupied_voxels
            .saturating_sub(keep.iter().filter(|v| **v).count());
        #[cfg_attr(not(feature = "manifold"), allow(unused_mut))]
        let mut open_face_report = None;
        let (mut out_mesh, cavity_mesh) = if options.preview_voxel_spheres {
            // Sphere preview: skip the expensive mesh building entirely.
            (self.source_mesh.clone(), IndexedMesh::default())
        } else {
            let (out, cavity, cavity_wall_score) = build_hollow_output_mesh(
                &self.source_mesh,
                &self.source_bbox,
                &self.grid,
                &self.solid,
                &self.dist,
                &keep,
                options,
                shell_voxels_f,
                smoothing_profile,
            );
            #[cfg(not(feature = "manifold"))]
            let _ = cavity_wall_score;
            #[cfg(feature = "manifold")]
            let (out, cavity) = finalize_hollow_output_mesh_for_manifold(
                &self.source_mesh,
                &self.source_bbox,
                &self.grid,
                &self.solid,
                &self.dist,
                &keep,
                options,
                shell_voxels_f,
                smoothing_profile,
                out,
                cavity,
                cavity_wall_score,
            );
            #[cfg(feature = "manifold")]
            let (out, cavity) = if closed_options.is_some() && !options.preview_cavity_only {
                let (out, cavity, report) = open_hollow_face(
                    &self.source_mesh,
                    requested_options,
                    self.grid.voxel_mm,
                    out,
                    cavity,
                );
                open_face_report = Some(report);
                (out, cavity)
            } else {
                (out, cavity)
            };
            (out, cavity)
        };
        let output_triangle_count = out_mesh.triangle_count();
        let mut maybe_cavity = if cavity_mesh.triangles.is_empty() {
            None
        } else {
            Some(cavity_mesh)
        };
        let mut preview_infill_mesh =
            if options.preview_cavity_only && matches!(options.mode, HollowMode::Infill) {
                let mesh = build_smooth_infill_mesh(
                    &self.source_bbox,
                    &self.grid,
                    &self.solid,
                    &keep,
                    options.infill_mode,
                    options.infill_cell_mm,
                    options.infill_beam_radius_mm,
                );
                if mesh.triangles.is_empty() {
                    None
                } else {
                    Some(mesh)
                }
            } else {
                None
            };
        let mut removed_voxel_centers =
            collect_removed_voxel_centers(&self.grid, &self.solid, &keep);
        let removed_voxel_indices = collect_removed_voxel_indices(&self.grid, &self.solid, &keep);
        let (mut blocked_voxel_centers, accepted_blocked_voxel_indices) =
            collect_blocked_voxel_data(&self.grid, &self.solid, &options.blocked_voxel_indices);

        // Unrotate all outputs so DragonFruit's own (unrotated) geometry
        // stays in sync with what Rust produces.
        let inv_quat = [
            -self.rotation_quat[0],
            -self.rotation_quat[1],
            -self.rotation_quat[2],
            self.rotation_quat[3],
        ];
        let is_identity = self.rotation_quat[0] == 0.0
            && self.rotation_quat[1] == 0.0
            && self.rotation_quat[2] == 0.0;
        if !is_identity {
            for p in &mut out_mesh.positions {
                *p = p.rotate_by_quat(inv_quat);
            }
            if let Some(ref mut cm) = maybe_cavity {
                for p in &mut cm.positions {
                    *p = p.rotate_by_quat(inv_quat);
                }
            }
            if let Some(ref mut im) = preview_infill_mesh {
                for p in &mut im.positions {
                    *p = p.rotate_by_quat(inv_quat);
                }
            }
            for chunk in removed_voxel_centers.chunks_exact_mut(3) {
                let v = Vec3::new(chunk[0], chunk[1], chunk[2]).rotate_by_quat(inv_quat);
                chunk[0] = v.x;
                chunk[1] = v.y;
                chunk[2] = v.z;
            }
            for chunk in blocked_voxel_centers.chunks_exact_mut(3) {
                let v = Vec3::new(chunk[0], chunk[1], chunk[2]).rotate_by_quat(inv_quat);
                chunk[0] = v.x;
                chunk[1] = v.y;
                chunk[2] = v.z;
            }
        }

        HollowOutcome {
            mesh: out_mesh,
            cavity_mesh: maybe_cavity,
            preview_infill_mesh,
            removed_voxel_centers,
            removed_voxel_indices,
            blocked_voxel_centers,
            blocked_voxel_indices: accepted_blocked_voxel_indices,
            report: HollowReport {
                mode: requested_options.mode,
                voxel_resolution: self.voxel_resolution,
                voxel_size_mm: self.grid.voxel_mm,
                shell_thickness_mm: options.shell_thickness_mm,
                source_triangle_count: self.source_triangle_count,
                output_triangle_count,
                grid_size: [self.grid.nx, self.grid.ny, self.grid.nz],
                occupied_voxels: self.occupied_voxels,
                shell_voxels: kept_shell,
                removed_voxels,
                open_face: open_face_report,
            },
        }
    }
}

/// Returns true if the removed voxel at (x, y, z) is adjacent (6-connected)
/// to at least one voxel that is not part of the removed cavity interior -
/// i.e. it is kept material (shell) or genuinely outside the solid volume.
/// Only these "boundary" removed voxels are ever visible in the rendered
/// InstancedMesh preview, since interior removed voxels are fully occluded
/// by the removed voxels surrounding them on all sides.
#[inline]
fn is_removed_voxel_boundary(
    grid: &GridSpec,
    solid: &[bool],
    keep: &[bool],
    x: usize,
    y: usize,
    z: usize,
) -> bool {
    for (dx, dy, dz) in N6 {
        let (nx, ny, nz) = (x as isize + dx, y as isize + dy, z as isize + dz);
        if !grid.in_bounds(nx, ny, nz) {
            // Conservative: treat an out-of-grid neighbor as exposed too.
            // Should not occur in practice given the 1-voxel construction
            // margin, but never hides a genuinely exposed voxel if it did.
            return true;
        }
        let n = grid.idx(nx as usize, ny as usize, nz as usize);
        if !solid[n] || keep[n] {
            // Neighbor is outside the solid mesh, or is kept (shell)
            // material -> this removed voxel sits on the visible cavity wall.
            return true;
        }
    }
    false
}

fn collect_removed_voxel_centers(grid: &GridSpec, solid: &[bool], keep: &[bool]) -> Vec<f32> {
    let mut centers = Vec::new();

    for z in 0..grid.nz {
        for y in 0..grid.ny {
            for x in 0..grid.nx {
                let index = grid.idx(x, y, z);
                if !solid[index] || keep[index] {
                    continue;
                }
                if !is_removed_voxel_boundary(grid, solid, keep, x, y, z) {
                    continue;
                }
                let center = grid.center_world(x, y, z);
                centers.push(center.x);
                centers.push(center.y);
                centers.push(center.z);
            }
        }
    }

    centers
}

fn collect_removed_voxel_indices(grid: &GridSpec, solid: &[bool], keep: &[bool]) -> Vec<u32> {
    let mut indices = Vec::new();

    for z in 0..grid.nz {
        for y in 0..grid.ny {
            for x in 0..grid.nx {
                let index = grid.idx(x, y, z);
                if !solid[index] || keep[index] {
                    continue;
                }
                if !is_removed_voxel_boundary(grid, solid, keep, x, y, z) {
                    continue;
                }
                indices.push(index as u32);
            }
        }
    }

    indices
}

/// Decodes committed blocked-voxel grid indices into world-space centers,
/// mirroring the exact acceptance rule used when the blockers are applied to
/// `keep` (`index` in bounds AND `solid[index]`). Returns centers and the
/// accepted indices in lockstep - entry `i` of the centers always describes
/// `accepted[i]` - so downstream positional mappings can never desync when a
/// stale index is dropped.
fn collect_blocked_voxel_data(
    grid: &GridSpec,
    solid: &[bool],
    blocked_indices: &[usize],
) -> (Vec<f32>, Vec<u32>) {
    let mut centers = Vec::with_capacity(blocked_indices.len() * 3);
    let mut accepted = Vec::with_capacity(blocked_indices.len());
    for &index in blocked_indices {
        if index >= solid.len() || !solid[index] {
            continue;
        }
        let z = index / (grid.nx * grid.ny);
        let yz = index % (grid.nx * grid.ny);
        let y = yz / grid.nx;
        let x = yz % grid.nx;
        let c = grid.center_world(x, y, z);
        centers.push(c.x);
        centers.push(c.y);
        centers.push(c.z);
        accepted.push(index as u32);
    }
    (centers, accepted)
}

/// Ray-casting (even-odd) point-in-polygon test. A 1:1 port of the frontend
/// `pointInPolygon` in `page.tsx` (the lasso resolver), including its
/// `((yj - yi) || 1e-6)` zero-slope guard, so Rust selects exactly the voxels
/// the polygon covers on screen.
#[inline]
fn point_in_polygon(polygon: &[[f32; 2]], x: f32, y: f32) -> bool {
    let mut inside = false;
    let n = polygon.len();
    if n == 0 {
        return false;
    }
    let mut j = n - 1;
    for i in 0..n {
        let xi = polygon[i][0];
        let yi = polygon[i][1];
        let xj = polygon[j][0];
        let yj = polygon[j][1];
        let denom = if (yj - yi) != 0.0 { yj - yi } else { 1e-6 };
        let intersects = ((yi > y) != (yj > y)) && (x < ((xj - xi) * (y - yi)) / denom + xi);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Projects a world point to container-relative pixels, a 1:1 port of
/// `projectWorldPoint`/`projectPointToCanvas` in `SceneCanvas.tsx`.
///
/// `view_proj` is a column-major 4x4 (`camera.projectionMatrix * matrixWorldInverse`,
/// exactly what `Matrix4.toArray()` produces). The clip-space multiply mirrors
/// THREE's `Vector3.applyMatrix4` (which divides by `w`), then the same
/// NDC-finite / `z ∈ [-1, 1]` rejection and pixel mapping
/// (`(ndc.x+1)*0.5*w`, `(1-ndc.y)*0.5*h`) the frontend uses. Returns `None`
/// for any voxel the frontend would have dropped.
#[inline]
fn project_world_to_pixel(
    view_proj: &[f32; 16],
    v: Vec3,
    rect_w: f32,
    rect_h: f32,
) -> Option<(f32, f32)> {
    let m = view_proj;
    // Column-major mat4 * vec4(v, 1): clip[row] = sum_col m[col*4 + row] * v[col].
    let clip_x = m[0] * v.x + m[4] * v.y + m[8] * v.z + m[12];
    let clip_y = m[1] * v.x + m[5] * v.y + m[9] * v.z + m[13];
    let clip_z = m[2] * v.x + m[6] * v.y + m[10] * v.z + m[14];
    let clip_w = m[3] * v.x + m[7] * v.y + m[11] * v.z + m[15];
    if clip_w == 0.0 {
        return None;
    }
    let ndc_x = clip_x / clip_w;
    let ndc_y = clip_y / clip_w;
    let ndc_z = clip_z / clip_w;
    if !ndc_x.is_finite() || !ndc_y.is_finite() || !ndc_z.is_finite() {
        return None;
    }
    if ndc_z < -1.0 || ndc_z > 1.0 {
        return None;
    }
    let px = (ndc_x + 1.0) * 0.5 * rect_w;
    let py = (1.0 - ndc_y) * 0.5 * rect_h;
    Some((px, py))
}

/// Faithful 1:1 Rust port of the frontend lasso loop
/// (`resolveBlockedHollowVoxelMarqueeSelection` in `page.tsx`, per voxel):
///   1. `center` = exported (UNROTATED) voxel center — grid center rotated by
///      `inv(session_rotation_quat)`, matching what the collectors export and
///      what the frontend consumed.
///   2. `local = (center - geom_center) * scale` (component-wise).
///   3. `local = model_quat * local` (`quaternionFromGlobalEuler(rotation)`).
///   4. `world = local + position`.
///   5. project → container pixels, then even-odd point-in-polygon.
///
/// It iterates EVERY removed (cavity) voxel — `solid && !keep` — with NO
/// boundary gate, so the full through-depth column is returned, not just the
/// visible cavity-wall shell. That is the whole point: selection is decoupled
/// from the boundary-filtered / cap-limited rendered subset.
#[allow(clippy::too_many_arguments)]
fn select_removed_voxels_in_polygon(
    grid: &GridSpec,
    solid: &[bool],
    keep: &[bool],
    session_rotation_quat: [f32; 4],
    polygon: &[[f32; 2]],
    view_proj: &[f32; 16],
    rect_w: f32,
    rect_h: f32,
    geom_center: Vec3,
    scale: Vec3,
    model_quat: [f32; 4],
    position: Vec3,
) -> Vec<u32> {
    if polygon.len() < 3 {
        return Vec::new();
    }

    let inv_rotation_quat = [
        -session_rotation_quat[0],
        -session_rotation_quat[1],
        -session_rotation_quat[2],
        session_rotation_quat[3],
    ];
    let rotation_is_identity = session_rotation_quat[0] == 0.0
        && session_rotation_quat[1] == 0.0
        && session_rotation_quat[2] == 0.0;

    let mut selected = Vec::new();
    for z in 0..grid.nz {
        for y in 0..grid.ny {
            for x in 0..grid.nx {
                let index = grid.idx(x, y, z);
                if !solid[index] || keep[index] {
                    continue;
                }

                // (1) Exported-space (unrotated) center, matching the collectors.
                let mut center = grid.center_world(x, y, z);
                if !rotation_is_identity {
                    center = center.rotate_by_quat(inv_rotation_quat);
                }
                // (2) local = (center - geom_center) * scale (component-wise).
                let local = Vec3::new(
                    (center.x - geom_center.x) * scale.x,
                    (center.y - geom_center.y) * scale.y,
                    (center.z - geom_center.z) * scale.z,
                );
                // (3) local = model_quat * local.
                let local = local.rotate_by_quat(model_quat);
                // (4) world = local + position.
                let world = local.add(position);
                // (5) project + point-in-polygon.
                let Some((px, py)) = project_world_to_pixel(view_proj, world, rect_w, rect_h)
                else {
                    continue;
                };
                if point_in_polygon(polygon, px, py) {
                    selected.push(index as u32);
                }
            }
        }
    }

    selected
}

#[cfg(not(feature = "manifold"))]
fn voxel_cavity_boundary_mesh(grid: &GridSpec, solid: &[bool], keep: &[bool]) -> IndexedMesh {
    let mut soup = Vec::<f32>::new();
    soup.reserve(keep.len() / 2 * 36);

    let s = grid.voxel_mm;
    for z in 0..grid.nz {
        for y in 0..grid.ny {
            for x in 0..grid.nx {
                let i = grid.idx(x, y, z);
                if !keep[i] {
                    continue;
                }

                let base = Vec3::new(
                    grid.min.x + x as f32 * s,
                    grid.min.y + y as f32 * s,
                    grid.min.z + z as f32 * s,
                );

                // +X face (only where neighboring voxel is carved interior)
                if is_cavity_neighbor(grid, solid, keep, x as isize + 1, y as isize, z as isize) {
                    emit_quad(
                        &mut soup,
                        Vec3::new(base.x + s, base.y, base.z),
                        Vec3::new(base.x + s, base.y + s, base.z),
                        Vec3::new(base.x + s, base.y + s, base.z + s),
                        Vec3::new(base.x + s, base.y, base.z + s),
                    );
                }

                // -X face
                if is_cavity_neighbor(grid, solid, keep, x as isize - 1, y as isize, z as isize) {
                    emit_quad(
                        &mut soup,
                        Vec3::new(base.x, base.y, base.z),
                        Vec3::new(base.x, base.y, base.z + s),
                        Vec3::new(base.x, base.y + s, base.z + s),
                        Vec3::new(base.x, base.y + s, base.z),
                    );
                }

                // +Y face
                if is_cavity_neighbor(grid, solid, keep, x as isize, y as isize + 1, z as isize) {
                    emit_quad(
                        &mut soup,
                        Vec3::new(base.x, base.y + s, base.z),
                        Vec3::new(base.x, base.y + s, base.z + s),
                        Vec3::new(base.x + s, base.y + s, base.z + s),
                        Vec3::new(base.x + s, base.y + s, base.z),
                    );
                }

                // -Y face
                if is_cavity_neighbor(grid, solid, keep, x as isize, y as isize - 1, z as isize) {
                    emit_quad(
                        &mut soup,
                        Vec3::new(base.x, base.y, base.z),
                        Vec3::new(base.x + s, base.y, base.z),
                        Vec3::new(base.x + s, base.y, base.z + s),
                        Vec3::new(base.x, base.y, base.z + s),
                    );
                }

                // +Z face
                if is_cavity_neighbor(grid, solid, keep, x as isize, y as isize, z as isize + 1) {
                    emit_quad(
                        &mut soup,
                        Vec3::new(base.x, base.y, base.z + s),
                        Vec3::new(base.x + s, base.y, base.z + s),
                        Vec3::new(base.x + s, base.y + s, base.z + s),
                        Vec3::new(base.x, base.y + s, base.z + s),
                    );
                }

                // -Z face
                if is_cavity_neighbor(grid, solid, keep, x as isize, y as isize, z as isize - 1) {
                    emit_quad(
                        &mut soup,
                        Vec3::new(base.x, base.y, base.z),
                        Vec3::new(base.x, base.y + s, base.z),
                        Vec3::new(base.x + s, base.y + s, base.z),
                        Vec3::new(base.x + s, base.y, base.z),
                    );
                }
            }
        }
    }

    IndexedMesh::from_triangle_soup(&soup, 1e-6)
}

const CUBE_CORNERS: [(usize, usize, usize); 8] = [
    (0, 0, 0),
    (1, 0, 0),
    (1, 1, 0),
    (0, 1, 0),
    (0, 0, 1),
    (1, 0, 1),
    (1, 1, 1),
    (0, 1, 1),
];

const TETRAHEDRA_IN_CUBE: [[usize; 4]; 6] = [
    [0, 5, 1, 6],
    [0, 1, 2, 6],
    [0, 2, 3, 6],
    [0, 3, 7, 6],
    [0, 7, 4, 6],
    [0, 4, 5, 6],
];

fn organic_boundary_mesh(
    grid: &GridSpec,
    positive: &[bool],
    negative: &[bool],
    scalar_field: &[f32],
) -> IndexedMesh {
    let mut soup = Vec::<f32>::new();
    let mut corner_pos = [Vec3::ZERO; 8];
    let mut corner_scalar = [0.0f32; 8];
    let mut corner_kept = [false; 8];
    let mut corner_carved = [false; 8];

    for z in 0..grid.nz.saturating_sub(1) {
        for y in 0..grid.ny.saturating_sub(1) {
            for x in 0..grid.nx.saturating_sub(1) {
                let mut has_scalar_positive = false;
                let mut has_scalar_negative = false;

                for (corner_i, &(dx, dy, dz)) in CUBE_CORNERS.iter().enumerate() {
                    let vx = x + dx;
                    let vy = y + dy;
                    let vz = z + dz;
                    let vi = grid.idx(vx, vy, vz);

                    corner_pos[corner_i] = grid.center_world(vx, vy, vz);
                    corner_kept[corner_i] = positive[vi];
                    corner_carved[corner_i] = negative[vi];
                    corner_scalar[corner_i] = scalar_field[vi];
                    if corner_kept[corner_i] || corner_carved[corner_i] {
                        if corner_scalar[corner_i] >= 0.0 {
                            has_scalar_positive = true;
                        } else {
                            has_scalar_negative = true;
                        }
                    }
                }

                // Scalar-sign-only gate: cubes whose classified corners all
                // share one scalar sign contain no isosurface. (Cubes with
                // only a hard-label crossing were exactly the shard
                // generators removed by the 2026-07-12 audit fix.)
                if !(has_scalar_positive && has_scalar_negative) {
                    continue;
                }

                for tet in TETRAHEDRA_IN_CUBE {
                    polygonize_cavity_tetrahedron(
                        &mut soup,
                        tet,
                        &corner_pos,
                        &corner_scalar,
                        &corner_kept,
                        &corner_carved,
                    );
                }
            }
        }
    }

    IndexedMesh::from_triangle_soup(&soup, 1e-6)
}

fn build_smoothed_cavity_scalar_field(
    grid: &GridSpec,
    solid: &[bool],
    keep: &[bool],
    dist: &[f32],
    shell_voxels_f: f32,
    smoothing_iterations: usize,
) -> Vec<f32> {
    let exterior_value = -2.5f32;
    let active_band_voxels = 4.5f32;
    let mut field = vec![exterior_value; solid.len()];

    for i in 0..solid.len() {
        if solid[i] {
            let shell_signed = shell_voxels_f - dist[i];
            if keep[i] {
                // Shell-proper voxels keep their natural positive value.
                // Blocked voxels deep in the cavity get a small epsilon so the
                // zero-crossing sits just inside the blocked region and the
                // scalar-field blur can smoothly diffuse it outward.
                field[i] = shell_signed.max(0.05 * shell_voxels_f.max(0.2));
            } else {
                field[i] = shell_signed.min(-0.05 * shell_voxels_f.max(0.2));
            }
        }
    }

    let mut active = vec![false; solid.len()];
    for z in 0..grid.nz {
        for y in 0..grid.ny {
            for x in 0..grid.nx {
                let i = grid.idx(x, y, z);
                if !solid[i] {
                    continue;
                }

                let center = field[i];
                let mut touches_sign_change = false;
                for dz in -1isize..=1 {
                    for dy in -1isize..=1 {
                        for dx in -1isize..=1 {
                            if dx == 0 && dy == 0 && dz == 0 {
                                continue;
                            }
                            let nx_i = x as isize + dx;
                            let ny_i = y as isize + dy;
                            let nz_i = z as isize + dz;
                            if !grid.in_bounds(nx_i, ny_i, nz_i) {
                                continue;
                            }
                            let ni = grid.idx(nx_i as usize, ny_i as usize, nz_i as usize);
                            if !solid[ni] {
                                continue;
                            }
                            if (center >= 0.0) != (field[ni] >= 0.0) {
                                touches_sign_change = true;
                                break;
                            }
                        }
                        if touches_sign_change {
                            break;
                        }
                    }
                    if touches_sign_change {
                        break;
                    }
                }

                if touches_sign_change || center.abs() <= active_band_voxels {
                    active[i] = true;
                }
            }
        }
    }

    // Blurring may round the cavity (raise the field: more material) but must
    // never lower it below the exact shell field: around a concave outer edge
    // the field is a cone (wall − radius) and an averaging blur pulls it
    // down, which moved the cavity wall towards the outer skin.
    let unblurred = field.clone();
    let mut scratch = field.clone();
    for _ in 0..smoothing_iterations {
        for z in 0..grid.nz {
            for y in 0..grid.ny {
                for x in 0..grid.nx {
                    let i = grid.idx(x, y, z);
                    if !active[i] {
                        scratch[i] = field[i];
                        continue;
                    }

                    let mut sum = field[i] * 5.0;
                    let mut weight = 5.0;
                    for dz in -1isize..=1 {
                        for dy in -1isize..=1 {
                            for dx in -1isize..=1 {
                                if dx == 0 && dy == 0 && dz == 0 {
                                    continue;
                                }
                                let nx_i = x as isize + dx;
                                let ny_i = y as isize + dy;
                                let nz_i = z as isize + dz;
                                if !grid.in_bounds(nx_i, ny_i, nz_i) {
                                    continue;
                                }
                                let ni = grid.idx(nx_i as usize, ny_i as usize, nz_i as usize);
                                if !solid[ni] {
                                    continue;
                                }

                                let step = dx.abs() + dy.abs() + dz.abs();
                                let w = match step {
                                    1 => 2.5,
                                    2 => 1.25,
                                    _ => 0.6,
                                };
                                sum += field[ni] * w;
                                weight += w;
                            }
                        }
                    }
                    let blurred = sum / weight;
                    scratch[i] = field[i] * 0.2 + blurred * 0.8;
                }
            }
        }
        std::mem::swap(&mut field, &mut scratch);
    }

    if smoothing_iterations > 0 {
        for (value, &floor) in field.iter_mut().zip(unblurred.iter()) {
            if *value < floor {
                *value = floor;
            }
        }
    }

    // Outer-skin guard: blur must never flip a kept voxel that sits on the
    // model's outer surface (6-adjacent to non-solid space or the grid
    // border) negative — a flip there lets the cavity isosurface exit
    // through the model's outer skin at thin features. Clamp those voxels
    // back to the same positive epsilon floor used at initialization.
    let skin_floor = 0.05 * shell_voxels_f.max(0.2);
    for z in 0..grid.nz {
        for y in 0..grid.ny {
            for x in 0..grid.nx {
                let i = grid.idx(x, y, z);
                if !keep[i] || !solid[i] {
                    continue;
                }
                let mut touches_outside = false;
                for (dx, dy, dz) in N6 {
                    let nx_i = x as isize + dx;
                    let ny_i = y as isize + dy;
                    let nz_i = z as isize + dz;
                    if !grid.in_bounds(nx_i, ny_i, nz_i) {
                        touches_outside = true;
                        break;
                    }
                    let ni = grid.idx(nx_i as usize, ny_i as usize, nz_i as usize);
                    if !solid[ni] {
                        touches_outside = true;
                        break;
                    }
                }
                if touches_outside {
                    field[i] = field[i].max(skin_floor);
                }
            }
        }
    }

    field
}

fn build_hollow_output_mesh(
    source_mesh: &IndexedMesh,
    source_bbox: &Aabb,
    grid: &GridSpec,
    solid: &[bool],
    dist: &[f32],
    keep: &[bool],
    options: &HollowOptions,
    shell_voxels_f: f32,
    smoothing_profile: InternalCavitySmoothingProfile,
) -> (IndexedMesh, IndexedMesh, usize) {
    let (cavity_mesh, cavity_wall_score) = build_cavity_inner_mesh(
        source_mesh,
        source_bbox,
        grid,
        solid,
        dist,
        keep,
        options,
        shell_voxels_f,
        smoothing_profile,
    );
    let out_mesh = if options.preview_cavity_only {
        cavity_mesh.clone()
    } else {
        let filtered_source =
            filter_source_mesh_for_openings(source_mesh, options, source_bbox, grid.voxel_mm);
        merge_meshes(&filtered_source, &cavity_mesh)
    };

    (
        normalize_mesh_for_boolean(out_mesh),
        cavity_mesh,
        cavity_wall_score,
    )
}

/// Build only the internal cavity (+ infill) mesh without the outer shell.
/// This is the portion that depends on the smoothing profile and must be
/// rebuilt on manifold retries. The outer shell is invariant.
fn build_cavity_inner_mesh(
    source_mesh: &IndexedMesh,
    source_bbox: &Aabb,
    grid: &GridSpec,
    solid: &[bool],
    dist: &[f32],
    keep: &[bool],
    options: &HollowOptions,
    shell_voxels_f: f32,
    smoothing_profile: InternalCavitySmoothingProfile,
) -> (IndexedMesh, usize) {
    let cavity_positive = keep.to_vec();
    let cavity_negative: Vec<bool> = solid
        .iter()
        .zip(keep.iter())
        .map(|(is_solid, is_kept)| *is_solid && !*is_kept)
        .collect();

    let cavity_scalar = build_smoothed_cavity_scalar_field(
        grid,
        solid,
        keep,
        dist,
        shell_voxels_f,
        smoothing_profile.scalar_field_blur_iterations,
    );
    let (cavity_mesh, wall_defect_score) =
        // The minimum-wall clamp runs after the weld, so welding cannot move
        // clamped vertices back towards the outer skin.
        drop_open_cavity_fragments(enforce_minimum_cavity_wall(
            stabilize_cavity_mesh_for_boolean(
                smooth_cavity_mesh(
                    organic_boundary_mesh(grid, &cavity_positive, &cavity_negative, &cavity_scalar),
                    grid.voxel_mm,
                    smoothing_profile.taubin_iterations,
                    smoothing_profile.taubin_max_step_scale,
                ),
                grid.voxel_mm,
            ),
            source_mesh,
            source_bbox,
            options,
            grid.voxel_mm,
        ));

    let infill_mesh = if matches!(options.mode, HollowMode::Infill) {
        build_smooth_infill_mesh(
            source_bbox,
            grid,
            solid,
            keep,
            options.infill_mode,
            options.infill_cell_mm,
            options.infill_beam_radius_mm,
        )
    } else {
        IndexedMesh::default()
    };

    // The infill lattice beams are closed tubes by construction; the cavity
    // wall's defect score is the meaningful manifold-failure predictor.
    let combined = if infill_mesh.triangles.is_empty() {
        cavity_mesh
    } else if cavity_mesh.triangles.is_empty() {
        infill_mesh
    } else {
        merge_meshes(&cavity_mesh, &infill_mesh)
    };
    (combined, wall_defect_score)
}

fn polygonize_cavity_tetrahedron(
    soup: &mut Vec<f32>,
    tet: [usize; 4],
    positions: &[Vec3; 8],
    scalar: &[f32; 8],
    kept: &[bool; 8],
    carved: &[bool; 8],
) {
    let tet_edges = [(0usize, 1usize), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)];
    let mut intersections = [Vec3::ZERO; 4];
    let mut intersection_count = 0usize;
    let mut side = [None; 4];
    let mut scalar_positive_count = 0usize;
    let mut scalar_negative_count = 0usize;

    for (local_i, &corner_i) in tet.iter().enumerate() {
        if !(kept[corner_i] || carved[corner_i]) {
            continue;
        }

        let is_positive = scalar[corner_i] >= 0.0;
        side[local_i] = Some(is_positive);
        if is_positive {
            scalar_positive_count += 1;
        } else {
            scalar_negative_count += 1;
        }
    }

    // Contour strictly by the scalar field's sign. The field is initialized
    // with signed epsilon floors that exactly match the hard kept/carved
    // labels (see build_smoothed_cavity_scalar_field), so with blur disabled
    // this is identical to hard-label contouring. With blur enabled the
    // isosurface legitimately migrates off the hard-label boundary; a tet
    // whose classified corners are all one scalar sign simply contains no
    // isosurface and must emit nothing. The previous per-tetrahedron
    // fallback to hard labels in that case emitted detached midpoint "shard"
    // triangles whose borders matched nothing (adjacent tets contoured by
    // the scalar criterion), making the cavity non-manifold by construction
    // and corrupting cross-section stencil parity (2026-07-12 audit).
    if scalar_positive_count == 0 || scalar_negative_count == 0 {
        return;
    }

    for (ea, eb) in tet_edges {
        let ia = tet[ea];
        let ib = tet[eb];
        let Some(a_positive) = side[ea] else {
            continue;
        };
        let Some(b_positive) = side[eb] else {
            continue;
        };

        if a_positive == b_positive {
            continue;
        }

        let pa = positions[ia];
        let pb = positions[ib];
        let va = scalar[ia];
        let vb = scalar[ib];
        let denom = va - vb;
        let t = if denom.abs() <= 1e-6 {
            0.5
        } else {
            (va / denom).clamp(0.0, 1.0)
        };

        intersections[intersection_count] = pa.add(pb.sub(pa).scale(t));
        intersection_count += 1;
    }

    if intersection_count < 3 {
        return;
    }

    let mut positive_centroid = Vec3::ZERO;
    let mut negative_centroid = Vec3::ZERO;
    let mut positive_count = 0usize;
    let mut negative_count = 0usize;
    for (local_i, &corner_i) in tet.iter().enumerate() {
        match side[local_i] {
            Some(true) => {
                positive_centroid = positive_centroid.add(positions[corner_i]);
                positive_count += 1;
            }
            Some(false) => {
                negative_centroid = negative_centroid.add(positions[corner_i]);
                negative_count += 1;
            }
            None => {}
        }
    }

    if positive_count == 0 || negative_count == 0 {
        return;
    }

    positive_centroid = positive_centroid.scale(1.0 / positive_count as f32);
    negative_centroid = negative_centroid.scale(1.0 / negative_count as f32);
    let desired_normal = negative_centroid.sub(positive_centroid);

    if intersection_count == 3 {
        emit_oriented_triangle(
            soup,
            intersections[0],
            intersections[1],
            intersections[2],
            desired_normal,
        );
        return;
    }

    if intersection_count == 4 {
        let center = intersections[0]
            .add(intersections[1])
            .add(intersections[2])
            .add(intersections[3])
            .scale(0.25);

        let mut ordered = [
            intersections[0],
            intersections[1],
            intersections[2],
            intersections[3],
        ];
        sort_points_around_axis(&mut ordered, center, desired_normal);

        emit_oriented_triangle(soup, ordered[0], ordered[1], ordered[2], desired_normal);
        emit_oriented_triangle(soup, ordered[0], ordered[2], ordered[3], desired_normal);
    }
}

fn emit_oriented_triangle(soup: &mut Vec<f32>, a: Vec3, b: Vec3, c: Vec3, desired_normal: Vec3) {
    let normal = b.sub(a).cross(c.sub(a));
    if normal.dot(desired_normal) < 0.0 {
        soup.extend_from_slice(&[a.x, a.y, a.z, c.x, c.y, c.z, b.x, b.y, b.z]);
    } else {
        soup.extend_from_slice(&[a.x, a.y, a.z, b.x, b.y, b.z, c.x, c.y, c.z]);
    }
}

fn sort_points_around_axis(points: &mut [Vec3; 4], center: Vec3, axis: Vec3) {
    let axis = vec3_normalize(axis).unwrap_or(Vec3::new(0.0, 0.0, 1.0));
    let helper = if axis.z.abs() < 0.95 {
        Vec3::new(0.0, 0.0, 1.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let u = vec3_normalize(helper.cross(axis)).unwrap_or(Vec3::new(1.0, 0.0, 0.0));
    let v = vec3_normalize(axis.cross(u)).unwrap_or(Vec3::new(0.0, 1.0, 0.0));

    points.sort_by(|a, b| {
        let da = (*a).sub(center);
        let db = (*b).sub(center);
        let aa = da.dot(v).atan2(da.dot(u));
        let ab = db.dot(v).atan2(db.dot(u));
        aa.total_cmp(&ab)
    });
}

/// Extra distance the minimum-wall clamp adds on top of the shell thickness
/// (f32 rounding and the residual chord after refinement).
const MIN_WALL_MARGIN_MM: f32 = 0.01;

/// Clamp/refine rounds of the minimum-wall pass. The last round only clamps,
/// so every vertex the pass creates or retargets is placed before it returns.
const MIN_WALL_ROUNDS: usize = 6;

/// Shortest cavity edge the minimum-wall refinement still splits, in voxels.
/// The sagitta of such a chord across a wall-radius arc is far below the
/// tolerance, so a deficit left on a shorter edge is not a chord effect and
/// falls back to raising the vertex target.
const MIN_WALL_SPLIT_EDGE_VOXELS: f32 = 0.05;

/// True when `p` lies in a region where the cavity is meant to reach the
/// outside (shell open face, drain-hole corridor). The minimum-wall clamp must
/// leave those vertices alone, or it would close or deform the opening.
fn near_hollow_opening(p: Vec3, options: &HollowOptions, bbox: &Aabb, voxel_mm: f32) -> bool {
    let wall = options.shell_thickness_mm.max(0.2);
    let pad = wall + 2.0 * voxel_mm;
    if matches!(options.mode, HollowMode::ShellOpenFace) {
        let shell_cut_depth = wall.max(voxel_mm * 1.5);
        let to_face = match options.open_face {
            OpenFace::XMin => p.x - bbox.min.x,
            OpenFace::XMax => bbox.max.x - p.x,
            OpenFace::YMin => p.y - bbox.min.y,
            OpenFace::YMax => bbox.max.y - p.y,
            OpenFace::ZMin => p.z - bbox.min.z,
            OpenFace::ZMax => bbox.max.z - p.z,
        };
        // Only the band the opening cuts away (same depth as
        // `filter_source_mesh_for_openings`). The drain-hole `pad` used here
        // before reached wall + 2 voxels deeper, so the side walls up to
        // 5.3 mm below the open face were never clamped (1.88 mm at 2 mm).
        if to_face <= shell_cut_depth {
            return true;
        }
    }
    if matches!(options.mode, HollowMode::Cavity) {
        for hole in &options.drain_holes {
            if hole.center_norm.iter().any(|&c| !(0.0..=1.0).contains(&c)) {
                continue;
            }
            let center = Vec3::new(
                bbox.min.x + (bbox.max.x - bbox.min.x) * hole.center_norm[0],
                bbox.min.y + (bbox.max.y - bbox.min.y) * hole.center_norm[1],
                bbox.min.z + (bbox.max.z - bbox.min.z) * hole.center_norm[2],
            );
            let (axis, length) =
                hole_axis_and_length(hole.direction, hole.center_norm, hole.length_mm, bbox, voxel_mm);
            let r = hole.radius_mm.max(voxel_mm * 0.75) * 1.2 + pad;
            let d = p.sub(center);
            let proj = d.dot(axis);
            if proj < -voxel_mm - pad || proj > length + voxel_mm + pad {
                continue;
            }
            if d.dot(d) - proj * proj <= r * r {
                return true;
            }
        }
    }
    false
}

/// Hard minimum wall: push every cavity vertex that ended up closer than the
/// shell thickness to the source surface back along the direction away from
/// its nearest surface point. Runs after all smoothing, so neither the
/// voxel grid, the scalar blur nor Taubin smoothing can leave a thin spot.
/// Vertices in opening regions (open face, drain-hole corridors) are not
/// moved. A move that would flip an incident triangle is
/// shortened step by step; vertices it cannot place safely are left where
/// they are (the wall measurement shows them).
///
/// Between the vertices (edge midpoints, centroids) the surface can still be
/// too thin where it bends around a concave outer edge: the chord cuts the
/// wall-radius arc. Such edges are split and the new vertex is clamped like
/// any other, so the surface converges to the exact offset. Raising the
/// target of the existing vertices instead (the previous approach) pushed the
/// foot of the arc beyond the adjacent flat offset: under a flat cavity
/// ceiling next to a raised feature it left a lip up to 0.15 mm deep, which
/// the slicer prints as unsupported strips one layer below the ceiling, for
/// any layer phase. Only a deficit that cannot be split (locked vertex, very
/// short edge, vertex budget used up) still raises the target, by the largest
/// single deficit and not by their sum.
fn enforce_minimum_cavity_wall(
    mut cavity: IndexedMesh,
    source: &IndexedMesh,
    bbox: &Aabb,
    options: &HollowOptions,
    voxel_mm: f32,
) -> IndexedMesh {
    use rayon::prelude::*;

    if cavity.triangles.is_empty() || source.triangles.is_empty() {
        return cavity;
    }
    let target = options.shell_thickness_mm.max(0.2) + MIN_WALL_MARGIN_MM;
    // With an open face, the source triangles the opening removes are air:
    // measure the wall against the skin that stays, or the clamp pushes the
    // cavity just below the cut away from the removed cap (tiny islands).
    let open_face_source;
    let source = if matches!(options.mode, HollowMode::ShellOpenFace) {
        open_face_source = filter_source_mesh_for_openings(source, options, bbox, voxel_mm);
        &open_face_source
    } else {
        source
    };
    let bvh = Bvh::build(source);

    // Only opening regions are locked. Open boundary edges elsewhere are
    // hairline cracks that `stabilize_cavity_mesh_for_boolean` welds later;
    // coincident crack vertices get the same target, so they stay weldable.
    let mut locked: Vec<bool> = cavity
        .positions
        .iter()
        .map(|p| near_hollow_opening(*p, options, bbox, voxel_mm))
        .collect();

    // Vertex -> incident triangles, for the flip check.
    let mut incident: Vec<Vec<u32>> = vec![Vec::new(); cavity.positions.len()];
    for (t, tri) in cavity.triangles.iter().enumerate() {
        for &v in tri {
            incident[v as usize].push(t as u32);
        }
    }

    let nearest = |p: Vec3| -> Option<(f32, Vec3, u32)> {
        let (dist2, face) = bvh.nearest_triangle(source, p)?;
        let [a, b, c] = source.tri_positions(face);
        Some((dist2.sqrt(), crate::core::bvh::closest_point_on_triangle(p, a, b, c), face))
    };
    // Shortest distance from `q` to the source, if it is below `limit`
    // (None otherwise). Only faces whose boxes reach into the small query box
    // are looked at, which keeps the per-sample check cheap.
    let distance_below = |q: Vec3, limit: f32| -> Option<f32> {
        let mut bb = Aabb::empty();
        bb.expand(q.sub(Vec3::new(limit, limit, limit)));
        bb.expand(q.add(Vec3::new(limit, limit, limit)));
        let mut best = limit;
        let mut found = false;
        bvh.query_aabb(source, &bb, |f| {
            let [a, b, c] = source.tri_positions(f);
            let d = point_triangle_distance(q, a, b, c);
            if d < best {
                best = d;
                found = true;
            }
        });
        found.then_some(best)
    };
    let mut nv = cavity.positions.len();
    // Per-vertex target: starts at wall + margin; only raised where a deficit
    // between vertices cannot be removed by splitting the edge.
    let mut tgt = vec![target; nv];
    let mut dist: Vec<f32> = (0..nv)
        .into_par_iter()
        .map(|i| nearest(cavity.positions[i]).map(|(d, _, _)| d).unwrap_or(f32::MAX))
        .collect();
    let max_extra = 0.5 * voxel_mm;
    let cluster_eps = 0.05 * voxel_mm;
    let sample_limit = target - MIN_WALL_MARGIN_MM * 0.5;
    let min_split_len = MIN_WALL_SPLIT_EDGE_VOXELS * voxel_mm;
    // Refinement may at most double the vertex count.
    let max_vertices = nv.saturating_mul(2);
    let mut split_edges_total = 0usize;
    let mut raised_vertices_total = 0usize;

    for round in 0..MIN_WALL_ROUNDS {
        // Vertex clamp. A few rounds: pushing away from one face near a
        // concave corner can bring a vertex closer to the other face.
        for _ in 0..4 {
            let proposals: Vec<(usize, Vec3)> = (0..nv)
                .into_par_iter()
                .filter(|&i| !locked[i] && dist[i] < tgt[i] - 1e-4)
                .filter_map(|i| {
                    let p = cavity.positions[i];
                    let (d, cp, _) = nearest(p)?;
                    if d >= tgt[i] - 1e-4 || d <= 1e-6 {
                        return None;
                    }
                    Some((i, cp.add(p.sub(cp).scale(tgt[i] / d))))
                })
                .collect();
            if proposals.is_empty() {
                break;
            }
            let mut moved = Vec::with_capacity(proposals.len());
            for (i, wanted) in proposals {
                let old = cavity.positions[i];
                // Near-coincident neighbours (sliver triangles between them)
                // move rigidly with the vertex, or the sliver would flip.
                let mut group = vec![i];
                for &t in &incident[i] {
                    for &v in &cavity.triangles[t as usize] {
                        let v = v as usize;
                        if v != i
                            && !locked[v]
                            && !group.contains(&v)
                            && cavity.positions[v].sub(old).length() < cluster_eps
                        {
                            group.push(v);
                        }
                    }
                }
                'try_moves: for members in [&group[..1], &group[..]] {
                    for frac in [1.0f32, 0.5, 0.25] {
                        let delta = wanted.sub(old).scale(frac);
                        let shifted = |v: u32| -> Vec3 {
                            let p = cavity.positions[v as usize];
                            if members.contains(&(v as usize)) { p.add(delta) } else { p }
                        };
                        let flips = members.iter().flat_map(|&m| incident[m].iter()).any(|&t| {
                            let tri = cavity.triangles[t as usize];
                            let p = |v: u32| cavity.positions[v as usize];
                            let n_old = p(tri[1]).sub(p(tri[0])).cross(p(tri[2]).sub(p(tri[0])));
                            let n_new = shifted(tri[1]).sub(shifted(tri[0])).cross(shifted(tri[2]).sub(shifted(tri[0])));
                            n_old.dot(n_new) <= 0.0
                        });
                        if !flips {
                            for &m in members {
                                cavity.positions[m] = cavity.positions[m].add(delta);
                                moved.push(m);
                            }
                            break 'try_moves;
                        }
                    }
                    if group.len() == 1 {
                        break;
                    }
                }
            }
            let updated: Vec<(usize, f32)> = moved
                .par_iter()
                .map(|&i| (i, nearest(cavity.positions[i]).map(|(d, _, _)| d).unwrap_or(f32::MAX)))
                .collect();
            if updated.is_empty() {
                break;
            }
            for (i, d) in updated {
                dist[i] = d;
            }
        }
        if round + 1 == MIN_WALL_ROUNDS {
            break;
        }

        // Surface between vertices: edge midpoints and centroids of triangles
        // near the wall limit. Per triangle: deficits of the midpoints of
        // edges 01, 12, 20 and of the centroid (0 = no deficit).
        let near_limit = target + max_extra;
        let deficient: Vec<(usize, [f32; 4])> = cavity
            .triangles
            .par_iter()
            .enumerate()
            .filter(|(_, tri)| tri.iter().any(|&v| dist[v as usize] < near_limit && !locked[v as usize]))
            .filter_map(|(t, tri)| {
                let p = [
                    cavity.positions[tri[0] as usize],
                    cavity.positions[tri[1] as usize],
                    cavity.positions[tri[2] as usize],
                ];
                let samples = [
                    p[0].add(p[1]).scale(0.5),
                    p[1].add(p[2]).scale(0.5),
                    p[2].add(p[0]).scale(0.5),
                    p[0].add(p[1]).add(p[2]).scale(1.0 / 3.0),
                ];
                let mut deficits = [0.0f32; 4];
                for (k, q) in samples.into_iter().enumerate() {
                    if let Some(d) = distance_below(q, sample_limit) {
                        deficits[k] = (sample_limit - d).max(0.0);
                    }
                }
                deficits.iter().any(|&d| d > 0.0).then_some((t, deficits))
            })
            .collect();
        if deficient.is_empty() {
            break;
        }

        // An edge is affected by its own midpoint and by the centroid of a
        // triangle it bounds. Split it when possible, else raise the targets
        // of its unlocked end vertices.
        let classify = |allow_split: bool| -> (Vec<(u32, u32)>, Vec<(u32, f32)>) {
            let mut split = Vec::new();
            let mut raise = Vec::new();
            for (t, deficits) in &deficient {
                let tri = cavity.triangles[*t];
                for (k, (a, b)) in [(0usize, 1usize), (1, 2), (2, 0)].into_iter().enumerate() {
                    let deficit = deficits[k].max(deficits[3]);
                    if deficit <= 0.0 {
                        continue;
                    }
                    let (va, vb) = (tri[a], tri[b]);
                    let (pa, pb) = (cavity.positions[va as usize], cavity.positions[vb as usize]);
                    let splittable = allow_split
                        && !locked[va as usize]
                        && !locked[vb as usize]
                        && pb.sub(pa).length() >= min_split_len
                        && !near_hollow_opening(pa.add(pb).scale(0.5), options, bbox, voxel_mm);
                    if splittable {
                        split.push((va.min(vb), va.max(vb)));
                    } else {
                        for v in [va, vb] {
                            if !locked[v as usize] {
                                raise.push((v, deficit + 1e-3));
                            }
                        }
                    }
                }
            }
            split.sort_unstable();
            split.dedup();
            (split, raise)
        };
        let (mut split, mut raise) = classify(true);
        if nv + split.len() > max_vertices {
            (split, raise) = classify(false);
        }

        // Fallback: raise by the largest single deficit of the vertex.
        if !raise.is_empty() {
            let mut extra = vec![0.0f32; nv];
            for (v, e) in raise {
                let v = v as usize;
                extra[v] = extra[v].max(e);
            }
            for (v, &e) in extra.iter().enumerate() {
                if e > 0.0 {
                    tgt[v] = (tgt[v].max(dist[v]) + e).min(target + max_extra);
                    raised_vertices_total += 1;
                }
            }
        }

        if !split.is_empty() {
            split_edges_total += split.len();
            // New vertex per split edge, in sorted edge order (deterministic).
            let mut midpoint_of: std::collections::HashMap<(u32, u32), u32> =
                std::collections::HashMap::with_capacity(split.len());
            for &(u, v) in &split {
                let m = cavity.positions[u as usize].add(cavity.positions[v as usize]).scale(0.5);
                midpoint_of.insert((u, v), cavity.positions.len() as u32);
                cavity.positions.push(m);
            }
            let mid = |a: u32, b: u32| midpoint_of.get(&(a.min(b), a.max(b))).copied();
            let mut triangles = Vec::with_capacity(cavity.triangles.len() + split.len() * 3);
            for tri in &cavity.triangles {
                let m = [mid(tri[0], tri[1]), mid(tri[1], tri[2]), mid(tri[2], tri[0])];
                let count = m.iter().filter(|x| x.is_some()).count();
                if count == 0 {
                    triangles.push(*tri);
                    continue;
                }
                // Rotate to a canonical pattern: one split edge first, or two
                // consecutive split edges first. Winding is kept.
                let r = (0..3)
                    .find(|&k| match count {
                        1 => m[k].is_some(),
                        2 => m[k].is_some() && m[(k + 1) % 3].is_some(),
                        _ => k == 0,
                    })
                    .unwrap_or(0);
                let (a, b, c) = (tri[r], tri[(r + 1) % 3], tri[(r + 2) % 3]);
                let (mab, mbc, mca) = (m[r], m[(r + 1) % 3], m[(r + 2) % 3]);
                match (mab, mbc, mca) {
                    (Some(x), None, None) => {
                        triangles.push([a, x, c]);
                        triangles.push([x, b, c]);
                    }
                    (Some(x), Some(y), None) => {
                        triangles.push([x, b, y]);
                        triangles.push([a, x, y]);
                        triangles.push([a, y, c]);
                    }
                    (Some(x), Some(y), Some(z)) => {
                        triangles.push([a, x, z]);
                        triangles.push([x, b, y]);
                        triangles.push([z, y, c]);
                        triangles.push([x, y, z]);
                    }
                    _ => unreachable!("canonical rotation puts a split edge first"),
                }
            }
            cavity.triangles = triangles;
            let old_nv = nv;
            nv = cavity.positions.len();
            locked.resize(nv, false);
            tgt.resize(nv, target);
            let new_dist: Vec<f32> = (old_nv..nv)
                .into_par_iter()
                .map(|i| nearest(cavity.positions[i]).map(|(d, _, _)| d).unwrap_or(f32::MAX))
                .collect();
            dist.extend(new_dist);
            incident = vec![Vec::new(); nv];
            for (t, tri) in cavity.triangles.iter().enumerate() {
                for &v in tri {
                    incident[v as usize].push(t as u32);
                }
            }
        }
    }

    if split_edges_total > 0 || raised_vertices_total > 0 {
        eprintln!(
            "[dragonfruit-mesh-repair] minimum wall refinement: split {split_edges_total} edges, raised {raised_vertices_total} vertex targets"
        );
    }
    cavity
}

/// Taubin-smooth the cavity surface with the shared pass in [`crate::smoothing`].
///
/// Locked boundary vertices and a voxel-scaled step, which is what the cavity needs: it meets preserved
/// source shell triangles at its rims, and those must not move.
fn smooth_cavity_mesh(
    mesh: IndexedMesh,
    voxel_mm: f32,
    iterations: usize,
    max_step_scale: f32,
) -> IndexedMesh {
    let mut out = mesh;
    crate::smoothing::taubin_smooth(
        &mut out,
        iterations,
        voxel_mm,
        (voxel_mm * max_step_scale).max(0.01),
    );
    out
}

fn stabilize_cavity_mesh_for_boolean(mesh: IndexedMesh, voxel_mm: f32) -> IndexedMesh {
    if mesh.triangles.is_empty() || mesh.positions.is_empty() {
        return mesh;
    }

    let topo = crate::core::halfedge::Topology::build(&mesh);
    let boundary_edges = topo.boundary_edges().len();
    let non_manifold_edges = topo.non_manifold_edges().len();
    if boundary_edges == 0 && non_manifold_edges == 0 {
        return mesh;
    }

    let bbox_diag = mesh.bbox().diag().max(1e-6);
    let mut best_mesh = mesh;
    let mut best_score = boundary_edges + non_manifold_edges * 4;

    for absolute_weld_mm in [voxel_mm * 0.015, voxel_mm * 0.035, voxel_mm * 0.075] {
        let weld_epsilon = (absolute_weld_mm / bbox_diag).clamp(1e-7, 1e-3);
        let candidate = normalize_mesh_for_boolean_with_weld(best_mesh.clone(), weld_epsilon);
        let candidate_topo = crate::core::halfedge::Topology::build(&candidate);
        let candidate_boundary = candidate_topo.boundary_edges().len();
        let candidate_non_manifold = candidate_topo.non_manifold_edges().len();
        let candidate_score = candidate_boundary + candidate_non_manifold * 4;

        if candidate_score < best_score
            || (candidate_score == best_score
                && candidate.triangle_count() >= best_mesh.triangle_count().saturating_sub(8))
        {
            best_score = candidate_score;
            best_mesh = candidate;
        }

        if best_score == 0 {
            break;
        }
    }

    best_mesh
}

fn apply_internal_cavity_chamfer_pass(
    grid: &GridSpec,
    solid: &[bool],
    keep: &mut [bool],
    dist: &[f32],
    protect_voxels: f32,
) {
    let mut carve = vec![false; keep.len()];

    for z in 0..grid.nz {
        for y in 0..grid.ny {
            for x in 0..grid.nx {
                let i = grid.idx(x, y, z);
                if !keep[i] || !solid[i] {
                    continue;
                }

                // Never bevel into the requested wall: only voxels farther
                // from the surface than the shell thickness may be carved.
                // (This used to protect only √2 voxels, so bevelling thinned
                // the wall to ~0.9 mm at 0.65 mm voxels.)
                if dist[i] <= protect_voxels {
                    continue;
                }

                let mut cavity_x = false;
                let mut cavity_y = false;
                let mut cavity_z = false;

                for (dx, dy, dz) in N6 {
                    let nx_i = x as isize + dx;
                    let ny_i = y as isize + dy;
                    let nz_i = z as isize + dz;
                    if !grid.in_bounds(nx_i, ny_i, nz_i) {
                        continue;
                    }

                    let ni = grid.idx(nx_i as usize, ny_i as usize, nz_i as usize);
                    if solid[ni] && !keep[ni] {
                        if dx != 0 {
                            cavity_x = true;
                        }
                        if dy != 0 {
                            cavity_y = true;
                        }
                        if dz != 0 {
                            cavity_z = true;
                        }
                    }
                }

                let axis_count = (cavity_x as u8) + (cavity_y as u8) + (cavity_z as u8);
                if axis_count >= 2 {
                    carve[i] = true;
                }
            }
        }
    }

    for (i, should_carve) in carve.into_iter().enumerate() {
        if should_carve {
            keep[i] = false;
        }
    }
}

fn effective_internal_cavity_chamfer_passes(
    shell_thickness_mm: f32,
    shell_voxels_f: f32,
    requested_passes: u8,
) -> u8 {
    if requested_passes == 0 {
        return 0;
    }

    if shell_thickness_mm < 1.5 {
        return 0;
    }

    // The chamfer pass only has a narrow voxel band to work with near the
    // interior rim. When the requested shell is too thin, bevelling can punch
    // through or create brittle seams that later boolean ops reject.
    //
    // Thin shells therefore skip chamfering entirely, while thicker shells
    // progressively unlock one or two passes.
    let max_passes = if shell_voxels_f < 2.5 {
        0
    } else if shell_voxels_f < 4.0 {
        1
    } else {
        2
    };

    requested_passes.min(max_passes)
}

#[derive(Debug, Clone, Copy)]
struct InternalCavitySmoothingProfile {
    scalar_field_blur_iterations: usize,
    taubin_iterations: usize,
    taubin_max_step_scale: f32,
}

#[cfg_attr(not(feature = "manifold"), allow(dead_code))]
impl InternalCavitySmoothingProfile {
    fn disabled(self) -> Self {
        Self {
            scalar_field_blur_iterations: 0,
            taubin_iterations: 0,
            taubin_max_step_scale: self.taubin_max_step_scale,
        }
    }

    fn is_disabled(self) -> bool {
        self.scalar_field_blur_iterations == 0 && self.taubin_iterations == 0
    }
}

fn effective_internal_cavity_smoothing_profile(
    shell_thickness_mm: f32,
    requested: bool,
    shell_voxels_f: f32,
) -> InternalCavitySmoothingProfile {
    if !requested {
        return InternalCavitySmoothingProfile {
            scalar_field_blur_iterations: 0,
            taubin_iterations: 0,
            taubin_max_step_scale: 0.42,
        };
    }

    // Thin shells still get a light smoothing pass for surface quality, but
    // not enough to aggressively reshape or pinch the cavity wall.
    if shell_thickness_mm < 1.5 || shell_voxels_f < 2.5 {
        return InternalCavitySmoothingProfile {
            scalar_field_blur_iterations: 3,
            taubin_iterations: 8,
            taubin_max_step_scale: 0.38,
        };
    }

    // Moderate shells get a medium smoothing pass.
    if shell_voxels_f < 3.5 {
        return InternalCavitySmoothingProfile {
            scalar_field_blur_iterations: 6,
            taubin_iterations: 12,
            taubin_max_step_scale: 0.50,
        };
    }

    // Thick shells benefit from heavier smoothing to produce a noticeably
    // cleaner, more organic inner cavity surface.
    InternalCavitySmoothingProfile {
        scalar_field_blur_iterations: 9,
        taubin_iterations: 18,
        taubin_max_step_scale: 0.62,
    }
}

#[cfg_attr(not(feature = "manifold"), allow(dead_code))]
fn reduced_internal_cavity_smoothing_profile(
    profile: InternalCavitySmoothingProfile,
) -> Option<InternalCavitySmoothingProfile> {
    if profile.is_disabled() {
        return None;
    }

    let next_blur = match profile.scalar_field_blur_iterations {
        0 | 1 => 0,
        n => (n / 2).max(1),
    };
    let next_taubin = match profile.taubin_iterations {
        0 | 1 => 0,
        n => (n / 2).max(1),
    };
    let next_step =
        (profile.taubin_max_step_scale * 0.82).clamp(0.16, profile.taubin_max_step_scale);

    let reduced = InternalCavitySmoothingProfile {
        scalar_field_blur_iterations: next_blur,
        taubin_iterations: next_taubin,
        taubin_max_step_scale: next_step,
    };

    if reduced.scalar_field_blur_iterations == profile.scalar_field_blur_iterations
        && reduced.taubin_iterations == profile.taubin_iterations
        && (reduced.taubin_max_step_scale - profile.taubin_max_step_scale).abs() <= f32::EPSILON
    {
        None
    } else {
        Some(reduced)
    }
}

/// Drops vertices not referenced by any triangle and remaps indices in
/// place. O(V + T), no hashing. Replaces the previous full triangle-soup
/// re-weld whose only observable effect was this same compaction (the
/// manifold backend tolerates unreferenced vertices, but downstream code
/// historically assumed none remain after normalization).
fn compact_unreferenced_vertices(mesh: &mut IndexedMesh) {
    let mut used = vec![false; mesh.positions.len()];
    for tri in &mesh.triangles {
        used[tri[0] as usize] = true;
        used[tri[1] as usize] = true;
        used[tri[2] as usize] = true;
    }
    if used.iter().all(|&u| u) {
        return;
    }
    let mut remap = vec![u32::MAX; mesh.positions.len()];
    let mut next = 0u32;
    let mut new_positions = Vec::with_capacity(mesh.positions.len());
    for (i, &is_used) in used.iter().enumerate() {
        if is_used {
            remap[i] = next;
            new_positions.push(mesh.positions[i]);
            next += 1;
        }
    }
    for tri in &mut mesh.triangles {
        tri[0] = remap[tri[0] as usize];
        tri[1] = remap[tri[1] as usize];
        tri[2] = remap[tri[2] as usize];
    }
    mesh.positions = new_positions;
}

/// Removes detached "shard" fragments from a generated cavity wall mesh:
/// edge-connected components, other than the largest (always kept --
/// ShellOpenFace/drain-hole modes legitimately produce an open main wall),
/// that contain boundary edges. Such fragments arise where the smoothed
/// scalar isosurface and the hard voxel labels disagree locally; they are
/// visually occluded, but their open borders make manifold conversion
/// structurally impossible and corrupt cross-section stencil parity.
///
/// Returns the cleaned mesh plus its residual defect score
/// (`boundary_edges + 4 * non_manifold_edges`), which manifold
/// stabilization uses to skip provably futile attempts.
fn drop_open_cavity_fragments(mesh: IndexedMesh) -> (IndexedMesh, usize) {
    if mesh.triangles.is_empty() {
        return (mesh, 0);
    }

    let topo = crate::core::halfedge::Topology::build(&mesh);
    let boundary_edges = topo.boundary_edges();
    let non_manifold_count = topo.non_manifold_edges().len();
    if boundary_edges.is_empty() {
        return (mesh, non_manifold_count * 4);
    }

    fn find(parent: &mut [u32], mut i: u32) -> u32 {
        while parent[i as usize] != i {
            parent[i as usize] = parent[parent[i as usize] as usize];
            i = parent[i as usize];
        }
        i
    }

    // Union-find over faces sharing an edge (any multiplicity, so
    // non-manifold edges still connect their components).
    let face_count = mesh.triangles.len();
    let mut parent: Vec<u32> = (0..face_count as u32).collect();
    for info in topo.edges.values() {
        let mut faces = info.faces.iter();
        if let Some(&first) = faces.next() {
            let root = find(&mut parent, first);
            for &other in faces {
                let other_root = find(&mut parent, other);
                parent[other_root as usize] = root;
            }
        }
    }

    let mut component_size = vec![0usize; face_count];
    for face in 0..face_count as u32 {
        let root = find(&mut parent, face);
        component_size[root as usize] += 1;
    }
    let mut component_open = vec![false; face_count];
    for key in &boundary_edges {
        if let Some(info) = topo.edges.get(key) {
            for &face in &info.faces {
                let root = find(&mut parent, face);
                component_open[root as usize] = true;
            }
        }
    }
    let largest_root = (0..face_count)
        .max_by_key(|&i| component_size[i])
        .unwrap_or(0) as u32;

    let retained: Vec<[u32; 3]> = mesh
        .triangles
        .iter()
        .enumerate()
        .filter(|(face, _)| {
            let root = find(&mut parent, *face as u32);
            root == largest_root || !component_open[root as usize]
        })
        .map(|(_, tri)| *tri)
        .collect();

    if retained.len() == mesh.triangles.len() {
        return (mesh, boundary_edges.len() + non_manifold_count * 4);
    }

    let dropped = mesh.triangles.len() - retained.len();
    let mut cleaned = IndexedMesh {
        positions: mesh.positions,
        triangles: retained,
    };
    compact_unreferenced_vertices(&mut cleaned);

    let cleaned_topo = crate::core::halfedge::Topology::build(&cleaned);
    let score = cleaned_topo.boundary_edges().len() + cleaned_topo.non_manifold_edges().len() * 4;
    eprintln!(
        "[dragonfruit-mesh-repair] cavity fragment cleanup: dropped {dropped} shard triangles, residual defect score {score}"
    );
    (cleaned, score)
}

/// Cheap topology-level defect summary: a single hash pass over the edges,
/// with none of the BVH self-intersection work `crate::analysis::analyze`
/// performs. Used to classify manifold-conversion failures before deciding
/// whether retries can possibly help.
#[cfg_attr(not(feature = "manifold"), allow(dead_code))]
#[derive(Debug, Clone, Copy)]
struct MeshDefectSummary {
    boundary_edges: usize,
    non_manifold_edges: usize,
    inconsistent_edges: usize,
}

#[cfg_attr(not(feature = "manifold"), allow(dead_code))]
fn summarize_mesh_defects(mesh: &IndexedMesh) -> MeshDefectSummary {
    let topo = crate::core::halfedge::Topology::build(mesh);
    MeshDefectSummary {
        boundary_edges: topo.boundary_edges().len(),
        non_manifold_edges: topo.non_manifold_edges().len(),
        inconsistent_edges: topo.inconsistent_edges(),
    }
}

/// Vertex welding can only close hairline cracks — boundary edges whose
/// counterparts sit within the weld epsilon. It cannot repair edges shared
/// by more than two faces, and it never changes winding, so retrying the
/// weld ladder against those defect classes is provably futile
/// (2026-07-12 audit: the ladder's absolute weld range is single-digit
/// micrometers, five orders of magnitude below voxel-scale defects).
#[cfg_attr(not(feature = "manifold"), allow(dead_code))]
fn weld_retries_worthwhile(defects: &MeshDefectSummary) -> bool {
    defects.non_manifold_edges == 0 && defects.inconsistent_edges == 0 && defects.boundary_edges > 0
}

fn normalize_mesh_for_boolean(mesh: IndexedMesh) -> IndexedMesh {
    normalize_mesh_for_boolean_with_weld(mesh, 1e-6)
}

fn normalize_mesh_for_boolean_with_weld(mesh: IndexedMesh, weld_epsilon: f32) -> IndexedMesh {
    let weld_epsilon = weld_epsilon.clamp(1e-7, 1e-3);
    let mut normalized = IndexedMesh::from_triangle_soup(&mesh.to_triangle_soup(), weld_epsilon);
    let positions = normalized.positions.clone();
    normalized.triangles.retain(|tri| {
        if tri[0] == tri[1] || tri[1] == tri[2] || tri[0] == tri[2] {
            return false;
        }

        let a = positions[tri[0] as usize];
        let b = positions[tri[1] as usize];
        let c = positions[tri[2] as usize];
        let area = b.sub(a).cross(c.sub(a)).length() * 0.5;
        area > 1e-16
    });

    if normalized.triangles.len() != mesh.triangles.len() {
        // Degenerate-triangle removal can orphan vertices. The previous full
        // triangle-soup re-weld here cost another O(T) soup materialization
        // plus ~3T serial hash interns per call, and its only observable
        // effect was orphan compaction (re-welding at the same epsilon
        // re-quantizes onto the same grid). Compact directly instead.
        compact_unreferenced_vertices(&mut normalized);
    }

    normalized
}

#[cfg(feature = "manifold")]
enum HollowManifoldStabilization {
    Stabilized(IndexedMesh),
    Failed(IndexedMesh),
}

#[cfg(feature = "manifold")]
fn try_roundtrip_manifold_mesh(mesh: IndexedMesh) -> Result<IndexedMesh, String> {
    use manifold_csg::Manifold;

    if mesh.triangles.is_empty() || mesh.positions.is_empty() {
        return Err("empty mesh".into());
    }

    let src_positions: Vec<f32> = mesh
        .positions
        .iter()
        .flat_map(|v| [v.x, v.y, v.z])
        .collect();
    let src_indices: Vec<u32> = mesh.triangles.iter().flat_map(|t| *t).collect();
    let model = Manifold::from_mesh_f32(&src_positions, 3, &src_indices)
        .map_err(|err| format!("from_mesh_f32 failed: {err:?}"))?;
    if model.is_empty() || model.num_tri() == 0 {
        return Err("manifold input became empty".into());
    }

    let (vp, np, ti) = model.to_mesh_f32();
    if np != 3 || ti.is_empty() || vp.is_empty() {
        return Err(format!(
            "to_mesh_f32 returned invalid output (np={np}, verts={}, tris={})",
            vp.len(),
            ti.len()
        ));
    }

    let out_positions: Vec<Vec3> = vp
        .chunks_exact(np)
        .map(|c| Vec3::new(c[0], c[1], c[2]))
        .collect();
    let out_triangles: Vec<[u32; 3]> = ti.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();

    Ok(IndexedMesh {
        positions: out_positions,
        triangles: out_triangles,
    })
}

#[cfg(feature = "manifold")]
fn stabilize_hollow_mesh_for_manifold(mesh: IndexedMesh) -> HollowManifoldStabilization {
    eprintln!(
        "[dragonfruit-mesh-repair] hollow manifold stabilization: start tris={} verts={}",
        mesh.triangle_count(),
        mesh.vertex_count()
    );

    match try_roundtrip_manifold_mesh(mesh.clone()) {
        Ok(roundtripped) => {
            eprintln!(
                "[dragonfruit-mesh-repair] hollow manifold stabilization: direct roundtrip ok tris={} verts={}",
                roundtripped.triangle_count(),
                roundtripped.vertex_count()
            );
            return HollowManifoldStabilization::Stabilized(roundtripped);
        }
        Err(reason) => {
            eprintln!(
                "[dragonfruit-mesh-repair] hollow manifold stabilization: direct roundtrip failed ({reason})"
            );
        }
    }

    // Classify the failure once, cheaply, before deciding whether weld
    // retries can possibly help. (Previously a full crate::analysis::analyze
    // — including a BVH self-intersection pass over every triangle — ran
    // after ALL retries failed, purely to print a log line.)
    let defects = summarize_mesh_defects(&mesh);
    eprintln!(
        "[dragonfruit-mesh-repair] hollow manifold stabilization: defect summary boundary={} non_manifold={} inconsistent_winding={}",
        defects.boundary_edges, defects.non_manifold_edges, defects.inconsistent_edges
    );

    if weld_retries_worthwhile(&defects) {
        for weld_epsilon in [2e-6_f32, 5e-6_f32, 1e-5_f32] {
            let candidate = normalize_mesh_for_boolean_with_weld(mesh.clone(), weld_epsilon);
            eprintln!(
                "[dragonfruit-mesh-repair] hollow manifold stabilization: retry weld_epsilon={weld_epsilon:.1e} tris={} verts={}",
                candidate.triangle_count(),
                candidate.vertex_count()
            );
            match try_roundtrip_manifold_mesh(candidate) {
                Ok(roundtripped) => {
                    eprintln!(
                        "[dragonfruit-mesh-repair] hollow manifold stabilization: retry succeeded weld_epsilon={weld_epsilon:.1e} tris={} verts={}",
                        roundtripped.triangle_count(),
                        roundtripped.vertex_count()
                    );
                    return HollowManifoldStabilization::Stabilized(roundtripped);
                }
                Err(reason) => {
                    eprintln!(
                        "[dragonfruit-mesh-repair] hollow manifold stabilization: retry failed weld_epsilon={weld_epsilon:.1e} ({reason})"
                    );
                }
            }
        }
        eprintln!(
            "[dragonfruit-mesh-repair] hollow manifold stabilization: all weld retries failed, returning normalized non-manifold mesh"
        );
    } else {
        eprintln!(
            "[dragonfruit-mesh-repair] hollow manifold stabilization: skipping weld retries — defect class cannot be fixed by vertex welding"
        );
    }

    HollowManifoldStabilization::Failed(mesh)
}

#[cfg(feature = "manifold")]
fn finalize_hollow_output_mesh_for_manifold(
    source_mesh: &IndexedMesh,
    source_bbox: &Aabb,
    grid: &GridSpec,
    solid: &[bool],
    dist: &[f32],
    keep: &[bool],
    options: &HollowOptions,
    shell_voxels_f: f32,
    smoothing_profile: InternalCavitySmoothingProfile,
    out_mesh: IndexedMesh,
    cavity_mesh: IndexedMesh,
    cavity_wall_score: usize,
) -> (IndexedMesh, IndexedMesh) {
    // A nonzero cavity wall defect score guarantees the merged mesh cannot
    // pass manifold conversion: merging is pure concatenation, and every
    // downstream weld epsilon is finer than the cavity-phase welds already
    // attempted (2026-07-12 audit). Skip provably futile attempts outright.
    let initial = if cavity_wall_score == 0 {
        stabilize_hollow_mesh_for_manifold(out_mesh)
    } else {
        eprintln!(
            "[dragonfruit-mesh-repair] hollow manifold stabilization: skipping initial attempt — cavity wall defect score {cavity_wall_score}"
        );
        HollowManifoldStabilization::Failed(out_mesh)
    };

    match initial {
        HollowManifoldStabilization::Stabilized(mesh) => (mesh, cavity_mesh),
        HollowManifoldStabilization::Failed(original_mesh) => {
            if smoothing_profile.is_disabled() {
                return (original_mesh, cavity_mesh);
            }

            // Build the outer shell once — it never changes between retries.
            let filtered_source =
                filter_source_mesh_for_openings(source_mesh, options, source_bbox, grid.voxel_mm);

            let mut retry_profile = smoothing_profile;
            while let Some(reduced_profile) =
                reduced_internal_cavity_smoothing_profile(retry_profile)
            {
                retry_profile = reduced_profile;
                eprintln!(
                    "[dragonfruit-mesh-repair] hollow manifold stabilization: retrying hollow build with reduced internal smoothing blur={} taubin={} step_scale={:.2}",
                    retry_profile.scalar_field_blur_iterations,
                    retry_profile.taubin_iterations,
                    retry_profile.taubin_max_step_scale,
                );

                // Only rebuild the cavity mesh — the outer shell is cached.
                let (retry_cavity_mesh, retry_score) = build_cavity_inner_mesh(
                    source_mesh,
                    source_bbox,
                    grid,
                    solid,
                    dist,
                    keep,
                    options,
                    shell_voxels_f,
                    retry_profile,
                );
                if retry_score != 0 {
                    eprintln!(
                        "[dragonfruit-mesh-repair] hollow manifold stabilization: skipping retry — cavity wall defect score {retry_score}"
                    );
                    continue;
                }
                let retry_mesh =
                    normalize_mesh_for_boolean(merge_meshes(&filtered_source, &retry_cavity_mesh));

                if let HollowManifoldStabilization::Stabilized(mesh) =
                    stabilize_hollow_mesh_for_manifold(retry_mesh)
                {
                    return (mesh, retry_cavity_mesh);
                }
            }

            if !retry_profile.is_disabled() {
                eprintln!(
                    "[dragonfruit-mesh-repair] hollow manifold stabilization: retrying hollow build without internal smoothing"
                );

                let (retry_cavity_mesh, retry_score) = build_cavity_inner_mesh(
                    source_mesh,
                    source_bbox,
                    grid,
                    solid,
                    dist,
                    keep,
                    options,
                    shell_voxels_f,
                    smoothing_profile.disabled(),
                );
                if retry_score != 0 {
                    eprintln!(
                        "[dragonfruit-mesh-repair] hollow manifold stabilization: skipping final retry — cavity wall defect score {retry_score}"
                    );
                    return (original_mesh, cavity_mesh);
                }
                let retry_mesh =
                    normalize_mesh_for_boolean(merge_meshes(&filtered_source, &retry_cavity_mesh));

                match stabilize_hollow_mesh_for_manifold(retry_mesh) {
                    HollowManifoldStabilization::Stabilized(mesh) => (mesh, retry_cavity_mesh),
                    HollowManifoldStabilization::Failed(_) => (original_mesh, cavity_mesh),
                }
            } else {
                (original_mesh, cavity_mesh)
            }
        }
    }
}

/// With the manifold backend, `ShellOpenFace` hollows exactly like `Cavity`
/// (closed cavity, minimum wall against the whole skin) and
/// `open_hollow_face` cuts the opening into the finished closed solid. The
/// result is a closed manifold again (the cavity surface joins the skin at
/// the rim), so drain holes can still be punched and the slicer sees a
/// watertight part. Cutting the skin away and leaving the cavity surface open
/// above it, as before, left a band the slicer filled (floating islands over
/// the opening) and a mesh `punch_cylinders` rejected. Without the manifold
/// backend there is no boolean, and the old voxel opening stays.
fn closed_options_for_open_face(options: &HollowOptions) -> Option<HollowOptions> {
    if cfg!(feature = "manifold") && matches!(options.mode, HollowMode::ShellOpenFace) {
        Some(HollowOptions {
            mode: HollowMode::Cavity,
            // `ShellOpenFace` never applied drain-hole corridors.
            drain_holes: Vec::new(),
            ..options.clone()
        })
    } else {
        None
    }
}

/// How far below the shell cut depth (in voxels) the cavity may start and
/// still count as reached by the open face. Under a flat face the cavity
/// ceiling sits at the wall plus less than one voxel (grid phase, clamp
/// margin); an edge or a corner pointing at the face keeps it much deeper,
/// and cutting down to it would chop off a visible part of the model.
#[cfg(feature = "manifold")]
const OPEN_FACE_REACH_VOXELS: f32 = 2.0;

/// Axis permutation that puts the outward normal of `face` on +Z. Only
/// swaps and sign changes (a proper rotation), so it is exact in floating
/// point and `open_face_from_local` undoes it bit for bit.
#[cfg(feature = "manifold")]
fn open_face_to_local(face: OpenFace, p: Vec3) -> Vec3 {
    match face {
        OpenFace::ZMax => p,
        OpenFace::ZMin => Vec3::new(p.x, -p.y, -p.z),
        OpenFace::XMax => Vec3::new(p.y, p.z, p.x),
        OpenFace::XMin => Vec3::new(p.y, -p.z, -p.x),
        OpenFace::YMax => Vec3::new(p.z, p.x, p.y),
        OpenFace::YMin => Vec3::new(p.z, -p.x, -p.y),
    }
}

#[cfg(feature = "manifold")]
fn open_face_from_local(face: OpenFace, q: Vec3) -> Vec3 {
    match face {
        OpenFace::ZMax => q,
        OpenFace::ZMin => Vec3::new(q.x, -q.y, -q.z),
        OpenFace::XMax => Vec3::new(q.z, q.x, q.y),
        OpenFace::XMin => Vec3::new(-q.z, q.x, -q.y),
        OpenFace::YMax => Vec3::new(q.y, q.z, q.x),
        OpenFace::YMin => Vec3::new(-q.y, -q.z, q.x),
    }
}

/// Removes the local minima of the upper edge of an opening's cross-section,
/// measured along `up` (the print direction, in the section plane; side
/// faces only). The edge is the ceiling of the opening: every point where it
/// hangs lower than on both sides starts an overhang the slicer prints as a
/// free island one layer above it. Raising the edge there to the lower of the
/// two neighbouring maxima ("filling the valley") only removes material; the
/// prism's wall check still applies to the result. Only valleys at most
/// `max_depth` deep (one voxel: ripples of the voxel surface) are filled.
///
/// The edge is sampled at every vertex position along the edge direction, so
/// between two samples both the old edge and the new one are straight and the
/// new one lies on or above the old one.
#[cfg(feature = "manifold")]
fn fill_opening_overhang_minima(
    section: manifold_csg::CrossSection,
    up: [f64; 2],
    max_depth: f64,
) -> manifold_csg::CrossSection {
    use manifold_csg::CrossSection;

    let across = [-up[1], up[0]];
    let polys = section.to_polygons();
    let to_ub = |p: [f64; 2]| (p[0] * across[0] + p[1] * across[1], p[0] * up[0] + p[1] * up[1]);
    let edges: Vec<((f64, f64), (f64, f64))> = polys
        .iter()
        .flat_map(|poly| {
            (0..poly.len()).map(move |i| (poly[i], poly[(i + 1) % poly.len()]))
        })
        .map(|(a, b)| (to_ub(a), to_ub(b)))
        .collect();
    let mut us: Vec<f64> = edges.iter().map(|e| e.0 .0).collect();
    us.sort_by(|a, b| a.total_cmp(b));
    us.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let mut samples = Vec::with_capacity(us.len() * 2);
    for w in us.windows(2) {
        samples.push(w[0]);
        samples.push(0.5 * (w[0] + w[1]));
    }
    if let Some(&last) = us.last() {
        samples.push(last);
    }
    // Topmost section interval on the line u = const: (inner middle, top).
    let column = |u: f64| -> Option<(f64, f64)> {
        let mut bs: Vec<f64> = edges
            .iter()
            .filter(|((ua, _), (ub, _))| ua != ub && (u - ua) * (u - ub) <= 0.0)
            .map(|((ua, ba), (ub, bb))| ba + (bb - ba) * (u - ua) / (ub - ua))
            .collect();
        bs.sort_by(|a, b| b.total_cmp(a));
        bs.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
        (bs.len() >= 2).then(|| (0.5 * (bs[0] + bs[1]), bs[0]))
    };
    let cols: Vec<Option<(f64, f64)>> = samples.iter().map(|&u| column(u)).collect();
    let mut fills: Vec<Vec<[f64; 2]>> = Vec::new();
    let mut start = 0;
    while start < samples.len() {
        if cols[start].is_none() {
            start += 1;
            continue;
        }
        let mut end = start;
        while end + 1 < samples.len() && cols[end + 1].is_some() {
            end += 1;
        }
        let top: Vec<f64> = (start..=end).map(|i| cols[i].unwrap().1).collect();
        let mut left = top.clone();
        for i in 1..left.len() {
            left[i] = left[i].max(left[i - 1]);
        }
        let mut right = top.clone();
        for i in (0..right.len().saturating_sub(1)).rev() {
            right[i] = right[i].max(right[i + 1]);
        }
        let mut raised: Vec<f64> = (0..top.len()).map(|i| left[i].min(right[i])).collect();
        // Only shallow valleys (ripples of the cavity's voxel surface); a
        // deeper valley is real geometry, e.g. the wall between two lobes.
        let mut i = 0;
        while i < raised.len() {
            if raised[i] - top[i] <= 1e-7 {
                i += 1;
                continue;
            }
            let mut j = i;
            while j + 1 < raised.len() && raised[j + 1] - top[j + 1] > 1e-7 {
                j += 1;
            }
            if (i..=j).any(|k| raised[k] - top[k] > max_depth) {
                raised[i..=j].copy_from_slice(&top[i..=j]);
            }
            i = j + 1;
        }
        if raised.iter().zip(&top).any(|(r, t)| r - t > 1e-7) {
            let from_ub = |u: f64, b: f64| [u * across[0] + b * up[0], u * across[1] + b * up[1]];
            let mut poly: Vec<[f64; 2]> =
                (0..top.len()).map(|i| from_ub(samples[start + i], raised[i])).collect();
            for i in (0..top.len()).rev() {
                poly.push(from_ub(samples[start + i], cols[start + i].unwrap().0));
            }
            let area: f64 = (0..poly.len())
                .map(|i| {
                    let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                    a[0] * b[1] - b[0] * a[1]
                })
                .sum();
            if area < 0.0 {
                poly.reverse();
            }
            fills.push(poly);
        }
        start = end + 1;
    }
    if fills.is_empty() {
        return section;
    }
    // Between two samples the fill's lower edge is straight, the section's
    // steep side is not: slivers between them stay as tiny holes, and a hole
    // in the section is a loose rod in the prism. Drop the holes the union
    // created that are smaller than a voxel face.
    let hole_area = max_depth * max_depth;
    let signed_area = |p: &Vec<[f64; 2]>| -> f64 {
        0.5 * (0..p.len())
            .map(|i| {
                let (a, b) = (p[i], p[(i + 1) % p.len()]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum::<f64>()
    };
    let kept: Vec<Vec<[f64; 2]>> = section
        .union(&CrossSection::from_polygons(&fills))
        .to_polygons()
        .into_iter()
        .filter(|p| {
            let a = signed_area(p);
            a > 0.0 || -a >= hole_area
        })
        .collect();
    CrossSection::from_polygons(&kept)
}

/// Edge-connected surface components (any edge multiplicity connects).
#[cfg(feature = "manifold")]
fn surface_component_count(mesh: &IndexedMesh) -> usize {
    let topo = crate::core::halfedge::Topology::build(mesh);
    let mut parent: Vec<u32> = (0..mesh.triangles.len() as u32).collect();
    fn find(parent: &mut [u32], mut i: u32) -> u32 {
        while parent[i as usize] != i {
            parent[i as usize] = parent[parent[i as usize] as usize];
            i = parent[i as usize];
        }
        i
    }
    for info in topo.edges.values() {
        let mut faces = info.faces.iter();
        if let Some(&first) = faces.next() {
            let root = find(&mut parent, first);
            for &other in faces {
                let other_root = find(&mut parent, other);
                parent[other_root as usize] = root;
            }
        }
    }
    (0..mesh.triangles.len() as u32)
        .filter(|&f| find(&mut parent, f) == f)
        .count()
}

/// Cuts the opening of `ShellOpenFace` into the closed hollow `closed`.
///
/// The cut plane lies half a voxel below the top of the cavity (measured
/// from the open face). The ceiling above the cavity's cross-section there
/// is removed by a prism that runs straight out through the face, so the
/// rest of the face, the rim and the outer dimensions stay. Where the skin
/// curves in above the cut (a dome, a sphere) the prism's sides would come
/// closer to the skin than the wall; then the face is cut flat at the cut
/// plane instead, which leaves the cavity wall untouched. If the cavity
/// does not come within `OPEN_FACE_REACH_VOXELS` of the shell cut depth, or
/// the cut fails, the closed hollow is returned and the report says why.
#[cfg(feature = "manifold")]
fn open_hollow_face(
    source: &IndexedMesh,
    options: &HollowOptions,
    voxel_mm: f32,
    closed: IndexedMesh,
    cavity: IndexedMesh,
) -> (IndexedMesh, IndexedMesh, OpenFaceReport) {
    use manifold_csg::{JoinType, Manifold};

    let face = options.open_face;
    let wall = options.shell_thickness_mm.max(0.2);
    let shell_cut_depth = wall.max(voxel_mm * 1.5);
    let reach = shell_cut_depth + OPEN_FACE_REACH_VOXELS * voxel_mm;
    let top = source
        .positions
        .iter()
        .map(|p| open_face_to_local(face, *p).z)
        .fold(f32::MIN, f32::max);
    let report = |status, cavity_depth: f32, cut_depth: f32, message: String| {
        eprintln!("[dragonfruit-mesh-repair] open face {face:?}: {message}");
        OpenFaceReport {
            status,
            cavity_depth_mm: cavity_depth,
            reach_mm: reach,
            cut_depth_mm: cut_depth,
            message,
        }
    };
    if cavity.triangles.is_empty() {
        let r = report(
            OpenFaceStatus::NoCavityAtFace,
            0.0,
            0.0,
            "nothing was hollowed, so there is no cavity to open.".into(),
        );
        return (closed, cavity, r);
    }
    let cavity_top = cavity
        .positions
        .iter()
        .map(|p| open_face_to_local(face, *p).z)
        .fold(f32::MIN, f32::max);
    let cavity_depth = top - cavity_top;
    if cavity_depth > reach {
        let r = report(
            OpenFaceStatus::NoCavityAtFace,
            cavity_depth,
            0.0,
            format!(
                "the cavity starts {cavity_depth:.2} mm below this face, deeper than the \
                 {reach:.2} mm an opening may cut (the part is too thin there for a cavity, \
                 or an edge or corner points at it). The model \
                 was hollowed closed: choose another face or punch drain holes."
            ),
        );
        return (closed, cavity, r);
    }
    let failed = |closed: IndexedMesh, cavity: IndexedMesh, why: &str| {
        let r = report(
            OpenFaceStatus::Failed,
            cavity_depth,
            0.0,
            format!("the opening could not be cut ({why}). The model was hollowed closed."),
        );
        (closed, cavity, r)
    };

    let local = |m: &IndexedMesh, flip: bool| -> Option<Manifold> {
        let positions: Vec<f32> = m
            .positions
            .iter()
            .flat_map(|p| {
                let q = open_face_to_local(face, *p);
                [q.x, q.y, q.z]
            })
            .collect();
        let indices: Vec<u32> = m
            .triangles
            .iter()
            .flat_map(|t| if flip { [t[0], t[2], t[1]] } else { *t })
            .collect();
        match Manifold::from_mesh_f32(&positions, 3, &indices) {
            Ok(model) if !model.is_empty() && model.num_tri() > 0 => Some(model),
            _ => None,
        }
    };
    let Some(solid) = local(&closed, false) else {
        return failed(closed, cavity, "the closed hollow is not manifold");
    };
    // The cavity surface faces into the void; flipped it is a closed solid.
    let Some(void) = local(&cavity, true) else {
        return failed(closed, cavity, "the cavity surface is not closed");
    };

    let cut_z = cavity_top - (0.5 * voxel_mm).max(0.05);
    let cut_depth = top - cut_z;
    // Close narrow notches of the section (grow, then shrink by the same
    // amount). The prism carries every notch straight through the rim, and a
    // notch a few hundredths of a millimetre wide leaves a free-standing fin
    // there that the slicer prints as an island (model_full, XMin: 0.18 mm²).
    let closing = 0.25 * voxel_mm as f64;
    let section = void
        .slice_to_cross_section(cut_z as f64)
        .offset(closing, JoinType::Round, 2.0, 32)
        .offset(-closing, JoinType::Round, 2.0, 32);
    // Side faces: the print direction lies in the section plane.
    let up = open_face_to_local(face, Vec3::new(0.0, 0.0, 1.0));
    let section = if up.z.abs() < 0.5 {
        fill_opening_overhang_minima(section, [up.x as f64, up.y as f64], voxel_mm as f64)
    } else {
        section
    };
    let min_area = (0.5 * voxel_mm as f64).powi(2);
    if section.is_empty() || section.area() < min_area {
        let r = report(
            OpenFaceStatus::NoCavityAtFace,
            cavity_depth,
            0.0,
            format!(
                "the cavity touches the cut plane {cut_depth:.2} mm below this face only in a \
                 point. The model was hollowed closed: choose another face or punch drain holes."
            ),
        );
        return (closed, cavity, r);
    }

    // Prism over the section, from a quarter voxel below the cut plane (so its
    // sides cross the cavity wall instead of touching it) out through the face.
    let base = cut_z - 0.25 * voxel_mm;
    let height = (top + 1.0 + voxel_mm - base) as f64;
    let prism = Manifold::extrude(&section, height).translate(0.0, 0.0, base as f64);

    // The prism's sides become cavity wall below the shell cut depth: they
    // must keep the wall to the skin wherever they run through material.
    let bvh = Bvh::build(source);
    let z_hi = (top - shell_cut_depth).max(base);
    let levels = (((z_hi - base) / (0.25 * voxel_mm)).ceil() as usize).max(1);
    let mut thinnest = f32::MAX;
    for poly in section.to_polygons() {
        for i in 0..poly.len() {
            let a = poly[i];
            let b = poly[(i + 1) % poly.len()];
            for xy in [a, [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]] {
                for k in 0..=levels {
                    let z = base + (z_hi - base) * k as f32 / levels as f32;
                    let p = open_face_from_local(face, Vec3::new(xy[0] as f32, xy[1] as f32, z));
                    let d = bvh
                        .nearest_triangle(source, p)
                        .map(|(d2, _)| d2.sqrt())
                        .unwrap_or(f32::MAX);
                    if d < wall && point_inside_mesh_parity(source, &bvh, p, voxel_mm) {
                        thinnest = thinnest.min(d);
                    }
                }
            }
        }
    }
    let (cutter, status) = if thinnest >= wall {
        (prism, OpenFaceStatus::OpenedThroughCeiling)
    } else {
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in &source.positions {
            let q = open_face_to_local(face, *p);
            lo = [lo[0].min(q.x), lo[1].min(q.y)];
            hi = [hi[0].max(q.x), hi[1].max(q.y)];
        }
        let slab = Manifold::cube(
            (hi[0] - lo[0] + 2.0) as f64,
            (hi[1] - lo[1] + 2.0) as f64,
            height,
            false,
        )
        .translate((lo[0] - 1.0) as f64, (lo[1] - 1.0) as f64, cut_z as f64);
        (slab, OpenFaceStatus::OpenedFlatCut)
    };

    let opened = solid.difference(&cutter);
    if opened.is_empty() || opened.num_tri() == 0 {
        return failed(closed, cavity, "the cut removed everything");
    }
    if opened.decompose().len() > solid.decompose().len() {
        return failed(closed, cavity, "the cut would leave loose pieces");
    }
    let (vp, np, ti) = opened.to_mesh_f32();
    if np != 3 || vp.is_empty() || ti.is_empty() {
        return failed(closed, cavity, "invalid boolean output");
    }
    let mesh = IndexedMesh {
        positions: vp
            .chunks_exact(3)
            .map(|c| open_face_from_local(face, Vec3::new(c[0], c[1], c[2])))
            .collect(),
        triangles: ti.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect(),
    };
    // Where the prism's sides cross the cavity wall the boolean creates
    // vertices nanometres apart that round to one f32 position (zero-area
    // triangles). Weld them; keep the welded mesh only if it is still
    // manifold.
    let welded = normalize_mesh_for_boolean(mesh.clone());
    let mesh = if welded.triangles.len() != mesh.triangles.len()
        && try_roundtrip_manifold_mesh(welded.clone()).is_ok()
    {
        welded
    } else {
        mesh
    };
    // Opened means the cavity surface now joins the skin: one surface fewer.
    if surface_component_count(&mesh) >= surface_component_count(&closed) {
        return failed(closed, cavity, "the cut did not reach the cavity");
    }

    // Inner surface of the opened part (interior view): everything that is
    // neither original skin nor the flat cut face.
    let mut inner = IndexedMesh {
        positions: mesh.positions.clone(),
        triangles: Vec::new(),
    };
    for t in &mesh.triangles {
        let [a, b, c] = [0, 1, 2].map(|k| mesh.positions[t[k] as usize]);
        let centroid = a.add(b).add(c).scale(1.0 / 3.0);
        let on_skin = bvh
            .nearest_triangle(source, centroid)
            .map(|(d2, _)| d2.sqrt() < 1e-3)
            .unwrap_or(false);
        let la = open_face_to_local(face, a);
        let lb = open_face_to_local(face, b);
        let lc = open_face_to_local(face, c);
        let on_cut = status == OpenFaceStatus::OpenedFlatCut
            && [la.z, lb.z, lc.z].iter().all(|z| (z - cut_z).abs() < 1e-4);
        if !on_skin && !on_cut {
            inner.triangles.push(*t);
        }
    }
    compact_unreferenced_vertices(&mut inner);

    let message = match status {
        OpenFaceStatus::OpenedThroughCeiling => format!(
            "opened through the ceiling over the cavity, {cut_depth:.2} mm deep; the outer \
             dimensions are unchanged."
        ),
        _ => format!(
            "cut flat {cut_depth:.2} mm below the face (an opening through the ceiling would \
             have left the rim {thinnest:.2} mm thin, less than the {wall:.2} mm wall)."
        ),
    };
    let r = report(status, cavity_depth, cut_depth, message);
    (mesh, inner, r)
}

fn retain_largest_connected_cavity_component(grid: &GridSpec, solid: &[bool], keep: &mut [bool]) {
    let mut component_ids = vec![-1i32; keep.len()];
    let mut component_sizes = Vec::<usize>::new();
    let mut queue = VecDeque::<(usize, usize, usize)>::new();

    for z in 0..grid.nz {
        for y in 0..grid.ny {
            for x in 0..grid.nx {
                let start_idx = grid.idx(x, y, z);
                if !solid[start_idx] || keep[start_idx] || component_ids[start_idx] >= 0 {
                    continue;
                }

                let component_id = component_sizes.len() as i32;
                component_ids[start_idx] = component_id;
                queue.push_back((x, y, z));

                let mut size = 0usize;
                while let Some((cx, cy, cz)) = queue.pop_front() {
                    size += 1;

                    for (dx, dy, dz) in N6 {
                        let nx_i = cx as isize + dx;
                        let ny_i = cy as isize + dy;
                        let nz_i = cz as isize + dz;
                        if !grid.in_bounds(nx_i, ny_i, nz_i) {
                            continue;
                        }

                        let ux = nx_i as usize;
                        let uy = ny_i as usize;
                        let uz = nz_i as usize;
                        let ni = grid.idx(ux, uy, uz);

                        if !solid[ni] || keep[ni] || component_ids[ni] >= 0 {
                            continue;
                        }

                        component_ids[ni] = component_id;
                        queue.push_back((ux, uy, uz));
                    }
                }

                component_sizes.push(size);
            }
        }
    }

    if component_sizes.len() <= 1 {
        return;
    }

    let mut largest_component_id = 0i32;
    let mut largest_size = 0usize;
    for (idx, size) in component_sizes.iter().enumerate() {
        if *size > largest_size {
            largest_size = *size;
            largest_component_id = idx as i32;
        }
    }

    for i in 0..keep.len() {
        if solid[i] && !keep[i] && component_ids[i] != largest_component_id {
            keep[i] = true;
        }
    }
}

#[cfg(not(feature = "manifold"))]
#[inline]
fn is_cavity_neighbor(
    grid: &GridSpec,
    solid: &[bool],
    keep: &[bool],
    x: isize,
    y: isize,
    z: isize,
) -> bool {
    if !grid.in_bounds(x, y, z) {
        return false;
    }
    let idx = grid.idx(x as usize, y as usize, z as usize);
    solid[idx] && !keep[idx]
}

fn merge_meshes(a: &IndexedMesh, b: &IndexedMesh) -> IndexedMesh {
    if b.triangles.is_empty() {
        return a.clone();
    }
    if a.triangles.is_empty() {
        return b.clone();
    }

    let mut out = IndexedMesh {
        positions: Vec::with_capacity(a.positions.len() + b.positions.len()),
        triangles: Vec::with_capacity(a.triangles.len() + b.triangles.len()),
    };

    out.positions.extend_from_slice(&a.positions);
    out.triangles.extend_from_slice(&a.triangles);

    let index_offset = out.positions.len() as u32;
    out.positions.extend_from_slice(&b.positions);
    for tri in &b.triangles {
        out.triangles.push([
            tri[0] + index_offset,
            tri[1] + index_offset,
            tri[2] + index_offset,
        ]);
    }

    out
}

fn filter_source_mesh_for_openings(
    mesh: &IndexedMesh,
    options: &HollowOptions,
    bbox: &Aabb,
    voxel_mm: f32,
) -> IndexedMesh {
    let mut out = IndexedMesh {
        positions: mesh.positions.clone(),
        triangles: Vec::with_capacity(mesh.triangles.len()),
    };

    let shell_cut_depth = options.shell_thickness_mm.max(voxel_mm * 1.5);

    for tri in &mesh.triangles {
        let a = mesh.positions[tri[0] as usize];
        let b = mesh.positions[tri[1] as usize];
        let c = mesh.positions[tri[2] as usize];
        let centroid = a.add(b).add(c).scale(1.0 / 3.0);

        let mut drop = false;

        if matches!(options.mode, HollowMode::ShellOpenFace) {
            let dist_to_open_face = match options.open_face {
                OpenFace::XMin => centroid.x - bbox.min.x,
                OpenFace::XMax => bbox.max.x - centroid.x,
                OpenFace::YMin => centroid.y - bbox.min.y,
                OpenFace::YMax => bbox.max.y - centroid.y,
                OpenFace::ZMin => centroid.z - bbox.min.z,
                OpenFace::ZMax => bbox.max.z - centroid.z,
            };
            if dist_to_open_face <= shell_cut_depth {
                drop = true;
            }
        }

        if !drop && matches!(options.mode, HollowMode::Cavity) && !options.drain_holes.is_empty() {
            for hole in &options.drain_holes {
                if point_in_drain_hole_cylinder(centroid, hole, bbox, voxel_mm) {
                    drop = true;
                    break;
                }
            }
        }

        if !drop {
            out.triangles.push(*tri);
        }
    }

    out
}

fn point_in_drain_hole_cylinder(p: Vec3, hole: &DrainHoleSpec, bbox: &Aabb, voxel_mm: f32) -> bool {
    // If the hole center is outside the bbox, the cylinder cannot contain
    // any point inside the mesh — bail early.
    if hole.center_norm.iter().any(|&c| c < 0.0 || c > 1.0) {
        return false;
    }
    let cx = hole.center_norm[0];
    let cy = hole.center_norm[1];
    let cz = hole.center_norm[2];
    let center = Vec3::new(
        bbox.min.x + (bbox.max.x - bbox.min.x) * cx,
        bbox.min.y + (bbox.max.y - bbox.min.y) * cy,
        bbox.min.z + (bbox.max.z - bbox.min.z) * cz,
    );

    let (axis, length_to_surface) = hole_axis_and_length(
        hole.direction,
        hole.center_norm,
        hole.length_mm,
        bbox,
        voxel_mm,
    );

    let r = hole.radius_mm.max(voxel_mm * 0.75) * 1.2;
    let d = p.sub(center);
    let proj = d.dot(axis);
    if proj < -voxel_mm || proj > length_to_surface + voxel_mm {
        return false;
    }

    let radial_sq = d.dot(d) - (proj * proj);
    radial_sq <= r * r
}

fn apply_drain_hole_corridor(
    grid: &GridSpec,
    keep: &mut [bool],
    hole: &DrainHoleSpec,
    bbox: &Aabb,
    voxel_mm: f32,
) {
    // If the hole center is outside the bbox, no corridor to carve.
    if hole.center_norm.iter().any(|&c| c < 0.0 || c > 1.0) {
        return;
    }
    let cx = hole.center_norm[0];
    let cy = hole.center_norm[1];
    let cz = hole.center_norm[2];
    let center = Vec3::new(
        bbox.min.x + (bbox.max.x - bbox.min.x) * cx,
        bbox.min.y + (bbox.max.y - bbox.min.y) * cy,
        bbox.min.z + (bbox.max.z - bbox.min.z) * cz,
    );
    let (axis, length_to_surface) = hole_axis_and_length(
        hole.direction,
        hole.center_norm,
        hole.length_mm,
        bbox,
        voxel_mm,
    );

    let radius = hole.radius_mm.max(voxel_mm * 0.75) * 1.15;
    let radius_sq = radius * radius;
    let corridor_pad = voxel_mm * 1.5;
    let corridor_min = -corridor_pad;
    let corridor_max = length_to_surface + corridor_pad;

    let (min_x, max_x, min_y, max_y, min_z, max_z) =
        corridor_index_bounds(grid, center, axis, length_to_surface, radius, corridor_pad);

    for z in min_z..=max_z {
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let i = grid.idx(x, y, z);
                if !keep[i] {
                    continue;
                }

                let p = grid.center_world(x, y, z);
                let d = p.sub(center);
                let proj = d.dot(axis);
                if proj < corridor_min || proj > corridor_max {
                    continue;
                }

                let radial_sq = d.dot(d) - (proj * proj);
                if radial_sq <= radius_sq {
                    keep[i] = false;
                }
            }
        }
    }
}

fn corridor_index_bounds(
    grid: &GridSpec,
    center: Vec3,
    axis: Vec3,
    length_to_surface: f32,
    radius: f32,
    pad: f32,
) -> (usize, usize, usize, usize, usize, usize) {
    let end = center.add(axis.scale(length_to_surface.max(0.0)));
    let reach = radius + pad + grid.voxel_mm;

    let min_w = center.min(end).sub(Vec3::new(reach, reach, reach));
    let max_w = center.max(end).add(Vec3::new(reach, reach, reach));

    let to_index_min = |value: f32, min_world: f32| -> isize {
        ((value - min_world) / grid.voxel_mm).floor() as isize
    };
    let to_index_max = |value: f32, min_world: f32| -> isize {
        ((value - min_world) / grid.voxel_mm).ceil() as isize
    };

    let min_x = to_index_min(min_w.x, grid.min.x).clamp(0, grid.nx as isize - 1) as usize;
    let max_x = to_index_max(max_w.x, grid.min.x).clamp(0, grid.nx as isize - 1) as usize;
    let min_y = to_index_min(min_w.y, grid.min.y).clamp(0, grid.ny as isize - 1) as usize;
    let max_y = to_index_max(max_w.y, grid.min.y).clamp(0, grid.ny as isize - 1) as usize;
    let min_z = to_index_min(min_w.z, grid.min.z).clamp(0, grid.nz as isize - 1) as usize;
    let max_z = to_index_max(max_w.z, grid.min.z).clamp(0, grid.nz as isize - 1) as usize;

    (min_x, max_x, min_y, max_y, min_z, max_z)
}

fn build_smooth_infill_mesh(
    source_bbox: &Aabb,
    grid: &GridSpec,
    solid: &[bool],
    keep: &[bool],
    infill_mode: InfillMode,
    infill_cell_mm: f32,
    infill_beam_radius_mm: f32,
) -> IndexedMesh {
    let spacing_mm = infill_cell_mm.clamp(3.0, 24.0);
    let radius_mm = infill_beam_radius_mm.clamp(0.25, 3.0);
    let sample_step = (grid.voxel_mm * 0.75).clamp(0.2, 1.2);
    let embed_pad = (radius_mm * 0.8).max(grid.voxel_mm * 0.8);
    let min_run_length = spacing_mm * 0.45;
    let circumference = std::f32::consts::TAU * radius_mm;
    let radial_segments = ((circumference / 0.45).ceil() as usize).clamp(14, 56);

    let center = source_bbox.min.add(source_bbox.max).scale(0.5);
    let extent = source_bbox.max.sub(source_bbox.min).scale(0.5);
    let dir_extent_pad = extent.length() + spacing_mm * 1.5;

    let directions: &[Vec3] = match infill_mode {
        InfillMode::Lattice => &[
            Vec3::new(1.0, 1.0, 1.0),
            Vec3::new(1.0, 1.0, -1.0),
            Vec3::new(1.0, -1.0, 1.0),
            Vec3::new(1.0, -1.0, -1.0),
        ],
        InfillMode::Pillar => &[Vec3::new(0.0, 0.0, 1.0)],
    };

    let mut soup = Vec::<f32>::new();
    for direction in directions {
        let axis = vec3_normalize(*direction).unwrap_or(Vec3::new(1.0, 1.0, 1.0));
        let helper = if axis.z.abs() < 0.95 {
            Vec3::new(0.0, 0.0, 1.0)
        } else {
            Vec3::new(0.0, 1.0, 0.0)
        };
        let basis_u = vec3_normalize(helper.cross(axis)).unwrap_or(Vec3::new(1.0, 0.0, 0.0));
        let basis_v = vec3_normalize(axis.cross(basis_u)).unwrap_or(Vec3::new(0.0, 1.0, 0.0));

        let u_extent = projected_half_extent(extent, basis_u) + spacing_mm;
        let v_extent = projected_half_extent(extent, basis_v) + spacing_mm;
        let line_span = dir_extent_pad * 2.0;
        let line_sample_count = (line_span / sample_step).ceil() as usize;
        let u_steps = ((u_extent * 2.0) / spacing_mm).ceil() as isize;
        let v_steps = ((v_extent * 2.0) / spacing_mm).ceil() as isize;

        for u_step in 0..=u_steps {
            let u_offset = -u_extent + u_step as f32 * spacing_mm;
            for v_step in 0..=v_steps {
                let v_offset = -v_extent + v_step as f32 * spacing_mm;
                let line_origin = center
                    .add(basis_u.scale(u_offset))
                    .add(basis_v.scale(v_offset))
                    .sub(axis.scale(dir_extent_pad));

                let mut run_start: Option<f32> = None;
                let mut last_inside_t = 0.0f32;
                for sample_idx in 0..=line_sample_count {
                    let t = sample_idx as f32 * sample_step;
                    let point = line_origin.add(axis.scale(t));
                    let inside = point_samples_carved_cavity(grid, solid, keep, point);
                    if inside {
                        if run_start.is_none() {
                            run_start = Some(t);
                        }
                        last_inside_t = t;
                    } else if let Some(start_t) = run_start.take() {
                        append_infill_beam_segment(
                            &mut soup,
                            line_origin,
                            axis,
                            start_t,
                            last_inside_t,
                            embed_pad,
                            min_run_length,
                            radius_mm,
                            radial_segments,
                        );
                    }
                }

                if let Some(start_t) = run_start.take() {
                    append_infill_beam_segment(
                        &mut soup,
                        line_origin,
                        axis,
                        start_t,
                        last_inside_t,
                        embed_pad,
                        min_run_length,
                        radius_mm,
                        radial_segments,
                    );
                }
            }
        }
    }

    if soup.is_empty() {
        return IndexedMesh::default();
    }

    normalize_mesh_for_boolean(IndexedMesh::from_triangle_soup(&soup, 1e-6))
}

fn append_infill_beam_segment(
    soup: &mut Vec<f32>,
    line_origin: Vec3,
    axis: Vec3,
    start_t: f32,
    end_t: f32,
    embed_pad: f32,
    min_run_length: f32,
    radius_mm: f32,
    radial_segments: usize,
) {
    let length = (end_t - start_t) + embed_pad * 2.0;
    if length < min_run_length {
        return;
    }

    let origin = line_origin.add(axis.scale((start_t - embed_pad).max(0.0)));
    let beam = build_cylinder_mesh(origin, axis, radius_mm, radius_mm, length, radial_segments);
    soup.extend_from_slice(&beam.to_triangle_soup());
}

#[inline]
fn point_samples_carved_cavity(
    grid: &GridSpec,
    solid: &[bool],
    keep: &[bool],
    point: Vec3,
) -> bool {
    let x = ((point.x - grid.min.x) / grid.voxel_mm).floor() as isize;
    let y = ((point.y - grid.min.y) / grid.voxel_mm).floor() as isize;
    let z = ((point.z - grid.min.z) / grid.voxel_mm).floor() as isize;
    if !grid.in_bounds(x, y, z) {
        return false;
    }
    let i = grid.idx(x as usize, y as usize, z as usize);
    solid[i] && !keep[i]
}

#[inline]
fn projected_half_extent(extent: Vec3, axis: Vec3) -> f32 {
    extent.x * axis.x.abs() + extent.y * axis.y.abs() + extent.z * axis.z.abs()
}

pub fn punch_cylinders(mesh: IndexedMesh, options: &HolePunchOptions) -> HolePunchOutcome {
    let source_triangle_count = mesh.triangle_count();
    if source_triangle_count == 0 || mesh.positions.is_empty() || options.punches.is_empty() {
        return HolePunchOutcome {
            mesh,
            report: HolePunchReport {
                source_triangle_count,
                output_triangle_count: source_triangle_count,
                removed_triangle_count: 0,
                punch_count: options.punches.len(),
            },
        };
    }

    #[cfg(feature = "manifold")]
    {
        eprintln!(
            "[dragonfruit-mesh-repair] hole punch: manifold-only mode start tris={} verts={} punches={}",
            mesh.triangle_count(),
            mesh.vertex_count(),
            options.punches.len()
        );

        if let Some(outcome) =
            punch_cylinders_manifold(mesh.clone(), options, source_triangle_count)
        {
            eprintln!(
                "[dragonfruit-mesh-repair] hole punch: direct manifold boolean succeeded tris={} -> {}",
                source_triangle_count,
                outcome.report.output_triangle_count
            );
            return outcome;
        }

        eprintln!(
            "[dragonfruit-mesh-repair] hole punch: direct manifold boolean failed, trying welded retries"
        );

        // Retry manifold punching on progressively more welded/normalized
        // variants before falling back to voxel punching.
        for weld_epsilon in [2e-6_f32, 5e-6_f32, 1e-5_f32] {
            let retry_mesh = normalize_mesh_for_boolean_with_weld(mesh.clone(), weld_epsilon);
            eprintln!(
                "[dragonfruit-mesh-repair] hole punch: retry weld_epsilon={weld_epsilon:.1e} tris={} verts={}",
                retry_mesh.triangle_count(),
                retry_mesh.vertex_count()
            );
            if retry_mesh.triangles.is_empty() || retry_mesh.positions.is_empty() {
                eprintln!(
                    "[dragonfruit-mesh-repair] hole punch: retry weld_epsilon={weld_epsilon:.1e} skipped because mesh became empty"
                );
                continue;
            }
            if let Some(outcome) =
                punch_cylinders_manifold(retry_mesh, options, source_triangle_count)
            {
                eprintln!(
                    "[dragonfruit-mesh-repair] hole punch: retry succeeded weld_epsilon={weld_epsilon:.1e} tris={} -> {}",
                    source_triangle_count,
                    outcome.report.output_triangle_count
                );
                return outcome;
            }
            eprintln!(
                "[dragonfruit-mesh-repair] hole punch: retry failed weld_epsilon={weld_epsilon:.1e}"
            );
        }

        eprintln!(
            "[dragonfruit-mesh-repair] hole punch: all manifold attempts failed; refusing voxel fallback and returning original mesh unchanged"
        );
        return HolePunchOutcome {
            mesh,
            report: HolePunchReport {
                source_triangle_count,
                output_triangle_count: source_triangle_count,
                removed_triangle_count: 0,
                punch_count: options.punches.len(),
            },
        };
    }

    #[cfg(not(feature = "manifold"))]
    {
        let source_bbox = mesh.bbox();
        let diag = source_bbox.diag().max(1e-3);

        let min_radius = options
            .punches
            .iter()
            .map(|p| p.radius_mm.max(0.1))
            .fold(f32::INFINITY, f32::min);
        let detail_voxel = if min_radius.is_finite() {
            (min_radius / 6.0).max(0.02)
        } else {
            0.08
        };
        let coarse_voxel = (diag / 220.0).max(0.02);
        let voxel_mm = detail_voxel.min(coarse_voxel).clamp(0.02, 0.2);

        // Pad by 1 voxel so outside flood-fill has a guaranteed margin.
        let padded_min = source_bbox.min.sub(Vec3::new(voxel_mm, voxel_mm, voxel_mm));
        let padded_max = source_bbox.max.add(Vec3::new(voxel_mm, voxel_mm, voxel_mm));
        let padded = Aabb {
            min: padded_min,
            max: padded_max,
        };

        let size = padded.max.sub(padded.min);
        let nx = ((size.x / voxel_mm).ceil() as usize).max(4);
        let ny = ((size.y / voxel_mm).ceil() as usize).max(4);
        let nz = ((size.z / voxel_mm).ceil() as usize).max(4);

        let grid = GridSpec {
            nx,
            ny,
            nz,
            voxel_mm,
            min: padded.min,
        };

        let tri_cache: Vec<TriangleCache> = mesh
            .triangles
            .iter()
            .map(|tri| {
                let a = mesh.positions[tri[0] as usize];
                let b = mesh.positions[tri[1] as usize];
                let c = mesh.positions[tri[2] as usize];
                TriangleCache::from_points(a, b, c)
            })
            .collect();

        let mut surface = vec![false; nx * ny * nz];
        let voxel_diag_half = (3.0f32).sqrt() * voxel_mm * 0.5;

        for tri in &tri_cache {
            let min_ix =
                (((tri.min.x - grid.min.x) / voxel_mm).floor() as isize - 1).max(0) as usize;
            let max_ix = (((tri.max.x - grid.min.x) / voxel_mm).ceil() as isize + 1)
                .min(nx as isize - 1) as usize;
            let min_iy =
                (((tri.min.y - grid.min.y) / voxel_mm).floor() as isize - 1).max(0) as usize;
            let max_iy = (((tri.max.y - grid.min.y) / voxel_mm).ceil() as isize + 1)
                .min(ny as isize - 1) as usize;
            let min_iz =
                (((tri.min.z - grid.min.z) / voxel_mm).floor() as isize - 1).max(0) as usize;
            let max_iz = (((tri.max.z - grid.min.z) / voxel_mm).ceil() as isize + 1)
                .min(nz as isize - 1) as usize;

            for z in min_iz..=max_iz {
                for y in min_iy..=max_iy {
                    for x in min_ix..=max_ix {
                        let p = grid.center_world(x, y, z);
                        let d = point_triangle_distance(p, tri.a, tri.b, tri.c);
                        if d <= voxel_diag_half {
                            surface[grid.idx(x, y, z)] = true;
                        }
                    }
                }
            }
        }

        let mut outside = vec![false; nx * ny * nz];
        let mut q = VecDeque::<(usize, usize, usize)>::new();

        let mut push_seed = |x: usize, y: usize, z: usize| {
            let i = grid.idx(x, y, z);
            if surface[i] || outside[i] {
                return;
            }
            outside[i] = true;
            q.push_back((x, y, z));
        };

        for x in 0..nx {
            for y in 0..ny {
                push_seed(x, y, 0);
                push_seed(x, y, nz - 1);
            }
        }
        for x in 0..nx {
            for z in 0..nz {
                push_seed(x, 0, z);
                push_seed(x, ny - 1, z);
            }
        }
        for y in 0..ny {
            for z in 0..nz {
                push_seed(0, y, z);
                push_seed(nx - 1, y, z);
            }
        }

        while let Some((x, y, z)) = q.pop_front() {
            for (dx, dy, dz) in N6 {
                let nx_i = x as isize + dx;
                let ny_i = y as isize + dy;
                let nz_i = z as isize + dz;
                if !grid.in_bounds(nx_i, ny_i, nz_i) {
                    continue;
                }
                let ux = nx_i as usize;
                let uy = ny_i as usize;
                let uz = nz_i as usize;
                let i = grid.idx(ux, uy, uz);
                if surface[i] || outside[i] {
                    continue;
                }
                outside[i] = true;
                q.push_back((ux, uy, uz));
            }
        }

        let mut solid: Vec<bool> = outside.iter().map(|is_outside| !*is_outside).collect();

        let drain_holes: Vec<DrainHoleSpec> = options
            .punches
            .iter()
            .map(|p| DrainHoleSpec {
                center_norm: p.center_norm,
                radius_mm: p.radius_mm,
                direction: p.direction,
                length_mm: p.length_mm,
            })
            .collect();

        refine_solid_near_punches_with_parity(&grid, &mut solid, &mesh, &source_bbox, &drain_holes);

        let mut keep = solid.clone();

        for hole in &drain_holes {
            apply_drain_hole_corridor(&grid, &mut keep, hole, &source_bbox, voxel_mm);
        }

        let tunnel_mesh = voxel_cavity_boundary_mesh(&grid, &solid, &keep);
        let filtered_source =
            filter_source_mesh_for_punch_openings(&mesh, &drain_holes, &source_bbox, voxel_mm);
        let out = merge_meshes(&filtered_source, &tunnel_mesh);
        let output_triangle_count = out.triangle_count();

        return HolePunchOutcome {
            mesh: out,
            report: HolePunchReport {
                source_triangle_count,
                output_triangle_count,
                removed_triangle_count: source_triangle_count.saturating_sub(output_triangle_count),
                punch_count: options.punches.len(),
            },
        };
    }
}

#[cfg(feature = "manifold")]
fn punch_cylinders_manifold(
    mesh: IndexedMesh,
    options: &HolePunchOptions,
    source_triangle_count: usize,
) -> Option<HolePunchOutcome> {
    use manifold_csg::Manifold;

    let src_positions: Vec<f32> = mesh
        .positions
        .iter()
        .flat_map(|v| [v.x, v.y, v.z])
        .collect();
    let src_indices: Vec<u32> = mesh.triangles.iter().flat_map(|t| *t).collect();
    let model = match Manifold::from_mesh_f32(&src_positions, 3, &src_indices) {
        Ok(model) => model,
        Err(err) => {
            eprintln!(
                "[dragonfruit-mesh-repair] hole punch manifold: source mesh rejected ({err:?}) tris={} verts={}",
                mesh.triangle_count(),
                mesh.vertex_count()
            );
            return None;
        }
    };
    if model.is_empty() || model.num_tri() == 0 {
        eprintln!(
            "[dragonfruit-mesh-repair] hole punch manifold: source mesh produced empty manifold tris={} verts={}",
            mesh.triangle_count(),
            mesh.vertex_count()
        );
        return None;
    }

    let bbox = mesh.bbox();
    let mut cutters: Option<Manifold> = None;
    let mut valid_punch_count = 0usize;

    for punch in &options.punches {
        if punch.radius_mm <= 0.0 {
            continue;
        }

        // Do not clamp center_norm to [0,1] — the gizmo allows pulling holes
        // outside the model bbox, and the cylinder should remain exactly where
        // the user placed it. If the cylinder does not intersect the mesh the
        // boolean is a no-op (correct), and partial intersections cut correctly.
        let cx = punch.center_norm[0];
        let cy = punch.center_norm[1];
        let cz = punch.center_norm[2];
        let center = Vec3::new(
            bbox.min.x + (bbox.max.x - bbox.min.x) * cx,
            bbox.min.y + (bbox.max.y - bbox.min.y) * cy,
            bbox.min.z + (bbox.max.z - bbox.min.z) * cz,
        );

        let (axis, length_mm) = hole_axis_and_length(
            punch.direction,
            punch.center_norm,
            punch.length_mm,
            &bbox,
            0.02,
        );

        if length_mm <= 1e-4 {
            continue;
        }

        let radius = punch.radius_mm.max(0.02);
        let radius_y = punch.radius_y_mm.unwrap_or(punch.radius_mm).max(0.02);
        let circumference = std::f32::consts::TAU * radius.max(radius_y);
        let radial_segments = ((circumference / 0.7).ceil() as usize).clamp(16, 80);
        let punch_mesh =
            build_cylinder_mesh(center, axis, radius, radius_y, length_mm, radial_segments);
        if punch_mesh.triangles.is_empty() {
            continue;
        }

        let p_positions: Vec<f32> = punch_mesh
            .positions
            .iter()
            .flat_map(|v| [v.x, v.y, v.z])
            .collect();
        let p_indices: Vec<u32> = punch_mesh.triangles.iter().flat_map(|t| *t).collect();

        let punch_m = match Manifold::from_mesh_f32(&p_positions, 3, &p_indices) {
            Ok(m) if !m.is_empty() && m.num_tri() > 0 => m,
            Ok(_) => {
                eprintln!(
                    "[dragonfruit-mesh-repair] hole punch manifold: punch #{:?} became empty radius_mm={} length_mm={} segments={}",
                    punch.center_norm,
                    radius,
                    length_mm,
                    radial_segments
                );
                continue;
            }
            Err(err) => {
                eprintln!(
                    "[dragonfruit-mesh-repair] hole punch manifold: punch mesh rejected center={:?} radius_mm={} length_mm={} segments={} ({err:?})",
                    punch.center_norm,
                    radius,
                    length_mm,
                    radial_segments
                );
                continue;
            }
        };

        valid_punch_count += 1;
        cutters = Some(match cutters {
            Some(existing) => existing.union(&punch_m),
            None => punch_m,
        });
    }

    let Some(cutters) = cutters else {
        return Some(HolePunchOutcome {
            mesh,
            report: HolePunchReport {
                source_triangle_count,
                output_triangle_count: source_triangle_count,
                removed_triangle_count: 0,
                punch_count: options.punches.len(),
            },
        });
    };

    let model = model.difference(&cutters);
    if model.is_empty() || model.num_tri() == 0 {
        eprintln!(
            "[dragonfruit-mesh-repair] hole punch manifold: batched difference became empty after {} valid punches",
            valid_punch_count
        );
        return Some(HolePunchOutcome {
            mesh: IndexedMesh::default(),
            report: HolePunchReport {
                source_triangle_count,
                output_triangle_count: 0,
                removed_triangle_count: source_triangle_count,
                punch_count: options.punches.len(),
            },
        });
    }

    if model.is_empty() || model.num_tri() == 0 {
        return Some(HolePunchOutcome {
            mesh: IndexedMesh::default(),
            report: HolePunchReport {
                source_triangle_count,
                output_triangle_count: 0,
                removed_triangle_count: source_triangle_count,
                punch_count: options.punches.len(),
            },
        });
    }

    let (vp, np, ti) = model.to_mesh_f32();
    if np != 3 || ti.is_empty() || vp.is_empty() {
        eprintln!(
            "[dragonfruit-mesh-repair] hole punch manifold: invalid output np={} verts={} tris={}",
            np,
            vp.len(),
            ti.len()
        );
        return None;
    }

    let out_positions: Vec<Vec3> = vp
        .chunks_exact(np)
        .map(|c| Vec3::new(c[0], c[1], c[2]))
        .collect();
    let out_triangles: Vec<[u32; 3]> = ti.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();

    let out = IndexedMesh {
        positions: out_positions,
        triangles: out_triangles,
    };
    let output_triangle_count = out.triangle_count();

    Some(HolePunchOutcome {
        mesh: out,
        report: HolePunchReport {
            source_triangle_count,
            output_triangle_count,
            removed_triangle_count: source_triangle_count.saturating_sub(output_triangle_count),
            punch_count: options.punches.len(),
        },
    })
}

fn build_cylinder_mesh(
    origin: Vec3,
    axis: Vec3,
    radius: f32,
    radius_y: f32,
    length: f32,
    segments: usize,
) -> IndexedMesh {
    let axis = vec3_normalize(axis).unwrap_or(Vec3::new(0.0, 0.0, -1.0));

    // Build orthonormal basis (u, v, axis).
    let helper = if axis.z.abs() < 0.95 {
        Vec3::new(0.0, 0.0, 1.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let u = vec3_normalize(helper.cross(axis)).unwrap_or(Vec3::new(1.0, 0.0, 0.0));
    let v = vec3_normalize(axis.cross(u)).unwrap_or(Vec3::new(0.0, 1.0, 0.0));

    let segs = segments.max(8);
    let mut positions = Vec::<Vec3>::with_capacity(2 + segs * 2);
    let mut triangles = Vec::<[u32; 3]>::with_capacity(segs * 4);

    let bottom_center_index = 0u32;
    let top_center_index = 1u32;

    positions.push(origin);
    positions.push(origin.add(axis.scale(length)));

    // Rings — use separate X/Y radii for oval support.
    for i in 0..segs {
        let t = i as f32 / segs as f32;
        let theta = t * std::f32::consts::TAU;
        let cs = theta.cos();
        let sn = theta.sin();
        let radial = u.scale(cs * radius).add(v.scale(sn * radius_y));

        positions.push(origin.add(radial));
        positions.push(origin.add(axis.scale(length)).add(radial));
    }

    let ring_base = 2u32;

    for i in 0..segs as u32 {
        let next = (i + 1) % segs as u32;

        let bi = ring_base + i * 2;
        let ti = bi + 1;
        let bn = ring_base + next * 2;
        let tn = bn + 1;

        // Bottom cap (normal approximately -axis)
        triangles.push([bottom_center_index, bn, bi]);

        // Top cap (normal approximately +axis)
        triangles.push([top_center_index, ti, tn]);

        // Side quad split
        triangles.push([bi, bn, tn]);
        triangles.push([bi, tn, ti]);
    }

    IndexedMesh {
        positions,
        triangles,
    }
}

#[cfg(not(feature = "manifold"))]
fn refine_solid_near_punches_with_parity(
    grid: &GridSpec,
    solid: &mut [bool],
    mesh: &IndexedMesh,
    bbox: &Aabb,
    punches: &[DrainHoleSpec],
) {
    if punches.is_empty() {
        return;
    }

    let bvh = Bvh::build(mesh);
    let mut parity_cache: Vec<Option<bool>> = vec![None; solid.len()];

    for hole in punches {
        // Skip holes positioned outside the bbox — they cannot intersect the mesh.
        if hole.center_norm.iter().any(|&c| c < 0.0 || c > 1.0) {
            continue;
        }
        let cx = hole.center_norm[0];
        let cy = hole.center_norm[1];
        let cz = hole.center_norm[2];
        let center = Vec3::new(
            bbox.min.x + (bbox.max.x - bbox.min.x) * cx,
            bbox.min.y + (bbox.max.y - bbox.min.y) * cy,
            bbox.min.z + (bbox.max.z - bbox.min.z) * cz,
        );

        let (axis, length_to_surface) = hole_axis_and_length(
            hole.direction,
            hole.center_norm,
            hole.length_mm,
            bbox,
            grid.voxel_mm,
        );

        let radius = hole.radius_mm.max(grid.voxel_mm * 0.75) * 1.2;
        let radius_sq = radius * radius;
        let corridor_pad = grid.voxel_mm * 1.5;
        let corridor_min = -corridor_pad;
        let corridor_max = length_to_surface + corridor_pad;

        let (min_x, max_x, min_y, max_y, min_z, max_z) =
            corridor_index_bounds(grid, center, axis, length_to_surface, radius, corridor_pad);

        for z in min_z..=max_z {
            for y in min_y..=max_y {
                for x in min_x..=max_x {
                    let i = grid.idx(x, y, z);
                    if !solid[i] {
                        continue;
                    }

                    let p = grid.center_world(x, y, z);
                    let d = p.sub(center);
                    let proj = d.dot(axis);
                    if proj < corridor_min || proj > corridor_max {
                        continue;
                    }

                    let radial_sq = d.dot(d) - (proj * proj);
                    if radial_sq > radius_sq {
                        continue;
                    }

                    let is_inside = if let Some(cached) = parity_cache[i] {
                        cached
                    } else {
                        let computed = point_inside_mesh_parity(mesh, &bvh, p, grid.voxel_mm);
                        parity_cache[i] = Some(computed);
                        computed
                    };

                    if !is_inside {
                        solid[i] = false;
                    }
                }
            }
        }
    }
}

fn refine_non_surface_solid_components_with_parity(
    grid: &GridSpec,
    surface: &[bool],
    solid: &mut [bool],
    mesh: &IndexedMesh,
) {
    let mut visited = vec![false; solid.len()];
    let bvh = Bvh::build(mesh);
    let mut component = Vec::<usize>::new();
    let mut queue = VecDeque::<usize>::new();

    for start in 0..solid.len() {
        if visited[start] || !solid[start] || surface[start] {
            continue;
        }

        visited[start] = true;
        queue.push_back(start);
        component.clear();

        while let Some(i) = queue.pop_front() {
            component.push(i);
            let z = i / (grid.nx * grid.ny);
            let rem = i - z * grid.nx * grid.ny;
            let y = rem / grid.nx;
            let x = rem - y * grid.nx;

            for (dx, dy, dz) in N6 {
                let nx_i = x as isize + dx;
                let ny_i = y as isize + dy;
                let nz_i = z as isize + dz;
                if !grid.in_bounds(nx_i, ny_i, nz_i) {
                    continue;
                }

                let ni = grid.idx(nx_i as usize, ny_i as usize, nz_i as usize);
                if visited[ni] || !solid[ni] || surface[ni] {
                    continue;
                }

                visited[ni] = true;
                queue.push_back(ni);
            }
        }

        let sample = component[0];
        let z = sample / (grid.nx * grid.ny);
        let rem = sample - z * grid.nx * grid.ny;
        let y = rem / grid.nx;
        let x = rem - y * grid.nx;
        let sample_p = grid.center_world(x, y, z);

        if !point_inside_mesh_parity(mesh, &bvh, sample_p, grid.voxel_mm) {
            for &i in &component {
                solid[i] = false;
            }
        }
    }
}

fn label_void_components(grid: &GridSpec, solid: &[bool]) -> Vec<i32> {
    let mut labels = vec![-1i32; solid.len()];
    let mut queue = VecDeque::<usize>::new();
    let mut next_label = 0i32;

    for start in 0..solid.len() {
        if solid[start] || labels[start] >= 0 {
            continue;
        }

        labels[start] = next_label;
        queue.push_back(start);

        while let Some(i) = queue.pop_front() {
            let z = i / (grid.nx * grid.ny);
            let rem = i - z * grid.nx * grid.ny;
            let y = rem / grid.nx;
            let x = rem - y * grid.nx;

            for (dx, dy, dz) in N6 {
                let nx_i = x as isize + dx;
                let ny_i = y as isize + dy;
                let nz_i = z as isize + dz;
                if !grid.in_bounds(nx_i, ny_i, nz_i) {
                    continue;
                }

                let ni = grid.idx(nx_i as usize, ny_i as usize, nz_i as usize);
                if solid[ni] || labels[ni] >= 0 {
                    continue;
                }

                labels[ni] = next_label;
                queue.push_back(ni);
            }
        }

        next_label += 1;
    }

    labels
}

fn preserve_source_void_separators(
    grid: &GridSpec,
    solid: &[bool],
    void_components: &[i32],
    keep: &mut [bool],
) {
    for z in 0..grid.nz {
        for y in 0..grid.ny {
            for x in 0..grid.nx {
                let i = grid.idx(x, y, z);
                if !solid[i] || keep[i] {
                    continue;
                }

                let mut first_label = -1i32;
                let mut separates_distinct_voids = false;

                for (dx, dy, dz) in N6 {
                    let nx_i = x as isize + dx;
                    let ny_i = y as isize + dy;
                    let nz_i = z as isize + dz;
                    if !grid.in_bounds(nx_i, ny_i, nz_i) {
                        continue;
                    }

                    let ni = grid.idx(nx_i as usize, ny_i as usize, nz_i as usize);
                    if solid[ni] {
                        continue;
                    }

                    let label = void_components[ni];
                    if label < 0 {
                        continue;
                    }

                    if first_label < 0 {
                        first_label = label;
                    } else if label != first_label {
                        separates_distinct_voids = true;
                        break;
                    }
                }

                if separates_distinct_voids {
                    keep[i] = true;
                }
            }
        }
    }
}

fn point_inside_mesh_parity(mesh: &IndexedMesh, bvh: &Bvh, p: Vec3, voxel_mm: f32) -> bool {
    // Skewed direction avoids axis-aligned degeneracy against many triangles.
    let ray_dir = Vec3::new(0.893, 0.372, 0.254);
    let origin = p.add(ray_dir.scale(voxel_mm * 0.173));
    (bvh.ray_hit_count(mesh, origin, ray_dir) & 1) == 1
}

#[cfg(not(feature = "manifold"))]
fn filter_source_mesh_for_punch_openings(
    mesh: &IndexedMesh,
    punches: &[DrainHoleSpec],
    bbox: &Aabb,
    voxel_mm: f32,
) -> IndexedMesh {
    let mut out = IndexedMesh {
        positions: mesh.positions.clone(),
        triangles: Vec::with_capacity(mesh.triangles.len()),
    };

    if punches.is_empty() {
        out.triangles.extend_from_slice(&mesh.triangles);
        return out;
    }

    for tri in &mesh.triangles {
        let a = mesh.positions[tri[0] as usize];
        let b = mesh.positions[tri[1] as usize];
        let c = mesh.positions[tri[2] as usize];
        let centroid = a.add(b).add(c).scale(1.0 / 3.0);

        let mut drop = false;
        for hole in punches {
            // Remove where source shell triangles overlap punch corridors so
            // tunnel openings fully break through both shell faces.
            if triangle_overlaps_drain_hole_cylinder(a, b, c, centroid, hole, bbox, voxel_mm) {
                drop = true;
                break;
            }
        }

        if !drop {
            out.triangles.push(*tri);
        }
    }

    out
}

#[cfg(not(feature = "manifold"))]
fn triangle_overlaps_drain_hole_cylinder(
    a: Vec3,
    b: Vec3,
    c: Vec3,
    centroid: Vec3,
    hole: &DrainHoleSpec,
    bbox: &Aabb,
    voxel_mm: f32,
) -> bool {
    // If the hole center is outside the bbox, no triangle can overlap it.
    if hole.center_norm.iter().any(|&c| c < 0.0 || c > 1.0) {
        return false;
    }
    let cx = hole.center_norm[0];
    let cy = hole.center_norm[1];
    let cz = hole.center_norm[2];
    let center = Vec3::new(
        bbox.min.x + (bbox.max.x - bbox.min.x) * cx,
        bbox.min.y + (bbox.max.y - bbox.min.y) * cy,
        bbox.min.z + (bbox.max.z - bbox.min.z) * cz,
    );

    let (axis, length_to_surface) = hole_axis_and_length(
        hole.direction,
        hole.center_norm,
        hole.length_mm,
        bbox,
        voxel_mm,
    );

    let radius = hole.radius_mm.max(voxel_mm * 0.55) * 1.03;
    let radius_sq = radius * radius;
    let length_pad = voxel_mm * 0.55;
    let min_t = -length_pad;
    let max_t = length_to_surface + length_pad;

    let point_inside = |p: Vec3| {
        let d = p.sub(center);
        let t = d.dot(axis);
        if t < min_t || t > max_t {
            return false;
        }
        let radial_sq = d.dot(d) - t * t;
        radial_sq <= radius_sq
    };

    // Fast point checks first.
    if point_inside(a) || point_inside(b) || point_inside(c) || point_inside(centroid) {
        return true;
    }

    // Then robust segment-vs-cylinder-axis checks for each triangle edge.
    segment_overlaps_finite_cylinder(a, b, center, axis, min_t, max_t, radius_sq)
        || segment_overlaps_finite_cylinder(b, c, center, axis, min_t, max_t, radius_sq)
        || segment_overlaps_finite_cylinder(c, a, center, axis, min_t, max_t, radius_sq)
}

#[cfg(not(feature = "manifold"))]
fn segment_overlaps_finite_cylinder(
    p0: Vec3,
    p1: Vec3,
    cyl_origin: Vec3,
    cyl_axis: Vec3,
    min_t: f32,
    max_t: f32,
    radius_sq: f32,
) -> bool {
    let d = p1.sub(p0); // segment direction
    let m = p0.sub(cyl_origin);

    let dd = d.dot(d).max(1e-12);
    let da = d.dot(cyl_axis);
    let ma = m.dot(cyl_axis);

    // Closest approach between segment and infinite axis line.
    let s = (-(m.dot(d) - ma * da) / dd).clamp(0.0, 1.0);
    let p = p0.add(d.scale(s));
    let dp = p.sub(cyl_origin);
    let t = dp.dot(cyl_axis);
    let t_clamped = t.clamp(min_t, max_t);
    let radial = dp.sub(cyl_axis.scale(t_clamped));
    let radial_sq = radial.dot(radial);

    radial_sq <= radius_sq
}

fn hole_axis_and_length(
    direction: Option<[f32; 3]>,
    center_norm: [f32; 3],
    length_mm: Option<f32>,
    bbox: &Aabb,
    tolerance_mm: f32,
) -> (Vec3, f32) {
    if let Some(dir) = direction {
        if let Some(axis) = vec3_normalize(Vec3::new(dir[0], dir[1], dir[2])) {
            let length = length_mm
                .unwrap_or_else(|| bbox.diag())
                .max(tolerance_mm * 2.0);
            return (axis, length);
        }
    }

    let cx = center_norm[0].clamp(0.0, 1.0);
    let cy = center_norm[1].clamp(0.0, 1.0);
    let cz = center_norm[2].clamp(0.0, 1.0);
    let center = Vec3::new(
        bbox.min.x + (bbox.max.x - bbox.min.x) * cx,
        bbox.min.y + (bbox.max.y - bbox.min.y) * cy,
        bbox.min.z + (bbox.max.z - bbox.min.z) * cz,
    );

    let distances = [
        (center.x - bbox.min.x, Vec3::new(-1.0, 0.0, 0.0)),
        (bbox.max.x - center.x, Vec3::new(1.0, 0.0, 0.0)),
        (center.y - bbox.min.y, Vec3::new(0.0, -1.0, 0.0)),
        (bbox.max.y - center.y, Vec3::new(0.0, 1.0, 0.0)),
        (center.z - bbox.min.z, Vec3::new(0.0, 0.0, -1.0)),
        (bbox.max.z - center.z, Vec3::new(0.0, 0.0, 1.0)),
    ];

    distances
        .iter()
        .copied()
        .min_by(|(da, _), (db, _)| da.total_cmp(db))
        .map(|(length, axis)| (axis, length.max(tolerance_mm * 2.0)))
        .unwrap_or((Vec3::new(0.0, 0.0, -1.0), tolerance_mm * 2.0))
}

fn vec3_normalize(v: Vec3) -> Option<Vec3> {
    let len = v.length();
    if len <= 1e-6 {
        None
    } else {
        Some(v.scale(1.0 / len))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unit icosphere generator for cavity-quality integration tests
    /// (methodology ported from the 2026-07-12 audit probe binary).
    fn test_icosphere(radius: f32, subdivisions: u32) -> IndexedMesh {
        let t = (1.0 + 5.0f32.sqrt()) / 2.0;
        let mut verts: Vec<Vec3> = vec![
            Vec3::new(-1.0, t, 0.0),
            Vec3::new(1.0, t, 0.0),
            Vec3::new(-1.0, -t, 0.0),
            Vec3::new(1.0, -t, 0.0),
            Vec3::new(0.0, -1.0, t),
            Vec3::new(0.0, 1.0, t),
            Vec3::new(0.0, -1.0, -t),
            Vec3::new(0.0, 1.0, -t),
            Vec3::new(t, 0.0, -1.0),
            Vec3::new(t, 0.0, 1.0),
            Vec3::new(-t, 0.0, -1.0),
            Vec3::new(-t, 0.0, 1.0),
        ];
        let mut faces: Vec<[u32; 3]> = vec![
            [0, 11, 5],
            [0, 5, 1],
            [0, 1, 7],
            [0, 7, 10],
            [0, 10, 11],
            [1, 5, 9],
            [5, 11, 4],
            [11, 10, 2],
            [10, 7, 6],
            [7, 1, 8],
            [3, 9, 4],
            [3, 4, 2],
            [3, 2, 6],
            [3, 6, 8],
            [3, 8, 9],
            [4, 9, 5],
            [2, 4, 11],
            [6, 2, 10],
            [8, 6, 7],
            [9, 8, 1],
        ];

        for _ in 0..subdivisions {
            let mut midpoint_cache: std::collections::HashMap<(u32, u32), u32> =
                std::collections::HashMap::new();
            let mut midpoint = |a: u32, b: u32, verts: &mut Vec<Vec3>| -> u32 {
                let key = if a < b { (a, b) } else { (b, a) };
                if let Some(&idx) = midpoint_cache.get(&key) {
                    return idx;
                }
                let pa = verts[a as usize];
                let pb = verts[b as usize];
                let mid = Vec3::new(
                    (pa.x + pb.x) * 0.5,
                    (pa.y + pb.y) * 0.5,
                    (pa.z + pb.z) * 0.5,
                );
                let idx = verts.len() as u32;
                verts.push(mid);
                midpoint_cache.insert(key, idx);
                idx
            };
            let mut next_faces = Vec::with_capacity(faces.len() * 4);
            for [a, b, c] in faces {
                let ab = midpoint(a, b, &mut verts);
                let bc = midpoint(b, c, &mut verts);
                let ca = midpoint(c, a, &mut verts);
                next_faces.push([a, ab, ca]);
                next_faces.push([b, bc, ab]);
                next_faces.push([c, ca, bc]);
                next_faces.push([ab, bc, ca]);
            }
            faces = next_faces;
        }

        // Project all vertices onto the sphere.
        for v in &mut verts {
            let len = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt().max(1e-9);
            let s = radius / len;
            *v = Vec3::new(v.x * s, v.y * s, v.z * s);
        }

        IndexedMesh {
            positions: verts,
            triangles: faces,
        }
    }

    fn count_edge_connected_components(mesh: &IndexedMesh) -> usize {
        let topo = crate::core::halfedge::Topology::build(mesh);
        let n = mesh.triangles.len();
        let mut parent: Vec<usize> = (0..n).collect();
        fn find(parent: &mut Vec<usize>, mut i: usize) -> usize {
            while parent[i] != i {
                parent[i] = parent[parent[i]];
                i = parent[i];
            }
            i
        }
        for info in topo.edges.values() {
            let mut faces = info.faces.iter();
            if let Some(&first) = faces.next() {
                let root = find(&mut parent, first as usize);
                for &other in faces {
                    let other_root = find(&mut parent, other as usize);
                    parent[other_root] = root;
                }
            }
        }
        let mut roots = std::collections::HashSet::new();
        for i in 0..n {
            let root = find(&mut parent, i);
            roots.insert(root);
        }
        roots.len()
    }

    /// P0 integration regression test (audit fix #2/#3/#3b): a smoothed
    /// cavity generated from a clean closed source mesh must itself be a
    /// single watertight surface. Before the P0 fixes, the per-tetrahedron
    /// hard-label fallback in the polygonizer emitted thousands of small
    /// open "shard" fragments (measured in the 2026-07-12 audit), whose
    /// boundary edges made manifold conversion structurally impossible and
    /// corrupted cross-section stencil rendering.
    #[test]
    fn smoothed_cavity_from_sphere_is_single_watertight_component() {
        let sphere = test_icosphere(20.0, 3);
        let options = HollowOptions {
            mode: HollowMode::Cavity,
            voxel_resolution: 64,
            shell_thickness_mm: 1.2,
            smooth_internal_surfaces: true,
            preview_cavity_only: true,
            ..HollowOptions::default()
        };

        let outcome = hollow_voxel(sphere, &options);
        let cavity = &outcome.mesh; // preview_cavity_only: out mesh IS the cavity
        assert!(
            cavity.triangle_count() > 1000,
            "expected a substantial cavity mesh, got {} triangles",
            cavity.triangle_count()
        );

        let topo = crate::core::halfedge::Topology::build(cavity);
        let boundary = topo.boundary_edges().len();
        let components = count_edge_connected_components(cavity);
        assert_eq!(
            boundary, 0,
            "smoothed cavity has {boundary} boundary edges (open shard fragments)"
        );
        assert_eq!(
            components, 1,
            "smoothed cavity split into {components} edge-connected components"
        );
    }

    /// P0 unit regression tests (audit fix #4): the weld-retry gate must
    /// only allow retries for defect classes vertex welding can actually
    /// fix (hairline boundary cracks), and must skip provably futile
    /// retries (non-manifold edges, inconsistent winding, or no defect).
    #[test]
    fn weld_gate_classifies_defect_classes() {
        // Closed tetrahedron with consistent outward winding: no defects.
        let tet = IndexedMesh {
            positions: vec![
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
            ],
            triangles: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]],
        };
        let clean = summarize_mesh_defects(&tet);
        assert_eq!(clean.boundary_edges, 0);
        assert_eq!(clean.non_manifold_edges, 0);
        assert_eq!(clean.inconsistent_edges, 0);
        assert!(
            !weld_retries_worthwhile(&clean),
            "no defects -> nothing for welding to fix"
        );

        // Same tetrahedron with one face removed: boundary-only defect,
        // the one class welding could conceivably repair.
        let open = IndexedMesh {
            positions: tet.positions.clone(),
            triangles: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3]],
        };
        let open_defects = summarize_mesh_defects(&open);
        assert!(open_defects.boundary_edges > 0);
        assert_eq!(open_defects.non_manifold_edges, 0);
        assert!(
            weld_retries_worthwhile(&open_defects),
            "boundary-only defects are weld-worthy"
        );

        // Third face glued onto an existing edge: non-manifold edge —
        // welding can never fix this, retries must be skipped.
        let mut non_manifold = tet.clone();
        non_manifold.positions.push(Vec3::new(1.0, 1.0, 1.0));
        non_manifold.triangles.push([0, 1, 4]);
        let nm_defects = summarize_mesh_defects(&non_manifold);
        assert!(nm_defects.non_manifold_edges > 0);
        assert!(
            !weld_retries_worthwhile(&nm_defects),
            "non-manifold edges are not fixable by welding"
        );
    }

    /// P0 invariants guard (audit fix #5, behavior-preserving refactor):
    /// after normalization removes degenerate triangles, the mesh must have
    /// no unreferenced vertices, all indices in range, and all
    /// non-degenerate input triangles preserved. Guards the replacement of
    /// the second full triangle-soup re-weld with direct orphan compaction.
    #[test]
    fn normalize_with_weld_compacts_orphans_and_preserves_triangles() {
        // Two well-separated valid triangles plus one degenerate (zero-area)
        // triangle whose vertices appear nowhere else.
        let positions = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(0.0, 10.0, 0.0),
            Vec3::new(0.0, 0.0, 20.0),
            Vec3::new(10.0, 0.0, 20.0),
            Vec3::new(0.0, 10.0, 20.0),
            // Degenerate triangle: three collinear points far from the rest.
            Vec3::new(50.0, 50.0, 50.0),
            Vec3::new(51.0, 50.0, 50.0),
            Vec3::new(52.0, 50.0, 50.0),
        ];
        let triangles = vec![[0u32, 1, 2], [3, 4, 5], [6, 7, 8]];
        let mesh = IndexedMesh {
            positions,
            triangles,
        };

        let normalized = normalize_mesh_for_boolean_with_weld(mesh, 1e-6);

        assert_eq!(
            normalized.triangles.len(),
            2,
            "degenerate triangle should be removed"
        );
        let mut used = vec![false; normalized.positions.len()];
        for tri in &normalized.triangles {
            for &v in tri {
                assert!(
                    (v as usize) < normalized.positions.len(),
                    "index {v} out of range after compaction"
                );
                used[v as usize] = true;
            }
        }
        assert!(
            used.iter().all(|&u| u),
            "normalization left unreferenced vertices behind"
        );
    }

    /// P0 unit regression test (audit fix #2): a tetrahedron whose corners
    /// straddle the hard kept/carved labels but NOT the scalar field's sign
    /// must emit nothing — the isosurface does not pass through it. Before
    /// the fix, the per-tet fallback emitted midpoint triangles here,
    /// producing detached shard fragments.
    #[test]
    fn polygonizer_emits_nothing_for_label_only_crossings() {
        let grid = GridSpec {
            nx: 2,
            ny: 2,
            nz: 2,
            voxel_mm: 1.0,
            min: Vec3::new(0.0, 0.0, 0.0),
        };
        // All 8 corners classified; hard labels split 4/4 along x, but the
        // blurred scalar field is uniformly positive (crossing moved away).
        let mut positive = vec![false; 8];
        let mut negative = vec![false; 8];
        let scalar = vec![0.5f32; 8];
        for z in 0..2 {
            for y in 0..2 {
                for x in 0..2 {
                    let i = grid.idx(x, y, z);
                    if x == 0 {
                        positive[i] = true;
                    } else {
                        negative[i] = true;
                    }
                }
            }
        }

        let mesh = organic_boundary_mesh(&grid, &positive, &negative, &scalar);
        assert_eq!(
            mesh.triangle_count(),
            0,
            "label-only crossing emitted {} shard triangles",
            mesh.triangle_count()
        );
    }

    /// P0 unit regression test (audit fix #3b): blur must never flip the
    /// scalar sign of a kept voxel on the model's outer skin (6-adjacent to
    /// non-solid space) — a flip there lets the cavity isosurface exit
    /// through the model's outer surface at thin features.
    #[test]
    fn scalar_field_blur_cannot_flip_outer_skin_voxels() {
        // 5x5x5 grid: a 1-voxel-thick solid kept wall at x=1 (adjacent to
        // empty space at x=0), backed by a large carved mass at x=2..=3
        // whose strongly negative values would otherwise blur the thin
        // wall negative.
        let grid = GridSpec {
            nx: 5,
            ny: 5,
            nz: 5,
            voxel_mm: 1.0,
            min: Vec3::new(0.0, 0.0, 0.0),
        };
        let n = grid.nx * grid.ny * grid.nz;
        let mut solid = vec![false; n];
        let mut keep = vec![false; n];
        let mut dist = vec![0.0f32; n];
        for z in 0..5 {
            for y in 0..5 {
                for x in 1..=3 {
                    let i = grid.idx(x, y, z);
                    solid[i] = true;
                    if x == 1 {
                        keep[i] = true;
                        dist[i] = 0.0;
                    } else {
                        // Deep carved voxels: large dist makes shell_signed
                        // strongly negative.
                        dist[i] = 25.0;
                    }
                }
            }
        }

        let shell_voxels_f = 1.0;
        let field =
            build_smoothed_cavity_scalar_field(&grid, &solid, &keep, &dist, shell_voxels_f, 9);

        for z in 0..5 {
            for y in 0..5 {
                let i = grid.idx(1, y, z);
                assert!(
                    field[i] >= 0.0,
                    "outer-skin kept voxel (1,{y},{z}) blurred negative: {}",
                    field[i]
                );
            }
        }
    }

    #[test]
    fn parity_refinement_clears_enclosed_non_surface_cavity_component() {
        let grid = GridSpec {
            nx: 5,
            ny: 5,
            nz: 5,
            voxel_mm: 1.0,
            min: Vec3::new(0.0, 0.0, 0.0),
        };

        let mut solid = vec![false; grid.nx * grid.ny * grid.nz];
        let mut surface = vec![false; solid.len()];

        for z in 1..=3 {
            for y in 1..=3 {
                for x in 1..=3 {
                    let i = grid.idx(x, y, z);
                    solid[i] = true;
                    surface[i] = x == 1 || x == 3 || y == 1 || y == 3 || z == 1 || z == 3;
                }
            }
        }

        let cavity_index = grid.idx(2, 2, 2);
        assert!(solid[cavity_index]);
        assert!(!surface[cavity_index]);

        let mesh = hollow_box_mesh(1.0, 4.0, 2.0, 3.0);
        refine_non_surface_solid_components_with_parity(&grid, &surface, &mut solid, &mesh);

        assert!(
            !solid[cavity_index],
            "parity refinement should clear the enclosed cavity center"
        );
    }

    #[test]
    fn removed_voxel_collectors_emit_boundary_only_not_full_interior() {
        // 7x7x7 grid; a 5x5x5 solid block occupies indices 1..=5 on every
        // axis. Its outer 1-voxel-thick layer is "kept" (the shell), leaving
        // an inner 3x3x3 sub-block (indices 2..=4) as the removed cavity.
        // Of those 27 removed voxels, only the very center one (3,3,3) has
        // no face-adjacent kept neighbor - the other 26 sit on the visible
        // cavity wall and must still be emitted.
        let grid = GridSpec {
            nx: 7,
            ny: 7,
            nz: 7,
            voxel_mm: 1.0,
            min: Vec3::new(0.0, 0.0, 0.0),
        };

        let mut solid = vec![false; grid.nx * grid.ny * grid.nz];
        let mut keep = vec![false; solid.len()];

        for z in 1..=5 {
            for y in 1..=5 {
                for x in 1..=5 {
                    let i = grid.idx(x, y, z);
                    solid[i] = true;
                    if x == 1 || x == 5 || y == 1 || y == 5 || z == 1 || z == 5 {
                        keep[i] = true;
                    }
                }
            }
        }

        let center_index = grid.idx(3, 3, 3);
        let boundary_index = grid.idx(2, 2, 2);
        assert!(solid[center_index] && !keep[center_index]);
        assert!(solid[boundary_index] && !keep[boundary_index]);

        let indices = collect_removed_voxel_indices(&grid, &solid, &keep);
        assert_eq!(
            indices.len(),
            26,
            "expected only the 26 shell-adjacent removed voxels, not the full 27-voxel interior"
        );
        assert!(
            !indices.contains(&(center_index as u32)),
            "fully-occluded interior voxel should be excluded"
        );
        assert!(
            indices.contains(&(boundary_index as u32)),
            "cavity-wall-adjacent voxel should still be included"
        );

        let centers = collect_removed_voxel_centers(&grid, &solid, &keep);
        assert_eq!(centers.len(), 26 * 3);
    }

    #[test]
    fn lasso_selection_returns_full_through_depth_cavity_column_not_just_boundary() {
        // 5x5x5 solid block; the outer 1-voxel shell (any coord in {0, 4}) is
        // kept, leaving the inner 3x3x3 (coords 1..=3) as the removed cavity.
        // The dead-center voxel (2,2,2) is fully occluded (all 6 face
        // neighbours are also removed), so the boundary filter drops it from
        // the rendered/exported set — that is exactly the surface-peel
        // regression this Rust selection restores.
        let grid = GridSpec {
            nx: 5,
            ny: 5,
            nz: 5,
            voxel_mm: 1.0,
            min: Vec3::new(0.0, 0.0, 0.0),
        };

        let mut solid = vec![false; grid.nx * grid.ny * grid.nz];
        let mut keep = vec![false; solid.len()];
        for z in 0..5 {
            for y in 0..5 {
                for x in 0..5 {
                    let i = grid.idx(x, y, z);
                    solid[i] = true;
                    let is_shell = x == 0 || x == 4 || y == 0 || y == 4 || z == 0 || z == 4;
                    if is_shell {
                        keep[i] = true;
                    }
                }
            }
        }

        // Analytic top-down orthographic view_proj (looking down -Z), so every
        // Z layer projects to the SAME screen x/y — a through-depth column.
        // ndc = world * 0.4 - 1  (world in [0,5] -> ndc in [-1,1]); w = 1.
        // Column-major (as Matrix4.toArray produces), matching THREE:
        //   clip.x = 0.4*wx - 1, clip.y = 0.4*wy - 1, clip.z = 0.4*wz - 1, w = 1.
        let view_proj: [f32; 16] = [
            0.4, 0.0, 0.0, 0.0, // col 0
            0.0, 0.4, 0.0, 0.0, // col 1
            0.0, 0.0, 0.4, 0.0, // col 2
            -1.0, -1.0, -1.0, 1.0, // col 3 (translation)
        ];
        let rect_w = 100.0_f32;
        let rect_h = 100.0_f32;
        // Identity model transform so projection is purely the analytic view.
        let identity_quat = [0.0_f32, 0.0, 0.0, 1.0];
        let geom_center = Vec3::ZERO;
        let scale = Vec3::new(1.0, 1.0, 1.0);
        let position = Vec3::ZERO;

        // A voxel center (cx, cy) projects to pixel:
        //   px = ((0.4*cx - 1) + 1) * 0.5 * 100 = 0.4*cx*50 = 20*cx
        //   py = (1 - (0.4*cy - 1)) * 0.5 * 100 = (2 - 0.4*cy)*50 = 100 - 20*cy
        // Center column x=y=2 -> center (2.5,2.5) -> px=50, py=50.
        // Corner column x=y=1 -> center (1.5,1.5) -> px=30, py=70.
        // A tight polygon around (50,50) selects ONLY the x=y=2 column and
        // excludes the (1,1,*) column at (30,70).
        let polygon: Vec<[f32; 2]> = vec![[45.0, 45.0], [55.0, 45.0], [55.0, 55.0], [45.0, 55.0]];

        let selected = select_removed_voxels_in_polygon(
            &grid,
            &solid,
            &keep,
            identity_quat,
            &polygon,
            &view_proj,
            rect_w,
            rect_h,
            geom_center,
            scale,
            identity_quat,
            position,
        );

        // The full through-depth center column (z = 1, 2, 3) must be selected,
        // INCLUDING the fully-occluded interior voxel (2,2,2).
        let center_deep = grid.idx(2, 2, 2);
        let center_near = grid.idx(2, 2, 1);
        let center_far = grid.idx(2, 2, 3);
        assert!(
            selected.contains(&(center_deep as u32)),
            "the fully-occluded interior voxel (2,2,2) must be selected (through-depth)"
        );
        assert!(
            selected.contains(&(center_near as u32)),
            "near-layer center voxel (2,2,1) must be selected"
        );
        assert!(
            selected.contains(&(center_far as u32)),
            "far-layer center voxel (2,2,3) must be selected"
        );

        // Exactly the three cavity voxels of the center column — nothing else.
        assert_eq!(
            selected.len(),
            3,
            "only the x=y=2 cavity column (3 removed voxels) should be selected"
        );

        // A removed voxel that projects OUTSIDE the polygon must be excluded.
        let outside = grid.idx(1, 1, 2); // projects to (30, 70)
        assert!(
            solid[outside] && !keep[outside],
            "(1,1,2) is a removed cavity voxel"
        );
        assert!(
            !selected.contains(&(outside as u32)),
            "a cavity voxel projecting outside the polygon must be excluded"
        );
    }

    #[test]
    fn blocked_voxel_collector_drops_stale_indices_and_stays_positionally_aligned() {
        let grid = GridSpec {
            nx: 3,
            ny: 3,
            nz: 3,
            voxel_mm: 1.0,
            min: Vec3::new(0.0, 0.0, 0.0),
        };

        let mut solid = vec![false; grid.nx * grid.ny * grid.nz];
        let first = grid.idx(1, 1, 1);
        let second = grid.idx(2, 1, 1);
        solid[first] = true;
        solid[second] = true;

        let not_solid = grid.idx(0, 0, 0);
        let out_of_bounds = solid.len() + 4;
        let blocked = vec![first, out_of_bounds, not_solid, second];

        let (centers, accepted) = collect_blocked_voxel_data(&grid, &solid, &blocked);

        // Acceptance must mirror the `keep[blocked_index] = true` rule
        // exactly: in-bounds AND solid.
        assert_eq!(accepted, vec![first as u32, second as u32]);
        assert_eq!(centers.len(), accepted.len() * 3);

        // Entry i of `centers` describes `accepted[i]` - after dropping the
        // two stale entries the second center must be `second`'s, not
        // `not_solid`'s.
        let expected = grid.center_world(2, 1, 1);
        assert_eq!(&centers[3..6], &[expected.x, expected.y, expected.z]);
    }

    #[test]
    fn source_void_separator_voxel_is_preserved() {
        let grid = GridSpec {
            nx: 3,
            ny: 3,
            nz: 3,
            voxel_mm: 1.0,
            min: Vec3::new(0.0, 0.0, 0.0),
        };

        let mut solid = vec![true; grid.nx * grid.ny * grid.nz];
        let left_void = grid.idx(0, 1, 1);
        let right_void = grid.idx(2, 1, 1);
        let separator = grid.idx(1, 1, 1);

        solid[left_void] = false;
        solid[right_void] = false;

        let void_components = label_void_components(&grid, &solid);
        assert_ne!(void_components[left_void], void_components[right_void]);

        let mut keep = solid.clone();
        keep[separator] = false;

        preserve_source_void_separators(&grid, &solid, &void_components, &mut keep);

        assert!(
            keep[separator],
            "separator voxel between distinct source voids should be preserved"
        );
    }

    #[test]
    fn thin_shells_disable_chamfering_until_there_is_enough_slack() {
        assert_eq!(effective_internal_cavity_chamfer_passes(1.0, 4.0, 2), 0);
        assert_eq!(effective_internal_cavity_chamfer_passes(2.0, 2.4, 2), 0);
        assert_eq!(effective_internal_cavity_chamfer_passes(2.0, 2.5, 2), 1);
        assert_eq!(effective_internal_cavity_chamfer_passes(2.0, 3.9, 2), 1);
        assert_eq!(effective_internal_cavity_chamfer_passes(2.0, 4.0, 2), 2);
        assert_eq!(effective_internal_cavity_chamfer_passes(2.0, 4.0, 1), 1);
    }

    #[test]
    fn thin_shells_use_reduced_internal_smoothing_until_there_is_enough_slack() {
        let thin = effective_internal_cavity_smoothing_profile(1.0, true, 2.4);
        assert_eq!(thin.scalar_field_blur_iterations, 3);
        assert_eq!(thin.taubin_iterations, 8);
        assert!(thin.taubin_max_step_scale < 0.42);

        let thick = effective_internal_cavity_smoothing_profile(2.0, true, 4.0);
        assert_eq!(thick.scalar_field_blur_iterations, 9);
        assert_eq!(thick.taubin_iterations, 18);
        assert!((thick.taubin_max_step_scale - 0.62).abs() < 1e-5);

        let disabled = effective_internal_cavity_smoothing_profile(2.0, false, 4.0);
        assert_eq!(disabled.scalar_field_blur_iterations, 0);
        assert_eq!(disabled.taubin_iterations, 0);
    }

    #[test]
    fn internal_smoothing_profile_backs_off_progressively_before_disabling() {
        let full = InternalCavitySmoothingProfile {
            scalar_field_blur_iterations: 9,
            taubin_iterations: 18,
            taubin_max_step_scale: 0.62,
        };

        let reduced_once = reduced_internal_cavity_smoothing_profile(full).unwrap();
        assert_eq!(reduced_once.scalar_field_blur_iterations, 4);
        assert_eq!(reduced_once.taubin_iterations, 9);
        assert!(reduced_once.taubin_max_step_scale < full.taubin_max_step_scale);

        let reduced_twice = reduced_internal_cavity_smoothing_profile(reduced_once).unwrap();
        assert_eq!(reduced_twice.scalar_field_blur_iterations, 2);
        assert_eq!(reduced_twice.taubin_iterations, 4);
        assert!(reduced_twice.taubin_max_step_scale < reduced_once.taubin_max_step_scale);

        let reduced_thrice = reduced_internal_cavity_smoothing_profile(reduced_twice).unwrap();
        assert_eq!(reduced_thrice.scalar_field_blur_iterations, 1);
        assert_eq!(reduced_thrice.taubin_iterations, 2);

        let reduced_fourth = reduced_internal_cavity_smoothing_profile(reduced_thrice).unwrap();
        assert_eq!(reduced_fourth.scalar_field_blur_iterations, 0);
        assert_eq!(reduced_fourth.taubin_iterations, 1);

        let disabled = reduced_internal_cavity_smoothing_profile(reduced_fourth).unwrap();
        assert!(disabled.is_disabled());
        assert!(reduced_internal_cavity_smoothing_profile(disabled).is_none());
    }

    #[test]
    fn blocked_kept_voxels_stay_positive_in_cavity_scalar_field() {
        let grid = GridSpec {
            nx: 3,
            ny: 1,
            nz: 1,
            voxel_mm: 1.0,
            min: Vec3::new(0.0, 0.0, 0.0),
        };

        let solid = vec![true, true, true];
        let keep = vec![true, false, true];
        let dist = vec![0.5, 1.5, 4.5];

        let field = build_smoothed_cavity_scalar_field(&grid, &solid, &keep, &dist, 1.0, 0);

        assert!(
            field[0] > 0.0,
            "shell-side kept voxels should stay positive"
        );
        assert!(field[1] < 0.0, "carved cavity voxels should stay negative");
        assert!(
            field[2] > 0.0,
            "blocked kept voxels deep in the cavity should remain positive"
        );
    }

    #[test]
    fn cavity_polygonizer_uses_scalar_sign_not_only_hard_voxel_labels() {
        let positions = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 1.0),
            Vec3::new(1.0, 1.0, 1.0),
            Vec3::new(0.0, 1.0, 1.0),
        ];
        let scalar = [1.0, -1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0];
        let kept = [true; 8];
        let carved = [false; 8];
        let mut soup = Vec::new();

        polygonize_cavity_tetrahedron(&mut soup, [0, 5, 1, 6], &positions, &scalar, &kept, &carved);

        assert_eq!(
            soup.len(),
            9,
            "scalar sign changes should contour through same-label voxel edges"
        );
    }

    #[test]
    fn cavity_micro_repair_can_weld_a_tiny_near_seam_before_boolean() {
        let v0 = Vec3::new(0.0, 0.0, 0.0);
        let v1 = Vec3::new(1.0, 0.0, 0.0);
        let v2 = Vec3::new(0.0, 1.0, 0.0);
        let v3 = Vec3::new(0.0, 0.0, 1.0);
        let v3_seam = Vec3::new(0.00002, 0.0, 1.00001);

        let mesh = IndexedMesh {
            positions: vec![v0, v1, v2, v3, v3_seam],
            triangles: vec![[0, 1, 2], [0, 3, 1], [1, 4, 2], [2, 3, 0]],
        };

        let before = crate::core::halfedge::Topology::build(&mesh);
        assert!(before.boundary_edges().len() > 0);

        let repaired = stabilize_cavity_mesh_for_boolean(mesh, 1.0);
        let after = crate::core::halfedge::Topology::build(&repaired);

        assert_eq!(after.boundary_edges().len(), 0);
        assert_eq!(after.non_manifold_edges().len(), 0);
    }

    fn hollow_box_mesh(
        outer_min: f32,
        outer_max: f32,
        inner_min: f32,
        inner_max: f32,
    ) -> IndexedMesh {
        merge_meshes(
            &box_mesh(outer_min, outer_max, false),
            &box_mesh(inner_min, inner_max, true),
        )
    }

    fn box_mesh(min: f32, max: f32, flip: bool) -> IndexedMesh {
        let positions = vec![
            Vec3::new(min, min, min),
            Vec3::new(max, min, min),
            Vec3::new(max, max, min),
            Vec3::new(min, max, min),
            Vec3::new(min, min, max),
            Vec3::new(max, min, max),
            Vec3::new(max, max, max),
            Vec3::new(min, max, max),
        ];

        let mut triangles = vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];

        if flip {
            for tri in &mut triangles {
                tri.swap(1, 2);
            }
        }

        IndexedMesh {
            positions,
            triangles,
        }
    }

    // --- Wall thickness regressions (Hellraicer round 4) -------------------

    /// Closed cuboid `[0,sx]x[0,sy]x[0,sz]`, outward winding, transformed by `f`.
    fn cuboid(sx: f32, sy: f32, sz: f32, f: impl Fn(Vec3) -> Vec3) -> IndexedMesh {
        let mut m = box_mesh(0.0, 1.0, false);
        for p in &mut m.positions {
            *p = f(Vec3::new(p.x * sx, p.y * sy, p.z * sz));
        }
        m
    }

    /// Closed mesh of the union of unit cells (`cell` mm) for which `filled`
    /// is true; only faces between a filled and an empty cell are emitted, so
    /// the mesh is watertight and manifold for face-connected shapes.
    fn cell_mesh(n: [i32; 3], cell: f32, filled: impl Fn(i32, i32, i32) -> bool) -> IndexedMesh {
        let inside = |i: i32, j: i32, k: i32| {
            i >= 0 && j >= 0 && k >= 0 && i < n[0] && j < n[1] && k < n[2] && filled(i, j, k)
        };
        let faces: [((i32, i32, i32), [(i32, i32, i32); 4]); 6] = [
            ((-1, 0, 0), [(0, 0, 0), (0, 0, 1), (0, 1, 1), (0, 1, 0)]),
            ((1, 0, 0), [(1, 0, 0), (1, 1, 0), (1, 1, 1), (1, 0, 1)]),
            ((0, -1, 0), [(0, 0, 0), (1, 0, 0), (1, 0, 1), (0, 0, 1)]),
            ((0, 1, 0), [(0, 1, 0), (0, 1, 1), (1, 1, 1), (1, 1, 0)]),
            ((0, 0, -1), [(0, 0, 0), (0, 1, 0), (1, 1, 0), (1, 0, 0)]),
            ((0, 0, 1), [(0, 0, 1), (1, 0, 1), (1, 1, 1), (0, 1, 1)]),
        ];
        let mut soup = Vec::<f32>::new();
        for i in 0..n[0] {
            for j in 0..n[1] {
                for k in 0..n[2] {
                    if !inside(i, j, k) {
                        continue;
                    }
                    for ((di, dj, dk), c) in faces {
                        if inside(i + di, j + dj, k + dk) {
                            continue;
                        }
                        let q: Vec<[f32; 3]> = c
                            .iter()
                            .map(|&(a, b, d)| [(i + a) as f32 * cell, (j + b) as f32 * cell, (k + d) as f32 * cell])
                            .collect();
                        for t in [[0usize, 1, 2], [0, 2, 3]] {
                            for v in t {
                                soup.extend_from_slice(&q[v]);
                            }
                        }
                    }
                }
            }
        }
        IndexedMesh::from_triangle_soup(&soup, 1e-6)
    }

    /// Minimum and median distance from the cavity surface to the source:
    /// vertices plus edge midpoints and centroids (the surface between them).
    fn cavity_wall_stats(source: &IndexedMesh, cavity: &IndexedMesh) -> (f32, f32) {
        let bvh = Bvh::build(source);
        let d = |p: Vec3| bvh.nearest_triangle(source, p).map(|(d2, _)| d2.sqrt()).unwrap_or(f32::MAX);
        let mut all: Vec<f32> = cavity.positions.iter().map(|p| d(*p)).collect();
        let mut min = all.iter().cloned().fold(f32::MAX, f32::min);
        for t in &cavity.triangles {
            let [a, b, c] = cavity.tri_positions_of(t);
            for q in [a.add(b).scale(0.5), b.add(c).scale(0.5), c.add(a).scale(0.5), a.add(b).add(c).scale(1.0 / 3.0)] {
                min = min.min(d(q));
            }
        }
        all.sort_by(|x, y| x.total_cmp(y));
        (min, all[all.len() / 2])
    }

    trait TriPositions {
        fn tri_positions_of(&self, t: &[u32; 3]) -> [Vec3; 3];
    }
    impl TriPositions for IndexedMesh {
        fn tri_positions_of(&self, t: &[u32; 3]) -> [Vec3; 3] {
            [self.positions[t[0] as usize], self.positions[t[1] as usize], self.positions[t[2] as usize]]
        }
    }

    fn app_cavity_options(voxel_resolution: u16, wall: f32) -> HollowOptions {
        HollowOptions {
            mode: HollowMode::Cavity,
            voxel_resolution,
            shell_thickness_mm: wall,
            smooth_internal_surfaces: true,
            internal_chamfer_passes: 2,
            ..HollowOptions::default()
        }
    }

    fn assert_wall(name: &str, source: &IndexedMesh, outcome: &HollowOutcome, wall: f32) {
        let cavity = outcome.cavity_mesh.as_ref().expect("cavity mesh");
        let (min, median) = cavity_wall_stats(source, cavity);
        assert!(min >= wall - 0.02, "{name}: thinnest wall {min:.3} mm < {wall} mm - 0.02");
        assert!(median <= wall + 0.1, "{name}: median wall {median:.3} mm, expected close to {wall} mm");
        let topo = crate::core::halfedge::Topology::build(&outcome.mesh);
        assert_eq!(topo.boundary_edges().len(), 0, "{name}: output has open edges");
        assert_eq!(topo.non_manifold_edges().len(), 0, "{name}: output has non-manifold edges");
    }

    /// A step block (concave outer edge where the upper block meets the lower
    /// one). The 26-neighbour chamfer distance used to cut the wall to ~66 %
    /// of the setting there at 0.65 mm voxels (1.32 mm for 2 mm).
    #[test]
    fn wall_is_not_thinner_than_requested_at_concave_outer_edge() {
        let source = cell_mesh([30, 30, 30], 1.0, |i, _j, k| k < 20 || i < 12);
        let outcome = hollow_voxel(source.clone(), &app_cavity_options(46, 2.0));
        assert_wall("concave edge", &source, &outcome, 2.0);
    }

    /// Top face 0.12 voxel below a voxel centre: the old band seeding put the
    /// zero level outside the model there and the wall came out 0.08 mm thin.
    #[test]
    fn wall_is_not_thinner_than_requested_at_unfavourable_grid_phase() {
        let voxel = 30.0 / 46.0;
        let source = cuboid(30.0, 30.0, 20.38 * voxel, |p| p);
        let outcome = hollow_voxel(source.clone(), &app_cavity_options(46, 2.0));
        assert_wall("grid phase", &source, &outcome, 2.0);
    }

    /// Faces oriented along (1, 0.414, 0.318), the direction the chamfer
    /// metric overestimated most (12.8 %).
    #[test]
    fn wall_is_not_thinner_than_requested_on_oblique_faces() {
        let a = vec3_normalize(Vec3::new(1.0, 2f32.sqrt() - 1.0, 2f32.sqrt() * (1.5f32.sqrt() - 1.0))).unwrap();
        let b = vec3_normalize(Vec3::new(0.0, 0.0, 1.0).cross(a)).unwrap();
        let c = a.cross(b);
        let rotate = move |p: Vec3| {
            let q = p.sub(Vec3::new(15.0, 15.0, 12.0));
            a.scale(q.x).add(b.scale(q.y)).add(c.scale(q.z))
        };
        let source = cuboid(30.0, 30.0, 24.0, rotate);
        let outcome = hollow_voxel(source.clone(), &app_cavity_options(70, 3.0));
        assert_wall("oblique", &source, &outcome, 3.0);
    }

    /// The minimum-wall clamp must leave drain-hole corridors alone: cavity
    /// vertices inside the corridor are not pushed back into the wall.
    #[test]
    fn minimum_wall_clamp_keeps_drain_hole_open() {
        // Finely tessellated (1 mm cells) like real models: the opening filter
        // drops source triangles by centroid, so a 12-triangle box never opens.
        let source = cell_mesh([30, 30, 24], 1.0, |_, _, _| true);
        let mut options = app_cavity_options(46, 2.0);
        options.drain_holes = vec![DrainHoleSpec {
            center_norm: [0.0, 0.5, 0.25],
            radius_mm: 1.5,
            direction: Some([1.0, 0.0, 0.0]),
            length_mm: Some(6.0),
        }];
        let outcome = hollow_voxel(source, &options);
        let topo = crate::core::halfedge::Topology::build(&outcome.mesh);
        assert_eq!(topo.non_manifold_edges().len(), 0);
        // Note: the in-hollow drain-hole path does not join outer skin and
        // cavity into one surface even without the clamp (verified against
        // the original code); the app punches holes with `punch_cylinders`.
        // What the clamp must guarantee is that it leaves the corridor open.
        // Cavity surface must still reach into the wall (x < wall) inside the
        // hole radius; without the opening lock the clamp would push those
        // vertices back to x >= wall + margin and close the corridor.
        let cavity = outcome.cavity_mesh.as_ref().expect("cavity");
        let in_corridor = cavity
            .positions
            .iter()
            .filter(|p| p.x < 1.9 && ((p.y - 15.0).powi(2) + (p.z - 6.0).powi(2)).sqrt() < 1.9)
            .count();
        assert!(in_corridor > 0, "no cavity surface in the drain corridor at the outer face");
    }

    /// Open face (ZMax): only the band the opening cuts away (shell thickness
    /// below the top) may stay thinner than the wall. The opening lock of the
    /// minimum-wall clamp used to reach wall + 2 voxels deeper, so the side
    /// walls 2.0 to 5.3 mm below the top were never clamped (model_full:
    /// 1.88 mm at 2.0 mm requested).
    #[test]
    fn open_face_wall_is_not_thinner_than_requested_below_the_opening() {
        // Finely tessellated (the opening filter drops source triangles by
        // centroid) and tilted like box_obl, normal ~ (2.5, 1, 1). A corner
        // points up, so the cut does not reach the cavity here; it only shows
        // the side walls just below the cut band (old: 1.963 mm).
        let a = vec3_normalize(Vec3::new(2.5, 1.0, 1.0)).unwrap();
        let b = vec3_normalize(Vec3::new(0.0, 0.0, 1.0).cross(a)).unwrap();
        let c = a.cross(b);
        let mut tilted = cell_mesh([30, 30, 24], 1.0, |_, _, _| true);
        for p in &mut tilted.positions {
            let q = p.sub(Vec3::new(15.0, 15.0, 12.0));
            *p = a.scale(q.x).add(b.scale(q.y)).add(c.scale(q.z));
        }
        let (min, _) = open_face_wall_check("tilted box", &tilted, 2.0);
        assert!(min >= 2.0 - 1e-3, "tilted box: thinnest wall below the opening {min:.4} mm");
        // Axis-aligned step block: the cut opens the cavity, which must keep
        // an open rim (the lock still covers the cut band).
        let step = cell_mesh([30, 30, 30], 1.0, |i, _j, k| k < 20 || i < 12);
        let (min, rim) = open_face_wall_check("step block", &step, 2.0);
        assert!(min >= 2.0 - 1e-3, "step block: thinnest wall below the opening {min:.4} mm");
        assert!(rim > 0, "step block: opening closed, cavity has no open rim");
    }

    /// Hollow `source` with an open ZMax face at 0.65 mm voxels; returns the
    /// thinnest wall (vertices, edge midpoints, centroids) more than the cut
    /// depth below the top and the number of open rim edges of the cavity.
    fn open_face_wall_check(name: &str, source: &IndexedMesh, wall: f32) -> (f32, usize) {
        let source = source.clone();
        let ext = source.bbox().max.sub(source.bbox().min);
        let resolution = (ext.x.max(ext.y).max(ext.z) / 0.65).round() as u16;
        let options = HollowOptions {
            mode: HollowMode::ShellOpenFace,
            open_face: OpenFace::ZMax,
            ..app_cavity_options(resolution, wall)
        };
        let outcome = hollow_voxel(source.clone(), &options);
        let cavity = outcome.cavity_mesh.as_ref().expect("cavity mesh");
        let voxel = outcome.report.voxel_size_mm;
        let cut = wall.max(voxel * 1.5);
        let top = source.bbox().max.z;
        // The wall that is printed: against the skin the opening leaves.
        let skin = filter_source_mesh_for_openings(&source, &options, &source.bbox(), voxel);
        let bvh = Bvh::build(&skin);
        let d = |p: Vec3| {
            bvh.nearest_triangle(&skin, p)
                .map(|(d2, _)| d2.sqrt())
                .unwrap_or(f32::MAX)
        };
        let mut min = f32::MAX;
        let mut at = Vec3::new(0.0, 0.0, 0.0);
        let mut check = |q: Vec3| {
            if top - q.z > cut {
                let w = d(q);
                if w < min {
                    min = w;
                    at = q;
                }
            }
        };
        for t in &cavity.triangles {
            let [a, b, c] = cavity.tri_positions_of(t);
            for q in [
                a,
                b,
                c,
                a.add(b).scale(0.5),
                b.add(c).scale(0.5),
                c.add(a).scale(0.5),
                a.add(b).add(c).scale(1.0 / 3.0),
            ] {
                check(q);
            }
        }
        // The opening itself stays open: the cavity wall has a rim (open
        // boundary) at the top.
        let rim = crate::core::halfedge::Topology::build(cavity).boundary_edges().len();
        let topo = crate::core::halfedge::Topology::build(&outcome.mesh);
        eprintln!(
            "open-face test {name}: min wall {min:.4} at {at:?} (top - z = {:.3}), cavity rim edges {rim}",
            top - at.z
        );
        assert_eq!(topo.non_manifold_edges().len(), 0, "{name}: non-manifold output");
        (min, rim)
    }

    /// Open face with the manifold backend: hollowed closed, then the opening
    /// is cut through the ceiling. The result is one closed manifold surface
    /// (skin and cavity joined), the outer dimensions stay, the cavity is open
    /// at the face, and drain holes can still be punched (R6: `NotManifold`).
    #[cfg(feature = "manifold")]
    #[test]
    fn open_face_opens_a_closed_hollow_and_keeps_it_punchable() {
        let source = cell_mesh([30, 30, 30], 1.0, |_, _, _| true);
        let sb = source.bbox();
        for face in [OpenFace::ZMax, OpenFace::XMin] {
            let options = HollowOptions {
                mode: HollowMode::ShellOpenFace,
                open_face: face,
                ..app_cavity_options(46, 2.0)
            };
            let outcome = hollow_voxel(source.clone(), &options);
            let report = outcome.report.open_face.as_ref().expect("open face report");
            assert_eq!(report.status, OpenFaceStatus::OpenedThroughCeiling, "{face:?}");
            let topo = crate::core::halfedge::Topology::build(&outcome.mesh);
            assert_eq!(topo.boundary_edges().len(), 0, "{face:?}: open edges");
            assert_eq!(topo.non_manifold_edges().len(), 0, "{face:?}: non-manifold edges");
            assert_eq!(surface_component_count(&outcome.mesh), 1, "{face:?}: cavity not opened");
            let ob = outcome.mesh.bbox();
            for (o, s) in [(ob.min, sb.min), (ob.max, sb.max)] {
                assert!(o.sub(s).length() < 1e-4, "{face:?}: outer dimensions changed");
            }
            // The face centre lies in the opening: no material on the line
            // from just inside the face to the middle of the part.
            let bvh = Bvh::build(&outcome.mesh);
            let (start, step) = match face {
                OpenFace::ZMax => (Vec3::new(15.0, 15.0, 29.9), Vec3::new(0.0, 0.0, -1.0)),
                _ => (Vec3::new(0.1, 15.0, 15.0), Vec3::new(1.0, 0.0, 0.0)),
            };
            for k in 0..15 {
                let p = start.add(step.scale(k as f32));
                assert!(
                    !point_inside_mesh_parity(&outcome.mesh, &bvh, p, 0.65),
                    "{face:?}: material at {p:?}"
                );
            }
            // Drain hole through the -Y wall into the cavity.
            let punched = punch_cylinders(
                outcome.mesh.clone(),
                &HolePunchOptions {
                    punches: vec![HolePunchSpec {
                        center_norm: [0.5, -1.0 / 30.0, 0.4],
                        radius_mm: 1.5,
                        radius_y_mm: None,
                        direction: Some([0.0, 1.0, 0.0]),
                        length_mm: Some(6.0),
                    }],
                },
            );
            assert!(punched.report.removed_triangle_count > 0, "{face:?}: punch removed nothing");
            let pt = crate::core::halfedge::Topology::build(&punched.mesh);
            assert_eq!(pt.boundary_edges().len(), 0, "{face:?}: punched mesh open");
            assert_eq!(pt.non_manifold_edges().len(), 0, "{face:?}: punched mesh non-manifold");
        }
    }

    /// Panel apply (`HollowSession::run`) and slice preparation
    /// (`hollow_voxel`) must produce the same hollow: they used to pick
    /// different smoothing profiles (ceil vs exact shell voxels).
    #[test]
    fn session_and_one_shot_paths_produce_the_same_hollow() {
        let source = cell_mesh([30, 30, 30], 1.0, |i, _j, k| k < 20 || i < 12);
        let options = app_cavity_options(46, 2.0);
        let one_shot = hollow_voxel(source.clone(), &options);
        let session = HollowSession::new(source, 46).run(&options);
        assert_eq!(one_shot.report.removed_voxels, session.report.removed_voxels);
        assert_eq!(one_shot.mesh.triangles, session.mesh.triangles);
        assert_eq!(one_shot.mesh.positions, session.mesh.positions);
    }

    /// Flat cavity ceiling next to a raised block (the foot of the "F" on
    /// model_full_x5, 0.78 mm voxels, 2 mm wall). The minimum-wall pass used
    /// to raise the target of the vertices around the concave outer edge at
    /// the block's base and pushed the foot of the arc below the flat ceiling
    /// (a lip up to 0.15 mm). The slicer prints that as unsupported strips one
    /// layer under the ceiling, whatever the layer phase. The surface between
    /// the vertices must still keep the full wall.
    #[test]
    fn cavity_ceiling_has_no_lip_below_the_flat_offset_next_to_a_raised_block() {
        let source = cell_mesh([60, 60, 40], 1.0, |i, j, k| {
            k < 30 || ((20..40).contains(&i) && (15..45).contains(&j))
        });
        let wall = 2.0;
        let options = app_cavity_options(77, wall);
        let outcome = hollow_voxel(source.clone(), &options);
        let cavity = outcome.cavity_mesh.as_ref().expect("cavity mesh");
        let ceiling = 30.0 - wall - MIN_WALL_MARGIN_MM;
        // Ceiling band around the block footprint (2 mm inside to 3 mm
        // outside its edge), away from the outer side walls.
        let mut lip = 0.0f32;
        let mut samples = 0usize;
        for p in &cavity.positions {
            let outside = (20.0 - p.x).max(p.x - 40.0).max((15.0 - p.y).max(p.y - 45.0));
            if p.z < ceiling - 1.0 || p.z > 30.0 || outside <= -2.0 || outside >= 3.0 {
                continue;
            }
            if p.x < 6.0 || p.x > 54.0 || p.y < 6.0 || p.y > 54.0 {
                continue;
            }
            samples += 1;
            lip = lip.max(ceiling - p.z);
        }
        assert!(samples > 100, "too few ceiling vertices near the block ({samples})");
        assert!(
            lip <= 0.002,
            "cavity surface hangs {lip:.4} mm below the flat ceiling (z {ceiling:.3}) next to the block"
        );
        let (min, _) = cavity_wall_stats(&source, cavity);
        assert!(min >= wall, "thinnest wall between vertices {min:.4} mm < {wall} mm");
        let topo = crate::core::halfedge::Topology::build(&outcome.mesh);
        assert_eq!(topo.boundary_edges().len(), 0, "output has open edges");
        assert_eq!(topo.non_manifold_edges().len(), 0, "output has non-manifold edges");
        let session = HollowSession::new(source, 77).run(&options);
        assert_eq!(outcome.mesh.positions, session.mesh.positions, "session path differs");
        assert_eq!(outcome.mesh.triangles, session.mesh.triangles, "session path differs");
    }

    #[test]
    fn infill_mode_keeps_more_material_than_plain_cavity() {
        let mesh = box_mesh(0.0, 10.0, false);
        let mut cavity_options = HollowOptions::default();
        cavity_options.mode = HollowMode::Cavity;
        cavity_options.voxel_resolution = 64;
        cavity_options.shell_thickness_mm = 1.6;
        cavity_options.smooth_internal_surfaces = false;
        cavity_options.internal_chamfer_passes = 0;

        let mut infill_options = cavity_options.clone();
        infill_options.mode = HollowMode::Infill;

        let cavity = hollow_voxel(mesh.clone(), &cavity_options);
        let infill = hollow_voxel(mesh, &infill_options);

        assert_eq!(
            infill.report.removed_voxels, cavity.report.removed_voxels,
            "smooth infill keeps the same cavity carve and adds support geometry afterward"
        );
        assert!(
            infill.mesh.triangle_count() > cavity.mesh.triangle_count(),
            "infill should generate additional internal lattice surfaces"
        );
    }
}

#[cfg(not(feature = "manifold"))]
#[inline]
fn emit_quad(out: &mut Vec<f32>, v0: Vec3, v1: Vec3, v2: Vec3, v3: Vec3) {
    // Tri 1: v0, v1, v2
    out.extend_from_slice(&[v0.x, v0.y, v0.z, v1.x, v1.y, v1.z, v2.x, v2.y, v2.z]);
    // Tri 2: v0, v2, v3
    out.extend_from_slice(&[v0.x, v0.y, v0.z, v2.x, v2.y, v2.z, v3.x, v3.y, v3.z]);
}

#[inline]
fn point_triangle_distance(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> f32 {
    // Real-Time Collision Detection (Christer Ericson), closest point on triangle.
    let ab = b.sub(a);
    let ac = c.sub(a);
    let ap = p.sub(a);

    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return ap.length();
    }

    let bp = p.sub(b);
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return bp.length();
    }

    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        let proj = a.add(ab.scale(v));
        return p.sub(proj).length();
    }

    let cp = p.sub(c);
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return cp.length();
    }

    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        let proj = a.add(ac.scale(w));
        return p.sub(proj).length();
    }

    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let edge = c.sub(b);
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        let proj = b.add(edge.scale(w));
        return p.sub(proj).length();
    }

    let n = ab.cross(ac);
    let n_len = n.length().max(1e-20);
    (p.sub(a).dot(n)).abs() / n_len
}
