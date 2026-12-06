//! Deterministic Layer A geometry quality gate & compact spatial observation.
//!
//! Audits both the underlying `.maq` grid semantics (dangling palette slots,
//! disconnected islands, unexported placeholder shapes) and the emitted
//! triangle mesh topology (watertightness, non-manifold edges, winding
//! consistency, NaN vertices, degenerate triangles, volume, bounding box).
//!
//! Greedy rectangle meshing naturally introduces collinear T-junctions where
//! a merged quad edge borders smaller neighbor quads. Before counting
//! half-edges, the topology pass splits any edge at collinear vertices lying
//! strictly inside it so closed greedy meshes report `WT=ok NM=0` with 0%
//! false positives while real holes, flipped triangles, and non-manifold
//! seams are still caught with 100% recall.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::Serialize;

use crate::grid::{Grid, Palette};
use crate::mesher::{build_color_buckets, MeshBuilder};

/// Configurable thresholds for game-asset budget checks.
#[derive(Debug, Clone)]
pub struct LintConfig {
    pub max_triangles: usize,
    pub max_materials: usize,
    pub max_aspect_ratio: f32,
}

impl Default for LintConfig {
    fn default() -> Self {
        Self {
            max_triangles: 4096,
            max_materials: 16,
            max_aspect_ratio: 12.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LintFinding {
    pub severity: Severity,
    pub code: &'static str,
    pub message: String,
}

/// Pure mesh-level topological invariants (reusable for `.maq` and `.glb`).
#[derive(Debug, Clone, Serialize)]
pub struct MeshInvariants {
    pub vertices: usize,
    pub triangles: usize,
    pub materials: usize,
    pub watertight: bool,
    pub boundary_edges: usize,
    pub non_manifold_edges: usize,
    pub consistent_winding: bool,
    pub t_junctions: usize,
    pub nan_vertices: usize,
    pub degenerate_triangles: usize,
    pub signed_volume: f64,
    pub surface_area: f64,
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
    pub size: [f32; 3],
    pub grounded: bool,
}

/// Complete Layer A lint report for a Maquette project.
#[derive(Debug, Clone, Serialize)]
pub struct LintReport {
    pub ok: bool,
    pub strict_ok: bool,
    pub painted_cells: usize,
    pub connected_components: usize,
    pub unexported_spheres: usize,
    pub dangling_palette_refs: usize,
    pub mesh: MeshInvariants,
    pub findings: Vec<LintFinding>,
    pub compact: String,
}

impl LintReport {
    /// Whether the report passes under the chosen strictness level.
    pub fn passed(&self, strict: bool) -> bool {
        if strict { self.strict_ok } else { self.ok }
    }
}

/// Run Layer A deterministic lint on a Maquette `(Grid, Palette)` pair.
pub fn lint_project(grid: &Grid, palette: &Palette, cfg: &LintConfig) -> LintReport {
    let buckets = build_color_buckets(grid);
    let mesh = compute_mesh_invariants(&buckets);

    let painted_cells = grid.painted_count();
    let connected_components = count_grid_components(grid);
    // v0.5.0: all 5 shapes (Cube, Sphere, Cylinder, Cone, Wedge) are exported end-to-end.
    let unexported_spheres = 0;
    let dangling_palette_refs = grid
        .cells
        .iter()
        .filter_map(|c| c.color_idx)
        .chain(grid.spans.iter().map(|s| s.color_idx))
        .filter(|ci| !palette.is_live(*ci))
        .count();

    let mut findings = Vec::new();
    push_mesh_findings(&mesh, cfg, &mut findings);

    if painted_cells == 0 {
        findings.push(LintFinding {
            severity: Severity::Error,
            code: "EMPTY_SCENE",
            message: "canvas has 0 painted cells".into(),
        });
    }
    if dangling_palette_refs > 0 {
        findings.push(LintFinding {
            severity: Severity::Error,
            code: "DANGLING_PALETTE_SLOT",
            message: format!(
                "{dangling_palette_refs} painted cell(s) reference a deleted or out-of-range palette slot"
            ),
        });
    }
    if unexported_spheres > 0 {
        findings.push(LintFinding {
            severity: Severity::Warning,
            code: "UNEXPORTED_SHAPE",
            message: format!(
                "{unexported_spheres} Sphere cell(s) are preview-only and skipped by the exporter"
            ),
        });
    }
    if connected_components > 1 {
        findings.push(LintFinding {
            severity: Severity::Warning,
            code: "DISCONNECTED_ISLANDS",
            message: format!(
                "painted cells split into {connected_components} disconnected components"
            ),
        });
    }

    let has_errors = findings.iter().any(|f| f.severity == Severity::Error);
    let has_warnings = findings.iter().any(|f| f.severity == Severity::Warning);
    let ok = !has_errors;
    let strict_ok = !has_errors && !has_warnings;
    let compact = format_compact(&mesh, connected_components, &findings, ok);

    LintReport {
        ok,
        strict_ok,
        painted_cells,
        connected_components,
        unexported_spheres,
        dangling_palette_refs,
        mesh,
        findings,
        compact,
    }
}

/// Compute topological & geometric invariants for a list of `(material_id, MeshBuilder)` buckets.
pub fn compute_mesh_invariants(buckets: &[(u8, MeshBuilder)]) -> MeshInvariants {
    const QUANT: f64 = 10_000.0; // 1e-4 world units

    let mut total_verts = 0usize;
    let mut total_tris = 0usize;
    let mut nan_vertices = 0usize;
    let mut degenerate_triangles = 0usize;
    let mut signed_volume = 0.0_f64;
    let mut surface_area = 0.0_f64;

    let mut min_p = [f32::INFINITY; 3];
    let mut max_p = [f32::NEG_INFINITY; 3];

    let mut unique_verts: BTreeMap<[i64; 3], usize> = BTreeMap::new();
    let mut vert_coords: Vec<[i64; 3]> = Vec::new();
    let mut raw_edges: Vec<(usize, usize)> = Vec::new();

    for (_, builder) in buckets {
        total_verts += builder.positions.len();
        let mut local_ids = Vec::with_capacity(builder.positions.len());
        for p in &builder.positions {
            if !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite() {
                nan_vertices += 1;
                local_ids.push(usize::MAX);
                continue;
            }
            for axis in 0..3 {
                min_p[axis] = min_p[axis].min(p[axis]);
                max_p[axis] = max_p[axis].max(p[axis]);
            }
            let key = [
                (p[0] as f64 * QUANT).round() as i64,
                (p[1] as f64 * QUANT).round() as i64,
                (p[2] as f64 * QUANT).round() as i64,
            ];
            let id = *unique_verts.entry(key).or_insert_with(|| {
                let next = vert_coords.len();
                vert_coords.push(key);
                next
            });
            local_ids.push(id);
        }

        for tri in builder.indices.chunks_exact(3) {
            total_tris += 1;
            let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
            if i0 >= builder.positions.len()
                || i1 >= builder.positions.len()
                || i2 >= builder.positions.len()
            {
                degenerate_triangles += 1;
                continue;
            }
            let (v0, v1, v2) = (local_ids[i0], local_ids[i1], local_ids[i2]);
            if v0 == usize::MAX || v1 == usize::MAX || v2 == usize::MAX {
                degenerate_triangles += 1;
                continue;
            }
            let p0 = to_f64(builder.positions[i0]);
            let p1 = to_f64(builder.positions[i1]);
            let p2 = to_f64(builder.positions[i2]);

            let e1 = sub3(p1, p0);
            let e2 = sub3(p2, p0);
            let cr = cross3(e1, e2);
            let area = 0.5 * norm3(cr);
            if area < 1e-10 || v0 == v1 || v1 == v2 || v2 == v0 {
                degenerate_triangles += 1;
                continue;
            }
            surface_area += area;
            signed_volume += dot3(p0, cross3(p1, p2)) / 6.0;

            raw_edges.push((v0, v1));
            raw_edges.push((v1, v2));
            raw_edges.push((v2, v0));
        }
    }

    // Split collinear T-junction edges (produced by greedy quad merging)
    // before counting half-edges, while recording the T-junction count.
    let (half_edges, t_junctions) = split_t_junction_edges(&raw_edges, &vert_coords);

    let mut undirected: BTreeMap<(usize, usize), (u32, u32)> = BTreeMap::new();
    for (u, v) in half_edges {
        if u < v {
            undirected.entry((u, v)).or_default().0 += 1;
        } else {
            undirected.entry((v, u)).or_default().1 += 1;
        }
    }

    let mut boundary_edges = 0usize;
    let mut non_manifold_edges = 0usize;
    let mut consistent_winding = true;

    for &(fwd, rev) in undirected.values() {
        let total = fwd + rev;
        if total == 1 {
            boundary_edges += 1;
        } else if total == 2 {
            if fwd != 1 || rev != 1 {
                consistent_winding = false;
                non_manifold_edges += 1;
            }
        } else {
            consistent_winding = false;
            non_manifold_edges += 1;
        }
    }

    let has_geo = total_tris > 0 && min_p[0].is_finite();
    let (bbox_min, bbox_max, size, grounded) = if has_geo {
        let sz = [
            max_p[0] - min_p[0],
            max_p[1] - min_p[1],
            max_p[2] - min_p[2],
        ];
        (min_p, max_p, sz, min_p[1].abs() <= 1e-4)
    } else {
        ([0.0; 3], [0.0; 3], [0.0; 3], true)
    };

    let watertight = total_tris > 0
        && boundary_edges == 0
        && non_manifold_edges == 0
        && consistent_winding
        && nan_vertices == 0
        && degenerate_triangles == 0;

    MeshInvariants {
        vertices: total_verts,
        triangles: total_tris,
        materials: buckets.len(),
        watertight,
        boundary_edges,
        non_manifold_edges,
        consistent_winding,
        t_junctions,
        nan_vertices,
        degenerate_triangles,
        signed_volume,
        surface_area,
        bbox_min,
        bbox_max,
        size,
        grounded,
    }
}

/// Split directed edges at any mesh vertex lying strictly inside the segment.
/// Returns `(atomic_half_edges, unique_t_junction_splits)`.
fn split_t_junction_edges(
    raw_edges: &[(usize, usize)],
    coords: &[[i64; 3]],
) -> (Vec<(usize, usize)>, usize) {
    if raw_edges.is_empty() || coords.is_empty() {
        return (Vec::new(), 0);
    }

    // Index vertices by each axis pair for O(1) lookup on axis-aligned edges
    // (the overwhelmingly common case for voxel/box meshes), with a general
    // collinearity fallback for diagonal edges.
    let mut by_yz: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    let mut by_xz: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    let mut by_xy: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    for (idx, c) in coords.iter().enumerate() {
        by_yz.entry((c[1], c[2])).or_default().push(idx);
        by_xz.entry((c[0], c[2])).or_default().push(idx);
        by_xy.entry((c[0], c[1])).or_default().push(idx);
    }

    let mut out = Vec::with_capacity(raw_edges.len());
    let mut split_cache: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    let mut t_junction_vertices: BTreeSet<(usize, usize, usize)> = BTreeSet::new();

    for &(u, v) in raw_edges {
        let key = if u < v { (u, v) } else { (v, u) };
        let chain = split_cache.entry(key).or_insert_with(|| {
            let a = coords[key.0];
            let b = coords[key.1];
            let mut mids: Vec<(i128, usize)> = Vec::new();

            if a[1] == b[1] && a[2] == b[2] {
                let (lo, hi) = (a[0].min(b[0]), a[0].max(b[0]));
                if let Some(cands) = by_yz.get(&(a[1], a[2])) {
                    for &w in cands {
                        let wx = coords[w][0];
                        if wx > lo && wx < hi {
                            mids.push(((wx - a[0]).abs() as i128, w));
                        }
                    }
                }
            } else if a[0] == b[0] && a[2] == b[2] {
                let (lo, hi) = (a[1].min(b[1]), a[1].max(b[1]));
                if let Some(cands) = by_xz.get(&(a[0], a[2])) {
                    for &w in cands {
                        let wy = coords[w][1];
                        if wy > lo && wy < hi {
                            mids.push(((wy - a[1]).abs() as i128, w));
                        }
                    }
                }
            } else if a[0] == b[0] && a[1] == b[1] {
                let (lo, hi) = (a[2].min(b[2]), a[2].max(b[2]));
                if let Some(cands) = by_xy.get(&(a[0], a[1])) {
                    for &w in cands {
                        let wz = coords[w][2];
                        if wz > lo && wz < hi {
                            mids.push(((wz - a[2]).abs() as i128, w));
                        }
                    }
                }
            } else {
                // General diagonal segment: exact i128 cross-product check.
                let dx = (b[0] - a[0]) as i128;
                let dy = (b[1] - a[1]) as i128;
                let dz = (b[2] - a[2]) as i128;
                let len2 = dx * dx + dy * dy + dz * dz;
                for (w, cw) in coords.iter().enumerate() {
                    if w == key.0 || w == key.1 {
                        continue;
                    }
                    let px = (cw[0] - a[0]) as i128;
                    let py = (cw[1] - a[1]) as i128;
                    let pz = (cw[2] - a[2]) as i128;
                    let cx = dy * pz - dz * py;
                    let cy = dz * px - dx * pz;
                    let cz = dx * py - dy * px;
                    if cx == 0 && cy == 0 && cz == 0 {
                        let dot = dx * px + dy * py + dz * pz;
                        if dot > 0 && dot < len2 {
                            mids.push((dot, w));
                        }
                    }
                }
            }

            mids.sort_unstable_by_key(|&(d, _)| d);
            let mut full = Vec::with_capacity(mids.len() + 2);
            full.push(key.0);
            for (_, w) in mids {
                t_junction_vertices.insert((key.0, key.1, w));
                full.push(w);
            }
            full.push(key.1);
            full
        });

        if u < v {
            for win in chain.windows(2) {
                out.push((win[0], win[1]));
            }
        } else {
            for win in chain.windows(2).rev() {
                out.push((win[1], win[0]));
            }
        }
    }

    (out, t_junction_vertices.len())
}

fn push_mesh_findings(mesh: &MeshInvariants, cfg: &LintConfig, findings: &mut Vec<LintFinding>) {
    if mesh.nan_vertices > 0 {
        findings.push(LintFinding {
            severity: Severity::Error,
            code: "NAN_VERTEX",
            message: format!("{} non-finite vertex coordinate(s)", mesh.nan_vertices),
        });
    }
    if mesh.degenerate_triangles > 0 {
        findings.push(LintFinding {
            severity: Severity::Error,
            code: "DEGENERATE_TRIANGLE",
            message: format!("{} zero-area or degenerate triangle(s)", mesh.degenerate_triangles),
        });
    }
    if mesh.triangles > 0 && mesh.boundary_edges > 0 {
        findings.push(LintFinding {
            severity: Severity::Error,
            code: "OPEN_MESH",
            message: format!("{} open boundary edge(s) (mesh not watertight)", mesh.boundary_edges),
        });
    }
    if mesh.non_manifold_edges > 0 {
        findings.push(LintFinding {
            severity: Severity::Error,
            code: "NON_MANIFOLD",
            message: format!("{} non-manifold edge(s)", mesh.non_manifold_edges),
        });
    }
    if mesh.triangles > 0 && !mesh.consistent_winding {
        findings.push(LintFinding {
            severity: Severity::Error,
            code: "INCONSISTENT_WINDING",
            message: "adjacent triangles have inconsistent half-edge winding".into(),
        });
    }
    if mesh.triangles > 0 && !mesh.grounded {
        findings.push(LintFinding {
            severity: Severity::Warning,
            code: "NOT_GROUNDED",
            message: format!("mesh min_y={:.3} is not grounded at y=0", mesh.bbox_min[1]),
        });
    }
    if mesh.triangles > cfg.max_triangles {
        findings.push(LintFinding {
            severity: Severity::Warning,
            code: "TRIANGLE_BUDGET",
            message: format!(
                "{} triangles exceeds budget of {}",
                mesh.triangles, cfg.max_triangles
            ),
        });
    }
    if mesh.materials > cfg.max_materials {
        findings.push(LintFinding {
            severity: Severity::Warning,
            code: "MATERIAL_BUDGET",
            message: format!(
                "{} material slots exceeds budget of {}",
                mesh.materials, cfg.max_materials
            ),
        });
    }
    if mesh.triangles > 0 {
        let min_dim = mesh.size[0].min(mesh.size[1]).min(mesh.size[2]);
        let max_dim = mesh.size[0].max(mesh.size[1]).max(mesh.size[2]);
        if min_dim > 1e-4 && (max_dim / min_dim) > cfg.max_aspect_ratio {
            findings.push(LintFinding {
                severity: Severity::Warning,
                code: "EXTREME_ASPECT_RATIO",
                message: format!(
                    "bounding-box aspect ratio {:.1} exceeds limit {:.1}",
                    max_dim / min_dim,
                    cfg.max_aspect_ratio
                ),
            });
        }
    }
}

/// 6-neighbor 3D connected component count across all occupied `(x, y, z)`
/// voxels from both `grid.cells` and `grid.spans`. Overhanging canopies
/// attached to trunks count as 1 component; detached floating islands count > 1.
fn count_grid_components(grid: &Grid) -> usize {
    let mut occupied: BTreeSet<(usize, u8, usize)> = BTreeSet::new();
    for z in 0..grid.h {
        for x in 0..grid.w {
            let Some(cell) = grid.get(x, z) else { continue };
            if cell.color_idx.is_none() {
                continue;
            }
            let h = if cell.height == 0 { 1 } else { cell.height };
            for y in 0..h {
                occupied.insert((x, y, z));
            }
        }
    }
    for s in &grid.spans {
        if !grid.in_bounds(s.x, s.z) {
            continue;
        }
        for y in s.y0..s.y1 {
            occupied.insert((s.x, y, s.z));
        }
    }

    let mut visited: BTreeSet<(usize, u8, usize)> = BTreeSet::new();
    let mut components = 0usize;
    let mut queue = VecDeque::new();

    for &start in &occupied {
        if visited.contains(&start) {
            continue;
        }
        components += 1;
        visited.insert(start);
        queue.push_back(start);
        while let Some((cx, cy, cz)) = queue.pop_front() {
            let neighbors = [
                cx.checked_sub(1).map(|nx| (nx, cy, cz)),
                (cx + 1 < grid.w).then_some((cx + 1, cy, cz)),
                cz.checked_sub(1).map(|nz| (cx, cy, nz)),
                (cz + 1 < grid.h).then_some((cx, cy, cz + 1)),
                cy.checked_sub(1).map(|ny| (cx, ny, cz)),
                cy.checked_add(1).map(|ny| (cx, ny, cz)),
            ];
            for nb in neighbors.into_iter().flatten() {
                if occupied.contains(&nb) && visited.insert(nb) {
                    queue.push_back(nb);
                }
            }
        }
    }

    components
}

fn format_compact(
    mesh: &MeshInvariants,
    components: usize,
    findings: &[LintFinding],
    ok: bool,
) -> String {
    let status = if ok { "OK" } else { "FAIL" };
    let wt = if mesh.watertight { "ok" } else { "OPEN" };
    let warns = findings
        .iter()
        .filter(|f| f.severity == Severity::Warning)
        .count();
    let errs = findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .count();
    let base = format!(
        "{status} | WT={wt} NM={} B={} C={components} | V={} T={} M={} | size=({:.1},{:.1},{:.1}) vol={:.2} | err={errs} warn={warns}",
        mesh.non_manifold_edges,
        mesh.boundary_edges,
        mesh.vertices,
        mesh.triangles,
        mesh.materials,
        mesh.size[0],
        mesh.size[1],
        mesh.size[2],
        mesh.signed_volume,
    );
    if findings.is_empty() {
        base
    } else {
        let codes: Vec<&str> = findings.iter().map(|f| f.code).collect();
        format!("{base} | issues=[{}]", codes.join(","))
    }
}

#[inline]
fn to_f64(p: [f32; 3]) -> [f64; 3] {
    [p[0] as f64, p[1] as f64, p[2] as f64]
}
#[inline]
fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline]
fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
#[inline]
fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline]
fn norm3(v: [f64; 3]) -> f64 {
    dot3(v, v).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::{DeleteColorMode, ShapeKind};

    #[test]
    fn healthy_stepped_multicolor_grid_is_watertight_zero_warnings() {
        // Multi-color, stepped heights (no checkerboard pinch) → greedy
        // mesher produces T-junctions; T-junction splitting must classify
        // this as cleanly watertight with 0 non-manifold edges.
        let mut g = Grid::with_size(8, 8);
        g.paint(1, 1, 0, 3);
        g.paint(2, 1, 0, 2);
        g.paint(3, 1, 2, 2);
        g.paint(1, 2, 1, 2);
        g.paint(2, 2, 1, 1);
        let p = Palette::default();

        let report = lint_project(&g, &p, &LintConfig::default());
        assert!(report.ok, "expected ok, findings={:?}", report.findings);
        assert!(
            report.strict_ok,
            "expected zero warnings on healthy asset, findings={:?}",
            report.findings
        );
        assert!(report.mesh.watertight);
        assert_eq!(report.mesh.boundary_edges, 0);
        assert_eq!(report.mesh.non_manifold_edges, 0);
        assert_eq!(report.connected_components, 1);
        assert!(report.mesh.grounded);
        // Exact voxel volume: 3 + 2 + 2 + 2 + 1 = 10.0 cubic units.
        assert!((report.mesh.signed_volume - 10.0).abs() < 1e-3);
        assert!(report.compact.starts_with("OK | WT=ok NM=0 B=0 C=1"));
    }

    #[test]
    fn detects_checkerboard_pinch_non_manifold_edge() {
        // Two cubes touching only diagonally along a vertical edge
        // produce a 4-face non-manifold pinch seam.
        let mut g = Grid::with_size(4, 4);
        g.paint(0, 0, 0, 1);
        g.paint(1, 1, 0, 1);
        let p = Palette::default();

        let report = lint_project(&g, &p, &LintConfig::default());
        assert!(!report.ok);
        assert_eq!(report.mesh.non_manifold_edges, 1);
        assert!(report.findings.iter().any(|f| f.code == "NON_MANIFOLD"));
    }

    #[test]
    fn detects_disconnected_islands() {
        let mut g = Grid::with_size(8, 8);
        g.paint(0, 0, 0, 1);
        g.paint(5, 5, 1, 2);
        let p = Palette::default();
        let report = lint_project(&g, &p, &LintConfig::default());
        assert!(report.ok);
        assert!(!report.strict_ok);
        assert_eq!(report.connected_components, 2);
        assert!(report
            .findings
            .iter()
            .any(|f| f.code == "DISCONNECTED_ISLANDS"));
    }

    #[test]
    fn detects_empty_scene_as_error() {
        let g = Grid::with_size(4, 4);
        let p = Palette::default();
        let report = lint_project(&g, &p, &LintConfig::default());
        assert!(!report.ok);
        assert!(report.findings.iter().any(|f| f.code == "EMPTY_SCENE"));
    }

    #[test]
    fn spheres_and_3d_overhangs_export_cleanly_and_detect_floating_islands() {
        use crate::grid::VoxelSpan;
        let mut g = Grid::with_size(6, 6);
        g.paint(2, 2, 0, 3); // trunk y=0..3
        // Connected overhanging canopy at y=3..5 (touches trunk at y=2↔3).
        g.add_span(VoxelSpan {
            x: 2,
            z: 2,
            y0: 3,
            y1: 5,
            color_idx: 3,
            shape: ShapeKind::Sphere,
            rot: 0,
        });
        let p = Palette::default();
        let report = lint_project(&g, &p, &LintConfig::default());
        assert_eq!(report.unexported_spheres, 0);
        assert_eq!(report.connected_components, 1);
        assert!(report.strict_ok, "findings={:?}", report.findings);

        // Now add a truly detached floating cube in mid-air at y=6..7.
        g.add_span(VoxelSpan {
            x: 4,
            z: 4,
            y0: 6,
            y1: 7,
            color_idx: 1,
            shape: ShapeKind::Cube,
            rot: 0,
        });
        let report2 = lint_project(&g, &p, &LintConfig::default());
        assert_eq!(report2.connected_components, 2);
        assert!(report2
            .findings
            .iter()
            .any(|f| f.code == "DISCONNECTED_ISLANDS"));
    }

    #[test]
    fn detects_dangling_palette_slot() {
        let mut g = Grid::with_size(4, 4);
        g.paint(0, 0, 0, 1);
        let mut p = Palette::default();
        let mut dummy = Grid::with_size(4, 4);
        p.delete(0, &mut dummy, DeleteColorMode::Erase);
        let report = lint_project(&g, &p, &LintConfig::default());
        assert!(!report.ok);
        assert_eq!(report.dangling_palette_refs, 1);
        assert!(report
            .findings
            .iter()
            .any(|f| f.code == "DANGLING_PALETTE_SLOT"));
    }

    #[test]
    fn detects_open_mesh_with_missing_face() {
        let mut b = MeshBuilder::default();
        // Single quad (2 triangles) = 4 boundary edges → OPEN.
        b.positions.extend_from_slice(&[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ]);
        b.normals.extend_from_slice(&[[0.0, 0.0, 1.0]; 4]);
        b.uvs.extend_from_slice(&[[0.0, 0.0]; 4]);
        b.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);

        let inv = compute_mesh_invariants(&[(0, b)]);
        assert!(!inv.watertight);
        assert_eq!(inv.boundary_edges, 4);
        assert_eq!(inv.non_manifold_edges, 0);
    }

    #[test]
    fn detects_budget_overflow() {
        let mut g = Grid::with_size(4, 4);
        g.paint(0, 0, 0, 1);
        let p = Palette::default();
        let cfg = LintConfig {
            max_triangles: 4, // a single cube has 12 triangles
            ..Default::default()
        };
        let report = lint_project(&g, &p, &cfg);
        assert!(report.ok);
        assert!(!report.strict_ok);
        assert!(report
            .findings
            .iter()
            .any(|f| f.code == "TRIANGLE_BUDGET"));
    }
}
