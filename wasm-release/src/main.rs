//! `wasm-release` — Multi-platform WASM Mini-Game release automation binary
//! (WeChat Mini-Game / Douyin Mini-Game / TikTok Mini Games; `crates/rlit_cli` v1).

mod error;
mod manual;
mod ops;
mod platform;

use clap::{Parser, Subcommand};
use error::Result;
use platform::WasmPlatform;
use rlit_cli::{CommandSpec, Contract, Effects, ErrorKind, Io};
use std::path::PathBuf;

static CONTRACT: Contract = Contract {
    tool: env!("CARGO_PKG_NAME"),
    version: env!("CARGO_PKG_VERSION"),
    commands: &[
        CommandSpec::new("manual-checklist", Effects::ReadOnly)
            .note("Lists platform-specific manual web-UI gates with direct portal URLs (WeChat / Douyin / TikTok) and automated CLI steps"),
        CommandSpec::new("env-check", Effects::ReadOnly)
            .env(&["WECHAT_DEVTOOLS_CLI", "WX_PRIVATE_KEY_PATH", "DOUYIN_DEVTOOLS_CLI", "DY_CLI_EMAIL"])
            .note("Checks official Mini-Game CLI & DevTools readiness for wx / dy / tiktok"),
        CommandSpec::new("verify-release", Effects::ReadOnly)
            .io(&[
                ("project_dir", Io::InputDir),
                ("screenshots_dir", Io::InputDir),
            ])
            .note("Pre-release hard gate: JS Bridge shell files, 4MiB/30MiB budget, iOS High-Performance flag, and optional filing screenshot SHA-256 uniqueness"),
        CommandSpec::new("preview", Effects::External)
            .io(&[
                ("project_dir", Io::InputDir),
                ("qr_output", Io::OutputFile),
            ])
            .env(&["WECHAT_DEVTOOLS_CLI", "WX_PRIVATE_KEY_PATH", "DOUYIN_DEVTOOLS_CLI"])
            .note("Generates real-device preview QR code via official WeChat/Douyin CLI (--dry-run supported)"),
        CommandSpec::new("upload", Effects::External)
            .io(&[("project_dir", Io::InputDir)])
            .env(&["WECHAT_DEVTOOLS_CLI", "WX_PRIVATE_KEY_PATH", "DOUYIN_DEVTOOLS_CLI"])
            .note("Uploads Development/Test build to WeChat MP / Douyin Open Platform (--dry-run / --confirm guarded)"),
        CommandSpec::new("sync-domains", Effects::ReadOnly)
            .note("Audits server/CDN/WebSocket domain allowlists for the target WASM Mini-Game platform"),
        CommandSpec::new("audit-status", Effects::ReadOnly)
            .note("Returns current audit status or direct portal URL handoff"),
        CommandSpec::new("submit-audit", Effects::External)
            .note("Submits build for platform review or returns explicit manual portal handoff"),
        CommandSpec::new("release", Effects::External)
            .note("Publishes approved build or returns explicit manual portal handoff"),
    ],
};

#[derive(Parser, Debug)]
#[command(
    name = "wasm-release",
    version,
    about = "Multi-platform WASM Mini-Game release CLI (WeChat / Douyin / TikTok) + manual portal handoff"
)]
struct Cli {
    /// Emit machine-readable r_lit CLI v1 JSON envelope.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Show mandatory manual web-portal gates + automated release pipeline for wx / dy / tiktok.
    ManualChecklist {
        /// Target platform: auto | wx | dy | tiktok.
        #[arg(long, default_value = "wx", value_name = "PLATFORM")]
        platform: String,
        /// Platform AppID (e.g. wx2b3b2801189e38cd or tta3e3d55e3d987cc802).
        #[arg(long, default_value = "", value_name = "APPID")]
        appid: String,
        /// Display name of the game.
        #[arg(long = "app-name", default_value = "Anubis Chain", value_name = "NAME")]
        app_name: String,
        /// Marketing version string (e.g. 1.0.0).
        #[arg(long = "app-version", default_value = "1.0.0", value_name = "VER")]
        app_version: String,
    },

    /// Check local CLI / DevTools / credentials readiness for the target platform.
    EnvCheck {
        /// Target platform: wx | dy | tiktok.
        #[arg(long, default_value = "wx", value_name = "PLATFORM")]
        platform: String,
    },

    /// Pre-release gate: JS Bridge shell files, 4MiB/30MiB budgets, iOS high-perf flag, and filing screenshots.
    VerifyRelease {
        /// Mini-Game package directory.
        #[arg(long = "project-dir", value_name = "DIR")]
        project_dir: PathBuf,
        /// Target platform: auto | wx | dy | tiktok (default auto-detects from shell files & appid).
        #[arg(long, default_value = "auto", value_name = "PLATFORM")]
        platform: String,
        /// Optional filing screenshots directory for SHA-256 uniqueness & 60KB-5MB bounds check.
        #[arg(long = "screenshots-dir", value_name = "DIR")]
        screenshots_dir: Option<PathBuf>,
        /// Enforce strict production checks (requires assembled godot.wasm.br).
        #[arg(long = "strict-prod")]
        strict_prod: bool,
    },

    /// Generate real-device preview QR via official platform CLI.
    Preview {
        /// Mini-Game package directory.
        #[arg(long = "project-dir", value_name = "DIR")]
        project_dir: PathBuf,
        /// Target platform: auto | wx | dy | tiktok.
        #[arg(long, default_value = "auto", value_name = "PLATFORM")]
        platform: String,
        /// Optional AppID override.
        #[arg(long, value_name = "APPID")]
        appid: Option<String>,
        /// Version label.
        #[arg(long = "app-version", default_value = "1.0.0", value_name = "VER")]
        app_version: String,
        /// Preview description.
        #[arg(long, default_value = "Preview build", value_name = "DESC")]
        desc: String,
        /// Optional QR output PNG path.
        #[arg(long = "qr-output", value_name = "FILE")]
        qr_output: Option<PathBuf>,
        /// Dry-run without invoking external CLI.
        #[arg(long = "dry-run")]
        dry_run: bool,
    },

    /// Upload Development/Test build via official platform CLI (requires --confirm or --dry-run).
    Upload {
        /// Mini-Game package directory.
        #[arg(long = "project-dir", value_name = "DIR")]
        project_dir: PathBuf,
        /// Target platform: auto | wx | dy | tiktok.
        #[arg(long, default_value = "auto", value_name = "PLATFORM")]
        platform: String,
        /// Optional AppID override.
        #[arg(long, value_name = "APPID")]
        appid: Option<String>,
        /// Release version string.
        #[arg(long = "app-version", default_value = "1.0.0", value_name = "VER")]
        app_version: String,
        /// Release notes / upload description.
        #[arg(long, default_value = "Release build", value_name = "DESC")]
        desc: String,
        /// Dry-run without uploading.
        #[arg(long = "dry-run")]
        dry_run: bool,
        /// Confirm live upload.
        #[arg(long)]
        confirm: bool,
    },

    /// Audit server / CDN / WebSocket domain allowlists for the target platform.
    SyncDomains {
        /// Target platform: wx | dy | tiktok.
        #[arg(long, default_value = "wx", value_name = "PLATFORM")]
        platform: String,
        /// Optional request domains (repeatable).
        #[arg(long = "request-domain", value_name = "URL")]
        request_domains: Vec<String>,
        /// Optional WebSocket domains (repeatable).
        #[arg(long = "ws-domain", value_name = "URL")]
        ws_domains: Vec<String>,
    },

    /// Check audit status or output direct portal handoff link.
    AuditStatus {
        /// Target platform: wx | dy | tiktok.
        #[arg(long, default_value = "wx", value_name = "PLATFORM")]
        platform: String,
        /// AppID.
        #[arg(long, default_value = "", value_name = "APPID")]
        appid: String,
        /// Version string.
        #[arg(long = "app-version", default_value = "1.0.0", value_name = "VER")]
        app_version: String,
    },

    /// Submit build for review (Douyin supports `tma audit`; WeChat/TikTok return manual portal handoff).
    SubmitAudit {
        /// Target platform: wx | dy | tiktok.
        #[arg(long, default_value = "wx", value_name = "PLATFORM")]
        platform: String,
        /// AppID.
        #[arg(long, default_value = "", value_name = "APPID")]
        appid: String,
        /// Version string.
        #[arg(long = "app-version", default_value = "1.0.0", value_name = "VER")]
        app_version: String,
        /// Douyin target host apps (e.g. douyin or douyin,toutiao).
        #[arg(long, default_value = "douyin", value_name = "HOSTS")]
        host: String,
        /// Auto-publish after Douyin audit passes.
        #[arg(long = "auto-publish")]
        auto_publish: bool,
        /// Dry-run without submitting.
        #[arg(long = "dry-run")]
        dry_run: bool,
        /// Confirm live submission.
        #[arg(long)]
        confirm: bool,
    },

    /// Publish approved version or output explicit manual portal handoff.
    Release {
        /// Target platform: wx | dy | tiktok.
        #[arg(long, default_value = "wx", value_name = "PLATFORM")]
        platform: String,
        /// AppID.
        #[arg(long, default_value = "", value_name = "APPID")]
        appid: String,
        /// Version string.
        #[arg(long = "app-version", default_value = "1.0.0", value_name = "VER")]
        app_version: String,
    },
}

#[tokio::main]
async fn main() {
    let cli: Cli = CONTRACT.parse();
    let res = run(cli).await;
    rlit_cli::finish(res, |e| e.kind());
}

async fn run(cli: Cli) -> Result<()> {
    let json_mode = cli.json;
    match cli.cmd {
        Cmd::ManualChecklist {
            platform,
            appid,
            app_name,
            app_version,
        } => {
            let p = WasmPlatform::parse_or_detect(&platform, None, Some(&appid));
            let rep = manual::build_manual_checklist(p, &appid, &app_name, &app_version);
            rlit_cli::set_data(&rep);
            if !json_mode {
                println!("[wasm-release manual-checklist] {} ({})", rep.platform_label, rep.appid);
                println!("  架构: {}", rep.bridge_architecture);
                for g in &rep.manual_gates {
                    println!("  [人工] {} -> {}", g.title, g.portal_url);
                }
            }
            Ok(())
        }
        Cmd::EnvCheck { platform } => {
            let p = WasmPlatform::parse_or_detect(&platform, None, None);
            let rep = ops::run_env_check(p);
            rlit_cli::set_data(&rep);
            if !json_mode {
                println!(
                    "[wasm-release env-check] {} node={} primary_cli={} devtools={}",
                    rep.platform_label,
                    rep.node_available,
                    rep.primary_cli_available,
                    rep.devtools_cli_available
                );
            }
            Ok(())
        }
        Cmd::VerifyRelease {
            project_dir,
            platform,
            screenshots_dir,
            strict_prod,
        } => {
            let rep = ops::run_verify_release(
                &project_dir,
                &platform,
                screenshots_dir.as_deref(),
                strict_prod,
            )?;
            for w in &rep.warnings {
                rlit_cli::warn(w.clone());
            }
            rlit_cli::set_data(&rep);
            if !json_mode {
                println!(
                    "[wasm-release verify-release] [{}] {} -> {} (main={:.2}MiB, total={:.2}MiB, shots={}/{})",
                    rep.platform_label,
                    rep.project_dir,
                    if rep.ok { "PASS" } else { "FAIL" },
                    rep.main_mb,
                    rep.total_mb,
                    rep.shots_unique,
                    rep.shots_checked
                );
                for p in &rep.passed {
                    println!("  ✓ {p}");
                }
                for w in &rep.warnings {
                    println!("  ⚠ {w}");
                }
                for e in &rep.errors {
                    eprintln!("  ✗ {e}");
                }
            }
            if !rep.ok {
                rlit_cli::set_failure_code(
                    ErrorKind::Input,
                    "release_gate_failed",
                    rep.errors.join("; "),
                );
            }
            Ok(())
        }
        Cmd::Preview {
            project_dir,
            platform,
            appid,
            app_version,
            desc,
            qr_output,
            dry_run,
        } => {
            let p = WasmPlatform::parse_or_detect(&platform, Some(&project_dir), appid.as_deref());
            let val = ops::run_preview_or_upload(
                "preview",
                p,
                &project_dir,
                appid.as_deref(),
                &app_version,
                &desc,
                qr_output.as_deref(),
                dry_run,
                true,
            )
            .await?;
            rlit_cli::set_data(&val);
            if !json_mode {
                println!("[wasm-release preview] [{}] mode={}", p.label(), val["mode"]);
            }
            Ok(())
        }
        Cmd::Upload {
            project_dir,
            platform,
            appid,
            app_version,
            desc,
            dry_run,
            confirm,
        } => {
            let p = WasmPlatform::parse_or_detect(&platform, Some(&project_dir), appid.as_deref());
            let val = ops::run_preview_or_upload(
                "upload",
                p,
                &project_dir,
                appid.as_deref(),
                &app_version,
                &desc,
                None,
                dry_run,
                confirm,
            )
            .await?;
            rlit_cli::set_data(&val);
            if !json_mode {
                println!("[wasm-release upload] [{}] mode={}", p.label(), val["mode"]);
            }
            Ok(())
        }
        Cmd::SyncDomains {
            platform,
            request_domains,
            ws_domains,
        } => {
            let p = WasmPlatform::parse_or_detect(&platform, None, None);
            let val = ops::build_domain_audit(p, &request_domains, &ws_domains);
            rlit_cli::set_data(&val);
            if !json_mode {
                println!("[wasm-release sync-domains] [{}] portal={}", p.label(), p.portal_url());
            }
            Ok(())
        }
        Cmd::AuditStatus {
            platform,
            appid,
            app_version,
        } => {
            let p = WasmPlatform::parse_or_detect(&platform, None, Some(&appid));
            let val = ops::build_portal_handoff("audit-status", p, &appid, &app_version);
            rlit_cli::set_data(&val);
            Ok(())
        }
        Cmd::SubmitAudit {
            platform,
            appid,
            app_version,
            host,
            auto_publish,
            dry_run,
            confirm,
        } => {
            let p = WasmPlatform::parse_or_detect(&platform, None, Some(&appid));
            let val = ops::run_submit_audit(
                p,
                &appid,
                &app_version,
                &host,
                auto_publish,
                dry_run,
                confirm,
            )
            .await?;
            rlit_cli::set_data(&val);
            if !json_mode {
                println!(
                    "[wasm-release submit-audit] [{}] mode={}",
                    p.label(),
                    val["mode"]
                );
            }
            Ok(())
        }
        Cmd::Release {
            platform,
            appid,
            app_version,
        } => {
            let p = WasmPlatform::parse_or_detect(&platform, None, Some(&appid));
            let val = ops::build_portal_handoff("release", p, &appid, &app_version);
            rlit_cli::set_data(&val);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rlit_cli_contract_matches_clap() {
        use clap::CommandFactory;
        let errs = rlit_cli::check_contract(&CONTRACT, &Cli::command());
        assert!(errs.is_empty(), "contract mismatch: {errs:?}");
    }

    #[test]
    fn platform_auto_detects_dy_and_wx_from_appid_and_files() {
        assert_eq!(
            WasmPlatform::parse_or_detect("auto", None, Some("tta3e3d55e3d987cc802")),
            WasmPlatform::Dy
        );
        assert_eq!(
            WasmPlatform::parse_or_detect("auto", None, Some("wx2b3b2801189e38cd")),
            WasmPlatform::Wx
        );
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("godot-dy-shim.js"), "// dy").unwrap();
        assert_eq!(
            WasmPlatform::parse_or_detect("auto", Some(dir.path()), None),
            WasmPlatform::Dy
        );
    }

    #[test]
    fn manual_checklist_covers_wx_dy_and_tiktok() {
        let wx = manual::build_manual_checklist(WasmPlatform::Wx, "wx123", "Test", "1.0.0");
        assert!(wx.bridge_architecture.contains("无传统二进制 SDK"));
        assert_eq!(wx.manual_gates.len(), 3);
        let dy = manual::build_manual_checklist(WasmPlatform::Dy, "tt123", "Test", "1.0.0");
        assert_eq!(dy.channel_code, "dy_minigame");
        assert!(dy.manual_gates[0].portal_url.contains("open-douyin.com"));
        let tt = manual::build_manual_checklist(WasmPlatform::Tiktok, "tt999", "Test", "1.0.0");
        assert_eq!(tt.channel_code, "tiktok_minigame");
    }
}
