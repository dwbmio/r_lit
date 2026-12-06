//! Declarative AI-first low-poly modeling DSL (`Maq-Script`) and
//! transactional evaluator.
//!
//! Designed so coding agents can author complete stylized low-poly assets
//! in ~50–150 tokens instead of hand-writing hundreds of lines of `.maq`
//! JSON. Every evaluation runs transactionally against `(Grid, Palette,
//! ProjectMeta)` with automatic rollback on any syntax error, runtime
//! limit, or strict Layer A `lint` failure.

use std::collections::BTreeMap;

use crate::color::Color;
use crate::grid::{
    Grid, Palette, ShapeKind, VoxelSpan, MAX_GRID, MAX_HEIGHT, MAX_SPAN_HEIGHT, MIN_GRID,
    MIN_HEIGHT,
};
use crate::lint::{lint_project, LintConfig, LintReport};
use crate::project::ProjectMeta;

/// Hard upper bound on executed primitive statements per `eval` call so
/// adversarial or fuzzed scripts always terminate in milliseconds.
pub const MAX_STATEMENTS: usize = 4096;

/// Compact language specification printed by `maquette-cli spec` (~380 tokens).
pub const SPEC_TEXT: &str = r#"# Maq-Script Reference (Maquette v0.5.0)
Compact declarative 3D low-poly modeling language. Canvas: (x, z) in [0..w, 0..h), vertical y in [0..64].
Comments start with `#` (after whitespace or line start). Separate inline statements with `;`.

## Statements
- canvas <w> <h>                                      # Reset grid size (4..128)
- pal <name>=<#RRGGBB> [<name2>=<#RRGGBB>...]         # Named palette colors (or raw slots 0..255)
- let <var> = <int_expr>                              # Integer scalar (+ - * / unary -)
- meta "<description>"                                # Optional model description (for AI textures)
- box <x> <z> <w> <d> h=<h> c=<col> [y0=0] [shape=cube|sphere|cyl|cone|wedge] [rot=0..3|n|e|s|w]
                                                      # Fill 3D box/span (aliases: rect, fill)
- wall <x> <z> <w> <d> h=<h> c=<col> [y0=0] [t=1]     # Hollow rectangular perimeter wall
- cyl <cx> <cz> r=<r> h=<h> c=<col> [y0=0]            # Circular voxel disk/column/canopy
- pillar <x> <z> h=<h> c=<col> [y0=0] [shape=...] [rot=...] # Single-cell column/primitive
- step <x> <z> <w> <d> h0=<h1> h1=<h2> dir=n|s|e|w c=<col>  # Stepped ramp / stairs
- cut <x> <z> <w> <d> [y0=<y0> h=<h>]                 # Erase column, or carve 3D tunnel/doorway
- raise <x> <z> <w> <d> dh=<delta>                    # Adjust painted cell heights
- recolor <x> <z> <w> <d> c=<col>                     # Recolor painted cells
- mirror x|z                                          # Mirror cells & 3D spans across X or Z center
- repeat <n> dx=<dx> dz=<dz> { <stmt>; ... }          # Repeat inner statements n times with offset

## Example (3D oak tree with overhanging canopy, ~48 tokens)
canvas 12 12
pal grass=#4d8c4a trunk=#6e4526 leaf=#2f7a3e top=#4ba351
cyl 6 6 r=3 h=1 c=grass
pillar 6 6 h=5 c=trunk shape=cyl
cyl 6 6 r=3 y0=4 h=2 c=leaf
cyl 6 6 r=2 y0=6 h=2 c=top
"#;

#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum DslError {
    #[error("line {line}: {message}")]
    Syntax { line: usize, message: String },
    #[error("line {line}: unknown color `{name}` (define with `pal {name}=#RRGGBB` or use slot index)")]
    UnknownColor { line: usize, name: String },
    #[error("line {line}: unknown variable `{name}`")]
    UnknownVar { line: usize, name: String },
    #[error("line {line}: palette full (max 256 slots)")]
    PaletteFull { line: usize },
    #[error("statement limit exceeded (max {MAX_STATEMENTS})")]
    StatementLimit,
    #[error("strict lint failed: {compact}")]
    StrictLintFailed { compact: String },
}

/// Result of a successful `eval_script` / `eval_script_into` call.
#[derive(Debug, Clone)]
pub struct EvalOutcome {
    pub grid: Grid,
    pub palette: Palette,
    pub meta: ProjectMeta,
    pub statements_executed: usize,
    pub lint: LintReport,
}

/// Evaluate a fresh `Maq-Script` into a new `(Grid, Palette, ProjectMeta)`.
pub fn eval_script(
    script: &str,
    strict: bool,
    lint_cfg: &LintConfig,
) -> Result<EvalOutcome, DslError> {
    let mut grid = Grid::default();
    let mut palette = Palette::default();
    let mut meta = ProjectMeta::default();
    let (stmts, lint) = eval_script_into(script, &mut grid, &mut palette, &mut meta, strict, lint_cfg)?;
    Ok(EvalOutcome {
        grid,
        palette,
        meta,
        statements_executed: stmts,
        lint,
    })
}

/// Transactionally evaluate `script` against existing state.
///
/// On any parse error, runtime error, or `--strict` lint failure, `grid`,
/// `palette`, and `meta` are automatically rolled back to their exact
/// pre-call state.
pub fn eval_script_into(
    script: &str,
    grid: &mut Grid,
    palette: &mut Palette,
    meta: &mut ProjectMeta,
    strict: bool,
    lint_cfg: &LintConfig,
) -> Result<(usize, LintReport), DslError> {
    let snap_grid = grid.clone();
    let snap_palette = palette.clone();
    let snap_meta = meta.clone();

    let mut ctx = ExecCtx {
        grid,
        palette,
        meta,
        vars: BTreeMap::new(),
        colors: BTreeMap::new(),
        statements: 0,
    };

    let res = execute_block(script, 1, 0, 0, &mut ctx);
    if let Err(err) = res {
        *ctx.grid = snap_grid;
        *ctx.palette = snap_palette;
        *ctx.meta = snap_meta;
        return Err(err);
    }

    let executed = ctx.statements;
    let report = lint_project(ctx.grid, ctx.palette, lint_cfg);
    if strict && !report.strict_ok {
        *ctx.grid = snap_grid;
        *ctx.palette = snap_palette;
        *ctx.meta = snap_meta;
        return Err(DslError::StrictLintFailed {
            compact: report.compact,
        });
    }
    Ok((executed, report))
}

struct ExecCtx<'a> {
    grid: &'a mut Grid,
    palette: &'a mut Palette,
    meta: &'a mut ProjectMeta,
    vars: BTreeMap<String, i64>,
    colors: BTreeMap<String, u8>,
    statements: usize,
}

impl ExecCtx<'_> {
    fn tick(&mut self) -> Result<(), DslError> {
        self.statements += 1;
        if self.statements > MAX_STATEMENTS {
            return Err(DslError::StatementLimit);
        }
        Ok(())
    }

    fn resolve_color(&self, line: usize, token: &str) -> Result<u8, DslError> {
        if let Some(&idx) = self.colors.get(token) {
            return Ok(idx);
        }
        if let Ok(n) = token.parse::<u8>()
            && self.palette.is_live(n)
        {
            return Ok(n);
        }
        Err(DslError::UnknownColor {
            line,
            name: token.to_string(),
        })
    }

    fn eval_int(&self, line: usize, expr: &str) -> Result<i64, DslError> {
        eval_int_expr(expr, &self.vars, line)
    }
}

fn execute_block(
    src: &str,
    base_line: usize,
    ox: i64,
    oz: i64,
    ctx: &mut ExecCtx<'_>,
) -> Result<(), DslError> {
    let items = split_statements(src, base_line)?;
    for (line, stmt) in items {
        execute_stmt(line, &stmt, ox, oz, ctx)?;
    }
    Ok(())
}

/// Split script into `(line_no, statement)` pairs, respecting `{ ... }`
/// blocks, quoted strings, `#` comments, and `;` separators.
fn split_statements(src: &str, base_line: usize) -> Result<Vec<(usize, String)>, DslError> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut brace_depth = 0usize;
    let mut in_quote = false;
    let mut in_comment = false;
    let mut line = base_line;
    let mut stmt_line = base_line;
    let mut prev_ch: Option<char> = None;

    for ch in src.chars() {
        if in_comment {
            if ch == '\n' {
                in_comment = false;
                line += 1;
                if brace_depth == 0 {
                    flush_stmt(&mut buf, stmt_line, &mut out);
                } else {
                    buf.push('\n');
                }
            }
            prev_ch = Some(ch);
            continue;
        }
        if in_quote {
            buf.push(ch);
            if ch == '"' {
                in_quote = false;
            } else if ch == '\n' {
                line += 1;
            }
            prev_ch = Some(ch);
            continue;
        }
        match ch {
            // Treat `#` as a comment only at line/token start so `#RRGGBB`
            // hex literals like `pal wall=#e8dcc8` stay intact.
            '#' if prev_ch.is_none() || prev_ch.is_some_and(|p| p.is_whitespace() || p == ';') => {
                in_comment = true;
            }
            '"' => {
                if buf.trim().is_empty() {
                    stmt_line = line;
                }
                in_quote = true;
                buf.push(ch);
            }
            '{' => {
                if buf.trim().is_empty() {
                    stmt_line = line;
                }
                brace_depth += 1;
                buf.push(ch);
            }
            '}' => {
                if brace_depth == 0 {
                    return Err(DslError::Syntax {
                        line,
                        message: "unexpected `}`".into(),
                    });
                }
                brace_depth -= 1;
                buf.push(ch);
                if brace_depth == 0 {
                    flush_stmt(&mut buf, stmt_line, &mut out);
                }
            }
            ';' if brace_depth == 0 => {
                flush_stmt(&mut buf, stmt_line, &mut out);
            }
            '\n' => {
                line += 1;
                if brace_depth == 0 {
                    flush_stmt(&mut buf, stmt_line, &mut out);
                } else {
                    buf.push('\n');
                }
            }
            _ => {
                if buf.trim().is_empty() && !ch.is_whitespace() {
                    stmt_line = line;
                }
                buf.push(ch);
            }
        }
        prev_ch = Some(ch);
    }

    if in_quote {
        return Err(DslError::Syntax {
            line,
            message: "unterminated string literal".into(),
        });
    }
    if brace_depth > 0 {
        return Err(DslError::Syntax {
            line,
            message: "unclosed `{` block".into(),
        });
    }
    flush_stmt(&mut buf, stmt_line, &mut out);
    Ok(out)
}

fn flush_stmt(buf: &mut String, line: usize, out: &mut Vec<(usize, String)>) {
    let trimmed = buf.trim();
    if !trimmed.is_empty() {
        out.push((line, trimmed.to_string()));
    }
    buf.clear();
}

fn execute_stmt(
    line: usize,
    stmt: &str,
    ox: i64,
    oz: i64,
    ctx: &mut ExecCtx<'_>,
) -> Result<(), DslError> {
    ctx.tick()?;

    // Special forms: `repeat ... { body }`, `let name = expr`, `meta "..."`.
    if let Some(rest) = strip_keyword(stmt, "repeat") {
        let Some(open) = rest.find('{') else {
            return Err(DslError::Syntax {
                line,
                message: "`repeat` requires `{ ... }` block".into(),
            });
        };
        let Some(close) = rest.rfind('}') else {
            return Err(DslError::Syntax {
                line,
                message: "`repeat` missing closing `}`".into(),
            });
        };
        let header = rest[..open].trim();
        let body = &rest[open + 1..close];
        let (pos, kw) = parse_args(header, line)?;
        if pos.len() != 1 {
            return Err(DslError::Syntax {
                line,
                message: "`repeat` expects `<count> dx=<int> dz=<int> { ... }`".into(),
            });
        }
        let count = ctx.eval_int(line, &pos[0])?.clamp(0, 256);
        let dx = kw
            .get("dx")
            .map(|v| ctx.eval_int(line, v))
            .transpose()?
            .unwrap_or(0);
        let dz = kw
            .get("dz")
            .map(|v| ctx.eval_int(line, v))
            .transpose()?
            .unwrap_or(0);
        for i in 0..count {
            let prev_i = ctx.vars.insert("i".to_string(), i);
            let res = execute_block(body, line, ox + dx * i, oz + dz * i, ctx);
            match prev_i {
                Some(old) => {
                    ctx.vars.insert("i".to_string(), old);
                }
                None => {
                    ctx.vars.remove("i");
                }
            }
            res?;
        }
        return Ok(());
    }

    if let Some(rest) = strip_keyword(stmt, "let") {
        let Some((lhs, rhs)) = rest.split_once('=') else {
            return Err(DslError::Syntax {
                line,
                message: "`let` expects `let <name> = <expr>`".into(),
            });
        };
        let name = lhs.trim();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(DslError::Syntax {
                line,
                message: format!("invalid variable name `{name}`"),
            });
        }
        let val = ctx.eval_int(line, rhs.trim())?;
        ctx.vars.insert(name.to_string(), val);
        return Ok(());
    }

    if let Some(rest) = strip_keyword(stmt, "meta") {
        let trimmed = rest.trim();
        let text = trimmed
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .ok_or_else(|| DslError::Syntax {
                line,
                message: "`meta` expects a double-quoted string".into(),
            })?;
        ctx.meta.model_description = text.to_string();
        return Ok(());
    }

    let (cmd, rest) = split_first_word(stmt);
    let (pos, kw) = parse_args(rest, line)?;

    match cmd {
        "canvas" => {
            if pos.len() != 2 {
                return Err(DslError::Syntax {
                    line,
                    message: "`canvas` expects `<w> <h>`".into(),
                });
            }
            let w = ctx.eval_int(line, &pos[0])?;
            let h = ctx.eval_int(line, &pos[1])?;
            if w < MIN_GRID as i64 || w > MAX_GRID as i64 || h < MIN_GRID as i64 || h > MAX_GRID as i64 {
                return Err(DslError::Syntax {
                    line,
                    message: format!("canvas size {w}×{h} out of bounds ({MIN_GRID}..={MAX_GRID})"),
                });
            }
            *ctx.grid = Grid::with_size(w as usize, h as usize);
        }
        "pal" | "palette" => {
            if kw.is_empty() {
                return Err(DslError::Syntax {
                    line,
                    message: "`pal` expects `<name>=<#RRGGBB> ...`".into(),
                });
            }
            for (name, hex) in kw {
                let color = parse_hex(&hex).ok_or_else(|| DslError::Syntax {
                    line,
                    message: format!("invalid hex color `{hex}` for `{name}` (expected `#RRGGBB`)"),
                })?;
                if let Some(&existing) = ctx.colors.get(&name) {
                    ctx.palette.update(existing, color);
                } else {
                    let slot = ctx.palette.add(color).ok_or(DslError::PaletteFull { line })?;
                    ctx.colors.insert(name, slot);
                }
            }
        }
        "box" | "rect" | "fill" => {
            if pos.len() != 4 {
                return Err(DslError::Syntax {
                    line,
                    message: format!("`{cmd}` expects `<x> <z> <w> <d> h=<h> c=<col>`"),
                });
            }
            let x0 = ctx.eval_int(line, &pos[0])? + ox;
            let z0 = ctx.eval_int(line, &pos[1])? + oz;
            let w = ctx.eval_int(line, &pos[2])?;
            let d = ctx.eval_int(line, &pos[3])?;
            let y0 = opt_y0(ctx, &kw, line)?;
            let h = req_height(ctx, &kw, line)?;
            let col = req_color(ctx, &kw, line)?;
            let shape = opt_shape(&kw, line)?;
            let rot = opt_rot(&kw, line)?;
            if w > 0 && d > 0 {
                for dz in 0..d {
                    for dx in 0..w {
                        place_volume(ctx.grid, x0 + dx, z0 + dz, y0, h, col, shape, rot);
                    }
                }
            }
        }
        "pillar" | "cell" => {
            if pos.len() != 2 {
                return Err(DslError::Syntax {
                    line,
                    message: format!("`{cmd}` expects `<x> <z> h=<h> c=<col>`"),
                });
            }
            let x = ctx.eval_int(line, &pos[0])? + ox;
            let z = ctx.eval_int(line, &pos[1])? + oz;
            let y0 = opt_y0(ctx, &kw, line)?;
            let h = req_height(ctx, &kw, line)?;
            let col = req_color(ctx, &kw, line)?;
            let shape = opt_shape(&kw, line)?;
            let rot = opt_rot(&kw, line)?;
            place_volume(ctx.grid, x, z, y0, h, col, shape, rot);
        }
        "wall" => {
            if pos.len() != 4 {
                return Err(DslError::Syntax {
                    line,
                    message: "`wall` expects `<x> <z> <w> <d> h=<h> c=<col> [y0=0] [t=1]`".into(),
                });
            }
            let x0 = ctx.eval_int(line, &pos[0])? + ox;
            let z0 = ctx.eval_int(line, &pos[1])? + oz;
            let w = ctx.eval_int(line, &pos[2])?;
            let d = ctx.eval_int(line, &pos[3])?;
            let y0 = opt_y0(ctx, &kw, line)?;
            let h = req_height(ctx, &kw, line)?;
            let col = req_color(ctx, &kw, line)?;
            let t = kw
                .get("t")
                .map(|v| ctx.eval_int(line, v))
                .transpose()?
                .unwrap_or(1)
                .max(1);
            if w > 0 && d > 0 {
                for dz in 0..d {
                    for dx in 0..w {
                        let on_border = dx < t || dx >= w - t || dz < t || dz >= d - t;
                        if on_border {
                            place_volume(ctx.grid, x0 + dx, z0 + dz, y0, h, col, ShapeKind::Cube, 0);
                        }
                    }
                }
            }
        }
        "cyl" => {
            if pos.len() != 2 {
                return Err(DslError::Syntax {
                    line,
                    message: "`cyl` expects `<cx> <cz> r=<r> h=<h> c=<col> [y0=0]`".into(),
                });
            }
            let cx = ctx.eval_int(line, &pos[0])? + ox;
            let cz = ctx.eval_int(line, &pos[1])? + oz;
            let r_str = kw.get("r").ok_or_else(|| DslError::Syntax {
                line,
                message: "`cyl` requires `r=<radius>`".into(),
            })?;
            let r = ctx.eval_int(line, r_str)?.max(0);
            let y0 = opt_y0(ctx, &kw, line)?;
            let h = req_height(ctx, &kw, line)?;
            let col = req_color(ctx, &kw, line)?;
            let r2_x4 = (2 * r + 1) * (2 * r + 1);
            for dz in -r..=r {
                for dx in -r..=r {
                    if 4 * (dx * dx + dz * dz) <= r2_x4 {
                        place_volume(ctx.grid, cx + dx, cz + dz, y0, h, col, ShapeKind::Cube, 0);
                    }
                }
            }
        }
        "step" => {
            if pos.len() != 4 {
                return Err(DslError::Syntax {
                    line,
                    message: "`step` expects `<x> <z> <w> <d> h0=<h1> h1=<h2> dir=n|s|e|w c=<col>`".into(),
                });
            }
            let x0 = ctx.eval_int(line, &pos[0])? + ox;
            let z0 = ctx.eval_int(line, &pos[1])? + oz;
            let w = ctx.eval_int(line, &pos[2])?;
            let d = ctx.eval_int(line, &pos[3])?;
            let h0 = kw
                .get("h0")
                .ok_or_else(|| DslError::Syntax {
                    line,
                    message: "`step` requires `h0=<int>`".into(),
                })
                .and_then(|v| ctx.eval_int(line, v))?;
            let h1 = kw
                .get("h1")
                .ok_or_else(|| DslError::Syntax {
                    line,
                    message: "`step` requires `h1=<int>`".into(),
                })
                .and_then(|v| ctx.eval_int(line, v))?;
            let dir = kw.get("dir").map(String::as_str).unwrap_or("e");
            let col = req_color(ctx, &kw, line)?;
            if w > 0 && d > 0 {
                for dz in 0..d {
                    for dx in 0..w {
                        let t = match dir {
                            "e" | "+x" => {
                                if w <= 1 { 1.0 } else { dx as f64 / (w - 1) as f64 }
                            }
                            "w" | "-x" => {
                                if w <= 1 { 1.0 } else { (w - 1 - dx) as f64 / (w - 1) as f64 }
                            }
                            "s" | "+z" => {
                                if d <= 1 { 1.0 } else { dz as f64 / (d - 1) as f64 }
                            }
                            "n" | "-z" => {
                                if d <= 1 { 1.0 } else { (d - 1 - dz) as f64 / (d - 1) as f64 }
                            }
                            other => {
                                return Err(DslError::Syntax {
                                    line,
                                    message: format!("unknown step dir `{other}` (use n|s|e|w)"),
                                });
                            }
                        };
                        let h = (h0 as f64 + (h1 - h0) as f64 * t).round() as i64;
                        let h_u8 = h.clamp(MIN_HEIGHT as i64, MAX_HEIGHT as i64) as u8;
                        paint_if_in_bounds(ctx.grid, x0 + dx, z0 + dz, col, h_u8, ShapeKind::Cube);
                    }
                }
            }
        }
        "cut" | "erase" => {
            if pos.len() != 4 {
                return Err(DslError::Syntax {
                    line,
                    message: format!("`{cmd}` expects `<x> <z> <w> <d> [y0=<y0> h=<h>]`"),
                });
            }
            let x0 = ctx.eval_int(line, &pos[0])? + ox;
            let z0 = ctx.eval_int(line, &pos[1])? + oz;
            let w = ctx.eval_int(line, &pos[2])?;
            let d = ctx.eval_int(line, &pos[3])?;
            let partial = kw.contains_key("y0") || kw.contains_key("h");
            let cy0 = opt_y0(ctx, &kw, line)?;
            let cy1 = if partial {
                let h = kw
                    .get("h")
                    .map(|v| ctx.eval_int(line, v))
                    .transpose()?
                    .unwrap_or(MAX_SPAN_HEIGHT as i64)
                    .clamp(1, MAX_SPAN_HEIGHT as i64) as u8;
                cy0.saturating_add(h).min(MAX_SPAN_HEIGHT)
            } else {
                MAX_SPAN_HEIGHT
            };
            if w > 0 && d > 0 {
                for dz in 0..d {
                    for dx in 0..w {
                        let (x, z) = (x0 + dx, z0 + dz);
                        if x >= 0 && z >= 0 && (x as usize) < ctx.grid.w && (z as usize) < ctx.grid.h {
                            if partial {
                                ctx.grid.carve_interval(x as usize, z as usize, cy0, cy1);
                            } else {
                                ctx.grid.erase(x as usize, z as usize);
                            }
                        }
                    }
                }
            }
        }
        "raise" => {
            if pos.len() != 4 {
                return Err(DslError::Syntax {
                    line,
                    message: "`raise` expects `<x> <z> <w> <d> dh=<delta>`".into(),
                });
            }
            let x0 = ctx.eval_int(line, &pos[0])? + ox;
            let z0 = ctx.eval_int(line, &pos[1])? + oz;
            let w = ctx.eval_int(line, &pos[2])?;
            let d = ctx.eval_int(line, &pos[3])?;
            let dh = kw
                .get("dh")
                .ok_or_else(|| DslError::Syntax {
                    line,
                    message: "`raise` requires `dh=<delta>`".into(),
                })
                .and_then(|v| ctx.eval_int(line, v))?;
            if w > 0 && d > 0 {
                for dz in 0..d {
                    for dx in 0..w {
                        let (x, z) = (x0 + dx, z0 + dz);
                        if x >= 0
                            && z >= 0
                            && let Some(cell) = ctx.grid.get(x as usize, z as usize).copied()
                            && let Some(ci) = cell.color_idx
                        {
                            let cur = if cell.height == 0 { 1 } else { cell.height } as i64;
                            let next = (cur + dh).clamp(MIN_HEIGHT as i64, MAX_HEIGHT as i64) as u8;
                            ctx.grid.paint_with_shape(x as usize, z as usize, ci, next, cell.shape);
                        }
                    }
                }
            }
        }
        "recolor" => {
            if pos.len() != 4 {
                return Err(DslError::Syntax {
                    line,
                    message: "`recolor` expects `<x> <z> <w> <d> c=<col>`".into(),
                });
            }
            let x0 = ctx.eval_int(line, &pos[0])? + ox;
            let z0 = ctx.eval_int(line, &pos[1])? + oz;
            let w = ctx.eval_int(line, &pos[2])?;
            let d = ctx.eval_int(line, &pos[3])?;
            let col = req_color(ctx, &kw, line)?;
            if w > 0 && d > 0 {
                for dz in 0..d {
                    for dx in 0..w {
                        let (x, z) = (x0 + dx, z0 + dz);
                        if x >= 0
                            && z >= 0
                            && let Some(cell) = ctx.grid.get(x as usize, z as usize).copied()
                            && cell.color_idx.is_some()
                        {
                            let h = if cell.height == 0 { 1 } else { cell.height };
                            ctx.grid.paint_with_shape(x as usize, z as usize, col, h, cell.shape);
                        }
                    }
                }
            }
        }
        "mirror" => {
            if pos.len() != 1 {
                return Err(DslError::Syntax {
                    line,
                    message: "`mirror` expects `x` or `z`".into(),
                });
            }
            let snap = ctx.grid.clone();
            match pos[0].as_str() {
                "x" | "X" => {
                    for z in 0..snap.h {
                        for x in 0..snap.w {
                            if let Some(cell) = snap.get(x, z)
                                && let Some(ci) = cell.color_idx
                            {
                                let mx = snap.w - 1 - x;
                                let h = if cell.height == 0 { 1 } else { cell.height };
                                ctx.grid.paint_with_shape(mx, z, ci, h, cell.shape);
                            }
                        }
                    }
                    for s in &snap.spans {
                        let mx = snap.w - 1 - s.x;
                        let mrot = match s.rot & 3 {
                            1 => 3,
                            3 => 1,
                            r => r,
                        };
                        ctx.grid.add_span(VoxelSpan { x: mx, rot: mrot, ..*s });
                    }
                }
                "z" | "Z" => {
                    for z in 0..snap.h {
                        for x in 0..snap.w {
                            if let Some(cell) = snap.get(x, z)
                                && let Some(ci) = cell.color_idx
                            {
                                let mz = snap.h - 1 - z;
                                let h = if cell.height == 0 { 1 } else { cell.height };
                                ctx.grid.paint_with_shape(x, mz, ci, h, cell.shape);
                            }
                        }
                    }
                    for s in &snap.spans {
                        let mz = snap.h - 1 - s.z;
                        let mrot = match s.rot & 3 {
                            0 => 2,
                            2 => 0,
                            r => r,
                        };
                        ctx.grid.add_span(VoxelSpan { z: mz, rot: mrot, ..*s });
                    }
                }
                other => {
                    return Err(DslError::Syntax {
                        line,
                        message: format!("`mirror` expects `x` or `z`, got `{other}`"),
                    });
                }
            }
        }
        other => {
            return Err(DslError::Syntax {
                line,
                message: format!("unknown command `{other}`"),
            });
        }
    }

    Ok(())
}

fn paint_if_in_bounds(grid: &mut Grid, x: i64, z: i64, col: u8, h: u8, shape: ShapeKind) {
    if x >= 0 && z >= 0 && (x as usize) < grid.w && (z as usize) < grid.h {
        grid.paint_with_shape(x as usize, z as usize, col, h, shape);
    }
}

/// Place a base column (when `y0 == 0 && h <= MAX_HEIGHT && rot == 0`) or a
/// sparse 3D `VoxelSpan` (when overhanging, taller than 8, or rotated).
#[allow(clippy::too_many_arguments)]
fn place_volume(
    grid: &mut Grid,
    x: i64,
    z: i64,
    y0: u8,
    h: u8,
    col: u8,
    shape: ShapeKind,
    rot: u8,
) {
    if x < 0 || z < 0 || (x as usize) >= grid.w || (z as usize) >= grid.h {
        return;
    }
    if y0 == 0 && h <= MAX_HEIGHT && rot == 0 {
        grid.paint_with_shape(x as usize, z as usize, col, h, shape);
    } else {
        let y1 = y0.saturating_add(h).min(MAX_SPAN_HEIGHT);
        grid.add_span(VoxelSpan {
            x: x as usize,
            z: z as usize,
            y0,
            y1,
            color_idx: col,
            shape,
            rot,
        });
    }
}

fn opt_y0(ctx: &ExecCtx<'_>, kw: &BTreeMap<String, String>, line: usize) -> Result<u8, DslError> {
    match kw.get("y0") {
        None => Ok(0),
        Some(raw) => {
            let val = ctx.eval_int(line, raw)?;
            Ok(val.clamp(0, (MAX_SPAN_HEIGHT - 1) as i64) as u8)
        }
    }
}

fn req_height(ctx: &ExecCtx<'_>, kw: &BTreeMap<String, String>, line: usize) -> Result<u8, DslError> {
    let raw = kw.get("h").ok_or_else(|| DslError::Syntax {
        line,
        message: "missing required `h=<height>` argument".into(),
    })?;
    let val = ctx.eval_int(line, raw)?;
    Ok(val.clamp(MIN_HEIGHT as i64, MAX_SPAN_HEIGHT as i64) as u8)
}

fn req_color(ctx: &ExecCtx<'_>, kw: &BTreeMap<String, String>, line: usize) -> Result<u8, DslError> {
    let raw = kw
        .get("c")
        .or_else(|| kw.get("color"))
        .ok_or_else(|| DslError::Syntax {
            line,
            message: "missing required `c=<color>` argument".into(),
        })?;
    ctx.resolve_color(line, raw)
}

fn opt_shape(kw: &BTreeMap<String, String>, line: usize) -> Result<ShapeKind, DslError> {
    match kw.get("shape").map(String::as_str) {
        None | Some("cube") => Ok(ShapeKind::Cube),
        Some("sphere") => Ok(ShapeKind::Sphere),
        Some("cyl") | Some("cylinder") => Ok(ShapeKind::Cylinder),
        Some("cone") => Ok(ShapeKind::Cone),
        Some("wedge") | Some("slope") => Ok(ShapeKind::Wedge),
        Some(other) => Err(DslError::Syntax {
            line,
            message: format!(
                "unknown shape `{other}` (use `cube`, `sphere`, `cyl`, `cone`, or `wedge`)"
            ),
        }),
    }
}

fn opt_rot(kw: &BTreeMap<String, String>, line: usize) -> Result<u8, DslError> {
    match kw.get("rot").map(String::as_str) {
        None | Some("0") | Some("n") => Ok(0),
        Some("1") | Some("w") => Ok(1),
        Some("2") | Some("s") => Ok(2),
        Some("3") | Some("e") => Ok(3),
        Some(other) => Err(DslError::Syntax {
            line,
            message: format!("unknown rot `{other}` (use 0..3 or n|e|s|w)"),
        }),
    }
}

fn strip_keyword<'a>(stmt: &'a str, kw: &str) -> Option<&'a str> {
    let rest = stmt.strip_prefix(kw)?;
    if rest.is_empty() || rest.starts_with(char::is_whitespace) {
        Some(rest.trim_start())
    } else {
        None
    }
}

fn split_first_word(s: &str) -> (&str, &str) {
    let s = s.trim();
    match s.find(char::is_whitespace) {
        Some(i) => (&s[..i], s[i..].trim_start()),
        None => (s, ""),
    }
}

fn parse_args(rest: &str, line: usize) -> Result<(Vec<String>, BTreeMap<String, String>), DslError> {
    let mut pos = Vec::new();
    let mut kw = BTreeMap::new();
    for tok in rest.split_whitespace() {
        if let Some((k, v)) = tok.split_once('=') {
            if k.is_empty() || v.is_empty() {
                return Err(DslError::Syntax {
                    line,
                    message: format!("malformed key=value token `{tok}`"),
                });
            }
            kw.insert(k.to_string(), v.to_string());
        } else {
            pos.push(tok.to_string());
        }
    }
    Ok((pos, kw))
}

fn parse_hex(s: &str) -> Option<Color> {
    let raw = s.strip_prefix('#').unwrap_or(s);
    if raw.len() != 6 {
        return None;
    }
    let bytes = u32::from_str_radix(raw, 16).ok()?;
    let r = ((bytes >> 16) & 0xff) as f32 / 255.0;
    let g = ((bytes >> 8) & 0xff) as f32 / 255.0;
    let b = (bytes & 0xff) as f32 / 255.0;
    Some(Color::srgb(r, g, b))
}

/// Tiny recursive-descent integer arithmetic evaluator (`+ - * / ()` + vars).
fn eval_int_expr(input: &str, vars: &BTreeMap<String, i64>, line: usize) -> Result<i64, DslError> {
    let tokens = lex_expr(input, line)?;
    let mut pos = 0usize;
    let val = parse_add(&tokens, &mut pos, vars, line)?;
    if pos != tokens.len() {
        return Err(DslError::Syntax {
            line,
            message: format!("unexpected trailing token in expression `{input}`"),
        });
    }
    Ok(val)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Num(i64),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    LParen,
    RParen,
}

fn lex_expr(s: &str, line: usize) -> Result<Vec<Tok>, DslError> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i] as char;
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        match c {
            '+' => {
                out.push(Tok::Plus);
                i += 1;
            }
            '-' => {
                out.push(Tok::Minus);
                i += 1;
            }
            '*' => {
                out.push(Tok::Star);
                i += 1;
            }
            '/' => {
                out.push(Tok::Slash);
                i += 1;
            }
            '(' => {
                out.push(Tok::LParen);
                i += 1;
            }
            ')' => {
                out.push(Tok::RParen);
                i += 1;
            }
            '0'..='9' => {
                let start = i;
                while i < bytes.len() && (bytes[i] as char).is_ascii_digit() {
                    i += 1;
                }
                let n = s[start..i].parse::<i64>().map_err(|_| DslError::Syntax {
                    line,
                    message: format!("integer overflow `{}`", &s[start..i]),
                })?;
                out.push(Tok::Num(n));
            }
            'a'..='z' | 'A'..='Z' | '_' => {
                let start = i;
                while i < bytes.len()
                    && ((bytes[i] as char).is_ascii_alphanumeric() || bytes[i] == b'_')
                {
                    i += 1;
                }
                out.push(Tok::Ident(s[start..i].to_string()));
            }
            _ => {
                return Err(DslError::Syntax {
                    line,
                    message: format!("unexpected char `{c}` in expression `{s}`"),
                });
            }
        }
    }
    Ok(out)
}

fn parse_add(
    toks: &[Tok],
    pos: &mut usize,
    vars: &BTreeMap<String, i64>,
    line: usize,
) -> Result<i64, DslError> {
    let mut lhs = parse_mul(toks, pos, vars, line)?;
    while let Some(tok) = toks.get(*pos) {
        match tok {
            Tok::Plus => {
                *pos += 1;
                lhs = lhs.saturating_add(parse_mul(toks, pos, vars, line)?);
            }
            Tok::Minus => {
                *pos += 1;
                lhs = lhs.saturating_sub(parse_mul(toks, pos, vars, line)?);
            }
            _ => break,
        }
    }
    Ok(lhs)
}

fn parse_mul(
    toks: &[Tok],
    pos: &mut usize,
    vars: &BTreeMap<String, i64>,
    line: usize,
) -> Result<i64, DslError> {
    let mut lhs = parse_unary(toks, pos, vars, line)?;
    while let Some(tok) = toks.get(*pos) {
        match tok {
            Tok::Star => {
                *pos += 1;
                lhs = lhs.saturating_mul(parse_unary(toks, pos, vars, line)?);
            }
            Tok::Slash => {
                *pos += 1;
                let rhs = parse_unary(toks, pos, vars, line)?;
                if rhs == 0 {
                    return Err(DslError::Syntax {
                        line,
                        message: "division by zero".into(),
                    });
                }
                lhs = lhs.saturating_div(rhs);
            }
            _ => break,
        }
    }
    Ok(lhs)
}

fn parse_unary(
    toks: &[Tok],
    pos: &mut usize,
    vars: &BTreeMap<String, i64>,
    line: usize,
) -> Result<i64, DslError> {
    match toks.get(*pos) {
        Some(Tok::Minus) => {
            *pos += 1;
            Ok(parse_unary(toks, pos, vars, line)?.saturating_neg())
        }
        Some(Tok::Plus) => {
            *pos += 1;
            parse_unary(toks, pos, vars, line)
        }
        _ => parse_primary(toks, pos, vars, line),
    }
}

fn parse_primary(
    toks: &[Tok],
    pos: &mut usize,
    vars: &BTreeMap<String, i64>,
    line: usize,
) -> Result<i64, DslError> {
    match toks.get(*pos).cloned() {
        Some(Tok::Num(n)) => {
            *pos += 1;
            Ok(n)
        }
        Some(Tok::Ident(name)) => {
            *pos += 1;
            vars.get(&name)
                .copied()
                .ok_or(DslError::UnknownVar { line, name })
        }
        Some(Tok::LParen) => {
            *pos += 1;
            let v = parse_add(toks, pos, vars, line)?;
            if toks.get(*pos) != Some(&Tok::RParen) {
                return Err(DslError::Syntax {
                    line,
                    message: "expected `)`".into(),
                });
            }
            *pos += 1;
            Ok(v)
        }
        _ => Err(DslError::Syntax {
            line,
            message: "expected integer or variable".into(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cottage_script_builds_watertight_asset_with_zero_warnings() {
        let script = r#"
            # Stylized cottage
            canvas 12 12
            meta "cozy low-poly timber cottage"
            pal wall=#e8dcc8 roof=#b84a39 wood=#6b4423 grass=#4d8c4a
            fill 0 0 12 12 h=1 c=grass
            wall 2 2 8 8 h=4 c=wall
            cut 5 9 2 1
            box 3 3 6 6 h=6 c=roof
            box 4 4 4 4 h=7 c=roof
            pillar 8 4 h=8 c=wood
        "#;
        let out = eval_script(script, true, &LintConfig::default()).unwrap();
        assert!(out.lint.strict_ok, "findings={:?}", out.lint.findings);
        assert!(out.lint.mesh.watertight);
        assert_eq!(out.lint.mesh.non_manifold_edges, 0);
        assert_eq!(out.meta.model_description, "cozy low-poly timber cottage");
        assert!(out.statements_executed >= 8);
    }

    #[test]
    fn parametric_repeat_mirror_cyl_and_step_work_together() {
        let script = r#"
            canvas 16 16
            let w = 14
            pal stone=#888c94 accent=#d4a038
            box 1 1 w w h=1 c=stone
            cyl 8 8 r=3 h=4 c=stone
            repeat 3 dx=2 dz=0 {
                pillar 2 2 h=3 c=accent
            }
            step 2 12 6 2 h0=1 h1=4 dir=e c=stone
            mirror x
        "#;
        let out = eval_script(script, true, &LintConfig::default()).unwrap();
        assert!(out.lint.strict_ok, "findings={:?}", out.lint.findings);
        assert!(out.lint.mesh.watertight);
        // Mirrored accent pillar from x=2 should appear at x=13.
        assert_eq!(out.grid.get(13, 2).unwrap().height, 3);
    }

    #[test]
    fn strict_failure_rolls_back_state_cleanly() {
        let mut grid = Grid::with_size(6, 6);
        grid.paint(1, 1, 0, 2);
        let mut palette = Palette::default();
        let mut meta = ProjectMeta::default();

        // Script creates two disconnected islands → strict lint fails → rollback.
        let bad = "canvas 8 8\npillar 0 0 h=1 c=0\npillar 6 6 h=1 c=1";
        let err = eval_script_into(bad, &mut grid, &mut palette, &mut meta, true, &LintConfig::default())
            .unwrap_err();
        assert!(matches!(err, DslError::StrictLintFailed { .. }));
        // Original 6×6 grid with (1,1) painted must be untouched.
        assert_eq!(grid.w, 6);
        assert_eq!(grid.get(1, 1).unwrap().height, 2);
    }

    #[test]
    fn fuzz_150_adversarial_and_random_scripts_never_panic() {
        // Deterministic LCG fuzzing across syntax errors, huge numbers,
        // division by zero, unclosed braces, and random valid programs.
        let adversarial = [
            "",
            "   # comment only\n",
            "canvas 0 0",
            "canvas 9999 9999",
            "let a = 1 / 0",
            "repeat 99999 dx=1 dz=0 { pillar 0 0 h=1 c=0 }",
            "repeat 2 dx=0 dz=0 { unclosed",
            "box 0 0 1 1 h=1 c=missing_color",
            "pal x=nothex",
            "meta \"unterminated",
            "mirror y",
            "step 0 0 4 4 h0=1 h1=4 dir=up c=0",
            "unknown_cmd 1 2 3",
        ];
        for s in adversarial {
            let _ = eval_script(s, true, &LintConfig::default());
        }

        let mut seed: u64 = 0x5eed_cafe_1234_5678;
        let mut next = || -> u64 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            seed >> 32
        };

        let mut succeeded = 0usize;
        for _ in 0..140 {
            let w = 4 + (next() % 13) as i64;
            let h = 4 + (next() % 13) as i64;
            let mut s = format!("canvas {w} {h}\npal a=#cc4433 b=#44aa66 c=#3366cc\n");
            let n_ops = 1 + (next() % 8);
            for _ in 0..n_ops {
                let x = (next() % (w as u64)) as i64;
                let z = (next() % (h as u64)) as i64;
                let rw = 1 + (next() % 4) as i64;
                let rd = 1 + (next() % 4) as i64;
                let hh = 1 + (next() % 8) as i64;
                let col = ["a", "b", "c"][(next() % 3) as usize];
                match next() % 6 {
                    0 => s.push_str(&format!("box {x} {z} {rw} {rd} h={hh} c={col}\n")),
                    1 => s.push_str(&format!("wall {x} {z} {rw} {rd} h={hh} c={col}\n")),
                    2 => s.push_str(&format!("cyl {x} {z} r={} h={hh} c={col}\n", 1 + next() % 3)),
                    3 => s.push_str(&format!("cut {x} {z} {rw} {rd}\n")),
                    4 => s.push_str(&format!("raise {x} {z} {rw} {rd} dh={}\n", (next() % 5) as i64 - 2)),
                    _ => s.push_str(if next().is_multiple_of(2) { "mirror x\n" } else { "mirror z\n" }),
                }
            }
            if let Ok(out) = eval_script(&s, false, &LintConfig::default()) {
                assert_eq!(out.lint.mesh.nan_vertices, 0);
                succeeded += 1;
            }
        }
        assert!(succeeded > 100, "most generated valid scripts should succeed: {succeeded}");
    }

    #[test]
    fn v05_3d_overhang_oak_tree_and_arched_bridge_and_primitives() {
        let tree = r#"
            canvas 12 12
            pal grass=#4d8c4a trunk=#6e4526 leaf=#2f7a3e top=#4ba351
            cyl 6 6 r=3 h=1 c=grass
            pillar 6 6 h=5 c=trunk shape=cyl
            cyl 6 6 r=3 y0=4 h=2 c=leaf
            cyl 6 6 r=2 y0=6 h=2 c=top
        "#;
        let out_tree = eval_script(tree, true, &LintConfig::default()).unwrap();
        assert!(out_tree.lint.strict_ok, "tree findings={:?}", out_tree.lint.findings);
        assert!(out_tree.lint.mesh.watertight);
        assert_eq!(out_tree.lint.connected_components, 1);

        let arch_bridge = r#"
            canvas 14 8
            pal stone=#8a8f98 rail=#5e636b
            box 2 2 10 4 h=4 c=stone
            cut 5 2 4 4 y0=0 h=3
            box 2 2 10 1 y0=4 h=1 c=rail
            mirror z
        "#;
        let out_bridge = eval_script(arch_bridge, true, &LintConfig::default()).unwrap();
        assert!(out_bridge.lint.strict_ok, "bridge findings={:?}", out_bridge.lint.findings);
        assert!(out_bridge.lint.mesh.watertight);
        assert_eq!(out_bridge.lint.connected_components, 1);
        // Solid 10×4×4=160 minus carved tunnel 4×4×3=48 plus two 10×1×1 rails=20 => 132.
        assert!((out_bridge.lint.mesh.signed_volume - 132.0).abs() < 1e-3);
    }
}
