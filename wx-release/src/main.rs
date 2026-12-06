//! `wx-release` — Pure-Rust WeChat Mini-Game official CLI / miniprogram-ci / OpenAPI release
//! automation binary (`crates/rlit_cli` contract v1).

mod error;
mod manual;
mod ops;

use clap::{Parser, Subcommand};
use error::Result;
use rlit_cli::{CommandSpec, Contract, Effects, Io};
use std::path::PathBuf;

static CONTRACT: Contract = Contract {
    tool: env!("CARGO_PKG_NAME"),
    version: env!("CARGO_PKG_VERSION"),
    commands: &[
        CommandSpec::new("manual-checklist", Effects::ReadOnly)
            .note("Outputs direct WeChat MP web-UI paths & pre-filled values for the manual gates (upload key + IP whitelist, filing, trial/audit/release)"),
        CommandSpec::new("env-check", Effects::ReadOnly)
            .io(&[("private_key", Io::InputFile)])
            .env(&["WX_APPID", "WX_APPSECRET", "WX_UPLOAD_KEY_PATH", "WX_DEVTOOLS_CLI", "WX_AUTHORIZER_TOKEN"])
            .note("Audits local WeChat DevTools CLI, miniprogram-ci, upload key, and OpenAPI token readiness"),
        CommandSpec::new("verify-release", Effects::ReadOnly)
            .io(&[("project_dir", Io::InputDir), ("screenshots_dir", Io::InputDir)])
            .note("Pre-upload hard gate: validates game.js/game.json/appid, 4MB main package & 30MB total package budgets, and optional 12-shot filing screenshot uniqueness & 60KB-5MB bounds"),
        CommandSpec::new("preview", Effects::External)
            .io(&[
                ("project_dir", Io::InputDir),
                ("private_key", Io::InputFile),
                ("qr_output", Io::OutputFile),
            ])
            .env(&["WX_APPID", "WX_UPLOAD_KEY_PATH", "WX_DEVTOOLS_CLI"])
            .note("Generates real-device preview QR image via official miniprogram-ci preview or WeChat DevTools CLI (supports --dry-run)"),
        CommandSpec::new("upload", Effects::External)
            .io(&[("project_dir", Io::InputDir), ("private_key", Io::InputFile)])
            .env(&["WX_APPID", "WX_UPLOAD_KEY_PATH", "WX_DEVTOOLS_CLI"])
            .note("Runs 4MB/30MB gate and uploads versioned Mini-Game build to WeChat MP Development Version via official miniprogram-ci or DevTools CLI (supports --dry-run)"),
        CommandSpec::new("sync-domains", Effects::External)
            .env(&["WX_APPID", "WX_APPSECRET", "WX_AUTHORIZER_TOKEN"])
            .note("Queries or updates Mini-Game legal server domains via official /wxa/modify_domain OpenAPI (supports --dry-run)"),
        CommandSpec::new("audit-status", Effects::ReadOnly)
            .env(&["WX_APPID", "WX_AUTHORIZER_TOKEN"])
            .note("Queries latest Mini-Game audit status via official OpenAPI (or emits MP Web-UI link in self-owned mode)"),
        CommandSpec::new("submit-audit", Effects::External)
            .env(&["WX_APPID", "WX_AUTHORIZER_TOKEN"])
            .note("Submits Mini-Game for audit via /wxa/submit_audit when WX_AUTHORIZER_TOKEN is present (guarded by --confirm), or cleanly hands off to MP Version Management URL"),
        CommandSpec::new("release", Effects::External)
            .env(&["WX_APPID", "WX_AUTHORIZER_TOKEN"])
            .note("Publishes approved Mini-Game via /wxa/release when WX_AUTHORIZER_TOKEN is present (guarded by --confirm), or cleanly hands off to MP Version Management URL"),
    ],
};

#[derive(Parser, Debug)]
#[command(
    name = "wx-release",
    version,
    about = "Pure-Rust WeChat Mini-Game official CLI / miniprogram-ci / OpenAPI release automation binary",
    long_about = "Automates WeChat Mini-Game release gating (4MB/30MB + filing screenshots), \
        real-device QR preview, versioned code upload via official miniprogram-ci / DevTools CLI, \
        domain sync, and third-party OpenAPI audit/release, with explicit MP web-UI handoff URLs."
)]
struct Cli {
    /// Output machine-readable r_lit CLI v1 JSON envelope.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Emit direct WeChat MP web-UI paths & pre-filled values for the manual gates.
    ManualChecklist {
        /// WeChat Mini-Game AppID (e.g. wx2b3b2801189e38cd).
        #[arg(long)]
        appid: String,
        /// Mini-Game display name (e.g. 阿努比斯之链).
        #[arg(long)]
        game_name: String,
        /// Monetization mode: iaa | iap | hybrid.
        #[arg(long, default_value = "iaa")]
        monetization: String,
        /// Whether the game requires online multiplayer (requires ICP filing before launch).
        #[arg(long)]
        online: bool,
    },

    /// Audit local WeChat DevTools CLI, miniprogram-ci, upload key, and OpenAPI readiness.
    EnvCheck {
        /// Optional explicit path to WeChat DevTools CLI.
        #[arg(long)]
        devtools_cli: Option<PathBuf>,
        /// Optional explicit path to private.<appid>.key upload key.
        #[arg(long)]
        private_key: Option<PathBuf>,
    },

    /// Hard pre-upload gate: validates game.json/appid, 4MB main / 30MB total budgets, and optional filing screenshots.
    VerifyRelease {
        /// WeChat Mini-Game project directory containing game.js and game.json.
        #[arg(long)]
        project_dir: PathBuf,
        /// Optional expected AppID to assert against project.config.json.
        #[arg(long)]
        expected_appid: Option<String>,
        /// Optional filing screenshots directory to audit uniqueness & 60KB-5MB bounds.
        #[arg(long)]
        screenshots_dir: Option<PathBuf>,
    },

    /// Generate real-device QR preview code via official miniprogram-ci or WeChat DevTools CLI.
    Preview {
        /// WeChat Mini-Game project directory.
        #[arg(long)]
        project_dir: PathBuf,
        /// Output image file for QR code.
        #[arg(long)]
        qr_output: PathBuf,
        /// WeChat Mini-Game AppID (optional if in WX_APPID or project.config.json).
        #[arg(long)]
        appid: Option<String>,
        /// Path to private.<appid>.key for headless miniprogram-ci.
        #[arg(long)]
        private_key: Option<PathBuf>,
        /// Preview note shown in WeChat client.
        #[arg(long, default_value = "titan-wall wx-release preview")]
        desc: String,
        /// CI robot index 1..30.
        #[arg(long, default_value_t = 1)]
        robot: u8,
        /// Optional explicit WeChat DevTools CLI path.
        #[arg(long)]
        devtools_cli: Option<PathBuf>,
        /// Preview assembled command without executing.
        #[arg(long)]
        dry_run: bool,
    },

    /// Run 4MB/30MB gate and upload versioned Mini-Game build to WeChat MP Development Version.
    Upload {
        /// WeChat Mini-Game project directory.
        #[arg(long)]
        project_dir: PathBuf,
        /// Release version string (e.g. 1.0.0).
        #[arg(long = "app-version")]
        app_version: String,
        /// Upload description shown in MP Version Management.
        #[arg(long, default_value = "titan-wall automated upload")]
        desc: String,
        /// WeChat Mini-Game AppID.
        #[arg(long)]
        appid: Option<String>,
        /// Path to private.<appid>.key for headless miniprogram-ci.
        #[arg(long)]
        private_key: Option<PathBuf>,
        /// CI robot index 1..30.
        #[arg(long, default_value_t = 1)]
        robot: u8,
        /// Optional explicit WeChat DevTools CLI path.
        #[arg(long)]
        devtools_cli: Option<PathBuf>,
        /// Skip pre-upload 4MB/30MB gate check.
        #[arg(long)]
        skip_gate: bool,
        /// Run gate & preview assembled upload command without uploading.
        #[arg(long)]
        dry_run: bool,
    },

    /// Query or update legal server domains via official /wxa/modify_domain OpenAPI.
    SyncDomains {
        /// Action: get | add | set.
        #[arg(long, default_value = "get")]
        action: String,
        /// Comma-separated HTTPS request domains.
        #[arg(long, default_value = "")]
        request_domains: String,
        /// Comma-separated WSS socket domains.
        #[arg(long, default_value = "")]
        ws_domains: String,
        /// Comma-separated HTTPS download domains.
        #[arg(long, default_value = "")]
        download_domains: String,
        /// Optional third-party authorizer_access_token (or env WX_AUTHORIZER_TOKEN).
        #[arg(long)]
        authorizer_token: Option<String>,
        /// Optional AppID (or env WX_APPID).
        #[arg(long)]
        appid: Option<String>,
        /// Optional AppSecret (or env WX_APPSECRET).
        #[arg(long)]
        appsecret: Option<String>,
        /// Preview payload without calling WeChat API.
        #[arg(long)]
        dry_run: bool,
    },

    /// Query latest audit status (third-party OpenAPI or self-owned MP handoff URL).
    AuditStatus {
        /// Optional third-party authorizer_access_token (or env WX_AUTHORIZER_TOKEN).
        #[arg(long)]
        authorizer_token: Option<String>,
        /// Optional AppID for manual handoff guidance.
        #[arg(long)]
        appid: Option<String>,
    },

    /// Submit Mini-Game for review via /wxa/submit_audit (third-party token) or emit MP handoff URL.
    SubmitAudit {
        /// Optional third-party authorizer_access_token (or env WX_AUTHORIZER_TOKEN).
        #[arg(long)]
        authorizer_token: Option<String>,
        /// Optional AppID.
        #[arg(long)]
        appid: Option<String>,
        /// Version description for reviewers.
        #[arg(long)]
        version_desc: Option<String>,
        /// Actually call /wxa/submit_audit (defaults to dry-run preflight without --confirm).
        #[arg(long)]
        confirm: bool,
    },

    /// Publish approved Mini-Game via /wxa/release (third-party token) or emit MP handoff URL.
    Release {
        /// Optional third-party authorizer_access_token (or env WX_AUTHORIZER_TOKEN).
        #[arg(long)]
        authorizer_token: Option<String>,
        /// Optional AppID.
        #[arg(long)]
        appid: Option<String>,
        /// Actually call /wxa/release (defaults to dry-run preflight without --confirm).
        #[arg(long)]
        confirm: bool,
    },
}

#[tokio::main]
async fn main() {
    let cli: Cli = CONTRACT.parse();
    let res = run_and_emit(cli).await;
    rlit_cli::finish(res, |e| e.kind());
}

async fn run_and_emit(cli: Cli) -> Result<()> {
    let json_mode = cli.json || rlit_cli::json_mode();
    let val = run(cli.command).await?;
    rlit_cli::set_data(&val);
    if !json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string())
        );
    }
    Ok(())
}

fn split_csv(s: &str) -> Vec<String> {
    s.split(',')
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect()
}

async fn run(cmd: Commands) -> Result<serde_json::Value> {
    match cmd {
        Commands::ManualChecklist {
            appid,
            game_name,
            monetization,
            online,
        } => {
            let rep = manual::build_wx_manual_checklist(&appid, &game_name, &monetization, online);
            Ok(serde_json::to_value(rep)?)
        }
        Commands::EnvCheck {
            devtools_cli,
            private_key,
        } => ops::op_env_check(devtools_cli.as_deref(), private_key.as_deref()).await,
        Commands::VerifyRelease {
            project_dir,
            expected_appid,
            screenshots_dir,
        } => {
            let rep = ops::op_verify_release(
                &project_dir,
                expected_appid.as_deref(),
                screenshots_dir.as_deref(),
            )?;
            Ok(serde_json::to_value(rep)?)
        }
        Commands::Preview {
            project_dir,
            qr_output,
            appid,
            private_key,
            desc,
            robot,
            devtools_cli,
            dry_run,
        } => {
            ops::op_preview(
                &project_dir,
                appid.as_deref(),
                private_key.as_deref(),
                &qr_output,
                &desc,
                robot,
                devtools_cli.as_deref(),
                dry_run,
            )
            .await
        }
        Commands::Upload {
            project_dir,
            app_version,
            desc,
            appid,
            private_key,
            robot,
            devtools_cli,
            skip_gate,
            dry_run,
        } => {
            ops::op_upload(
                &project_dir,
                appid.as_deref(),
                &app_version,
                &desc,
                private_key.as_deref(),
                robot,
                devtools_cli.as_deref(),
                skip_gate,
                dry_run,
            )
            .await
        }
        Commands::SyncDomains {
            action,
            request_domains,
            ws_domains,
            download_domains,
            authorizer_token,
            appid,
            appsecret,
            dry_run,
        } => {
            ops::op_sync_domains(
                &action,
                &split_csv(&request_domains),
                &split_csv(&ws_domains),
                &split_csv(&download_domains),
                authorizer_token.as_deref(),
                appid.as_deref(),
                appsecret.as_deref(),
                dry_run,
            )
            .await
        }
        Commands::AuditStatus {
            authorizer_token,
            appid,
        } => ops::op_audit_status(authorizer_token.as_deref(), appid.as_deref()).await,
        Commands::SubmitAudit {
            authorizer_token,
            appid,
            version_desc,
            confirm,
        } => {
            ops::op_submit_or_release(
                false,
                authorizer_token.as_deref(),
                appid.as_deref(),
                version_desc.as_deref(),
                confirm,
            )
            .await
        }
        Commands::Release {
            authorizer_token,
            appid,
            confirm,
        } => {
            ops::op_submit_or_release(
                true,
                authorizer_token.as_deref(),
                appid.as_deref(),
                None,
                confirm,
            )
            .await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn rlit_cli_contract_is_valid() {
        rlit_cli::check_contract(&CONTRACT, &Cli::command());
        let schema = rlit_cli::schema_for(&CONTRACT, &Cli::command());
        assert_eq!(schema["contract"], 1);
        assert_eq!(schema["tool"], "wx-release");
        assert_eq!(schema["commands"].as_array().map(|a| a.len()), Some(9));
    }

    #[test]
    fn manual_checklist_adapts_to_iaa_and_iap() {
        let iaa = manual::build_wx_manual_checklist("wx2b3b2801189e38cd", "阿努比斯之链", "iaa", false);
        assert_eq!(iaa.manual_gates.len(), 3);
        let iap = manual::build_wx_manual_checklist("wx2b3b2801189e38cd", "阿努比斯之链", "iap", true);
        assert_eq!(iap.manual_gates.len(), 4);
    }

    #[test]
    fn verify_release_enforces_4mb_main_pkg_and_subpackage_exclusion() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("game.js"), "console.log('ok');").unwrap();
        std::fs::write(
            dir.path().join("game.json"),
            r#"{"deviceOrientation":"portrait","subpackages":[{"name":"engine","root":"sub_engine"}]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("project.config.json"),
            r#"{"appid":"wx2b3b2801189e38cd","compileType":"game"}"#,
        )
        .unwrap();
        // Put 5MB inside subpackage -> main pkg stays tiny, total < 30MB -> PASS
        std::fs::create_dir_all(dir.path().join("sub_engine")).unwrap();
        std::fs::write(dir.path().join("sub_engine/big.pck"), vec![0u8; 5 * 1024 * 1024]).unwrap();

        let rep = ops::op_verify_release(dir.path(), Some("wx2b3b2801189e38cd"), None).unwrap();
        assert!(rep.ok, "errors: {:?}", rep.errors);
        assert!(rep.main_pkg_bytes < 1024 * 1024);
        assert!(rep.total_pkg_bytes > 5 * 1024 * 1024);

        // Wrong expected appid -> FAIL
        let rep_bad = ops::op_verify_release(dir.path(), Some("wx0000000000000000"), None).unwrap();
        assert!(!rep_bad.ok);
    }
}
