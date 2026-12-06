//! Grid → triangle-list geometry (`v0.5.0`: 3D cube spans + 5 primitives + real UVs).
//!
//! Pure, headless builder consumed identically by:
//! * The GUI preview (`preview_mesh`),
//! * The glTF/GLB exporter (`crate::export`),
//! * The pure-CPU 4-view rasterizer (`crate::render`), and
//! * The Layer A topological linter (`crate::lint`).
//!
//! ## Algorithms
//! * **Cube voxels** (from both base 2D `grid.cells` and 3D `grid.spans`):
//!   merged into a unified 3D occupancy volume and meshed via greedy
//!   rectangle merging with face culling and true box-projection UVs.
//! * **Non-cube primitives** (`Sphere`, `Cylinder`, `Cone`, `Wedge`):
//!   emitted directly into their per-color `MeshBuilder` buckets as
//!   watertight, outward-CCW triangle meshes with analytic normals & UVs.

use std::collections::BTreeSet;
use std::f32::consts::TAU;

use crate::grid::{Cell, Grid, ShapeKind, VoxelSpan, CELL_SIZE};

/// Legacy sphere-instance record retained for API compatibility.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SphereInstance {
    pub grid_x: usize,
    pub grid_z: usize,
    pub height: u8,
    pub color_idx: u8,
}

/// Collect every painted base cell whose shape is `Sphere`.
pub fn build_sphere_instances(grid: &Grid) -> Vec<SphereInstance> {
    let mut out = Vec::new();
    for z in 0..grid.h {
        for x in 0..grid.w {
            let Some(cell) = grid.get(x, z) else { continue };
            if !matches!(cell.shape, ShapeKind::Sphere) {
                continue;
            }
            let Some(color_idx) = cell.color_idx else {
                continue;
            };
            out.push(SphereInstance {
                grid_x: x,
                grid_z: z,
                height: height_of(cell),
                color_idx,
            });
        }
    }
    out
}

fn is_cube_voxel(cell: &Cell) -> bool {
    cell.color_idx.is_some() && matches!(cell.shape, ShapeKind::Cube)
}

/// Dense 3D cube occupancy volume combining `grid.cells` (Cube) and
/// `grid.spans` (Cube `[y0, y1)`).
struct CubeVolume {
    w: usize,
    h_y: usize,
    d: usize,
    /// Layout: `(x * d + z) * h_y + y`.
    voxels: Vec<Option<u8>>,
}

impl CubeVolume {
    fn from_grid(grid: &Grid) -> Self {
        let mut max_y = 0usize;
        for cell in &grid.cells {
            if is_cube_voxel(cell) {
                max_y = max_y.max(height_of(cell) as usize);
            }
        }
        for s in &grid.spans {
            if matches!(s.shape, ShapeKind::Cube) && grid.in_bounds(s.x, s.z) {
                max_y = max_y.max(s.y1 as usize);
            }
        }
        if max_y == 0 {
            return Self {
                w: grid.w,
                h_y: 0,
                d: grid.h,
                voxels: Vec::new(),
            };
        }

        let mut voxels = vec![None; grid.w * grid.h * max_y];
        let stride_x = grid.h * max_y;

        for z in 0..grid.h {
            for x in 0..grid.w {
                let Some(cell) = grid.get(x, z) else { continue };
                if !is_cube_voxel(cell) {
                    continue;
                }
                let Some(ci) = cell.color_idx else { continue };
                let h = height_of(cell) as usize;
                let base = x * stride_x + z * max_y;
                for y in 0..h {
                    voxels[base + y] = Some(ci);
                }
            }
        }
        for s in &grid.spans {
            if !matches!(s.shape, ShapeKind::Cube) || !grid.in_bounds(s.x, s.z) {
                continue;
            }
            let base = s.x * stride_x + s.z * max_y;
            let y0 = (s.y0 as usize).min(max_y);
            let y1 = (s.y1 as usize).min(max_y);
            for y in y0..y1 {
                voxels[base + y] = Some(s.color_idx);
            }
        }

        Self {
            w: grid.w,
            h_y: max_y,
            d: grid.h,
            voxels,
        }
    }

    #[inline]
    fn get(&self, x: i64, y: i64, z: i64) -> Option<u8> {
        if x < 0 || y < 0 || z < 0 {
            return None;
        }
        let (xu, yu, zu) = (x as usize, y as usize, z as usize);
        if xu >= self.w || yu >= self.h_y || zu >= self.d {
            return None;
        }
        self.voxels[(xu * self.d + zu) * self.h_y + yu]
    }
}

/// Precomputed face-culling sets so `Wedge` roofs/ramps sitting flush
/// on `Cube` walls or side-by-side with identical `Wedge`s fuse cleanly
/// with zero internal faces and `NM=0`.
#[derive(Default)]
struct WedgeFusion {
    /// Cube `+Y` faces at `(x, y_slab, z)` completely covered by a Wedge bottom.
    covered_cube_top: BTreeSet<(usize, usize, usize)>,
    /// Cube `+X` / `-X` / `+Z` / `-Z` faces covered by a Wedge back wall.
    covered_cube_x_plus: BTreeSet<(usize, usize, usize)>,
    covered_cube_x_minus: BTreeSet<(usize, usize, usize)>,
    covered_cube_z_plus: BTreeSet<(usize, usize, usize)>,
    covered_cube_z_minus: BTreeSet<(usize, usize, usize)>,
    /// All wedges indexed by `(x, z, y0, y1, rot)` for cheek culling.
    wedges: BTreeSet<(usize, usize, u8, u8, u8)>,
}

impl WedgeFusion {
    fn build(vol: &CubeVolume, spans: &[VoxelSpan]) -> Self {
        let mut f = Self::default();
        for s in spans {
            if !matches!(s.shape, ShapeKind::Wedge) || s.y1 <= s.y0 {
                continue;
            }
            let rot = s.rot & 3;
            f.wedges.insert((s.x, s.z, s.y0, s.y1, rot));
            if s.y0 > 0 && vol.get(s.x as i64, s.y0 as i64 - 1, s.z as i64).is_some() {
                f.covered_cube_top.insert((s.x, s.y0 as usize, s.z));
            }
            // Back wall direction in world coords:
            // rot 0 -> -Z (neighbor at z-1, its +Z face at z_slab = s.z)
            // rot 1 -> -X (neighbor at x-1, its +X face at x_slab = s.x)
            // rot 2 -> +Z (neighbor at z+1, its -Z face at z_slab = s.z+1)
            // rot 3 -> +X (neighbor at x+1, its -X face at x_slab = s.x+1)
            let (nx, nz) = match rot {
                0 => (s.x as i64, s.z as i64 - 1),
                1 => (s.x as i64 - 1, s.z as i64),
                2 => (s.x as i64, s.z as i64 + 1),
                _ => (s.x as i64 + 1, s.z as i64),
            };
            let full_back = (s.y0..s.y1).all(|y| vol.get(nx, y as i64, nz).is_some());
            if full_back {
                for y in s.y0..s.y1 {
                    match rot {
                        0 => { f.covered_cube_z_plus.insert((s.x, y as usize, s.z)); }
                        1 => { f.covered_cube_x_plus.insert((s.x, y as usize, s.z)); }
                        2 => { f.covered_cube_z_minus.insert((s.x, y as usize, s.z + 1)); }
                        _ => { f.covered_cube_x_minus.insert((s.x + 1, y as usize, s.z)); }
                    }
                }
            }
        }
        f
    }
}

/// Default builder — greedy rectangle meshing for all 3D Cube voxels
/// plus watertight procedural meshes for `Sphere`, `Cylinder`, `Cone`,
/// and `Wedge` primitives.
pub fn build_color_buckets(grid: &Grid) -> Vec<(u8, MeshBuilder)> {
    let mut buckets: Vec<Option<MeshBuilder>> = Vec::new();
    let vol = CubeVolume::from_grid(grid);

    // Collect all non-cube spans (from base cells + 3D spans) so WedgeFusion
    // can cull internal seams against CubeVolume and adjacent wedges.
    let mut prim_spans: Vec<VoxelSpan> = Vec::new();
    for z in 0..grid.h {
        for x in 0..grid.w {
            let Some(cell) = grid.get(x, z) else { continue };
            let Some(ci) = cell.color_idx else { continue };
            if matches!(cell.shape, ShapeKind::Cube) {
                continue;
            }
            prim_spans.push(VoxelSpan {
                x,
                z,
                y0: 0,
                y1: height_of(cell),
                color_idx: ci,
                shape: cell.shape,
                rot: 0,
            });
        }
    }
    for s in &grid.spans {
        if !matches!(s.shape, ShapeKind::Cube) && grid.in_bounds(s.x, s.z) && s.y1 > s.y0 {
            prim_spans.push(*s);
        }
    }

    let fusion = WedgeFusion::build(&vol, &prim_spans);
    if vol.h_y > 0 {
        emit_x_slabs(&vol, &fusion, &mut buckets);
        emit_y_slabs(&vol, &fusion, &mut buckets);
        emit_z_slabs(&vol, &fusion, &mut buckets);
    }

    for s in &prim_spans {
        emit_primitive(s, &vol, &fusion, ensure_bucket(&mut buckets, s.color_idx as usize));
    }

    collect(buckets)
}

/// Regression oracle for cube cells: one unit quad per visible voxel face,
/// no rectangle merging.
pub fn build_color_buckets_culled(grid: &Grid) -> Vec<(u8, MeshBuilder)> {
    let mut buckets: Vec<Option<MeshBuilder>> = Vec::new();
    let vol = CubeVolume::from_grid(grid);
    if vol.h_y == 0 {
        return Vec::new();
    }

    for z in 0..vol.d {
        for x in 0..vol.w {
            for y in 0..vol.h_y {
                let Some(ci) = vol.get(x as i64, y as i64, z as i64) else {
                    continue;
                };
                for face in 0..6u8 {
                    let (dx, dy, dz) = FACE_DIRS[face as usize];
                    if vol
                        .get(x as i64 + dx as i64, y as i64 + dy as i64, z as i64 + dz as i64)
                        .is_some()
                    {
                        continue;
                    }
                    ensure_bucket(&mut buckets, ci as usize).push_unit_face(x, y as u32, z, face);
                }
            }
        }
    }

    collect(buckets)
}

fn collect(buckets: Vec<Option<MeshBuilder>>) -> Vec<(u8, MeshBuilder)> {
    let mut out = Vec::new();
    for (i, slot) in buckets.into_iter().enumerate() {
        if let Some(b) = slot {
            out.push((i as u8, b));
        }
    }
    out
}

fn ensure_bucket(buckets: &mut Vec<Option<MeshBuilder>>, idx: usize) -> &mut MeshBuilder {
    if buckets.len() <= idx {
        buckets.resize_with(idx + 1, || None);
    }
    buckets[idx].get_or_insert_with(MeshBuilder::default)
}

fn height_of(cell: &Cell) -> u8 {
    if cell.height == 0 { 1 } else { cell.height }
}

const FACE_DIRS: [(i32, i32, i32); 6] = [
    (1, 0, 0),
    (-1, 0, 0),
    (0, 1, 0),
    (0, -1, 0),
    (0, 0, 1),
    (0, 0, -1),
];

const FACE_NORMALS: [[f32; 3]; 6] = [
    [1.0, 0.0, 0.0],
    [-1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, -1.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, -1.0],
];

const FACE_QUADS: [[[f32; 3]; 4]; 6] = [
    // +X
    [[1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [1.0, 1.0, 1.0], [1.0, 0.0, 1.0]],
    // -X
    [[0.0, 0.0, 1.0], [0.0, 1.0, 1.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0]],
    // +Y
    [[0.0, 1.0, 0.0], [0.0, 1.0, 1.0], [1.0, 1.0, 1.0], [1.0, 1.0, 0.0]],
    // -Y
    [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 1.0], [0.0, 0.0, 1.0]],
    // +Z
    [[1.0, 0.0, 1.0], [1.0, 1.0, 1.0], [0.0, 1.0, 1.0], [0.0, 0.0, 1.0]],
    // -Z
    [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
];

// ---------------------------------------------------------------------
// Non-cube low-poly primitive emitters (watertight, outward-CCW, real UVs)
// ---------------------------------------------------------------------

fn emit_primitive(span: &VoxelSpan, vol: &CubeVolume, fusion: &WedgeFusion, b: &mut MeshBuilder) {
    match span.shape {
        ShapeKind::Cube => {}
        ShapeKind::Sphere => emit_sphere(span, b),
        ShapeKind::Cylinder => emit_cylinder(span, b),
        ShapeKind::Cone => emit_cone(span, b),
        ShapeKind::Wedge => emit_wedge(span, vol, fusion, b),
    }
}

fn emit_sphere(span: &VoxelSpan, b: &mut MeshBuilder) {
    const SLICES: usize = 12;
    const STACKS: usize = 8;
    let cx = (span.x as f32 + 0.5) * CELL_SIZE;
    let cz = (span.z as f32 + 0.5) * CELL_SIZE;
    let y0 = span.y0 as f32 * CELL_SIZE;
    let y1 = span.y1 as f32 * CELL_SIZE;
    let cy = 0.5 * (y0 + y1);
    let rx = 0.5 * CELL_SIZE;
    let ry = 0.5 * (y1 - y0);

    let ring_pt = |st: usize, sl: usize| -> ([f32; 3], [f32; 3], [f32; 2]) {
        let phi = std::f32::consts::PI * (st as f32 / STACKS as f32);
        let theta = TAU * ((sl % SLICES) as f32 / SLICES as f32);
        let sp = phi.sin();
        let cp = phi.cos();
        let ct = theta.cos();
        let st_ang = theta.sin();
        let pos = [cx + rx * sp * ct, cy + ry * cp, cz - rx * sp * st_ang];
        let nrm = normalize3([sp * ct / rx, cp / ry, -sp * st_ang / rx]);
        let uv = [sl as f32 / SLICES as f32, st as f32 / STACKS as f32];
        (pos, nrm, uv)
    };

    let top = ([cx, cy + ry, cz], [0.0, 1.0, 0.0], [0.5, 0.0]);
    let bot = ([cx, cy - ry, cz], [0.0, -1.0, 0.0], [0.5, 1.0]);

    for sl in 0..SLICES {
        let p1 = ring_pt(1, sl);
        let p2 = ring_pt(1, sl + 1);
        b.push_tri_uv(top, p1, p2);

        for st in 1..(STACKS - 1) {
            let a = ring_pt(st, sl);
            let bb = ring_pt(st + 1, sl);
            let c = ring_pt(st + 1, sl + 1);
            let d = ring_pt(st, sl + 1);
            b.push_tri_uv(a, bb, c);
            b.push_tri_uv(a, c, d);
        }

        let b1 = ring_pt(STACKS - 1, sl + 1);
        let b2 = ring_pt(STACKS - 1, sl);
        b.push_tri_uv(bot, b1, b2);
    }
}

fn emit_cylinder(span: &VoxelSpan, b: &mut MeshBuilder) {
    const SLICES: usize = 12;
    let cx = (span.x as f32 + 0.5) * CELL_SIZE;
    let cz = (span.z as f32 + 0.5) * CELL_SIZE;
    let y0 = span.y0 as f32 * CELL_SIZE;
    let y1 = span.y1 as f32 * CELL_SIZE;
    let r = 0.5 * CELL_SIZE;
    let h = y1 - y0;

    let pt = |sl: usize, y: f32| -> [f32; 3] {
        let theta = TAU * ((sl % SLICES) as f32 / SLICES as f32);
        [cx + r * theta.cos(), y, cz - r * theta.sin()]
    };
    let radial = |sl: usize| -> [f32; 3] {
        let theta = TAU * ((sl % SLICES) as f32 / SLICES as f32);
        [theta.cos(), 0.0, -theta.sin()]
    };

    let top_c = ([cx, y1, cz], [0.0, 1.0, 0.0], [0.5, 0.5]);
    let bot_c = ([cx, y0, cz], [0.0, -1.0, 0.0], [0.5, 0.5]);

    for sl in 0..SLICES {
        let u0 = sl as f32 / SLICES as f32;
        let u1 = (sl + 1) as f32 / SLICES as f32;
        let n0 = radial(sl);
        let n1 = radial(sl + 1);
        let t0 = pt(sl, y1);
        let t1 = pt(sl + 1, y1);
        let b0 = pt(sl, y0);
        let b1 = pt(sl + 1, y0);

        // Side quad (CCW outward).
        b.push_tri_uv((t0, n0, [u0, h]), (b0, n0, [u0, 0.0]), (b1, n1, [u1, 0.0]));
        b.push_tri_uv((t0, n0, [u0, h]), (b1, n1, [u1, 0.0]), (t1, n1, [u1, h]));

        // Top cap (+Y).
        let uv_t0 = [0.5 + 0.5 * n0[0], 0.5 + 0.5 * n0[2]];
        let uv_t1 = [0.5 + 0.5 * n1[0], 0.5 + 0.5 * n1[2]];
        b.push_tri_uv(top_c, (t0, [0.0, 1.0, 0.0], uv_t0), (t1, [0.0, 1.0, 0.0], uv_t1));

        // Bottom cap (-Y).
        b.push_tri_uv(bot_c, (b1, [0.0, -1.0, 0.0], uv_t1), (b0, [0.0, -1.0, 0.0], uv_t0));
    }
}

fn emit_cone(span: &VoxelSpan, b: &mut MeshBuilder) {
    const SLICES: usize = 12;
    let cx = (span.x as f32 + 0.5) * CELL_SIZE;
    let cz = (span.z as f32 + 0.5) * CELL_SIZE;
    let y0 = span.y0 as f32 * CELL_SIZE;
    let y1 = span.y1 as f32 * CELL_SIZE;
    let r = 0.5 * CELL_SIZE;
    let h = (y1 - y0).max(1e-4);

    let pt = |sl: usize| -> [f32; 3] {
        let theta = TAU * ((sl % SLICES) as f32 / SLICES as f32);
        [cx + r * theta.cos(), y0, cz - r * theta.sin()]
    };
    let bot_c = ([cx, y0, cz], [0.0, -1.0, 0.0], [0.5, 0.5]);

    for sl in 0..SLICES {
        let b0 = pt(sl);
        let b1 = pt(sl + 1);
        let apex = [cx, y1, cz];
        let mid_theta = TAU * ((sl as f32 + 0.5) / SLICES as f32);
        let n_side = normalize3([h * mid_theta.cos(), r, -h * mid_theta.sin()]);
        let u0 = sl as f32 / SLICES as f32;
        let u1 = (sl + 1) as f32 / SLICES as f32;

        b.push_tri_uv(
            (apex, n_side, [0.5 * (u0 + u1), h]),
            (b0, n_side, [u0, 0.0]),
            (b1, n_side, [u1, 0.0]),
        );

        let t0 = TAU * ((sl % SLICES) as f32 / SLICES as f32);
        let t1 = TAU * (((sl + 1) % SLICES) as f32 / SLICES as f32);
        b.push_tri_uv(
            bot_c,
            (b1, [0.0, -1.0, 0.0], [0.5 + 0.5 * t1.cos(), 0.5 - 0.5 * t1.sin()]),
            (b0, [0.0, -1.0, 0.0], [0.5 + 0.5 * t0.cos(), 0.5 - 0.5 * t0.sin()]),
        );
    }
}

fn emit_wedge(span: &VoxelSpan, vol: &CubeVolume, fusion: &WedgeFusion, b: &mut MeshBuilder) {
    let ox = span.x as f32 * CELL_SIZE;
    let oz = span.z as f32 * CELL_SIZE;
    let y0 = span.y0 as f32 * CELL_SIZE;
    let y1 = span.y1 as f32 * CELL_SIZE;
    let rot = span.rot & 3;

    // Rotate local (lx, lz) in [0,1]^2 by `rot * 90°` CCW (det = +1).
    let p = |lx: f32, y: f32, lz: f32| -> [f32; 3] {
        let (rx, rz) = match rot {
            0 => (lx, lz),
            1 => (lz, 1.0 - lx),
            2 => (1.0 - lx, 1.0 - lz),
            _ => (1.0 - lz, lx),
        };
        [ox + rx * CELL_SIZE, y, oz + rz * CELL_SIZE]
    };

    let b0 = p(0.0, y0, 0.0);
    let b1 = p(1.0, y0, 0.0);
    let b2 = p(1.0, y0, 1.0);
    let b3 = p(0.0, y0, 1.0);
    let t0 = p(0.0, y1, 0.0);
    let t1 = p(1.0, y1, 0.0);

    // Bottom quad (-Y): cull if flush on top of a solid cube.
    let bottom_covered =
        span.y0 > 0 && vol.get(span.x as i64, span.y0 as i64 - 1, span.z as i64).is_some();
    if !bottom_covered {
        b.push_quad([b0, b1, b2, b3], [0.0, -1.0, 0.0]);
    }

    // Back vertical wall: cull if flush against solid cube column.
    let (bx, bz) = match rot {
        0 => (span.x as i64, span.z as i64 - 1),
        1 => (span.x as i64 - 1, span.z as i64),
        2 => (span.x as i64, span.z as i64 + 1),
        _ => (span.x as i64 + 1, span.z as i64),
    };
    let back_covered = (span.y0..span.y1).all(|y| vol.get(bx, y as i64, bz).is_some());
    if !back_covered {
        let n_back = face_normal(b0, t0, t1);
        b.push_quad([b0, t0, t1, b1], n_back);
    }

    // Sloped ramp face (always exposed).
    let n_slope = face_normal(t0, b3, b2);
    b.push_quad([t0, b3, b2, t1], n_slope);

    // Left/right triangular cheeks: cull if adjacent identical wedge matches.
    let (lx_off, lz_off, rx_off, rz_off): (i64, i64, i64, i64) = match rot {
        0 => (-1, 0, 1, 0),
        1 => (0, 1, 0, -1),
        2 => (1, 0, -1, 0),
        _ => (0, -1, 0, 1),
    };
    let has_wedge = |dx: i64, dz: i64| -> bool {
        let nx = span.x as i64 + dx;
        let nz = span.z as i64 + dz;
        nx >= 0
            && nz >= 0
            && fusion
                .wedges
                .contains(&(nx as usize, nz as usize, span.y0, span.y1, rot))
    };
    if !has_wedge(lx_off, lz_off) {
        let n_left = face_normal(b3, t0, b0);
        b.push_tri_uv(
            (b3, n_left, box_uv(b3, n_left)),
            (t0, n_left, box_uv(t0, n_left)),
            (b0, n_left, box_uv(b0, n_left)),
        );
    }
    if !has_wedge(rx_off, rz_off) {
        let n_right = face_normal(b1, t1, b2);
        b.push_tri_uv(
            (b1, n_right, box_uv(b1, n_right)),
            (t1, n_right, box_uv(t1, n_right)),
            (b2, n_right, box_uv(b2, n_right)),
        );
    }
}

#[inline]
fn face_normal(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> [f32; 3] {
    let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    normalize3([
        e1[1] * e2[2] - e1[2] * e2[1],
        e1[2] * e2[0] - e1[0] * e2[2],
        e1[0] * e2[1] - e1[1] * e2[0],
    ])
}

#[inline]
fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len < 1e-8 {
        [0.0, 1.0, 0.0]
    } else {
        [v[0] / len, v[1] / len, v[2] / len]
    }
}

/// World-unit triplanar / box-projection UV so 1 tile = 1×1 world cell.
#[inline]
fn box_uv(p: [f32; 3], n: [f32; 3]) -> [f32; 2] {
    let ax = n[0].abs();
    let ay = n[1].abs();
    let az = n[2].abs();
    if ay >= ax && ay >= az {
        [p[0] / CELL_SIZE, p[2] / CELL_SIZE]
    } else if ax >= az {
        [p[2] / CELL_SIZE, p[1] / CELL_SIZE]
    } else {
        [p[0] / CELL_SIZE, p[1] / CELL_SIZE]
    }
}

// ---------------------------------------------------------------------
// Greedy mesher internals (3D CubeVolume)
// ---------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct Rect {
    color: u8,
    u0: usize,
    v0: usize,
    u1: usize,
    v1: usize,
}

fn greedy_merge_mask(u_dim: usize, v_dim: usize, mask: &[Option<u8>]) -> Vec<Rect> {
    let mut merged = vec![false; u_dim * v_dim];
    let mut out = Vec::new();
    for u in 0..u_dim {
        for v in 0..v_dim {
            let idx = u * v_dim + v;
            if merged[idx] {
                continue;
            }
            let Some(color) = mask[idx] else { continue };

            let mut v1 = v + 1;
            while v1 < v_dim {
                let i2 = u * v_dim + v1;
                if merged[i2] || mask[i2] != Some(color) {
                    break;
                }
                v1 += 1;
            }

            let mut u1 = u + 1;
            'outer: while u1 < u_dim {
                for vv in v..v1 {
                    let i2 = u1 * v_dim + vv;
                    if merged[i2] || mask[i2] != Some(color) {
                        break 'outer;
                    }
                }
                u1 += 1;
            }

            for uu in u..u1 {
                for vv in v..v1 {
                    merged[uu * v_dim + vv] = true;
                }
            }
            out.push(Rect {
                color,
                u0: u,
                v0: v,
                u1,
                v1,
            });
        }
    }
    out
}

fn emit_x_slabs(vol: &CubeVolume, fusion: &WedgeFusion, buckets: &mut Vec<Option<MeshBuilder>>) {
    let w = vol.w as i64;
    let d = vol.d;
    let max_y = vol.h_y;
    if d == 0 {
        return;
    }
    for x_slab in 0..=w {
        let mut plus = vec![None; d * max_y];
        let mut minus = vec![None; d * max_y];
        for z in 0..d {
            for y in 0..max_y {
                let behind = vol.get(x_slab - 1, y as i64, z as i64);
                let ahead = vol.get(x_slab, y as i64, z as i64);
                let idx = z * max_y + y;
                if let Some(c) = behind
                    && ahead.is_none()
                    && !fusion.covered_cube_x_plus.contains(&(x_slab as usize, y, z))
                {
                    plus[idx] = Some(c);
                }
                if let Some(c) = ahead
                    && behind.is_none()
                    && !fusion.covered_cube_x_minus.contains(&(x_slab as usize, y, z))
                {
                    minus[idx] = Some(c);
                }
            }
        }
        let x_plane = x_slab as f32 * CELL_SIZE;
        for r in greedy_merge_mask(d, max_y, &plus) {
            let (z0, z1) = (r.u0 as f32 * CELL_SIZE, r.u1 as f32 * CELL_SIZE);
            let (y0, y1) = (r.v0 as f32 * CELL_SIZE, r.v1 as f32 * CELL_SIZE);
            ensure_bucket(buckets, r.color as usize).push_quad(
                [
                    [x_plane, y0, z0],
                    [x_plane, y1, z0],
                    [x_plane, y1, z1],
                    [x_plane, y0, z1],
                ],
                [1.0, 0.0, 0.0],
            );
        }
        for r in greedy_merge_mask(d, max_y, &minus) {
            let (z0, z1) = (r.u0 as f32 * CELL_SIZE, r.u1 as f32 * CELL_SIZE);
            let (y0, y1) = (r.v0 as f32 * CELL_SIZE, r.v1 as f32 * CELL_SIZE);
            ensure_bucket(buckets, r.color as usize).push_quad(
                [
                    [x_plane, y0, z1],
                    [x_plane, y1, z1],
                    [x_plane, y1, z0],
                    [x_plane, y0, z0],
                ],
                [-1.0, 0.0, 0.0],
            );
        }
    }
}

fn emit_y_slabs(vol: &CubeVolume, fusion: &WedgeFusion, buckets: &mut Vec<Option<MeshBuilder>>) {
    let w = vol.w;
    let d = vol.d;
    let max_y = vol.h_y;
    if w == 0 || d == 0 {
        return;
    }
    for y_slab in 0..=max_y as i64 {
        let mut plus = vec![None; w * d];
        let mut minus = vec![None; w * d];
        for x in 0..w {
            for z in 0..d {
                let behind = vol.get(x as i64, y_slab - 1, z as i64);
                let ahead = vol.get(x as i64, y_slab, z as i64);
                let idx = x * d + z;
                if let Some(c) = behind
                    && ahead.is_none()
                    && !fusion.covered_cube_top.contains(&(x, y_slab as usize, z))
                {
                    plus[idx] = Some(c);
                }
                if let Some(c) = ahead && behind.is_none() {
                    minus[idx] = Some(c);
                }
            }
        }
        let y_plane = y_slab as f32 * CELL_SIZE;
        for r in greedy_merge_mask(w, d, &plus) {
            let (x0, x1) = (r.u0 as f32 * CELL_SIZE, r.u1 as f32 * CELL_SIZE);
            let (z0, z1) = (r.v0 as f32 * CELL_SIZE, r.v1 as f32 * CELL_SIZE);
            ensure_bucket(buckets, r.color as usize).push_quad(
                [
                    [x0, y_plane, z0],
                    [x0, y_plane, z1],
                    [x1, y_plane, z1],
                    [x1, y_plane, z0],
                ],
                [0.0, 1.0, 0.0],
            );
        }
        for r in greedy_merge_mask(w, d, &minus) {
            let (x0, x1) = (r.u0 as f32 * CELL_SIZE, r.u1 as f32 * CELL_SIZE);
            let (z0, z1) = (r.v0 as f32 * CELL_SIZE, r.v1 as f32 * CELL_SIZE);
            ensure_bucket(buckets, r.color as usize).push_quad(
                [
                    [x0, y_plane, z0],
                    [x1, y_plane, z0],
                    [x1, y_plane, z1],
                    [x0, y_plane, z1],
                ],
                [0.0, -1.0, 0.0],
            );
        }
    }
}

fn emit_z_slabs(vol: &CubeVolume, fusion: &WedgeFusion, buckets: &mut Vec<Option<MeshBuilder>>) {
    let w = vol.w;
    let d = vol.d as i64;
    let max_y = vol.h_y;
    if w == 0 {
        return;
    }
    for z_slab in 0..=d {
        let mut plus = vec![None; w * max_y];
        let mut minus = vec![None; w * max_y];
        for x in 0..w {
            for y in 0..max_y {
                let behind = vol.get(x as i64, y as i64, z_slab - 1);
                let ahead = vol.get(x as i64, y as i64, z_slab);
                let idx = x * max_y + y;
                if let Some(c) = behind
                    && ahead.is_none()
                    && !fusion.covered_cube_z_plus.contains(&(x, y, z_slab as usize))
                {
                    plus[idx] = Some(c);
                }
                if let Some(c) = ahead
                    && behind.is_none()
                    && !fusion.covered_cube_z_minus.contains(&(x, y, z_slab as usize))
                {
                    minus[idx] = Some(c);
                }
            }
        }
        let z_plane = z_slab as f32 * CELL_SIZE;
        for r in greedy_merge_mask(w, max_y, &plus) {
            let (x0, x1) = (r.u0 as f32 * CELL_SIZE, r.u1 as f32 * CELL_SIZE);
            let (y0, y1) = (r.v0 as f32 * CELL_SIZE, r.v1 as f32 * CELL_SIZE);
            ensure_bucket(buckets, r.color as usize).push_quad(
                [
                    [x1, y0, z_plane],
                    [x1, y1, z_plane],
                    [x0, y1, z_plane],
                    [x0, y0, z_plane],
                ],
                [0.0, 0.0, 1.0],
            );
        }
        for r in greedy_merge_mask(w, max_y, &minus) {
            let (x0, x1) = (r.u0 as f32 * CELL_SIZE, r.u1 as f32 * CELL_SIZE);
            let (y0, y1) = (r.v0 as f32 * CELL_SIZE, r.v1 as f32 * CELL_SIZE);
            ensure_bucket(buckets, r.color as usize).push_quad(
                [
                    [x0, y0, z_plane],
                    [x0, y1, z_plane],
                    [x1, y1, z_plane],
                    [x1, y0, z_plane],
                ],
                [0.0, 0.0, -1.0],
            );
        }
    }
}

/// Raw, un-rendered geometry for one color/material bucket.
#[derive(Default, Clone)]
pub struct MeshBuilder {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

impl MeshBuilder {
    pub fn translate(&mut self, ox: f32, oy: f32, oz: f32) {
        for p in &mut self.positions {
            p[0] += ox;
            p[1] += oy;
            p[2] += oz;
        }
    }

    fn push_unit_face(&mut self, x: usize, y: u32, z: usize, face: u8) {
        let normal = FACE_NORMALS[face as usize];
        let quad = &FACE_QUADS[face as usize];
        let fx = x as f32 * CELL_SIZE;
        let fy = y as f32 * CELL_SIZE;
        let fz = z as f32 * CELL_SIZE;
        let corners = [
            [fx + quad[0][0] * CELL_SIZE, fy + quad[0][1] * CELL_SIZE, fz + quad[0][2] * CELL_SIZE],
            [fx + quad[1][0] * CELL_SIZE, fy + quad[1][1] * CELL_SIZE, fz + quad[1][2] * CELL_SIZE],
            [fx + quad[2][0] * CELL_SIZE, fy + quad[2][1] * CELL_SIZE, fz + quad[2][2] * CELL_SIZE],
            [fx + quad[3][0] * CELL_SIZE, fy + quad[3][1] * CELL_SIZE, fz + quad[3][2] * CELL_SIZE],
        ];
        self.push_quad(corners, normal);
    }

    fn push_quad(&mut self, corners: [[f32; 3]; 4], normal: [f32; 3]) {
        let base = self.positions.len() as u32;
        for p in corners {
            self.positions.push(p);
            self.normals.push(normal);
            self.uvs.push(box_uv(p, normal));
        }
        self.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    fn push_tri_uv(
        &mut self,
        a: ([f32; 3], [f32; 3], [f32; 2]),
        b: ([f32; 3], [f32; 3], [f32; 2]),
        c: ([f32; 3], [f32; 3], [f32; 2]),
    ) {
        let base = self.positions.len() as u32;
        for (p, n, uv) in [a, b, c] {
            self.positions.push(p);
            self.normals.push(n);
            self.uvs.push(uv);
        }
        self.indices.extend_from_slice(&[base, base + 1, base + 2]);
    }

    pub fn with_world_origin(mut self, ox: f32, oz: f32) -> Self {
        for p in &mut self.positions {
            p[0] += ox;
            p[2] += oz;
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lint::compute_mesh_invariants;

    fn paint(grid: &mut Grid, x: usize, z: usize, color: u8, height: u8) {
        grid.paint(x, z, color, height);
    }

    fn quads(b: &MeshBuilder) -> usize {
        b.indices.len() / 6
    }

    fn quad_area_sum(b: &MeshBuilder) -> f32 {
        let n_quads = quads(b);
        let mut area = 0.0;
        for q in 0..n_quads {
            let base = q * 4;
            let a = b.positions[base];
            let bb = b.positions[base + 1];
            let d = b.positions[base + 3];
            let ab = [bb[0] - a[0], bb[1] - a[1], bb[2] - a[2]];
            let ad = [d[0] - a[0], d[1] - a[1], d[2] - a[2]];
            let cross = [
                ab[1] * ad[2] - ab[2] * ad[1],
                ab[2] * ad[0] - ab[0] * ad[2],
                ab[0] * ad[1] - ab[1] * ad[0],
            ];
            area += (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt();
        }
        area
    }

    fn total_quads(buckets: &[(u8, MeshBuilder)]) -> usize {
        buckets.iter().map(|(_, b)| quads(b)).sum()
    }

    fn total_area(buckets: &[(u8, MeshBuilder)]) -> f32 {
        buckets.iter().map(|(_, b)| quad_area_sum(b)).sum()
    }

    #[test]
    fn culled_single_cell_emits_six_faces() {
        let mut grid = Grid::with_size(4, 4);
        paint(&mut grid, 0, 0, 0, 1);
        let buckets = build_color_buckets_culled(&grid);
        assert_eq!(buckets.len(), 1);
        let (ci, b) = &buckets[0];
        assert_eq!(*ci, 0);
        assert_eq!(b.positions.len(), 24);
        assert_eq!(b.indices.len(), 36);
    }

    #[test]
    fn greedy_two_adjacent_same_color_merges_top_and_bottom() {
        let mut grid = Grid::with_size(4, 4);
        paint(&mut grid, 0, 0, 0, 1);
        paint(&mut grid, 1, 0, 0, 1);
        let greedy = build_color_buckets(&grid);
        assert_eq!(total_quads(&greedy), 6);
        let culled = build_color_buckets_culled(&grid);
        assert!((total_area(&greedy) - total_area(&culled)).abs() < 1e-3);
    }

    #[test]
    fn greedy_l_shape_surface_area_matches_culled_with_fewer_quads() {
        let mut grid = Grid::with_size(8, 8);
        paint(&mut grid, 0, 0, 0, 1);
        paint(&mut grid, 1, 0, 0, 1);
        paint(&mut grid, 2, 0, 0, 1);
        paint(&mut grid, 2, 1, 0, 1);
        paint(&mut grid, 2, 2, 0, 1);
        let greedy = build_color_buckets(&grid);
        let culled = build_color_buckets_culled(&grid);
        assert!((total_area(&greedy) - total_area(&culled)).abs() < 1e-3);
        assert!(total_quads(&greedy) < total_quads(&culled));
    }

    #[test]
    fn greedy_handles_max_height_column() {
        use crate::grid::MAX_HEIGHT;
        let mut grid = Grid::with_size(4, 4);
        paint(&mut grid, 0, 0, 0, MAX_HEIGHT);
        let greedy = build_color_buckets(&grid);
        assert_eq!(total_quads(&greedy), 6);
    }

    #[test]
    fn all_five_primitives_emit_watertight_positive_volume_meshes_with_real_uvs() {
        for shape in [
            ShapeKind::Cube,
            ShapeKind::Sphere,
            ShapeKind::Cylinder,
            ShapeKind::Cone,
            ShapeKind::Wedge,
        ] {
            let mut grid = Grid::with_size(4, 4);
            grid.add_span(VoxelSpan {
                x: 1,
                z: 1,
                y0: 0,
                y1: 2,
                color_idx: 0,
                shape,
                rot: 1,
            });
            let buckets = build_color_buckets(&grid);
            assert_eq!(buckets.len(), 1, "{shape:?} must emit 1 color bucket");
            let b = &buckets[0].1;
            assert!(
                b.uvs.iter().any(|uv| uv[0] != 0.0 || uv[1] != 0.0),
                "{shape:?} must emit non-zero UVs"
            );
            let inv = compute_mesh_invariants(&buckets);
            assert!(
                inv.watertight && inv.non_manifold_edges == 0 && inv.signed_volume > 0.1,
                "{shape:?} failed manifold check: WT={} B={} NM={} vol={:.3}",
                inv.watertight,
                inv.boundary_edges,
                inv.non_manifold_edges,
                inv.signed_volume,
            );
        }
    }

    #[test]
    fn overhanging_3d_arch_culls_internal_seams_and_stays_watertight() {
        let mut grid = Grid::with_size(6, 6);
        grid.paint(1, 2, 0, 4);
        grid.paint(3, 2, 0, 4);
        // Overhanging lintel at y=[3,4) spanning across empty gap at (2,2)!
        grid.add_span(VoxelSpan {
            x: 2,
            z: 2,
            y0: 3,
            y1: 4,
            color_idx: 0,
            shape: ShapeKind::Cube,
            rot: 0,
        });
        let buckets = build_color_buckets(&grid);
        let inv = compute_mesh_invariants(&buckets);
        assert!(inv.watertight && inv.non_manifold_edges == 0);
        // Volume = 4 + 4 + 1 = 9 cubic units.
        assert!((inv.signed_volume - 9.0).abs() < 1e-3);
    }

    #[test]
    fn cycle_shape_noop_on_empty_cell() {
        let mut grid = Grid::with_size(2, 2);
        assert!(grid.cycle_shape(0, 0).is_none());
    }
}
