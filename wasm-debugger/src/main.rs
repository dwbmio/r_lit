//! `wasm-debugger` — Unified WASM / WeChat Mini-Game package gate, log collector,
//! smoke checker, and real-device debugging binary (`crates/rlit_cli` contract v1).

mod device;
mod error;
mod log_server;
mod package_check;
mod pck_check;
mod smoke;
mod wasm_check;

use clap::{Parser, Subcommand};
use error::Result;
use rlit_cli::{CommandSpec, Contract, Effects, ErrorKind, Io};
use std::path::PathBuf;

static CONTRACT: Contract = Contract {
    tool: env!("CARGO_PKG_NAME"),
    version: env!("CARGO_PKG_VERSION"),
    commands: &[
        CommandSpec::new("verify-package", Effects::ReadOnly)
            .io(&[
                ("pkg_dir", Io::InputDir),
                ("hotupdate_dir", Io::InputDir),
            ])
            .note("Static release gate for WeChat Mini-Game / WASM packages (files, requires, size limits, WASM, PCK, hot-update manifest)"),
        CommandSpec::new("verify-wasm", Effects::ReadOnly)
            .io(&[("file", Io::InputFile)])
            .note("Native Brotli + WASM game marker, prod-clean, and Memory section limits check"),
        CommandSpec::new("verify-pck", Effects::ReadOnly)
            .io(&[("file", Io::InputFile)])
            .note("Native Brotli + Godot GDPC format-3 and rust.gdextension strip verification"),
        CommandSpec::new("log-server", Effects::External)
            .io(&[("output_log", Io::OutputFile)])
            .note("HTTP log collector on 9421 for DevTools & LAN real devices (--duration-secs 0 blocks until Ctrl-C)"),
        CommandSpec::new("smoke-check", Effects::External)
            .io(&[("log_file", Io::InputFile)])
            .note("Evaluates boot markers, game-ready endpoints, error budget, and [memprobe] snapshots"),
        CommandSpec::new("device-debug", Effects::External)
            .io(&[
                ("qr_output", Io::OutputFile),
                ("log_file", Io::InputFile),
            ])
            .env(&["WECHAT_DEVTOOLS_CLI", "WECHAT_DEVTOOLS_CLI_TOKEN"])
            .note("Drives WeChat DevTools CLI (preview/auto-preview/reload/open/auto/upload) and real-device [memprobe] analysis"),
    ],
};

#[derive(Parser, Debug)]
#[command(
    name = "wasm-debugger",
    version,
    about = "Unified WASM / WeChat Mini-Game package gate, log collector, smoke checker, and real-device debugger",
    long_about = "Pure-Rust single binary replacing scattered JS/Shell scripts for WASM & WeChat Mini-Game \
        package verification, DevTools/LAN log collection, boot smoke checking, and real-device preview/debug."
)]
struct Cli {
    /// Output machine-readable r_lit CLI v1 JSON envelope.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Static release gate for a WeChat Mini-Game / WASM package directory.
    VerifyPackage {
        /// Assembled package directory (contains game.js, subpkg_engine, subpkg_data).
        #[arg(long = "pkg-dir", value_name = "DIR")]
        pkg_dir: PathBuf,
        /// Target game identifier (zuma / tung / racing / down100 / emoji / classroom / busy-bus).
        #[arg(long, value_name = "GAME")]
        game: String,
        /// Target WASM Mini-Game platform (auto / wx / dy / tiktok; default auto-detects from shell files & appid).
        #[arg(long, default_value = "auto", value_name = "PLATFORM")]
        platform: String,
        /// Optional hot-update output directory (contains manifest.json + index.bin.br).
        #[arg(long = "hotupdate-dir", value_name = "DIR")]
        hotupdate_dir: Option<PathBuf>,
        /// Enable strict production checks (ARCRATE_PROD_CLEAN=1, zero dev-tools symbols, no placeholders).
        #[arg(long)]
        prod: bool,
        /// Require ARCRATE_OFFLINE_ONLY=1 in WASM binary.
        #[arg(long = "expect-offline")]
        expect_offline: bool,
        /// Optional first-launch total download budget in MiB (default 8.5).
        #[arg(long = "first-launch-max-mib", value_name = "MIB")]
        first_launch_max_mib: Option<f64>,
    },

    /// Verify godot.wasm / godot.wasm.br game marker, Memory section, and prod cleanliness.
    VerifyWasm {
        /// Path to godot.wasm or godot.wasm.br.
        #[arg(long, value_name = "FILE")]
        file: PathBuf,
        /// Expected game identifier.
        #[arg(long, value_name = "GAME")]
        game: String,
        /// Optional custom ASCII marker overriding the built-in game marker table.
        #[arg(long, value_name = "TEXT")]
        marker: Option<String>,
        /// Require ARCRATE_OFFLINE_ONLY=1.
        #[arg(long = "expect-offline")]
        expect_offline: bool,
        /// Fail if MJDebugHud / ARCRATE_DEV_TOOLS=1 symbols exist.
        #[arg(long = "forbid-dev-tools")]
        forbid_dev_tools: bool,
        /// Require ARCRATE_PROD_CLEAN=1.
        #[arg(long = "expect-prod-clean")]
        expect_prod_clean: bool,
    },

    /// Verify Godot PCK (index.pck / index.bin.br) is GDPC format-3 with no rust.gdextension.
    VerifyPck {
        /// Path to index.pck or index.bin.br.
        #[arg(long, value_name = "FILE")]
        file: PathBuf,
        /// Optional compressed file size limit in MiB.
        #[arg(long = "max-br-mib", value_name = "MIB")]
        max_br_mib: Option<f64>,
        /// Optional decompressed PCK size limit in MiB (MEMFS footprint).
        #[arg(long = "max-raw-mib", value_name = "MIB")]
        max_raw_mib: Option<f64>,
    },

    /// Start the HTTP console log collector (default 127.0.0.1:9421; --allow-lan for real devices).
    LogServer {
        /// Port to listen on (default 9421).
        #[arg(long, default_value_t = 9421, value_name = "PORT")]
        port: u16,
        /// Bind 0.0.0.0 so real devices on the same LAN can push logs directly.
        #[arg(long = "allow-lan")]
        allow_lan: bool,
        /// Bounded capture window in seconds (0 = run until Ctrl-C).
        #[arg(long = "duration-secs", default_value_t = 0, value_name = "SECS")]
        duration_secs: u64,
        /// Optional JSONL file path to dump captured log entries on exit.
        #[arg(long = "output-log", value_name = "FILE")]
        output_log: Option<PathBuf>,
    },

    /// Evaluate runtime boot markers, game endpoints, error count, and [memprobe] metrics.
    SmokeCheck {
        /// Target game identifier.
        #[arg(long, value_name = "GAME")]
        game: String,
        /// log-server port (default 9421).
        #[arg(long, default_value_t = 9421, value_name = "PORT")]
        port: u16,
        /// log-server host (default 127.0.0.1).
        #[arg(long, default_value = "127.0.0.1", value_name = "HOST")]
        host: String,
        /// Number of recent entries to fetch from log-server.
        #[arg(long, default_value_t = 1000, value_name = "N")]
        tail: usize,
        /// Optional local log file for offline evaluation instead of querying HTTP log-server.
        #[arg(long = "log-file", value_name = "FILE")]
        log_file: Option<PathBuf>,
        /// Additional required markers (repeatable).
        #[arg(long, value_name = "MARKER")]
        extra: Vec<String>,
        /// Maximum allowed error entries (default 0).
        #[arg(long = "max-errors", default_value_t = 0, value_name = "N")]
        max_errors: usize,
    },

    /// Drive WeChat DevTools real-device preview/debug CLI or analyze [memprobe] snapshots.
    DeviceDebug {
        /// Action: preview | auto-preview | reload | open | auto | upload | probe-mem.
        #[arg(long, value_name = "ACTION")]
        action: String,
        /// WeChat Mini-Game project directory (optional for probe-mem).
        #[arg(long = "project-dir", value_name = "DIR")]
        project_dir: Option<PathBuf>,
        /// Explicit WeChat DevTools CLI binary path (overrides auto-detection).
        #[arg(long = "cli-bin", value_name = "PATH")]
        cli_bin: Option<String>,
        /// Output PNG path for the preview QR code (recorded as an artifact).
        #[arg(long = "qr-output", value_name = "FILE")]
        qr_output: Option<PathBuf>,
        /// Automation WebSocket port for `auto` action (default 9420).
        #[arg(long = "auto-port", default_value_t = 9420, value_name = "PORT")]
        auto_port: u16,
        /// Release version string for `upload` action (e.g. 1.4.0).
        #[arg(long, value_name = "VER")]
        version: Option<String>,
        /// Description text for `preview` / `upload`.
        #[arg(long, value_name = "TEXT")]
        desc: Option<String>,
        /// log-server port for `probe-mem` action (default 9421).
        #[arg(long = "log-port", default_value_t = 9421, value_name = "PORT")]
        log_port: u16,
        /// Optional local log file for `probe-mem` action.
        #[arg(long = "log-file", value_name = "FILE")]
        log_file: Option<PathBuf>,
    },
}

#[tokio::main]
async fn main() {
    let cli: Cli = CONTRACT.parse();
    let res = run(cli).await;
    rlit_cli::finish(res, |e| e.kind());
}

async fn run(cli: Cli) -> Result<()> {
    let json_mode = rlit_cli::json_mode();
    match cli.cmd {
        Cmd::VerifyWasm {
            file,
            game,
            marker,
            expect_offline,
            forbid_dev_tools,
            expect_prod_clean,
        } => {
            let rep = wasm_check::verify_wasm_file(
                &file,
                &game,
                marker.as_deref(),
                expect_offline,
                forbid_dev_tools,
                expect_prod_clean,
            )?;
            for w in &rep.warnings {
                rlit_cli::warn(w.clone());
            }
            rlit_cli::set_data(&rep);
            if !json_mode {
                println!(
                    "[wasm-debugger verify-wasm] {} expect={} -> {}",
                    rep.file,
                    rep.expected_game,
                    if rep.ok() { "OK" } else { "FAIL" }
                );
                if let Some(ref m) = rep.memory {
                    println!(
                        "  memory: initial={}p ({:.1} MiB), max={:?}p ({:?} MiB)",
                        m.initial_pages, m.initial_mib, m.max_pages, m.max_mib
                    );
                }
                for w in &rep.warnings {
                    println!("  ⚠ {w}");
                }
                for e in &rep.errors {
                    eprintln!("  ✗ {e}");
                }
            }
            if !rep.ok() {
                rlit_cli::set_failure_code(
                    ErrorKind::Input,
                    "wasm_check_failed",
                    rep.errors.join("; "),
                );
            }
            Ok(())
        }
        Cmd::VerifyPck {
            file,
            max_br_mib,
            max_raw_mib,
        } => {
            let rep = pck_check::verify_pck_file(&file, max_br_mib, max_raw_mib)?;
            for w in &rep.warnings {
                rlit_cli::warn(w.clone());
            }
            rlit_cli::set_data(&rep);
            if !json_mode {
                println!(
                    "[wasm-debugger verify-pck] {} -> {} (magic={}, format={}, entries={}, raw={} B)",
                    rep.file,
                    if rep.ok() { "OK" } else { "FAIL" },
                    rep.magic,
                    rep.pack_format,
                    rep.entry_count,
                    rep.raw_bytes
                );
                for e in &rep.errors {
                    eprintln!("  ✗ {e}");
                }
            }
            if !rep.ok() {
                rlit_cli::set_failure_code(
                    ErrorKind::Input,
                    "pck_check_failed",
                    rep.errors.join("; "),
                );
            }
            Ok(())
        }
        Cmd::VerifyPackage {
            pkg_dir,
            game,
            platform,
            hotupdate_dir,
            prod,
            expect_offline,
            first_launch_max_mib,
        } => {
            let rep = package_check::verify_wx_package(
                &pkg_dir,
                &game,
                &platform,
                hotupdate_dir.as_deref(),
                prod,
                expect_offline,
                first_launch_max_mib,
            )?;
            for w in &rep.warnings {
                rlit_cli::warn(w.clone());
            }
            rlit_cli::set_data(&rep);
            if !json_mode {
                println!(
                    "[wasm-debugger verify-package] [{}] {} game={} ({}) -> {}",
                    rep.platform_label,
                    rep.pkg_dir,
                    rep.game,
                    if rep.prod_mode { "PROD" } else { "dev" },
                    if rep.ok() { "PASS" } else { "FAIL" }
                );
                for p in &rep.passed_checks {
                    println!("  ✓ {p}");
                }
                for w in &rep.warnings {
                    println!("  ⚠ {w}");
                }
                for e in &rep.errors {
                    eprintln!("  ✗ {e}");
                }
            }
            if !rep.ok() {
                rlit_cli::set_failure_code(
                    ErrorKind::Input,
                    "package_check_failed",
                    rep.errors.join("; "),
                );
            }
            Ok(())
        }
        Cmd::LogServer {
            port,
            allow_lan,
            duration_secs,
            output_log,
        } => {
            let summary = log_server::run_log_server(
                port,
                allow_lan,
                duration_secs,
                output_log.as_deref(),
                json_mode,
            )
            .await?;
            if let Some(ref p) = output_log {
                rlit_cli::add_artifact(p, "log");
            }
            rlit_cli::set_data(&summary);
            if !json_mode {
                println!(
                    "[wasm-debugger log-server] stopped: logs={}, errors={}, warns={}, memSnapshots={}",
                    summary.log_count,
                    summary.error_count,
                    summary.warn_count,
                    summary.mem_snapshots_count
                );
            }
            Ok(())
        }
        Cmd::SmokeCheck {
            game,
            port,
            host,
            tail,
            log_file,
            extra,
            max_errors,
        } => {
            let (src, entries) = if let Some(ref lf) = log_file {
                smoke::load_log_file_entries(lf)?
            } else {
                smoke::fetch_recent_entries(&host, port, tail).await?
            };
            let rep = smoke::evaluate_smoke_lines(&src, &game, &entries, &extra, max_errors)?;
            for w in &rep.warnings {
                rlit_cli::warn(w.clone());
            }
            rlit_cli::set_data(&rep);
            if !json_mode {
                println!(
                    "[wasm-debugger smoke-check] game={} source={} -> {} (lines={}, errors={})",
                    rep.game,
                    rep.source,
                    if rep.ok() { "PASS" } else { "FAIL" },
                    rep.last_boot_lines,
                    rep.error_count
                );
                for m in rep.core_markers.iter().chain(rep.final_markers.iter()) {
                    println!("  {} {}", if m.matched { "✓" } else { "✗" }, m.marker);
                }
                println!(
                    "  [memprobe] verdict={} samples={} peak={:?}MiB p95={:?}ms warn={}",
                    rep.mem_probe.verdict,
                    rep.mem_probe.samples,
                    rep.mem_probe.peak_heap_mib,
                    rep.mem_probe.worst_p95_ms,
                    rep.mem_probe.mem_warnings
                );
                for e in &rep.errors {
                    eprintln!("  ✗ {e}");
                }
            }
            if !rep.ok() {
                rlit_cli::set_failure_code(
                    ErrorKind::Input,
                    "smoke_check_failed",
                    rep.errors.join("; "),
                );
            }
            Ok(())
        }
        Cmd::DeviceDebug {
            action,
            project_dir,
            cli_bin,
            qr_output,
            auto_port,
            version,
            desc,
            log_port,
            log_file,
        } => {
            let rep = device::run_device_debug(
                &action,
                project_dir.as_deref(),
                cli_bin.as_deref(),
                qr_output.as_deref(),
                auto_port,
                version.as_deref(),
                desc.as_deref(),
                log_port,
                log_file.as_deref(),
            )
            .await?;
            if let Some(ref qr) = qr_output {
                rlit_cli::add_artifact(qr, "qr-code");
            }
            rlit_cli::set_data(&rep);
            if !json_mode {
                println!(
                    "[wasm-debugger device-debug] action={} -> {}",
                    rep.action,
                    if rep.ok() { "OK" } else { "FAIL" }
                );
                if !rep.stdout.trim().is_empty() {
                    println!("{}", rep.stdout.trim());
                }
                if let Some(ref m) = rep.mem_probe {
                    println!(
                        "  [memprobe] verdict={} samples={} peak={:?}MiB grows={:?} p95={:?}ms warn={}",
                        m.verdict,
                        m.samples,
                        m.peak_heap_mib,
                        m.max_grows,
                        m.worst_p95_ms,
                        m.mem_warnings
                    );
                    for n in &m.notes {
                        println!("  - {n}");
                    }
                }
                for e in &rep.errors {
                    eprintln!("  ✗ {e}");
                }
            }
            if !rep.ok() {
                rlit_cli::set_failure_code(
                    ErrorKind::External,
                    "device_debug_failed",
                    rep.errors.join("; "),
                );
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn rlit_cli_contract_matches_clap_definition() {
        rlit_cli::check_contract(&CONTRACT, &Cli::command());
        let schema = rlit_cli::schema_for(&CONTRACT, &Cli::command());
        assert_eq!(schema["contract"], 1);
        assert_eq!(schema["tool"], "wasm-debugger");
        assert_eq!(schema["commands"].as_array().map(|a| a.len()), Some(6));
    }
}
