//! Universal pure-Rust `.glb` game-asset finishing pipeline (`v0.7.0`).
//!
//! Consumes any external `.glb` (from `wrong-nebula/forma`, Meshy, Blender,
//! Quaternius, or Maquette) and produces a game-engine-ready stylized `.glb`
//! in milliseconds with **zero Blender / Python / GPU dependencies**:
//!
//! 1. Flatten glTF scene-graph transforms (TRS & 4×4 matrices) into world space;
//! 2. Normalize orientation (`--rot-x`), target height (`--height`), XZ pivot
//!    centering, and floor grounding (`min_y = 0`);
//! 3. Bake a **crack-free smooth-normal inverted-hull Toon outline**;
//! 4. Strip PBR clutter (`KHR_materials_unlit`) and optionally downsample
//!    (`--max-tex`) / posterize (`--posterize`) embedded PNG albedo textures;
//! 5. Optionally attach a `UCX_Collision` bounding-box collision mesh;
//! 6. Run Layer A topological `lint` + optional 4-view studio CPU PNG preview.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Write};
use std::path::Path;

use serde::Serialize;

use crate::color::Color;
use crate::grid::Palette;
use crate::lint::{compute_mesh_invariants, MeshInvariants};
use crate::mesher::MeshBuilder;
use crate::render::{self, RenderError, RenderOptions, RenderView};

#[derive(Debug, thiserror::Error)]
pub enum PolishError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("gltf parse error: {0}")]
    Gltf(String),
    #[error("input GLB contains no triangle geometry")]
    Empty,
    #[error("png error: {0}")]
    Png(String),
    #[error("render error: {0}")]
    Render(#[from] RenderError),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Knobs for [`polish_glb`].
#[derive(Debug, Clone)]
pub struct PolishOptions {
    /// Center XZ at origin and ground `min_y = 0`.
    pub ground: bool,
    /// Optional uniform scale so total Y height equals this value (meters).
    pub target_height: Option<f32>,
    /// Optional X-axis rotation in degrees (e.g. `-90` for Z-up imports).
    pub rot_x_deg: f32,
    /// Bake smooth-normal inverted-hull Toon outline mesh.
    pub outline: bool,
    /// Outline extrusion percent of bounding diagonal (`0.0..=10.0`).
    pub outline_width_pct: f32,
    /// Outline color.
    pub outline_color: Color,
    /// Emit `KHR_materials_unlit` matte materials (strip PBR specular/ORM).
    pub strip_pbr: bool,
    /// Optional max texture dimension (e.g. `128` downsamples >128px PNGs).
    pub max_tex: Option<u32>,
    /// Optional cel-shading posterization levels (e.g. `5`, >= 2).
    pub posterize_steps: Option<u8>,
    /// Emit a sibling `UCX_Collision` AABB collision hull node.
    pub collision_box: bool,
}

impl Default for PolishOptions {
    fn default() -> Self {
        Self {
            ground: true,
            target_height: None,
            rot_x_deg: 0.0,
            outline: true,
            outline_width_pct: 2.0,
            outline_color: Color::BLACK,
            strip_pbr: true,
            max_tex: None,
            posterize_steps: None,
            collision_box: false,
        }
    }
}

/// Summary returned by [`polish_glb`].
#[derive(Debug, Clone, Serialize)]
pub struct PolishReport {
    pub primitives: usize,
    pub textures_processed: usize,
    pub outline_baked: bool,
    pub collision_added: bool,
    pub invariants: MeshInvariants,
    pub compact: String,
}

struct PolishedPrim {
    name: String,
    mesh: MeshBuilder,
    base_color: [f32; 4],
    png_bytes: Option<Vec<u8>>,
}

/// Polish an arbitrary `.glb` file into a game-ready stylized `.glb`,
/// optionally rendering a pure-CPU preview PNG in the same pass.
pub fn polish_glb(
    input: &Path,
    output: &Path,
    opts: &PolishOptions,
    render_out: Option<(&Path, RenderView, u32)>,
) -> Result<PolishReport, PolishError> {
    let raw = fs::read(input)?;
    let mut prims = load_glb_primitives(&raw)?;
    if prims.is_empty() {
        return Err(PolishError::Empty);
    }

    // 1. Optional X rotation (e.g. Z-up → Y-up).
    if opts.rot_x_deg.abs() > 1e-4 {
        let rad = opts.rot_x_deg.to_radians();
        let (s, c) = rad.sin_cos();
        for pr in &mut prims {
            for p in &mut pr.mesh.positions {
                let (y, z) = (p[1], p[2]);
                p[1] = c * y - s * z;
                p[2] = s * y + c * z;
            }
            for n in &mut pr.mesh.normals {
                let (y, z) = (n[1], n[2]);
                n[1] = c * y - s * z;
                n[2] = s * y + c * z;
            }
        }
    }

    // 2. Compute bounds, optional uniform height scale, and grounding/pivot.
    let (mut min_p, mut max_p) = compute_bounds(&prims);
    if let Some(target_h) = opts.target_height {
        let cur_h = (max_p[1] - min_p[1]).max(1e-5);
        let scale = target_h / cur_h;
        for pr in &mut prims {
            for p in &mut pr.mesh.positions {
                p[0] *= scale;
                p[1] *= scale;
                p[2] *= scale;
            }
        }
        (min_p, max_p) = compute_bounds(&prims);
    }
    if opts.ground {
        let ox = -0.5 * (min_p[0] + max_p[0]);
        let oy = -min_p[1];
        let oz = -0.5 * (min_p[2] + max_p[2]);
        for pr in &mut prims {
            pr.mesh.translate(ox, oy, oz);
        }
        (min_p, max_p) = compute_bounds(&prims);
    }

    // 3. Process embedded PNG textures (downsample + posterize).
    let mut textures_processed = 0usize;
    for pr in &mut prims {
        if let Some(bytes) = pr.png_bytes.take() {
            let processed = process_png(&bytes, opts.max_tex, opts.posterize_steps)?;
            pr.png_bytes = Some(processed);
            textures_processed += 1;
        } else if let Some(steps) = opts.posterize_steps
            && steps >= 2
        {
            for ch in &mut pr.base_color[..3] {
                *ch = posterize_f32(*ch, steps);
            }
        }
    }

    // 4. Compute invariants & optional smooth-normal inverted-hull outline.
    let buckets: Vec<(u8, MeshBuilder)> = prims
        .iter()
        .enumerate()
        .map(|(i, pr)| ((i % 255) as u8, pr.mesh.clone()))
        .collect();
    let invariants = compute_mesh_invariants(&buckets);

    let diag = ((max_p[0] - min_p[0]).powi(2)
        + (max_p[1] - min_p[1]).powi(2)
        + (max_p[2] - min_p[2]).powi(2))
    .sqrt();
    let outline_mesh = if opts.outline && opts.outline_width_pct > 0.0 && diag > 1e-6 {
        let dist = diag * (opts.outline_width_pct.clamp(0.0, 10.0) * 0.01);
        Some(build_smooth_inverted_hull(&prims, dist))
    } else {
        None
    };

    let collision_mesh = if opts.collision_box {
        Some(build_aabb_box(min_p, max_p))
    } else {
        None
    };

    // 5. Write polished GLB.
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    write_polished_glb(
        output,
        &prims,
        outline_mesh.as_ref(),
        collision_mesh.as_ref(),
        opts,
    )?;

    // 6. Optional pure-CPU studio preview PNG straight from the polished GLB!
    if let Some((png_path, view, size)) = render_out {
        if let Some(parent) = png_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let mut pal_colors = Vec::with_capacity(prims.len());
        for pr in &prims {
            pal_colors.push(Some(Color::srgba(
                pr.base_color[0],
                pr.base_color[1],
                pr.base_color[2],
                pr.base_color[3],
            )));
        }
        let palette = Palette::from_colors(pal_colors, 0);
        let ropts = RenderOptions {
            width: size,
            height: size,
            view,
            outline: opts.outline,
            ..RenderOptions::default()
        };
        let rgba = render::render_buckets_to_rgba(&buckets, &palette, &ropts)?;
        render::write_rgba_png(&rgba, size, size, png_path)?;
    }

    let wt = if invariants.watertight { "ok" } else { "OPEN" };
    let compact = format!(
        "POLISHED | WT={wt} NM={} B={} | V={} T={} M={} | size=({:.2},{:.2},{:.2}) grounded={} | outline={} tex={} col={}",
        invariants.non_manifold_edges,
        invariants.boundary_edges,
        invariants.vertices,
        invariants.triangles,
        invariants.materials,
        invariants.size[0],
        invariants.size[1],
        invariants.size[2],
        invariants.grounded,
        outline_mesh.is_some(),
        textures_processed,
        collision_mesh.is_some(),
    );

    Ok(PolishReport {
        primitives: prims.len(),
        textures_processed,
        outline_baked: outline_mesh.is_some(),
        collision_added: collision_mesh.is_some(),
        invariants,
        compact,
    })
}

// ---------------------------------------------------------------------
// GLB reader (scene-graph transform flattening + buffer extraction)
// ---------------------------------------------------------------------

fn load_glb_primitives(raw: &[u8]) -> Result<Vec<PolishedPrim>, PolishError> {
    let glb = gltf::Glb::from_slice(raw).map_err(|e| PolishError::Gltf(e.to_string()))?;
    let bin = glb.bin.as_deref().unwrap_or(&[]);
    let doc = gltf::Gltf::from_slice(&glb.json)
        .map_err(|e| PolishError::Gltf(e.to_string()))?
        .document;

    let mut out = Vec::new();
    let identity = mat4_identity();

    let mut visited_any = false;
    for scene in doc.scenes() {
        for node in scene.nodes() {
            visited_any = true;
            walk_node(&node, identity, bin, &mut out);
        }
    }
    if !visited_any {
        for node in doc.nodes() {
            walk_node(&node, identity, bin, &mut out);
        }
    }
    Ok(out)
}

fn walk_node(
    node: &gltf::Node<'_>,
    parent_mat: [[f32; 4]; 4],
    bin: &[u8],
    out: &mut Vec<PolishedPrim>,
) {
    // Skip pre-existing outline or collision helper nodes so re-polishing is idempotent.
    if let Some(name) = node.name() {
        let low = name.to_ascii_lowercase();
        if low.contains("outline") || low.starts_with("ucx_") || low == "collision" {
            return;
        }
    }

    let local = node.transform().matrix();
    let world = mat4_mul(parent_mat, local);

    if let Some(mesh) = node.mesh() {
        let mesh_name = mesh.name().unwrap_or("Part").to_string();
        for (pi, prim) in mesh.primitives().enumerate() {
            if prim.mode() != gltf::mesh::Mode::Triangles {
                continue;
            }
            let reader = prim.reader(|_| Some(bin));
            let Some(pos_iter) = reader.read_positions() else {
                continue;
            };
            let raw_pos: Vec<[f32; 3]> = pos_iter.collect();
            if raw_pos.is_empty() {
                continue;
            }

            let raw_nrm: Option<Vec<[f32; 3]>> = reader.read_normals().map(|it| it.collect());
            let raw_uv: Option<Vec<[f32; 2]>> = reader
                .read_tex_coords(0)
                .map(|tc| tc.into_f32().collect());
            let indices: Vec<u32> = match reader.read_indices() {
                Some(idx) => idx.into_u32().collect(),
                None => (0..raw_pos.len() as u32).collect(),
            };
            if indices.len() < 3 {
                continue;
            }

            let positions: Vec<[f32; 3]> = raw_pos
                .iter()
                .map(|&p| mat4_transform_point(world, p))
                .collect();

            let normals: Vec<[f32; 3]> = if let Some(nrms) = raw_nrm
                && nrms.len() == positions.len()
            {
                nrms.iter()
                    .map(|&n| normalize3(mat4_transform_vec(world, n)))
                    .collect()
            } else {
                compute_flat_normals(&positions, &indices)
            };

            let uvs: Vec<[f32; 2]> = if let Some(u) = raw_uv
                && u.len() == positions.len()
            {
                u
            } else {
                positions
                    .iter()
                    .zip(normals.iter())
                    .map(|(&p, &n)| box_uv(p, n))
                    .collect()
            };

            let mat = prim.material();
            let pbr = mat.pbr_metallic_roughness();
            let base_color = pbr.base_color_factor();
            let png_bytes = pbr.base_color_texture().and_then(|info| {
                let img = info.texture().source();
                match img.source() {
                    gltf::image::Source::View {
                        view,
                        mime_type: "image/png",
                    } => {
                        let start = view.offset();
                        let end = start.saturating_add(view.length());
                        bin.get(start..end).map(|s| s.to_vec())
                    }
                    _ => None,
                }
            });

            out.push(PolishedPrim {
                name: mat
                    .name()
                    .map(String::from)
                    .unwrap_or_else(|| format!("{mesh_name}_{pi}")),
                mesh: MeshBuilder {
                    positions,
                    normals,
                    uvs,
                    indices,
                },
                base_color,
                png_bytes,
            });
        }
    }

    for child in node.children() {
        walk_node(&child, world, bin, out);
    }
}

// ---------------------------------------------------------------------
// Smooth-normal inverted-hull outline & AABB collision builder
// ---------------------------------------------------------------------

/// Extrude every vertex along the **averaged normal of all coincident
/// positions** so hard-edged CAD / box corners never crack open, then
/// flip triangle winding for zero-shader backface-culled Toon outlines.
fn build_smooth_inverted_hull(prims: &[PolishedPrim], dist: f32) -> MeshBuilder {
    const QUANT: f64 = 10_000.0;
    let mut smooth: BTreeMap<[i64; 3], [f64; 3]> = BTreeMap::new();

    for pr in prims {
        for (p, n) in pr.mesh.positions.iter().zip(pr.mesh.normals.iter()) {
            let key = [
                (p[0] as f64 * QUANT).round() as i64,
                (p[1] as f64 * QUANT).round() as i64,
                (p[2] as f64 * QUANT).round() as i64,
            ];
            let acc = smooth.entry(key).or_insert([0.0; 3]);
            acc[0] += n[0] as f64;
            acc[1] += n[1] as f64;
            acc[2] += n[2] as f64;
        }
    }

    let mut out = MeshBuilder::default();
    for pr in prims {
        let base = out.positions.len() as u32;
        for (p, n) in pr.mesh.positions.iter().zip(pr.mesh.normals.iter()) {
            let key = [
                (p[0] as f64 * QUANT).round() as i64,
                (p[1] as f64 * QUANT).round() as i64,
                (p[2] as f64 * QUANT).round() as i64,
            ];
            let sn = smooth.get(&key).copied().unwrap_or([n[0] as f64, n[1] as f64, n[2] as f64]);
            let len = (sn[0] * sn[0] + sn[1] * sn[1] + sn[2] * sn[2]).sqrt();
            let dir = if len > 1e-8 {
                [(sn[0] / len) as f32, (sn[1] / len) as f32, (sn[2] / len) as f32]
            } else {
                *n
            };
            out.positions.push([
                p[0] + dir[0] * dist,
                p[1] + dir[1] * dist,
                p[2] + dir[2] * dist,
            ]);
            out.normals.push([-dir[0], -dir[1], -dir[2]]);
            out.uvs.push([0.0, 0.0]);
        }
        for tri in pr.mesh.indices.chunks_exact(3) {
            out.indices
                .extend_from_slice(&[base + tri[0], base + tri[2], base + tri[1]]);
        }
    }
    out
}

fn build_aabb_box(min_p: [f32; 3], max_p: [f32; 3]) -> MeshBuilder {
    let [x0, y0, z0] = min_p;
    let [x1, y1, z1] = max_p;
    let mut b = MeshBuilder::default();
    let faces = [
        ([[x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [x1, y0, z1]], [1.0, 0.0, 0.0]),
        ([[x0, y0, z1], [x0, y1, z1], [x0, y1, z0], [x0, y0, z0]], [-1.0, 0.0, 0.0]),
        ([[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]], [0.0, 1.0, 0.0]),
        ([[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]], [0.0, -1.0, 0.0]),
        ([[x1, y0, z1], [x1, y1, z1], [x0, y1, z1], [x0, y0, z1]], [0.0, 0.0, 1.0]),
        ([[x0, y0, z0], [x0, y1, z0], [x1, y1, z0], [x1, y0, z0]], [0.0, 0.0, -1.0]),
    ];
    for (corners, n) in faces {
        let base = b.positions.len() as u32;
        for c in corners {
            b.positions.push(c);
            b.normals.push(n);
            b.uvs.push([0.0, 0.0]);
        }
        b.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    b
}

// ---------------------------------------------------------------------
// Pure-Rust PNG downsampler & Toon posterizer (replaces Python scripts)
// ---------------------------------------------------------------------

fn process_png(
    bytes: &[u8],
    max_tex: Option<u32>,
    posterize: Option<u8>,
) -> Result<Vec<u8>, PolishError> {
    if max_tex.is_none() && posterize.is_none() {
        return Ok(bytes.to_vec());
    }
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| PolishError::Png(e.to_string()))?;
    let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(0)];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| PolishError::Png(e.to_string()))?;
    let (mut w, mut h) = (info.width as usize, info.height as usize);
    let mut rgba = to_rgba8(&buf[..info.buffer_size()], info.color_type)?;

    if let Some(max_dim) = max_tex
        && max_dim > 0
        && (w > max_dim as usize || h > max_dim as usize)
    {
        let scale = (max_dim as f32 / w.max(h) as f32).min(1.0);
        let nw = ((w as f32 * scale).round() as usize).max(1);
        let nh = ((h as f32 * scale).round() as usize).max(1);
        rgba = resize_box(&rgba, w, h, nw, nh);
        w = nw;
        h = nh;
    }

    if let Some(steps) = posterize
        && steps >= 2
    {
        let s = (steps - 1) as f32;
        for px in rgba.chunks_exact_mut(4) {
            for ch in &mut px[..3] {
                let q = ((*ch as f32 / 255.0) * s).round() / s;
                *ch = (q.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        }
    }

    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc
            .write_header()
            .map_err(|e| PolishError::Png(e.to_string()))?;
        writer
            .write_image_data(&rgba)
            .map_err(|e| PolishError::Png(e.to_string()))?;
    }
    Ok(out)
}

fn to_rgba8(src: &[u8], ct: png::ColorType) -> Result<Vec<u8>, PolishError> {
    match ct {
        png::ColorType::Rgba => Ok(src.to_vec()),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((src.len() / 3) * 4);
            for c in src.chunks_exact(3) {
                out.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
            Ok(out)
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(src.len() * 4);
            for &g in src {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            Ok(out)
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((src.len() / 2) * 4);
            for c in src.chunks_exact(2) {
                out.extend_from_slice(&[c[0], c[0], c[0], c[1]]);
            }
            Ok(out)
        }
        other => Err(PolishError::Png(format!("unsupported png color type {other:?}"))),
    }
}

fn resize_box(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
    let mut dst = vec![0u8; dw * dh * 4];
    for dy in 0..dh {
        let sy0 = (dy * sh) / dh;
        let sy1 = (((dy + 1) * sh) / dh).max(sy0 + 1).min(sh);
        for dx in 0..dw {
            let sx0 = (dx * sw) / dw;
            let sx1 = (((dx + 1) * sw) / dw).max(sx0 + 1).min(sw);
            let mut acc = [0u32; 4];
            let mut cnt = 0u32;
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let i = (sy * sw + sx) * 4;
                    acc[0] += src[i] as u32;
                    acc[1] += src[i + 1] as u32;
                    acc[2] += src[i + 2] as u32;
                    acc[3] += src[i + 3] as u32;
                    cnt += 1;
                }
            }
            let di = (dy * dw + dx) * 4;
            let c = cnt.max(1);
            dst[di] = (acc[0] / c) as u8;
            dst[di + 1] = (acc[1] / c) as u8;
            dst[di + 2] = (acc[2] / c) as u8;
            dst[di + 3] = (acc[3] / c) as u8;
        }
    }
    dst
}

#[inline]
fn posterize_f32(v: f32, steps: u8) -> f32 {
    let s = (steps - 1) as f32;
    ((v.clamp(0.0, 1.0) * s).round() / s).clamp(0.0, 1.0)
}

// ---------------------------------------------------------------------
// Compact GLB writer for polished assets
// ---------------------------------------------------------------------

fn write_polished_glb(
    out_path: &Path,
    prims: &[PolishedPrim],
    outline: Option<&MeshBuilder>,
    collision: Option<&MeshBuilder>,
    opts: &PolishOptions,
) -> Result<(), PolishError> {
    let mut blob = Vec::<u8>::new();
    let mut accessors = Vec::<serde_json::Value>::new();
    let mut buffer_views = Vec::<serde_json::Value>::new();
    let mut materials = Vec::<serde_json::Value>::new();
    let mut images = Vec::<serde_json::Value>::new();
    let mut textures = Vec::<serde_json::Value>::new();
    let mut samplers = Vec::<serde_json::Value>::new();
    let mut body_prims = Vec::<serde_json::Value>::new();

    for pr in prims {
        let pos_a = push_vec3(&mut blob, &mut accessors, &mut buffer_views, &pr.mesh.positions, true);
        let nrm_a = push_vec3(&mut blob, &mut accessors, &mut buffer_views, &pr.mesh.normals, false);
        let uv_a = push_vec2(&mut blob, &mut accessors, &mut buffer_views, &pr.mesh.uvs);
        let idx_a = push_u32(&mut blob, &mut accessors, &mut buffer_views, &pr.mesh.indices);

        let mut pbr = serde_json::json!({
            "baseColorFactor": pr.base_color,
            "metallicFactor": 0.0,
            "roughnessFactor": 1.0
        });
        if let Some(png_bytes) = &pr.png_bytes {
            if samplers.is_empty() {
                samplers.push(serde_json::json!({
                    "magFilter": 9728,
                    "minFilter": 9728,
                    "wrapS": 10497,
                    "wrapT": 10497
                }));
            }
            let bv = push_raw(&mut blob, &mut buffer_views, png_bytes);
            let img_i = images.len();
            images.push(serde_json::json!({ "bufferView": bv, "mimeType": "image/png" }));
            let tex_i = textures.len();
            textures.push(serde_json::json!({ "sampler": 0, "source": img_i }));
            pbr["baseColorTexture"] = serde_json::json!({ "index": tex_i });
        }

        let mut mat = serde_json::json!({
            "name": pr.name,
            "pbrMetallicRoughness": pbr,
            "doubleSided": false
        });
        if opts.strip_pbr {
            mat["extensions"] = serde_json::json!({ "KHR_materials_unlit": {} });
        }
        let mat_i = materials.len();
        materials.push(mat);

        body_prims.push(serde_json::json!({
            "attributes": { "POSITION": pos_a, "NORMAL": nrm_a, "TEXCOORD_0": uv_a },
            "indices": idx_a,
            "material": mat_i
        }));
    }

    let mut meshes = vec![serde_json::json!({ "name": "Body", "primitives": body_prims })];
    let mut children = vec![1u32];
    let mut nodes = vec![
        serde_json::json!({ "name": "PolishedAsset", "children": [] }),
        serde_json::json!({ "name": "Body", "mesh": 0 }),
    ];

    if let Some(o) = outline {
        let pos_a = push_vec3(&mut blob, &mut accessors, &mut buffer_views, &o.positions, true);
        let nrm_a = push_vec3(&mut blob, &mut accessors, &mut buffer_views, &o.normals, false);
        let idx_a = push_u32(&mut blob, &mut accessors, &mut buffer_views, &o.indices);
        let c = opts.outline_color.to_srgba();
        let mat_i = materials.len();
        materials.push(serde_json::json!({
            "name": "Outline",
            "pbrMetallicRoughness": {
                "baseColorFactor": [c.red, c.green, c.blue, c.alpha],
                "metallicFactor": 0.0,
                "roughnessFactor": 1.0
            },
            "doubleSided": false,
            "extensions": { "KHR_materials_unlit": {} }
        }));
        let mesh_i = meshes.len();
        meshes.push(serde_json::json!({
            "name": "Body_outline",
            "primitives": [{
                "attributes": { "POSITION": pos_a, "NORMAL": nrm_a },
                "indices": idx_a,
                "material": mat_i
            }]
        }));
        let node_i = nodes.len() as u32;
        children.push(node_i);
        nodes.push(serde_json::json!({ "name": "Body_outline", "mesh": mesh_i }));
    }

    if let Some(col) = collision {
        let pos_a = push_vec3(&mut blob, &mut accessors, &mut buffer_views, &col.positions, true);
        let nrm_a = push_vec3(&mut blob, &mut accessors, &mut buffer_views, &col.normals, false);
        let idx_a = push_u32(&mut blob, &mut accessors, &mut buffer_views, &col.indices);
        let mesh_i = meshes.len();
        meshes.push(serde_json::json!({
            "name": "UCX_Collision",
            "primitives": [{
                "attributes": { "POSITION": pos_a, "NORMAL": nrm_a },
                "indices": idx_a
            }]
        }));
        let node_i = nodes.len() as u32;
        children.push(node_i);
        nodes.push(serde_json::json!({ "name": "UCX_Collision", "mesh": mesh_i }));
    }
    nodes[0]["children"] = serde_json::json!(children);

    let mut doc = serde_json::json!({
        "asset": { "version": "2.0", "generator": format!("Maquette {} (polish)", env!("CARGO_PKG_VERSION")) },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": nodes,
        "meshes": meshes,
        "materials": materials,
        "accessors": accessors,
        "bufferViews": buffer_views,
        "buffers": [{ "byteLength": blob.len() }]
    });
    if !images.is_empty() {
        doc["images"] = serde_json::json!(images);
        doc["textures"] = serde_json::json!(textures);
        doc["samplers"] = serde_json::json!(samplers);
    }
    if opts.strip_pbr || outline.is_some() {
        doc["extensionsUsed"] = serde_json::json!(["KHR_materials_unlit"]);
    }

    let mut json_bytes = serde_json::to_vec(&doc)?;
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(0x20);
    }
    while !blob.len().is_multiple_of(4) {
        blob.push(0x00);
    }
    let total_len = (12 + 8 + json_bytes.len() + 8 + blob.len()) as u32;

    let mut f = fs::File::create(out_path)?;
    f.write_all(&0x46546C67u32.to_le_bytes())?; // "glTF"
    f.write_all(&2u32.to_le_bytes())?;
    f.write_all(&total_len.to_le_bytes())?;
    f.write_all(&(json_bytes.len() as u32).to_le_bytes())?;
    f.write_all(&0x4E4F534Au32.to_le_bytes())?; // "JSON"
    f.write_all(&json_bytes)?;
    f.write_all(&(blob.len() as u32).to_le_bytes())?;
    f.write_all(&0x004E4942u32.to_le_bytes())?; // "BIN\0"
    f.write_all(&blob)?;
    Ok(())
}

fn align4(blob: &mut Vec<u8>) {
    while !blob.len().is_multiple_of(4) {
        blob.push(0);
    }
}

fn push_vec3(
    blob: &mut Vec<u8>,
    accessors: &mut Vec<serde_json::Value>,
    views: &mut Vec<serde_json::Value>,
    data: &[[f32; 3]],
    with_bounds: bool,
) -> usize {
    align4(blob);
    let off = blob.len();
    let mut mn = [f32::INFINITY; 3];
    let mut mx = [f32::NEG_INFINITY; 3];
    for p in data {
        for i in 0..3 {
            mn[i] = mn[i].min(p[i]);
            mx[i] = mx[i].max(p[i]);
            blob.extend_from_slice(&p[i].to_le_bytes());
        }
    }
    let len = blob.len() - off;
    let bv = views.len();
    views.push(serde_json::json!({ "buffer": 0, "byteOffset": off, "byteLength": len, "target": 34962 }));
    let mut acc = serde_json::json!({ "bufferView": bv, "componentType": 5126, "count": data.len(), "type": "VEC3" });
    if with_bounds && !data.is_empty() {
        acc["min"] = serde_json::json!(mn);
        acc["max"] = serde_json::json!(mx);
    }
    let idx = accessors.len();
    accessors.push(acc);
    idx
}

fn push_vec2(
    blob: &mut Vec<u8>,
    accessors: &mut Vec<serde_json::Value>,
    views: &mut Vec<serde_json::Value>,
    data: &[[f32; 2]],
) -> usize {
    align4(blob);
    let off = blob.len();
    for p in data {
        blob.extend_from_slice(&p[0].to_le_bytes());
        blob.extend_from_slice(&p[1].to_le_bytes());
    }
    let len = blob.len() - off;
    let bv = views.len();
    views.push(serde_json::json!({ "buffer": 0, "byteOffset": off, "byteLength": len, "target": 34962 }));
    let idx = accessors.len();
    accessors.push(serde_json::json!({ "bufferView": bv, "componentType": 5126, "count": data.len(), "type": "VEC2" }));
    idx
}

fn push_u32(
    blob: &mut Vec<u8>,
    accessors: &mut Vec<serde_json::Value>,
    views: &mut Vec<serde_json::Value>,
    data: &[u32],
) -> usize {
    align4(blob);
    let off = blob.len();
    for i in data {
        blob.extend_from_slice(&i.to_le_bytes());
    }
    let len = blob.len() - off;
    let bv = views.len();
    views.push(serde_json::json!({ "buffer": 0, "byteOffset": off, "byteLength": len, "target": 34963 }));
    let idx = accessors.len();
    accessors.push(serde_json::json!({ "bufferView": bv, "componentType": 5125, "count": data.len(), "type": "SCALAR" }));
    idx
}

fn push_raw(blob: &mut Vec<u8>, views: &mut Vec<serde_json::Value>, data: &[u8]) -> usize {
    align4(blob);
    let off = blob.len();
    blob.extend_from_slice(data);
    let bv = views.len();
    views.push(serde_json::json!({ "buffer": 0, "byteOffset": off, "byteLength": data.len() }));
    bv
}

// ---------------------------------------------------------------------
// Small 3D math helpers
// ---------------------------------------------------------------------

fn compute_bounds(prims: &[PolishedPrim]) -> ([f32; 3], [f32; 3]) {
    let mut mn = [f32::INFINITY; 3];
    let mut mx = [f32::NEG_INFINITY; 3];
    for pr in prims {
        for p in &pr.mesh.positions {
            for i in 0..3 {
                mn[i] = mn[i].min(p[i]);
                mx[i] = mx[i].max(p[i]);
            }
        }
    }
    (mn, mx)
}

fn compute_flat_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut acc = vec![[0.0f32; 3]; positions.len()];
    for tri in indices.chunks_exact(3) {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if a >= positions.len() || b >= positions.len() || c >= positions.len() {
            continue;
        }
        let e1 = [
            positions[b][0] - positions[a][0],
            positions[b][1] - positions[a][1],
            positions[b][2] - positions[a][2],
        ];
        let e2 = [
            positions[c][0] - positions[a][0],
            positions[c][1] - positions[a][1],
            positions[c][2] - positions[a][2],
        ];
        let n = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        for idx in [a, b, c] {
            acc[idx][0] += n[0];
            acc[idx][1] += n[1];
            acc[idx][2] += n[2];
        }
    }
    acc.into_iter().map(normalize3).collect()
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

#[inline]
fn box_uv(p: [f32; 3], n: [f32; 3]) -> [f32; 2] {
    let (ax, ay, az) = (n[0].abs(), n[1].abs(), n[2].abs());
    if ay >= ax && ay >= az {
        [p[0], p[2]]
    } else if ax >= az {
        [p[2], p[1]]
    } else {
        [p[0], p[1]]
    }
}

// Column-major 4×4 matrix helpers matching glTF's `[[f32; 4]; 4]` layout.
fn mat4_identity() -> [[f32; 4]; 4] {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn mat4_mul(a: [[f32; 4]; 4], b: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let mut out = [[0.0f32; 4]; 4];
    for c in 0..4 {
        for r in 0..4 {
            out[c][r] = a[0][r] * b[c][0]
                + a[1][r] * b[c][1]
                + a[2][r] * b[c][2]
                + a[3][r] * b[c][3];
        }
    }
    out
}

fn mat4_transform_point(m: [[f32; 4]; 4], p: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * p[0] + m[1][0] * p[1] + m[2][0] * p[2] + m[3][0],
        m[0][1] * p[0] + m[1][1] * p[1] + m[2][1] * p[2] + m[3][1],
        m[0][2] * p[0] + m[1][2] * p[1] + m[2][2] * p[2] + m[3][2],
    ]
}

fn mat4_transform_vec(m: [[f32; 4]; 4], v: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * v[0] + m[1][0] * v[1] + m[2][0] * v[2],
        m[0][1] * v[0] + m[1][1] * v[1] + m[2][1] * v[2],
        m[0][2] * v[0] + m[1][2] * v[1] + m[2][2] * v[2],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::{self, ExportFormat, ExportOptions, OutlineConfig};
    use crate::grid::Grid;

    #[test]
    fn polish_normalizes_grounds_scales_bakes_smooth_outline_collision_and_renders_quad() {
        let tmp = tempfile::tempdir().unwrap();
        let raw_glb = tmp.path().join("raw.glb");
        let polished_glb = tmp.path().join("polished.glb");
        let quad_png = tmp.path().join("quad.png");

        let mut g = Grid::with_size(6, 6);
        g.paint(1, 1, 0, 4);
        g.paint(2, 1, 2, 2);
        export::write(
            &g,
            &Palette::default(),
            &ExportOptions {
                path: raw_glb.clone(),
                format: ExportFormat::Glb,
                outline: OutlineConfig {
                    enabled: false,
                    ..Default::default()
                },
            },
        )
        .unwrap();

        let report = polish_glb(
            &raw_glb,
            &polished_glb,
            &PolishOptions {
                ground: true,
                target_height: Some(2.0),
                outline: true,
                outline_width_pct: 2.0,
                collision_box: true,
                posterize_steps: Some(4),
                ..Default::default()
            },
            Some((&quad_png, RenderView::Quad, 256)),
        )
        .unwrap();

        assert!(report.outline_baked);
        assert!(report.collision_added);
        assert!(report.invariants.watertight);
        assert!(report.invariants.grounded);
        assert!((report.invariants.size[1] - 2.0).abs() < 1e-3);
        assert!(quad_png.exists());

        // Real gltf import verification (Body + Body_outline + UCX_Collision).
        let (doc, _, _) = gltf::import(&polished_glb).unwrap();
        let names: Vec<String> = doc
            .nodes()
            .filter_map(|n| n.name().map(String::from))
            .collect();
        assert!(names.contains(&"Body".to_string()));
        assert!(names.contains(&"Body_outline".to_string()));
        assert!(names.contains(&"UCX_Collision".to_string()));
    }
}
