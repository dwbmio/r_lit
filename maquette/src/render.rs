//! Pure-CPU triangle rasterizer for headless preview PNGs.
//!
//! Used by `maquette-cli render` and available as a library function
//! for anyone (CI, AI agents, docs generators, thumbnail pipelines) who
//! needs single-view or 4-view studio pictures of a `.maq` project
//! without booting Bevy or a GPU.
//!
//! Design constraints:
//!
//! * **No GPU**. Software scanline rasterization so the CLI runs on any
//!   headless CI node or agent sandbox.
//! * **Deterministic**. Same input → byte-identical PNG output.
//! * **Multi-view studio ready (`v0.3.0`)**. Supports `iso` (default),
//!   `quad` (2×2 `ISO / FRONT / RIGHT / TOP` contact sheet with crisp
//!   pixel labels), and orthographic `front`, `back`, `left`, `right`,
//!   `top` views, plus an optional depth-silhouette `--outline` pass.

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use crate::color::Color;
use crate::grid::{Grid, Palette};
use crate::mesher::{build_color_buckets, MeshBuilder};

/// Default output dimensions.
pub const DEFAULT_SIZE: u32 = 512;

/// Camera preset for [`RenderOptions`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RenderView {
    /// Canonical 3/4 isometric view (yaw = -45°, pitch ≈ 35.264°).
    #[default]
    Iso,
    /// 2×2 studio contact sheet: ISO (top-left), FRONT (top-right),
    /// RIGHT (bottom-left), TOP (bottom-right).
    Quad,
    /// Looking from +Z toward origin (+X right, +Y up).
    Front,
    /// Looking from -Z toward origin (-X right, +Y up).
    Back,
    /// Looking from +X toward origin (-Z right, +Y up).
    Right,
    /// Looking from -X toward origin (+Z right, +Y up).
    Left,
    /// Looking from +Y downward (+X right, -Z up).
    Top,
}

impl RenderView {
    pub fn label(self) -> &'static str {
        match self {
            Self::Iso => "ISO",
            Self::Quad => "QUAD",
            Self::Front => "FRONT",
            Self::Back => "BACK",
            Self::Right => "RIGHT",
            Self::Left => "LEFT",
            Self::Top => "TOP",
        }
    }
}

/// Knobs for [`render_to_rgba`] / [`write_png`]. Defaults reproduce
/// the shipping single-view `maquette-cli render` look.
#[derive(Debug, Clone)]
pub struct RenderOptions {
    pub width: u32,
    pub height: u32,
    /// sRGB background color. Applied wherever no triangle wins the
    /// depth test.
    pub background: [u8; 3],
    /// Fraction of the shorter tile axis left empty around the model.
    pub margin: f32,
    /// Base luminance applied even when the surface faces away from
    /// the light.
    pub ambient: f32,
    /// Light direction **in camera space**, un-normalised.
    pub light_dir: [f32; 3],
    /// Camera preset (`Iso`, `Quad`, or any orthographic cardinal view).
    pub view: RenderView,
    /// Optional 1-pixel silhouette & depth-discontinuity dark outline pass.
    pub outline: bool,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            width: DEFAULT_SIZE,
            height: DEFAULT_SIZE,
            background: [24, 26, 30],
            margin: 0.08,
            ambient: 0.35,
            light_dir: [0.3, 0.55, 0.78],
            view: RenderView::Iso,
            outline: false,
        }
    }
}

#[derive(thiserror::Error, Debug)]
pub enum RenderError {
    #[error("invalid render size: {w}×{h} (both dimensions must be > 0)")]
    InvalidSize { w: u32, h: u32 },
    #[error("png encode failed: {0}")]
    Png(#[from] png::EncodingError),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

/// Rasterize `grid` / `palette` into an RGBA8 byte buffer of length
/// `opts.width * opts.height * 4`.
pub fn render_to_rgba(
    grid: &Grid,
    palette: &Palette,
    opts: &RenderOptions,
) -> Result<Vec<u8>, RenderError> {
    let buckets = build_color_buckets(grid);
    render_buckets_to_rgba(&buckets, palette, opts)
}

/// Rasterize pre-built `(color_idx, MeshBuilder)` buckets into an RGBA8
/// buffer. Reusable by both `.maq` rendering and future `.glb` pipelines.
pub fn render_buckets_to_rgba(
    buckets: &[(u8, MeshBuilder)],
    palette: &Palette,
    opts: &RenderOptions,
) -> Result<Vec<u8>, RenderError> {
    if opts.width == 0 || opts.height == 0 {
        return Err(RenderError::InvalidSize {
            w: opts.width,
            h: opts.height,
        });
    }
    let w = opts.width as usize;
    let h = opts.height as usize;

    let bg = [
        opts.background[0],
        opts.background[1],
        opts.background[2],
        255u8,
    ];
    let mut fb = vec![bg; w * h];

    if opts.view == RenderView::Quad {
        if w < 2 || h < 2 {
            return Err(RenderError::InvalidSize {
                w: opts.width,
                h: opts.height,
            });
        }
        let hw = w / 2;
        let hh = h / 2;
        let tiles = [
            (RenderView::Iso, 0, 0, hw, hh),
            (RenderView::Front, hw, 0, w - hw, hh),
            (RenderView::Right, 0, hh, hw, h - hh),
            (RenderView::Top, hw, hh, w - hw, h - hh),
        ];

        for (view, ox, oy, tw, th) in tiles {
            if !buckets.is_empty() {
                render_tile(buckets, palette, opts, view, ox, oy, tw, th, w, &mut fb);
            }
            draw_label(
                view.label(),
                ox + 6,
                oy + 6,
                [185, 192, 204, 255],
                w,
                h,
                &mut fb,
            );
        }

        // Subtle 1-pixel cross divider between quadrants.
        let divider = [48, 52, 60, 255];
        for y in 0..h {
            fb[y * w + hw] = divider;
        }
        for x in 0..w {
            fb[hh * w + x] = divider;
        }
        return Ok(flatten(fb));
    }

    if !buckets.is_empty() {
        render_tile(buckets, palette, opts, opts.view, 0, 0, w, h, w, &mut fb);
    }
    Ok(flatten(fb))
}

/// Convenience wrapper around [`render_to_rgba`] that writes the
/// image as sRGB PNG at `out`.
pub fn write_png(
    grid: &Grid,
    palette: &Palette,
    opts: &RenderOptions,
    out: &Path,
) -> Result<(), RenderError> {
    let rgba = render_to_rgba(grid, palette, opts)?;
    write_rgba_png(&rgba, opts.width, opts.height, out)
}

/// Encode an RGBA8 buffer to an sRGB PNG byte vector in memory (zero FS I/O).
pub fn encode_png_bytes(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, RenderError> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(rgba)?;
    }
    Ok(out)
}

/// Encode an RGBA8 buffer to an sRGB PNG file on disk.
pub fn write_rgba_png(
    rgba: &[u8],
    width: u32,
    height: u32,
    out: &Path,
) -> Result<(), RenderError> {
    let file = File::create(out)?;
    let buf = BufWriter::new(file);
    let mut encoder = png::Encoder::new(buf, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    Ok(())
}

// --------------------------------------------------------------------
// Tile rasterization & camera projection
// --------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn render_tile(
    buckets: &[(u8, MeshBuilder)],
    palette: &Palette,
    opts: &RenderOptions,
    view: RenderView,
    ox: usize,
    oy: usize,
    tw: usize,
    th: usize,
    stride: usize,
    fb: &mut [[u8; 4]],
) {
    let basis = view_basis(view);
    let mut tris: Vec<Tri> = Vec::new();
    let mut bounds = Bounds2::empty();

    for (ci, builder) in buckets {
        let color = palette.get(*ci).unwrap_or(Color::WHITE);
        let lin = color.to_linear();
        let rgb = [lin.red, lin.green, lin.blue];

        let rotated_pos: Vec<[f32; 3]> = builder
            .positions
            .iter()
            .map(|p| apply_basis(&basis, *p))
            .collect();
        let rotated_nrm: Vec<[f32; 3]> = builder
            .normals
            .iter()
            .map(|n| apply_basis(&basis, *n))
            .collect();

        for p in &rotated_pos {
            bounds.include(p[0], p[1]);
        }

        for chunk in builder.indices.chunks_exact(3) {
            let i0 = chunk[0] as usize;
            let i1 = chunk[1] as usize;
            let i2 = chunk[2] as usize;
            tris.push(Tri {
                v: [rotated_pos[i0], rotated_pos[i1], rotated_pos[i2]],
                n: rotated_nrm[i0],
                color: rgb,
            });
        }
    }

    if tris.is_empty() {
        return;
    }

    let model_w = (bounds.max_x - bounds.min_x).max(1e-3);
    let model_h = (bounds.max_y - bounds.min_y).max(1e-3);
    let margin_x = tw as f32 * opts.margin;
    let margin_y = th as f32 * opts.margin;
    let avail_w = (tw as f32 - 2.0 * margin_x).max(1.0);
    let avail_h = (th as f32 - 2.0 * margin_y).max(1.0);
    let scale = (avail_w / model_w).min(avail_h / model_h);
    let cx_model = (bounds.min_x + bounds.max_x) * 0.5;
    let cy_model = (bounds.min_y + bounds.max_y) * 0.5;
    let cx_screen = tw as f32 * 0.5;
    let cy_screen = th as f32 * 0.5;

    let mut depth = vec![f32::NEG_INFINITY; tw * th];
    let mut tile_fb = vec![
        [opts.background[0], opts.background[1], opts.background[2], 255u8];
        tw * th
    ];
    let light = normalize3(opts.light_dir);
    let mut z_min = f32::INFINITY;
    let mut z_max = f32::NEG_INFINITY;

    for t in &tris {
        // Backface cull in camera space (normal pointing away from +Z viewer).
        let n = normalize3(t.n);
        if n[2] < -1e-4 {
            continue;
        }
        let p0 = project(&t.v[0], cx_model, cy_model, scale, cx_screen, cy_screen);
        let p1 = project(&t.v[1], cx_model, cy_model, scale, cx_screen, cy_screen);
        let p2 = project(&t.v[2], cx_model, cy_model, scale, cx_screen, cy_screen);

        z_min = z_min.min(p0[2]).min(p1[2]).min(p2[2]);
        z_max = z_max.max(p0[2]).max(p1[2]).max(p2[2]);

        let nl = (n[0] * light[0] + n[1] * light[1] + n[2] * light[2]).max(0.0);
        let shade = opts.ambient + (1.0 - opts.ambient) * nl;

        let lin = [
            (t.color[0] * shade).clamp(0.0, 1.0),
            (t.color[1] * shade).clamp(0.0, 1.0),
            (t.color[2] * shade).clamp(0.0, 1.0),
        ];
        let pixel = [
            f_to_u8(linear_to_srgb(lin[0])),
            f_to_u8(linear_to_srgb(lin[1])),
            f_to_u8(linear_to_srgb(lin[2])),
            255u8,
        ];

        rasterize(&p0, &p1, &p2, pixel, tw, th, &mut tile_fb, &mut depth);
    }

    if opts.outline && z_max > z_min {
        apply_silhouette_outline(tw, th, (z_max - z_min) * 0.08, &depth, &mut tile_fb);
    }

    for y in 0..th {
        let dst_row = (oy + y) * stride + ox;
        let src_row = y * tw;
        fb[dst_row..dst_row + tw].copy_from_slice(&tile_fb[src_row..src_row + tw]);
    }
}

/// 1-pixel silhouette & depth-jump darkening pass (zero extra geometry).
fn apply_silhouette_outline(
    tw: usize,
    th: usize,
    depth_thresh: f32,
    depth: &[f32],
    tile_fb: &mut [[u8; 4]],
) {
    let outline_px = [14u8, 15, 18, 255];
    let mut mask = vec![false; tw * th];
    for y in 0..th {
        for x in 0..tw {
            let idx = y * tw + x;
            let z = depth[idx];
            if !z.is_finite() {
                continue;
            }
            let mut is_edge = false;
            for (dx, dy) in [(-1isize, 0isize), (1, 0), (0, -1), (0, 1)] {
                let nx = x as isize + dx;
                let ny = y as isize + dy;
                if nx < 0 || ny < 0 || nx >= tw as isize || ny >= th as isize {
                    is_edge = true;
                    break;
                }
                let nz = depth[ny as usize * tw + nx as usize];
                if !nz.is_finite() || (z - nz) > depth_thresh {
                    is_edge = true;
                    break;
                }
            }
            mask[idx] = is_edge;
        }
    }
    for (idx, &edge) in mask.iter().enumerate() {
        if edge {
            tile_fb[idx] = outline_px;
        }
    }
}

/// 3×3 orthonormal camera basis rows `[right, up, forward]` so
/// `apply_basis(p) = [dot(right,p), dot(up,p), dot(forward,p)]`.
fn view_basis(view: RenderView) -> [[f32; 3]; 3] {
    match view {
        RenderView::Iso | RenderView::Quad => {
            const YAW: f32 = -std::f32::consts::FRAC_PI_4; // -45°
            const PITCH: f32 = 0.615_479_7; // asin(1/sqrt(3))
            let ycos = YAW.cos();
            let ysin = YAW.sin();
            let pcos = PITCH.cos();
            let psin = PITCH.sin();
            [
                [ycos, 0.0, ysin],
                [psin * ysin, pcos, -psin * ycos],
                [-pcos * ysin, psin, pcos * ycos],
            ]
        }
        // Looking from +Z toward origin: screen +X = +X, +Y = +Y, depth = +Z.
        RenderView::Front => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        // Looking from -Z toward origin: screen +X = -X, +Y = +Y, depth = -Z.
        RenderView::Back => [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
        // Looking from +X toward origin: screen +X = -Z, +Y = +Y, depth = +X.
        RenderView::Right => [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
        // Looking from -X toward origin: screen +X = +Z, +Y = +Y, depth = -X.
        RenderView::Left => [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]],
        // Looking from +Y downward: screen +X = +X, +Y = -Z, depth = +Y.
        RenderView::Top => [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]],
    }
}

#[inline]
fn apply_basis(b: &[[f32; 3]; 3], p: [f32; 3]) -> [f32; 3] {
    [
        b[0][0] * p[0] + b[0][1] * p[1] + b[0][2] * p[2],
        b[1][0] * p[0] + b[1][1] * p[1] + b[1][2] * p[2],
        b[2][0] * p[0] + b[2][1] * p[1] + b[2][2] * p[2],
    ]
}

struct Tri {
    v: [[f32; 3]; 3],
    n: [f32; 3],
    color: [f32; 3],
}

struct Bounds2 {
    min_x: f32,
    max_x: f32,
    min_y: f32,
    max_y: f32,
}

impl Bounds2 {
    fn empty() -> Self {
        Self {
            min_x: f32::INFINITY,
            max_x: f32::NEG_INFINITY,
            min_y: f32::INFINITY,
            max_y: f32::NEG_INFINITY,
        }
    }
    fn include(&mut self, x: f32, y: f32) {
        if x < self.min_x {
            self.min_x = x;
        }
        if x > self.max_x {
            self.max_x = x;
        }
        if y < self.min_y {
            self.min_y = y;
        }
        if y > self.max_y {
            self.max_y = y;
        }
    }
}

#[inline]
fn project(
    p: &[f32; 3],
    cx_model: f32,
    cy_model: f32,
    scale: f32,
    cx_screen: f32,
    cy_screen: f32,
) -> [f32; 3] {
    let sx = (p[0] - cx_model) * scale + cx_screen;
    let sy = cy_screen - (p[1] - cy_model) * scale;
    [sx, sy, p[2]]
}

#[allow(clippy::too_many_arguments)]
fn rasterize(
    p0: &[f32; 3],
    p1: &[f32; 3],
    p2: &[f32; 3],
    color: [u8; 4],
    w: usize,
    h: usize,
    fb: &mut [[u8; 4]],
    zbuf: &mut [f32],
) {
    let min_x = p0[0].min(p1[0]).min(p2[0]).floor().max(0.0) as i32;
    let max_x = p0[0]
        .max(p1[0])
        .max(p2[0])
        .ceil()
        .min((w as i32 - 1) as f32) as i32;
    let min_y = p0[1].min(p1[1]).min(p2[1]).floor().max(0.0) as i32;
    let max_y = p0[1]
        .max(p1[1])
        .max(p2[1])
        .ceil()
        .min((h as i32 - 1) as f32) as i32;
    if max_x < min_x || max_y < min_y {
        return;
    }

    let area = edge(p0[0], p0[1], p1[0], p1[1], p2[0], p2[1]);
    if area.abs() < 1e-7 {
        return;
    }
    let inv_area = 1.0 / area;
    let ccw = area > 0.0;

    for y in min_y..=max_y {
        let py = y as f32 + 0.5;
        let row = y as usize * w;
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let w0 = edge(p1[0], p1[1], p2[0], p2[1], px, py);
            let w1 = edge(p2[0], p2[1], p0[0], p0[1], px, py);
            let w2 = edge(p0[0], p0[1], p1[0], p1[1], px, py);
            let inside = if ccw {
                w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0
            } else {
                w0 <= 0.0 && w1 <= 0.0 && w2 <= 0.0
            };
            if !inside {
                continue;
            }
            let z = (w0 * p0[2] + w1 * p1[2] + w2 * p2[2]) * inv_area;
            let idx = row + x as usize;
            if z > zbuf[idx] {
                zbuf[idx] = z;
                fb[idx] = color;
            }
        }
    }
}

#[inline]
fn edge(ax: f32, ay: f32, bx: f32, by: f32, cx: f32, cy: f32) -> f32 {
    (bx - ax) * (cy - ay) - (by - ay) * (cx - ax)
}

#[inline]
fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let len2 = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if len2 < 1e-12 {
        return [0.0, 1.0, 0.0];
    }
    let inv = 1.0 / len2.sqrt();
    [v[0] * inv, v[1] * inv, v[2] * inv]
}

#[inline]
fn linear_to_srgb(x: f32) -> f32 {
    if x <= 0.003_130_8 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

#[inline]
fn f_to_u8(x: f32) -> u8 {
    (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn flatten(fb: Vec<[u8; 4]>) -> Vec<u8> {
    let mut out = Vec::with_capacity(fb.len() * 4);
    for px in fb {
        out.extend_from_slice(&px);
    }
    out
}

// Minimal 3×5 uppercase bitmap font for quad-view corner labels (zero deps).
fn glyph_3x5(ch: char) -> [u8; 5] {
    match ch {
        'I' => [0b111, 0b010, 0b010, 0b010, 0b111],
        'S' => [0b111, 0b100, 0b111, 0b001, 0b111],
        'O' => [0b111, 0b101, 0b101, 0b101, 0b111],
        'F' => [0b111, 0b100, 0b110, 0b100, 0b100],
        'R' => [0b110, 0b101, 0b110, 0b101, 0b101],
        'N' => [0b101, 0b111, 0b111, 0b101, 0b101],
        'T' => [0b111, 0b010, 0b010, 0b010, 0b010],
        'G' => [0b111, 0b100, 0b101, 0b101, 0b111],
        'H' => [0b101, 0b101, 0b111, 0b101, 0b101],
        'P' => [0b111, 0b101, 0b111, 0b100, 0b100],
        _ => [0; 5],
    }
}

fn draw_label(
    text: &str,
    x0: usize,
    y0: usize,
    color: [u8; 4],
    w: usize,
    h: usize,
    fb: &mut [[u8; 4]],
) {
    let scale = if w >= 384 && h >= 384 { 2 } else { 1 };
    for (ci, ch) in text.chars().enumerate() {
        let rows = glyph_3x5(ch);
        let gx = x0 + ci * 4 * scale;
        for (ry, bits) in rows.iter().enumerate() {
            for rx in 0..3usize {
                if (bits >> (2 - rx)) & 1 == 0 {
                    continue;
                }
                for sy in 0..scale {
                    for sx in 0..scale {
                        let px = gx + rx * scale + sx;
                        let py = y0 + ry * scale + sy;
                        if px < w && py < h {
                            fb[py * w + px] = color;
                        }
                    }
                }
            }
        }
    }
}

// --------------------------------------------------------------------
// Tests
// --------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Grid;

    fn sample_grid() -> Grid {
        let mut g = Grid::with_size(4, 4);
        g.paint(0, 0, 0, 2);
        g.paint(1, 0, 0, 2);
        g.paint(2, 0, 3, 1);
        g.paint(2, 1, 3, 1);
        g
    }

    #[test]
    fn empty_grid_produces_background_only() {
        let grid = Grid::with_size(4, 4);
        let palette = Palette::default();
        let opts = RenderOptions {
            width: 32,
            height: 32,
            ..Default::default()
        };
        let rgba = render_to_rgba(&grid, &palette, &opts).unwrap();
        assert_eq!(rgba.len(), 32 * 32 * 4);
        let bg = &opts.background;
        for chunk in rgba.chunks_exact(4) {
            assert_eq!(&chunk[..3], bg, "empty grid should be pure background");
            assert_eq!(chunk[3], 255);
        }
    }

    #[test]
    fn painted_grid_writes_non_background_pixels() {
        let grid = sample_grid();
        let palette = Palette::default();
        let opts = RenderOptions {
            width: 64,
            height: 64,
            ..Default::default()
        };
        let rgba = render_to_rgba(&grid, &palette, &opts).unwrap();
        let bg = opts.background;
        let non_bg = rgba
            .chunks_exact(4)
            .filter(|c| c[0] != bg[0] || c[1] != bg[1] || c[2] != bg[2])
            .count();
        assert!(non_bg >= 32, "painted grid should cover >=32 px: {non_bg}");
    }

    #[test]
    fn buffer_length_matches_dimensions() {
        let grid = sample_grid();
        let palette = Palette::default();
        let opts = RenderOptions {
            width: 17,
            height: 23,
            ..Default::default()
        };
        let rgba = render_to_rgba(&grid, &palette, &opts).unwrap();
        assert_eq!(rgba.len(), 17 * 23 * 4);
    }

    #[test]
    fn zero_dimensions_rejected() {
        let grid = sample_grid();
        let palette = Palette::default();
        let opts = RenderOptions {
            width: 0,
            height: 16,
            ..Default::default()
        };
        assert!(matches!(
            render_to_rgba(&grid, &palette, &opts),
            Err(RenderError::InvalidSize { w: 0, h: 16 })
        ));
    }

    #[test]
    fn render_is_deterministic() {
        let grid = sample_grid();
        let palette = Palette::default();
        let opts = RenderOptions {
            width: 64,
            height: 64,
            view: RenderView::Quad,
            outline: true,
            ..Default::default()
        };
        let a = render_to_rgba(&grid, &palette, &opts).unwrap();
        let b = render_to_rgba(&grid, &palette, &opts).unwrap();
        assert_eq!(a, b, "same inputs must produce identical bytes");
    }

    #[test]
    fn quad_view_renders_all_four_quadrants_and_dividers() {
        let grid = sample_grid();
        let palette = Palette::default();
        let opts = RenderOptions {
            width: 128,
            height: 128,
            view: RenderView::Quad,
            ..Default::default()
        };
        let rgba = render_to_rgba(&grid, &palette, &opts).unwrap();
        let bg = opts.background;
        let count_quad = |x0: usize, y0: usize| -> usize {
            let mut n = 0;
            // Skip label region and divider line.
            for y in (y0 + 16)..(y0 + 60) {
                for x in (x0 + 4)..(x0 + 60) {
                    let i = (y * 128 + x) * 4;
                    if rgba[i] != bg[0] || rgba[i + 1] != bg[1] || rgba[i + 2] != bg[2] {
                        n += 1;
                    }
                }
            }
            n
        };
        assert!(count_quad(0, 0) > 20, "ISO quadrant should have geometry");
        assert!(count_quad(64, 0) > 20, "FRONT quadrant should have geometry");
        assert!(count_quad(0, 64) > 20, "RIGHT quadrant should have geometry");
        assert!(count_quad(64, 64) > 20, "TOP quadrant should have geometry");
    }

    #[test]
    fn all_cardinal_views_produce_valid_images() {
        let grid = sample_grid();
        let palette = Palette::default();
        for view in [
            RenderView::Iso,
            RenderView::Front,
            RenderView::Back,
            RenderView::Right,
            RenderView::Left,
            RenderView::Top,
        ] {
            let opts = RenderOptions {
                width: 64,
                height: 64,
                view,
                outline: true,
                ..Default::default()
            };
            let rgba = render_to_rgba(&grid, &palette, &opts).unwrap();
            assert_eq!(rgba.len(), 64 * 64 * 4);
            let bg = opts.background;
            let non_bg = rgba
                .chunks_exact(4)
                .filter(|c| c[0] != bg[0] || c[1] != bg[1] || c[2] != bg[2])
                .count();
            assert!(non_bg > 20, "view {view:?} should render geometry");
        }
    }

    #[test]
    fn writes_png_to_disk() {
        let grid = sample_grid();
        let palette = Palette::default();
        let opts = RenderOptions {
            width: 32,
            height: 32,
            ..Default::default()
        };
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("out.png");
        write_png(&grid, &palette, &opts, &path).unwrap();

        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..8], &[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

        let decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
        let reader = decoder.read_info().unwrap();
        assert_eq!(reader.info().width, 32);
        assert_eq!(reader.info().height, 32);
    }

    #[test]
    fn top_face_is_lit_brighter_than_side() {
        let mut g = Grid::with_size(8, 8);
        g.paint(3, 3, 2, 4);
        let palette = Palette::default();
        let opts = RenderOptions {
            width: 128,
            height: 128,
            ..Default::default()
        };
        let rgba = render_to_rgba(&g, &palette, &opts).unwrap();

        let pixel_at = |x: usize, y: usize| -> [u8; 3] {
            let i = (y * 128 + x) * 4;
            [rgba[i], rgba[i + 1], rgba[i + 2]]
        };
        let top = pixel_at(64, 40);
        let side = pixel_at(40, 90);
        let lum = |c: [u8; 3]| c[0] as u32 + c[1] as u32 + c[2] as u32;
        assert!(
            lum(top) > lum(side),
            "expected top face brighter than side: top={top:?} side={side:?}"
        );
    }
}
