//! `ios-debugger` — Unified iOS signing asset inspector, Xcode/IPA App Store release gate,
//! Mach-O/staticlib verifier, real-device build/install/launch driver, and log smoke checker
//! (`crates/rlit_cli` contract v1).

mod binary_check;
mod devices;
mod error;
mod export_check;
mod profile;
mod signing;
mod smoke;
mod upload;

use clap::{Parser, Subcommand};
use error::Result;
use rlit_cli::{CommandSpec, Contract, Effects, ErrorKind, Io};
use std::path::PathBuf;

static CONTRACT: Contract = Contract {
    tool: env!("CARGO_PKG_NAME"),
    version: env!("CARGO_PKG_VERSION"),
    commands: &[
        CommandSpec::new("inspect-signing", Effects::ReadOnly)
            .io(&[
                ("profile", Io::InputFile),
                ("cert", Io::InputFile),
                ("p12", Io::InputFile),
            ])
            .env(&["IOS_DIST_P12_PASSWORD"])
            .note("Headless parser & SHA-256 validator for .mobileprovision, .cer, .p12, and local macOS Keychain identities/WWDR G3"),
        CommandSpec::new("verify-export", Effects::ReadOnly)
            .io(&[
                ("export_dir", Io::InputDir),
                ("ipa", Io::InputFile),
            ])
            .note("Static & App Store compliance gate for Godot iOS .export/ios directories and .ipa archives (Info.plist, PrivacyInfo, SIWA, PCK env, prod-clean)"),
        CommandSpec::new("verify-binary", Effects::ReadOnly)
            .io(&[("path", Io::InputFile)])
            .note("Verifies iOS .a / Mach-O / .app / .xcarchive arm64 slice, linked frameworks, and ARCRATE_PROD_CLEAN / zero dev-tools symbols"),
        CommandSpec::new("devices", Effects::ReadOnly)
            .io(&[("profile", Io::InputFile)])
            .env(&["DEVELOPER_DIR"])
            .note("Lists Xcode SDKs/iOS runtimes and connected physical iOS devices with Developer Mode & provisioning profile UDID checks"),
        CommandSpec::new("device-debug", Effects::External)
            .io(&[
                ("project", Io::InputDir),
                ("app", Io::InputDir),
            ])
            .env(&["DEVELOPER_DIR"])
            .note("Drives xcodebuild + xcrun devicectl (build | install | launch | run, with optional --env KEY=VAL) on connected physical iOS devices"),
        CommandSpec::new("smoke-check", Effects::ReadOnly)
            .io(&[("log_file", Io::InputFile)])
            .note("Evaluates captured iOS runtime logs against Godot/game boot markers and error budget"),
        CommandSpec::new("profile", Effects::External)
            .io(&[
                ("app", Io::InputDir),
                ("output_dir", Io::OutputDir),
            ])
            .env(&["DEVELOPER_DIR"])
            .note("[Godot Only for --touch-script / --autoplay-level / --skip-*] Runs real-device Instruments profiling (xctrace Time Profiler + Activity Monitor) with optional Godot dev-tools DevTouchDriver script injection; rejects prod-clean binaries when touch replay is enabled"),
        CommandSpec::new("upload-appstore", Effects::External)
            .io(&[
                ("ipa", Io::InputFile),
                ("p8_file", Io::InputFile),
            ])
            .env(&[
                "DEVELOPER_DIR",
                "ASC_API_KEY_ID",
                "ASC_API_ISSUER_ID",
                "ASC_API_KEY_PATH",
                "APPLE_ID",
                "APPLE_APP_SPECIFIC_PASSWORD",
            ])
            .note("Replaces GUI Transporter: runs local prod IPA gate + xcrun altool (validate | upload | status | list-apps | dry-run) to TestFlight / App Store Connect"),
    ],
};

#[derive(Parser, Debug)]
#[command(
    name = "ios-debugger",
    version,
    about = "Unified iOS signing inspector, App Store export/IPA gate, binary verifier, and real-device debugger",
    long_about = "Pure-Rust single binary converging iOS signing validation (.mobileprovision/.cer/.p12), \
        App Store export/IPA release gating, Mach-O/staticlib checks, real-device build/install/launch, \
        and iOS runtime smoke checking under the r_lit CLI v1 contract."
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
    /// Inspect and verify .mobileprovision, .cer, .p12, and local macOS Keychain signing identities.
    InspectSigning {
        /// Path to a .mobileprovision file.
        #[arg(long, value_name = "FILE")]
        profile: Option<PathBuf>,
        /// Path to a DER .cer certificate file.
        #[arg(long, value_name = "FILE")]
        cert: Option<PathBuf>,
        /// Path to a PKCS#12 .p12 archive.
        #[arg(long, value_name = "FILE")]
        p12: Option<PathBuf>,
        /// Environment variable holding the .p12 password (default IOS_DIST_P12_PASSWORD).
        #[arg(long = "p12-password-env", value_name = "ENV")]
        p12_password_env: Option<String>,
        /// Expected Bundle ID (e.g. com.gamescilite.g.anubischain).
        #[arg(long = "expected-bundle-id", value_name = "BUNDLE_ID")]
        expected_bundle_id: Option<String>,
        /// Expected Apple Team ID (e.g. 2YEYYJX2ER).
        #[arg(long = "expected-team-id", value_name = "TEAM_ID")]
        expected_team_id: Option<String>,
        /// Expected profile kind: development | ad-hoc | app-store | enterprise.
        #[arg(long = "expected-kind", value_name = "KIND")]
        expected_kind: Option<String>,
        /// Expected certificate SHA-256 fingerprint (colon or raw hex, case-insensitive).
        #[arg(long = "expected-cert-sha256", value_name = "SHA256")]
        expected_cert_sha256: Option<String>,
        /// Require com.apple.developer.applesignin=['Default'] in profile entitlements.
        #[arg(long = "require-apple-signin")]
        require_apple_signin: bool,
        /// Assert that a specific device UDID is authorized in a development/ad-hoc profile.
        #[arg(long = "check-device-udid", value_name = "UDID")]
        check_device_udid: Option<String>,
        /// Include local macOS Keychain codesigning identities and Apple WWDR G3 check.
        #[arg(long)]
        keychain: bool,
    },

    /// Run static & App Store compliance verification on a Godot iOS export directory or .ipa archive.
    VerifyExport {
        /// Path to Godot iOS export directory (e.g. zuma/.export/ios).
        #[arg(long = "export-dir", value_name = "DIR")]
        export_dir: Option<PathBuf>,
        /// Path to an exported .ipa archive.
        #[arg(long, value_name = "FILE")]
        ipa: Option<PathBuf>,
        /// Project name inside export-dir (default zuma).
        #[arg(long, default_value = "zuma", value_name = "PROJ")]
        proj: String,
        /// Release stage: dev | prod (default prod).
        #[arg(long, default_value = "prod", value_name = "STAGE")]
        stage: String,
        /// Expected CFBundleIdentifier / PRODUCT_BUNDLE_IDENTIFIER.
        #[arg(long = "expected-bundle-id", value_name = "BUNDLE_ID")]
        expected_bundle_id: Option<String>,
        /// Require Sign in with Apple entitlement and AuthenticationServices linkage.
        #[arg(long = "require-apple-signin")]
        require_apple_signin: bool,
        /// Require ARCRATE_PROD_CLEAN=1 marker in Rust staticlib / Mach-O executable.
        #[arg(long = "expect-clean-marker")]
        expect_clean_marker: bool,
    },

    /// Verify iOS .a static library, Mach-O executable, .app bundle, or .xcarchive.
    VerifyBinary {
        /// Path to .a, Mach-O binary, .app bundle, or .xcarchive.
        #[arg(long, value_name = "PATH")]
        path: PathBuf,
        /// Required linked Apple system frameworks (repeatable, e.g. AuthenticationServices).
        #[arg(long = "require-framework", value_name = "NAME")]
        require_framework: Vec<String>,
        /// Require ARCRATE_PROD_CLEAN=1 marker.
        #[arg(long = "expect-prod-clean")]
        expect_prod_clean: bool,
        /// Fail if any dev-tools marker or class symbol is present.
        #[arg(long = "forbid-dev-tools")]
        forbid_dev_tools: bool,
        /// Require ARCRATE_OFFLINE_ONLY=1 marker.
        #[arg(long = "expect-offline")]
        expect_offline: bool,
    },

    /// Inspect local Xcode SDKs, iOS runtimes, and connected physical iOS devices.
    Devices {
        /// Optional explicit DEVELOPER_DIR override.
        #[arg(long = "developer-dir", value_name = "DIR")]
        developer_dir: Option<String>,
        /// Optional .mobileprovision to cross-check whether connected device UDIDs are authorized.
        #[arg(long, value_name = "FILE")]
        profile: Option<PathBuf>,
    },

    /// Build, install, and launch a Godot iOS project on a connected physical device.
    DeviceDebug {
        /// Action: build | install | launch | run (build + install + launch).
        #[arg(long, value_name = "ACTION")]
        action: String,
        /// Path to Xcode project (e.g. zuma/.export/ios/zuma.xcodeproj). Required for build/run.
        #[arg(long, value_name = "DIR")]
        project: Option<PathBuf>,
        /// Xcode scheme name (default zuma).
        #[arg(long, default_value = "zuma", value_name = "SCHEME")]
        scheme: String,
        /// Build configuration (default Release).
        #[arg(long, default_value = "Release", value_name = "CFG")]
        configuration: String,
        /// Apple Development Team ID (default 2YEYYJX2ER).
        #[arg(long = "team-id", default_value = "2YEYYJX2ER", value_name = "TEAM_ID")]
        team_id: String,
        /// Bundle ID to launch on device (default com.gamescilite.g.anubischain).
        #[arg(
            long = "bundle-id",
            default_value = "com.gamescilite.g.anubischain",
            value_name = "BUNDLE_ID"
        )]
        bundle_id: String,
        /// Target device UDID, CoreDevice UUID, or name (defaults to first connected device).
        #[arg(long = "device", value_name = "ID")]
        device: Option<String>,
        /// Pre-built .app bundle path (for action=install).
        #[arg(long, value_name = "DIR")]
        app: Option<PathBuf>,
        /// Signing style: automatic | manual (default automatic).
        #[arg(long = "signing-style", default_value = "automatic", value_name = "STYLE")]
        signing_style: String,
        /// Explicit PROVISIONING_PROFILE_SPECIFIER when --signing-style manual.
        #[arg(long = "profile-specifier", value_name = "SPEC")]
        profile_specifier: Option<String>,
        /// Build against generic/platform=iOS instead of a specific connected device destination.
        #[arg(long = "generic-build")]
        generic_build: bool,
        /// Environment variables passed to the launched iOS process (`KEY=VAL`, repeatable; forwarded to `devicectl launch -e`).
        #[arg(long = "env", value_name = "KEY=VAL")]
        launch_env: Vec<String>,
        /// Optional explicit DEVELOPER_DIR override.
        #[arg(long = "developer-dir", value_name = "DIR")]
        developer_dir: Option<String>,
    },

    /// Profile a physical iOS device via xcrun xctrace (Time Profiler + Activity Monitor) with optional Godot-Only dev-tools touch script replay.
    Profile {
        /// Bundle ID to launch or attach on device (default com.gamescilite.g.anubischain).
        #[arg(
            long = "bundle-id",
            default_value = "com.gamescilite.g.anubischain",
            value_name = "BUNDLE_ID"
        )]
        bundle_id: String,
        /// Target device UDID, CoreDevice UUID, or name (defaults to first connected device).
        #[arg(long = "device", value_name = "ID")]
        device: Option<String>,
        /// Optional .app bundle path (used for Godot-Only dev-tools binary gate and optional --install).
        #[arg(long, value_name = "DIR")]
        app: Option<PathBuf>,
        /// Install --app onto the device before launching and profiling.
        #[arg(long)]
        install: bool,
        /// [Godot Only | dev-tools] Touch replay DSL injected via MJ_DEV_TOUCH_SCRIPT (e.g. `wait:2;tap_node:ArcadeBtn0;wait:1.5;tap_node:LevelMedal_1;drag:0.5,0.75,0.3,0.35,0.4`). Rejected on prod-clean binaries.
        #[arg(long = "touch-script", value_name = "DSL")]
        touch_script: Option<String>,
        /// Additional process environment variables (`KEY=VAL`, repeatable; forwarded to `devicectl launch -e`).
        #[arg(long = "env", value_name = "KEY=VAL")]
        launch_env: Vec<String>,
        /// [Godot Only | dev-tools] Inject MJ_DEV_SKIP_SPLASH=1.
        #[arg(long = "skip-splash")]
        skip_splash: bool,
        /// [Godot Only | dev-tools] Inject MJ_DEV_SKIP_MENU=1.
        #[arg(long = "skip-menu")]
        skip_menu: bool,
        /// [Godot Only | dev-tools] Inject MJ_ZUMA_AUTOPLAY=1 and MJ_ZUMA_LEVEL=<N> for automated gameplay stress.
        #[arg(long = "autoplay-level", value_name = "N")]
        autoplay_level: Option<u32>,
        /// Warmup seconds after launch before starting xctrace sampling (default 3).
        #[arg(long = "warmup-secs", default_value_t = 3, value_name = "SECS")]
        warmup_secs: u64,
        /// Time Profiler recording duration in seconds (default 12).
        #[arg(long = "duration-secs", default_value_t = 12, value_name = "SECS")]
        duration_secs: u64,
        /// Comma-separated xctrace templates: time-profiler,activity-monitor (default both).
        #[arg(
            long = "templates",
            default_value = "time-profiler,activity-monitor",
            value_name = "LIST"
        )]
        templates: String,
        /// Directory to store generated .trace bundles (defaults to /tmp/ios-debugger-profile-<ts>).
        #[arg(long = "output-dir", value_name = "DIR")]
        output_dir: Option<PathBuf>,
        /// Skip devicectl launch and attach xctrace directly to the already-running process.
        #[arg(long = "attach-only")]
        attach_only: bool,
        /// Optional explicit DEVELOPER_DIR override.
        #[arg(long = "developer-dir", value_name = "DIR")]
        developer_dir: Option<String>,
    },

    /// Evaluate a captured iOS runtime log file against boot markers and error budget.
    SmokeCheck {
        /// Target game identifier (default zuma).
        #[arg(long, default_value = "zuma", value_name = "GAME")]
        game: String,
        /// Path to captured iOS console/runtime log file.
        #[arg(long = "log-file", value_name = "FILE")]
        log_file: PathBuf,
        /// Additional required log markers (repeatable).
        #[arg(long, value_name = "MARKER")]
        extra: Vec<String>,
        /// Maximum allowed ERROR/FATAL lines (default 0).
        #[arg(long = "max-errors", default_value_t = 0, value_name = "N")]
        max_errors: usize,
    },

    /// Validate or upload a signed .ipa to TestFlight / App Store Connect via xcrun altool (replaces GUI Transporter).
    UploadAppstore {
        /// Action: validate | upload | status | list-apps | dry-run.
        #[arg(long, value_name = "ACTION")]
        action: String,
        /// Path to signed .ipa archive (required for validate | upload | dry-run).
        #[arg(long, value_name = "FILE")]
        ipa: Option<PathBuf>,
        /// Expected Bundle ID (for local prod gate & list-apps filter).
        #[arg(long = "expected-bundle-id", value_name = "BUNDLE_ID")]
        expected_bundle_id: Option<String>,
        /// App Store Connect API Key ID (or env ASC_API_KEY_ID).
        #[arg(long = "api-key", value_name = "KEY_ID")]
        api_key: Option<String>,
        /// App Store Connect API Issuer UUID (or env ASC_API_ISSUER_ID).
        #[arg(long = "api-issuer", value_name = "ISSUER_ID")]
        api_issuer: Option<String>,
        /// Path to AuthKey_<KEY_ID>.p8 private key file (or env ASC_API_KEY_PATH).
        #[arg(long = "p8-file", value_name = "FILE")]
        p8_file: Option<PathBuf>,
        /// Apple ID email (alternative to API Key; reads password from --password-env).
        #[arg(long = "apple-id", value_name = "EMAIL")]
        apple_id: Option<String>,
        /// Env var holding Apple App-Specific Password (default APPLE_APP_SPECIFIC_PASSWORD).
        #[arg(
            long = "password-env",
            default_value = "APPLE_APP_SPECIFIC_PASSWORD",
            value_name = "ENV"
        )]
        password_env: String,
        /// Delivery UUID returned by upload (required for action=status).
        #[arg(long = "delivery-id", value_name = "UUID")]
        delivery_id: Option<String>,
        /// Wait for Apple App Store Connect processing completion (--wait).
        #[arg(long)]
        wait: bool,
        /// Skip local verify-export --ipa prod gate before contacting Apple.
        #[arg(long = "skip-local-gate")]
        skip_local_gate: bool,
        /// Optional explicit DEVELOPER_DIR override.
        #[arg(long = "developer-dir", value_name = "DIR")]
        developer_dir: Option<String>,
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
        Cmd::InspectSigning {
            profile,
            cert,
            p12,
            p12_password_env,
            expected_bundle_id,
            expected_team_id,
            expected_kind,
            expected_cert_sha256,
            require_apple_signin,
            check_device_udid,
            keychain,
        } => {
            let rep = signing::run_inspect_signing(
                profile.as_deref(),
                cert.as_deref(),
                p12.as_deref(),
                p12_password_env.as_deref(),
                expected_bundle_id.as_deref(),
                expected_team_id.as_deref(),
                expected_kind.as_deref(),
                expected_cert_sha256.as_deref(),
                require_apple_signin,
                check_device_udid.as_deref(),
                keychain,
            )?;
            for w in &rep.warnings {
                rlit_cli::warn(w.clone());
            }
            rlit_cli::set_data(&rep);
            if !json_mode {
                println!(
                    "[ios-debugger inspect-signing] -> {}",
                    if rep.ok() { "PASS" } else { "FAIL" }
                );
                if let Some(ref p) = rep.profile {
                    println!(
                        "  profile: {} (kind={}, uuid={}, app_id={}, siwa={}, devices={})",
                        p.name,
                        p.profile_kind,
                        p.uuid,
                        p.application_identifier,
                        p.apple_signin_enabled,
                        p.provisioned_devices.len()
                    );
                    for c in &p.certificates {
                        println!("    cert: sha256={} subject={}", c.sha256, c.subject);
                    }
                }
                if let Some(ref c) = rep.cert {
                    println!("  cert: sha256={} subject={}", c.sha256, c.subject);
                }
                for c in &rep.p12_certs {
                    println!("  p12_cert: sha256={} subject={}", c.sha256, c.subject);
                }
                if let Some(ref kc) = rep.keychain {
                    println!(
                        "  keychain: identities={} wwdr_g3={}",
                        kc.valid_identities.len(),
                        kc.wwdr_g3_installed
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
                    "signing_inspect_failed",
                    rep.errors.join("; "),
                );
            }
            Ok(())
        }
        Cmd::VerifyExport {
            export_dir,
            ipa,
            proj,
            stage,
            expected_bundle_id,
            require_apple_signin,
            expect_clean_marker,
        } => {
            let rep = match (export_dir.as_deref(), ipa.as_deref()) {
                (Some(dir), None) => export_check::verify_ios_export_dir(
                    dir,
                    &proj,
                    &stage,
                    expected_bundle_id.as_deref(),
                    require_apple_signin,
                    expect_clean_marker,
                )?,
                (None, Some(ipa_path)) => export_check::verify_ipa_archive(
                    ipa_path,
                    &stage,
                    expected_bundle_id.as_deref(),
                    expect_clean_marker,
                )?,
                _ => {
                    return Err(error::Error::Usage(
                        "verify-export 必须二选一提供 --export-dir 或 --ipa".to_string(),
                    ));
                }
            };
            for w in &rep.warnings {
                rlit_cli::warn(w.clone());
            }
            rlit_cli::set_data(&rep);
            if !json_mode {
                println!(
                    "[ios-debugger verify-export] {} mode={} stage={} -> {}",
                    rep.target,
                    rep.mode,
                    rep.stage,
                    if rep.ok() { "PASS" } else { "FAIL" }
                );
                println!(
                    "  bundle_id={:?} env={:?} siwa={:?} privacy_tracking={:?} prod_clean={:?}",
                    rep.bundle_id,
                    rep.env_name,
                    rep.apple_signin_entitlement,
                    rep.privacy_tracking,
                    rep.prod_clean
                );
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
                    "ios_export_verify_failed",
                    rep.errors.join("; "),
                );
            }
            Ok(())
        }
        Cmd::VerifyBinary {
            path,
            require_framework,
            expect_prod_clean,
            forbid_dev_tools,
            expect_offline,
        } => {
            let rep = binary_check::verify_binary(
                &path,
                &require_framework,
                expect_prod_clean,
                forbid_dev_tools,
                expect_offline,
            )?;
            for w in &rep.warnings {
                rlit_cli::warn(w.clone());
            }
            rlit_cli::set_data(&rep);
            if !json_mode {
                println!(
                    "[ios-debugger verify-binary] {} -> {} (arm64={}, prod_clean={}, dev_markers={})",
                    rep.resolved_binary,
                    if rep.ok() { "PASS" } else { "FAIL" },
                    rep.is_arm64,
                    rep.prod_clean,
                    rep.dev_tool_markers.len()
                );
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
                    "ios_binary_verify_failed",
                    rep.errors.join("; "),
                );
            }
            Ok(())
        }
        Cmd::Devices {
            developer_dir,
            profile,
        } => {
            let rep = devices::list_devices(developer_dir.as_deref(), profile.as_deref()).await?;
            for w in &rep.warnings {
                rlit_cli::warn(w.clone());
            }
            rlit_cli::set_data(&rep);
            if !json_mode {
                println!(
                    "[ios-debugger devices] Xcode {} ({}) dir={} -> {} device(s)",
                    rep.xcode.xcode_version,
                    rep.xcode.build_version,
                    rep.xcode.developer_dir,
                    rep.devices.len()
                );
                for d in &rep.devices {
                    println!(
                        "  - {} ({}, iOS {}) udid={} core={} state={} dev_mode={} profile_ok={:?}",
                        d.name,
                        d.model,
                        d.os_version,
                        d.udid,
                        d.core_device_id,
                        d.connection_state,
                        d.developer_mode,
                        d.authorized_in_profile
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
                    ErrorKind::External,
                    "ios_devices_failed",
                    rep.errors.join("; "),
                );
            }
            Ok(())
        }
        Cmd::DeviceDebug {
            action,
            project,
            scheme,
            configuration,
            team_id,
            bundle_id,
            device,
            app,
            signing_style,
            profile_specifier,
            generic_build,
            launch_env,
            developer_dir,
        } => {
            let parsed_env = devices::parse_env_pairs(&launch_env)?;
            let rep = devices::run_device_debug(
                &action,
                developer_dir.as_deref(),
                project.as_deref(),
                &scheme,
                &configuration,
                &team_id,
                &bundle_id,
                device.as_deref(),
                app.as_deref(),
                &signing_style,
                profile_specifier.as_deref(),
                generic_build,
                &parsed_env,
            )
            .await?;
            for w in &rep.warnings {
                rlit_cli::warn(w.clone());
            }
            if let Some(ref ap) = rep.app_path {
                rlit_cli::add_artifact(ap, "ios-app");
            }
            rlit_cli::set_data(&rep);
            if !json_mode {
                println!(
                    "[ios-debugger device-debug] action={} -> {} (device={:?})",
                    rep.action,
                    if rep.ok() { "OK" } else { "FAIL" },
                    rep.device_udid
                );
                if let Some(ref ap) = rep.app_path {
                    println!("  app: {ap}");
                }
                for tip in &rep.remediation {
                    println!("  💡 {tip}");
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
                    ErrorKind::External,
                    "ios_device_debug_failed",
                    rep.errors.join("; "),
                );
            }
            Ok(())
        }
        Cmd::Profile {
            bundle_id,
            device,
            app,
            install,
            touch_script,
            launch_env,
            skip_splash,
            skip_menu,
            autoplay_level,
            warmup_secs,
            duration_secs,
            templates,
            output_dir,
            attach_only,
            developer_dir,
        } => {
            let parsed_env = devices::parse_env_pairs(&launch_env)?;
            let rep = profile::run_profile(
                developer_dir.as_deref(),
                &bundle_id,
                device.as_deref(),
                app.as_deref(),
                install,
                touch_script.as_deref(),
                &parsed_env,
                skip_splash,
                skip_menu,
                autoplay_level,
                warmup_secs,
                duration_secs,
                &templates,
                output_dir.as_deref(),
                attach_only,
            )
            .await?;
            for w in &rep.warnings {
                rlit_cli::warn(w.clone());
            }
            if let Some(ref tp) = rep.time_profiler {
                rlit_cli::add_artifact(&tp.trace_path, "xctrace-time-profiler");
            }
            if let Some(ref am) = rep.activity_monitor {
                rlit_cli::add_artifact(&am.trace_path, "xctrace-activity-monitor");
            }
            rlit_cli::set_data(&rep);
            if !json_mode {
                println!(
                    "[ios-debugger profile] scope={} bundle={} pid={:?} -> {}",
                    rep.engine_scope,
                    rep.bundle_id,
                    rep.pid,
                    if rep.ok() { "OK" } else { "FAIL" }
                );
                if let Some(ref am) = rep.activity_monitor {
                    println!(
                        "  ActivityMonitor ({} samples): CPU avg={:.1}% max={:.1}% | Footprint avg={:.1} MiB max={:.1} MiB",
                        am.samples,
                        am.cpu_avg_pct,
                        am.cpu_max_pct,
                        am.footprint_avg_mib,
                        am.footprint_max_mib
                    );
                }
                if let Some(ref tp) = rep.time_profiler {
                    println!(
                        "  TimeProfiler ({} rows): total={:.1}ms | Main::iteration={:.1}ms ({:.1}%)",
                        tp.sample_rows,
                        tp.total_sample_ms,
                        tp.main_iteration_ms,
                        tp.main_iteration_pct
                    );
                    for s in tp.top_inclusive.iter().take(8) {
                        println!("    - {:5.1}% ({:6.1}ms) {}", s.pct, s.ms, s.name);
                    }
                }
                for tip in &rep.remediation {
                    println!("  💡 {tip}");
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
                    ErrorKind::External,
                    "ios_profile_failed",
                    rep.errors.join("; "),
                );
            }
            Ok(())
        }
        Cmd::SmokeCheck {
            game,
            log_file,
            extra,
            max_errors,
        } => {
            let rep = smoke::run_smoke_check(&game, &log_file, &extra, max_errors)?;
            for w in &rep.warnings {
                rlit_cli::warn(w.clone());
            }
            rlit_cli::set_data(&rep);
            if !json_mode {
                println!(
                    "[ios-debugger smoke-check] game={} log={} -> {} (lines={}, errors={})",
                    rep.game,
                    rep.log_file,
                    if rep.ok() { "PASS" } else { "FAIL" },
                    rep.total_lines,
                    rep.error_count
                );
                for c in &rep.checks {
                    println!("  {} {}", if c.matched { "✓" } else { "✗" }, c.marker);
                }
                for e in &rep.errors {
                    eprintln!("  ✗ {e}");
                }
            }
            if !rep.ok() {
                rlit_cli::set_failure_code(
                    ErrorKind::Input,
                    "ios_smoke_check_failed",
                    rep.errors.join("; "),
                );
            }
            Ok(())
        }
        Cmd::UploadAppstore {
            action,
            ipa,
            expected_bundle_id,
            api_key,
            api_issuer,
            p8_file,
            apple_id,
            password_env,
            delivery_id,
            wait,
            skip_local_gate,
            developer_dir,
        } => {
            let rep = upload::run_upload_appstore(
                &action,
                ipa.as_deref(),
                expected_bundle_id.as_deref(),
                api_key.as_deref(),
                api_issuer.as_deref(),
                p8_file.as_deref(),
                apple_id.as_deref(),
                &password_env,
                delivery_id.as_deref(),
                wait,
                skip_local_gate,
                developer_dir.as_deref(),
            )
            .await?;
            for w in &rep.warnings {
                rlit_cli::warn(w.clone());
            }
            rlit_cli::set_data(&rep);
            if !json_mode {
                println!(
                    "[ios-debugger upload-appstore] action={} altool={} auth={} -> {}",
                    rep.action,
                    rep.altool_version,
                    rep.auth_mode,
                    if rep.ok() { "OK" } else { "FAIL" }
                );
                if let Some(ref did) = rep.delivery_id {
                    println!("  delivery_id: {did}");
                }
                for pe in &rep.product_errors {
                    eprintln!("  ✗ {pe}");
                }
                for tip in &rep.remediation {
                    println!("  💡 {tip}");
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
                    ErrorKind::External,
                    "ios_upload_appstore_failed",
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
    use tempfile::NamedTempFile;

    #[test]
    fn rlit_cli_contract_matches_clap_definition() {
        rlit_cli::check_contract(&CONTRACT, &Cli::command());
        let schema = rlit_cli::schema_for(&CONTRACT, &Cli::command());
        assert_eq!(schema["contract"], 1);
        assert_eq!(schema["tool"], "ios-debugger");
        assert_eq!(schema["commands"].as_array().map(|a| a.len()), Some(8));
    }

    #[test]
    fn validate_godot_touch_script_checks_syntax_and_bounds() {
        assert_eq!(
            profile::validate_godot_touch_script(
                "wait:2;tap_node:ArcadeBtn0;tap:0.5,0.68;drag:0.5,0.75,0.3,0.35,0.4;log:battle;loop:2"
            )
            .unwrap(),
            5
        );
        assert!(profile::validate_godot_touch_script("tap:1.2,0.5").is_err());
        assert!(profile::validate_godot_touch_script("unknown:1").is_err());
        assert!(profile::validate_godot_touch_script("").is_err());
    }

    #[test]
    fn parse_time_profile_xml_resolves_refs_and_ranks_hotspots() {
        let xml = r#"<trace-query-result><node><row>
            <weight id="w1">2000000</weight>
            <backtrace id="b1">
                <frame id="f1" name="LeafDraw"/>
                <frame id="f2" name="Main::iteration()"/>
            </backtrace>
        </row><row>
            <weight ref="w1"/>
            <backtrace ref="b1"/>
        </row></node></trace-query-result>"#;
        let rep = profile::parse_time_profile_xml(xml, "/tmp/demo.trace").unwrap();
        assert_eq!(rep.sample_rows, 2);
        assert_eq!(rep.total_sample_ms, 4.0);
        assert_eq!(rep.main_iteration_ms, 4.0);
        assert_eq!(rep.top_self[0].name, "LeafDraw");
    }

    #[test]
    fn parse_activity_monitor_xml_filters_by_pid() {
        let xml = r#"<trace-query-result><node>
            <schema>
                <col><mnemonic>process</mnemonic></col>
                <col><mnemonic>cpu-percent</mnemonic></col>
                <col><mnemonic>memory-physical-footprint</mnemonic></col>
            </schema>
            <row>
                <process id="p1" fmt="zuma (1234)">zuma</process>
                <percentage id="c1">14.2</percentage>
                <size-in-bytes id="m1">268435456</size-in-bytes>
            </row>
            <row>
                <process id="p2" fmt="other (9999)">other</process>
                <percentage id="c2">99.0</percentage>
                <size-in-bytes id="m2">536870912</size-in-bytes>
            </row>
        </node></trace-query-result>"#;
        let rep = profile::parse_activity_monitor_xml(xml, "/tmp/am.trace", Some(1234), "zuma")
            .unwrap();
        assert_eq!(rep.samples, 1);
        assert_eq!(rep.cpu_avg_pct, 14.2);
        assert_eq!(rep.footprint_avg_mib, 256.0);
    }

    #[test]
    fn godot_dev_touch_gate_rejects_prod_and_accepts_dev_tools() {
        let mut prod = NamedTempFile::new().unwrap();
        use std::io::Write;
        prod.write_all(b"bin ARCRATE_PROD_CLEAN=1 end").unwrap();
        let (ok, errs) = binary_check::check_godot_dev_touch_capable(prod.path()).unwrap();
        assert!(!ok);
        assert!(errs.iter().any(|e| e.contains("Godot Only 门禁拦截")));

        let mut dev = NamedTempFile::new().unwrap();
        dev.write_all(b"bin ARCRATE_DEV_TOOLS=1 DevTouchDriver end")
            .unwrap();
        let (ok2, errs2) = binary_check::check_godot_dev_touch_capable(dev.path()).unwrap();
        assert!(ok2, "errs: {errs2:?}");
    }

    #[test]
    fn diagnose_altool_error_emits_actionable_tips() {
        let tips = upload::diagnose_altool_error(
            "No suitable application records were found. Verify your bundle identifier.",
        );
        assert!(tips.iter().any(|t| t.contains("App Store Connect")));
    }

    #[test]
    fn extract_mobileprovision_xml_handles_cms_prefix_and_suffix() {
        let fake_cms = b"\x30\x82\x01\x00junk<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>Name</key><string>demo</string></dict></plist>\x00trailing";
        let xml = signing::extract_mobileprovision_plist_bytes(fake_cms).unwrap();
        assert!(xml.starts_with(b"<?xml"));
        assert!(xml.ends_with(b"</plist>"));
    }

    #[test]
    fn normalize_sha256_strips_colons_and_lowercases() {
        assert_eq!(
            signing::normalize_sha256("67:E2:C4:A2:33"),
            "67e2c4a233"
        );
    }

    #[test]
    fn scan_prod_clean_markers_detects_clean_and_forbidden() {
        let clean_bin = b"xxxARCRATE_PROD_CLEAN=1yyy";
        let (clean, offline, devs) = binary_check::scan_prod_clean_markers(clean_bin);
        assert!(clean);
        assert!(!offline);
        assert!(devs.is_empty());

        let dirty_bin = b"ARCRATE_DEV_TOOLS=1 MJDebugHud";
        let (clean2, _, devs2) = binary_check::scan_prod_clean_markers(dirty_bin);
        assert!(!clean2);
        assert_eq!(devs2.len(), 2);
    }

    #[test]
    fn smoke_check_passes_and_fails_on_error_budget() {
        let mut f = NamedTempFile::new().unwrap();
        use std::io::Write;
        writeln!(f, "Godot Engine v4.6.1").unwrap();
        writeln!(f, "gdext_rust_init ok").unwrap();
        writeln!(f, "[zuma] ready").unwrap();
        let rep = smoke::run_smoke_check("zuma", f.path(), &[], 0).unwrap();
        assert!(rep.ok());

        writeln!(f, "ERROR: sample crash").unwrap();
        let rep2 = smoke::run_smoke_check("zuma", f.path(), &[], 0).unwrap();
        assert!(!rep2.ok());
        assert_eq!(rep2.error_count, 1);
    }
}
