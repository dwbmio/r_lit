//! Dual-engine routing & external `forma` subprocess bridge (`v0.8.0`).
//!
//! Strictly enforces GPL-3.0 process isolation: **zero** Forma source code or
//! crate dependencies live in `maquette`. When a script uses `Forma-Pipe`
//! syntax (or `--engine forma` is requested), this module spawns the user's
//! externally installed `forma` binary (or `npx -y forma-3d`) as an isolated
//! child process to produce raw watertight `.glb` geometry, then pipes it
//! directly into [`crate::polish::polish_glb`] for game-engine normalization,
//! smooth-normal Toon outline baking, texture slimming, collision generation,
//! and 4-view CPU previewing.
//!
//! When `forma` is not installed, all native Maquette workflows remain 100%
//! functional and `bridge` returns an actionable installation message.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::dsl::{self, DslError};
use crate::export::{self, ExportFormat, ExportOptions, OutlineConfig};
use crate::lint::LintConfig;
use crate::polish::{self, PolishError, PolishOptions, PolishReport};
use crate::render::RenderView;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineChoice {
    Auto,
    Maquette,
    Forma,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResolvedEngine {
    Maquette,
    Forma,
}

#[derive(Debug, Clone, Default)]
pub struct BridgeConfig {
    /// Explicit path to an external `forma` executable (overrides `MAQUETTE_FORMA_BIN` and `PATH`).
    pub forma_bin: Option<PathBuf>,
    /// Extra arguments passed to the external executable before `eval` (e.g. `["-y", "forma-3d"]` for `npx`).
    pub forma_prefix_args: Vec<String>,
    /// Run external `forma eval` with `--strict` (default true).
    pub strict: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("dsl error: {0}")]
    Dsl(#[from] DslError),
    #[error("export error: {0}")]
    Export(#[from] export::ExportError),
    #[error("polish error: {0}")]
    Polish(#[from] PolishError),
    #[error(
        "external `forma` engine not found — install `forma` on PATH, install Node (`npx forma-3d`), \
         or pass `--forma-bin <path>` / `MAQUETTE_FORMA_BIN`. Native Maquette `Maq-Script` remains 100% usable."
    )]
    FormaNotInstalled,
    #[error("external `forma` subprocess failed (code {code:?}): {stderr}")]
    FormaFailed { code: Option<i32>, stderr: String },
}

#[derive(Debug, Clone, Serialize)]
pub struct BridgeReport {
    pub engine: ResolvedEngine,
    pub forma_bin: Option<String>,
    pub generate_ms: f64,
    pub polish_ms: f64,
    pub total_ms: f64,
    pub polish: PolishReport,
}

/// Heuristic dialect detector for `--engine auto`.
///
/// `Forma-Pipe` scripts contain `|` pipelines or parenthesized geometry calls
/// like `box(`, `cyl(`, `sphere(`, `revolve(`, `extrude2d(`, `gear(`, `loft(`,
/// `thread(`, `sweep(`, `pipe(`, `torus(`, `cone(`, `units(`.
pub fn detect_engine(script: &str) -> ResolvedEngine {
    for raw_line in script.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        if line.contains('|') {
            return ResolvedEngine::Forma;
        }
        for kw in [
            "box(", "cyl(", "cone(", "sphere(", "torus(", "revolve(", "extrude2d(",
            "pipe(", "gear(", "loft(", "thread(", "sweep(", "arc_tube(", "tube(",
            "text3d(", "units(",
        ] {
            if line.contains(kw) {
                return ResolvedEngine::Forma;
            }
        }
    }
    ResolvedEngine::Maquette
}

/// Resolve an external `forma` executable + prefix args without bundling any GPL code.
pub fn resolve_forma_command(cfg: &BridgeConfig) -> Option<(PathBuf, Vec<String>)> {
    if let Some(bin) = &cfg.forma_bin {
        return Some((bin.clone(), cfg.forma_prefix_args.clone()));
    }
    if let Ok(env_bin) = std::env::var("MAQUETTE_FORMA_BIN")
        && !env_bin.trim().is_empty()
    {
        return Some((PathBuf::from(env_bin.trim()), Vec::new()));
    }
    if which_in_path("forma").is_some() {
        return Some((PathBuf::from("forma"), Vec::new()));
    }
    if which_in_path("npx").is_some() {
        return Some((
            PathBuf::from("npx"),
            vec!["-y".to_string(), "forma-3d".to_string()],
        ));
    }
    None
}

fn which_in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let cand = dir.join(name);
        if cand.is_file() {
            return Some(cand);
        }
        #[cfg(windows)]
        {
            let cand_exe = dir.join(format!("{name}.exe"));
            if cand_exe.is_file() {
                return Some(cand_exe);
            }
        }
    }
    None
}

/// Generate raw geometry via either native `Maquette` (`Maq-Script`) or external
/// `Forma` subprocess (`Forma-Pipe`), then run the unified pure-Rust game-asset
/// [`polish_glb`] finishing pipeline.
pub fn run_bridge(
    script: &str,
    choice: EngineChoice,
    out_glb: &Path,
    polish_opts: &PolishOptions,
    render_out: Option<(&Path, RenderView, u32)>,
    cfg: &BridgeConfig,
) -> Result<BridgeReport, BridgeError> {
    let total_t0 = Instant::now();
    let engine = match choice {
        EngineChoice::Auto => detect_engine(script),
        EngineChoice::Maquette => ResolvedEngine::Maquette,
        EngineChoice::Forma => ResolvedEngine::Forma,
    };

    let tmp_raw = unique_temp_glb();
    let gen_t0 = Instant::now();
    let forma_bin_used: Option<String>;

    match engine {
        ResolvedEngine::Maquette => {
            forma_bin_used = None;
            let outcome = dsl::eval_script(script, cfg.strict, &LintConfig::default())?;
            export::write(
                &outcome.grid,
                &outcome.palette,
                &ExportOptions {
                    path: tmp_raw.clone(),
                    format: ExportFormat::Glb,
                    outline: OutlineConfig {
                        enabled: false,
                        ..Default::default()
                    },
                },
            )?;
        }
        ResolvedEngine::Forma => {
            let (bin, prefix) = resolve_forma_command(cfg).ok_or(BridgeError::FormaNotInstalled)?;
            forma_bin_used = Some(bin.display().to_string());

            let mut cmd = Command::new(&bin);
            cmd.args(&prefix).arg("eval");
            if cfg.strict {
                cmd.arg("--strict");
            }
            cmd.arg("--scene").arg("--out").arg(&tmp_raw);
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());

            let mut child = cmd.spawn().map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    BridgeError::FormaNotInstalled
                } else {
                    BridgeError::Io(e)
                }
            })?;
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(script.as_bytes())?;
            }
            let output = child.wait_with_output()?;
            if !output.status.success() || !tmp_raw.exists() {
                let _ = std::fs::remove_file(&tmp_raw);
                return Err(BridgeError::FormaFailed {
                    code: output.status.code(),
                    stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
                });
            }
        }
    }
    let generate_ms = gen_t0.elapsed().as_secs_f64() * 1000.0;

    let pol_t0 = Instant::now();
    let polish_res = polish::polish_glb(&tmp_raw, out_glb, polish_opts, render_out);
    let _ = std::fs::remove_file(&tmp_raw);
    let polish = polish_res?;
    let polish_ms = pol_t0.elapsed().as_secs_f64() * 1000.0;
    let total_ms = total_t0.elapsed().as_secs_f64() * 1000.0;

    Ok(BridgeReport {
        engine,
        forma_bin: forma_bin_used,
        generate_ms,
        polish_ms,
        total_ms,
        polish,
    })
}

fn unique_temp_glb() -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "maquette-bridge-{}-{}-{n}.glb",
        std::process::id(),
        nanos
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialect_detector_routes_maq_vs_forma_accurately() {
        let maq = "canvas 12 12\npal a=#ff0000\nbox 1 1 4 4 h=3 c=a\n";
        assert_eq!(detect_engine(maq), ResolvedEngine::Maquette);

        let forma1 = "flange = box(4, 2, 0.4) | cut(cyl(0.5, 1))";
        assert_eq!(detect_engine(forma1), ResolvedEngine::Forma);

        let forma2 = "units(\"mm\")\na = gear(16, module=2.0, h=5.0)";
        assert_eq!(detect_engine(forma2), ResolvedEngine::Forma);
    }

    #[test]
    fn auto_bridge_runs_native_maquette_and_polishes_with_zero_external_deps() {
        let tmp = tempfile::tempdir().unwrap();
        let out_glb = tmp.path().join("auto_table.glb");
        let out_png = tmp.path().join("auto_table.png");

        let script = "canvas 8 8\npal w=#7d4f2c\npillar 2 2 h=3 c=w\nmirror x; mirror z\nbox 2 2 4 4 y0=3 h=1 c=w\n";
        let rep = run_bridge(
            script,
            EngineChoice::Auto,
            &out_glb,
            &PolishOptions {
                target_height: Some(1.0),
                collision_box: true,
                ..Default::default()
            },
            Some((&out_png, RenderView::Quad, 128)),
            &BridgeConfig {
                strict: true,
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(rep.engine, ResolvedEngine::Maquette);
        assert!(rep.polish.outline_baked);
        assert!(rep.polish.collision_added);
        assert!(rep.polish.invariants.watertight);
        assert!(out_glb.exists() && out_png.exists());
    }

    #[test]
    fn missing_forma_binary_returns_actionable_error() {
        let tmp = tempfile::tempdir().unwrap();
        let out_glb = tmp.path().join("missing.glb");
        let err = run_bridge(
            "a = box(1, 1, 1)",
            EngineChoice::Forma,
            &out_glb,
            &PolishOptions::default(),
            None,
            &BridgeConfig {
                forma_bin: Some(PathBuf::from("/nonexistent/forma-bin-999")),
                forma_prefix_args: Vec::new(),
                strict: true,
            },
        )
        .unwrap_err();
        assert!(matches!(err, BridgeError::FormaNotInstalled));
    }
}
