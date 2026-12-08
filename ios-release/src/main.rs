//! `ios-release` — Pure-Rust Apple App Store Connect official API v1 release automation CLI
//! (`crates/rlit_cli` contract v1).
//!
//! Automates every operation supported by Apple's official App Store Connect REST API & CLI
//! (ES256 `.p8` JWT auth, zero Ruby, zero 2FA cookies), while explicitly surfacing direct
//! App Store Connect URLs & pre-filled values for the 2 manual web-UI gates (Create App &
//! first-time App Privacy nutrition labels).

mod asc;
mod error;
mod manual;
mod ops;

use asc::AscCredentials;
use clap::{Args, Parser, Subcommand};
use error::Result;
use ops::ReleaseMetadata;
use rlit_cli::{CommandSpec, Contract, Effects, Io};
use std::path::PathBuf;

static CONTRACT: Contract = Contract {
    tool: env!("CARGO_PKG_NAME"),
    version: env!("CARGO_PKG_VERSION"),
    commands: &[
        CommandSpec::new("manual-checklist", Effects::ReadOnly)
            .note("Outputs direct App Store Connect URLs & copy-paste values for the manual web-UI gates Apple's public API does not cover (Create App, App Privacy labels, .p8 key)"),
        CommandSpec::new("auth-check", Effects::ReadOnly)
            .io(&[("p8_file", Io::InputFile)])
            .env(&["ASC_API_KEY_ID", "ASC_API_ISSUER_ID", "ASC_API_KEY_PATH"])
            .note("Validates Apple .p8 PKCS#8 ES256 private key, signs JWT, and verifies live connectivity to api.appstoreconnect.apple.com"),
        CommandSpec::new("ensure-bundle-id", Effects::External)
            .io(&[("p8_file", Io::InputFile)])
            .env(&["ASC_API_KEY_ID", "ASC_API_ISSUER_ID", "ASC_API_KEY_PATH"])
            .note("Registers Explicit Bundle ID and enables requested capabilities (e.g. SIGN_IN_WITH_APPLE) via official /v1/bundleIds API"),
        CommandSpec::new("inspect-app", Effects::ReadOnly)
            .io(&[("p8_file", Io::InputFile)])
            .env(&["ASC_API_KEY_ID", "ASC_API_ISSUER_ID", "ASC_API_KEY_PATH"])
            .note("Queries App Store Connect app record, versions, builds, and review submissions; returns manual Create-App checklist if shell does not exist yet"),
        CommandSpec::new("sync-metadata", Effects::External)
            .io(&[("manifest", Io::InputFile), ("p8_file", Io::InputFile)])
            .env(&["ASC_API_KEY_ID", "ASC_API_ISSUER_ID", "ASC_API_KEY_PATH"])
            .note("Validates Apple limits/guidelines and syncs localized store metadata (name/subtitle/promo/description/keywords/URLs/review notes) via official API"),
        CommandSpec::new("sync-screenshots", Effects::External)
            .io(&[("assets_dir", Io::InputDir), ("p8_file", Io::InputFile)])
            .env(&["ASC_API_KEY_ID", "ASC_API_ISSUER_ID", "ASC_API_KEY_PATH"])
            .note("Validates RGB zero-alpha PNGs & exact Apple iPhone 6.9\"/6.5\"/iPhone Duo/iPad 13\" + Product Page Header (3840x1646) + Search Results (3840x2560), and uploads via appScreenshots & appAssetLibraryPlacements APIs"),
        CommandSpec::new("set-availability", Effects::External)
            .io(&[("p8_file", Io::InputFile)])
            .env(&["ASC_API_KEY_ID", "ASC_API_ISSUER_ID", "ASC_API_KEY_PATH"])
            .note("Configures distribution territories via /v2/appAvailabilities & /v1/territoryAvailabilities (north_america | us_only | us_ca | overseas | global_cn | cn_only | custom:USA,CAN,...)"),
        CommandSpec::new("upload-build", Effects::External)
            .io(&[("ipa", Io::InputFile), ("p8_file", Io::InputFile)])
            .env(&["ASC_API_KEY_ID", "ASC_API_ISSUER_ID", "ASC_API_KEY_PATH", "DEVELOPER_DIR"])
            .note("Uploads or validates an .ipa to App Store Connect / TestFlight using official API Key auth (iTMSTransporter or xcrun altool, zero Apple ID password)"),
        CommandSpec::new("submit-review", Effects::External)
            .io(&[("p8_file", Io::InputFile)])
            .env(&["ASC_API_KEY_ID", "ASC_API_ISSUER_ID", "ASC_API_KEY_PATH"])
            .note("Links latest VALID build to AppStoreVersion and submits via official /v1/reviewSubmissions API (defaults to dry-run preflight unless --confirm is passed)"),
        CommandSpec::new("status", Effects::ReadOnly)
            .io(&[("p8_file", Io::InputFile)])
            .env(&["ASC_API_KEY_ID", "ASC_API_ISSUER_ID", "ASC_API_KEY_PATH"])
            .note("Shows live App Store version state, active reviewSubmissions, recent TestFlight/App Store builds, and direct portal URLs"),
    ],
};

#[derive(Args, Debug, Clone)]
struct AuthArgs {
    /// App Store Connect API Key ID (or env ASC_API_KEY_ID).
    #[arg(long)]
    key_id: Option<String>,
    /// App Store Connect API Issuer ID (or env ASC_API_ISSUER_ID).
    #[arg(long)]
    issuer_id: Option<String>,
    /// Path to Apple AuthKey_<KEY_ID>.p8 PKCS#8 private key (or env ASC_API_KEY_PATH).
    #[arg(long)]
    p8_file: Option<PathBuf>,
}

#[derive(Args, Debug)]
struct SyncMetadataArgs {
    #[command(flatten)]
    auth: AuthArgs,
    /// JSON manifest file (supports ios-release schema or titan-wall cert_materials export).
    #[arg(long)]
    manifest: Option<PathBuf>,
    /// 10-digit App Store Connect Apple ID.
    #[arg(long)]
    app_id: Option<String>,
    /// Explicit iOS Bundle ID.
    #[arg(long)]
    bundle_id: Option<String>,
    /// Target iOS marketing version (e.g. 1.0.0).
    #[arg(long = "app-version")]
    app_version: Option<String>,
    /// App Store Connect locale code (e.g. en-US or zh-Hans).
    #[arg(long)]
    locale: Option<String>,
    /// App Name (<=30 chars).
    #[arg(long)]
    name: Option<String>,
    /// Subtitle (<=30 chars).
    #[arg(long)]
    subtitle: Option<String>,
    /// Promotional Text (<=170 chars).
    #[arg(long)]
    promo_text: Option<String>,
    /// Full Description (<=4000 chars).
    #[arg(long)]
    description: Option<String>,
    /// Search Keywords (<=100 chars, comma-separated).
    #[arg(long)]
    keywords: Option<String>,
    /// Public HTTPS Privacy Policy URL.
    #[arg(long)]
    privacy_url: Option<String>,
    /// Public HTTPS Support URL.
    #[arg(long)]
    support_url: Option<String>,
    /// Copyright string (e.g. "2026 GameSci Lite").
    #[arg(long)]
    copyright: Option<String>,
    /// App Review Notes (English recommended).
    #[arg(long)]
    review_notes: Option<String>,
    /// Reviewer contact first name.
    #[arg(long)]
    contact_first_name: Option<String>,
    /// Reviewer contact last name.
    #[arg(long)]
    contact_last_name: Option<String>,
    /// Reviewer contact email.
    #[arg(long)]
    contact_email: Option<String>,
    /// Reviewer contact phone number (with country code, e.g. +86...).
    #[arg(long)]
    contact_phone: Option<String>,
    /// Validate metadata & preview planned API calls without mutating App Store Connect.
    #[arg(long)]
    dry_run: bool,
}

#[derive(Parser, Debug)]
#[command(
    name = "ios-release",
    version,
    about = "Pure-Rust App Store Connect official API v1 release automation + manual web-UI handoff checklist",
    long_about = "Automates all official Apple App Store Connect REST API & CLI workflows \
        (Bundle ID, metadata, screenshots, territories, IPA upload, reviewSubmissions) with \
        ES256 .p8 JWT auth, and emits direct portal URLs & copy-paste values for the manual web gates."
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
    /// Emit direct App Store Connect URLs & exact pre-filled values for the manual web-UI gates.
    ManualChecklist {
        /// Explicit iOS Bundle ID (e.g. com.gamescilite.g.anubischain).
        #[arg(long)]
        bundle_id: String,
        /// Primary App Name (e.g. Anubis Chain).
        #[arg(long)]
        app_name: String,
        /// Internal SKU (e.g. anubis-chain-ios).
        #[arg(long)]
        sku: String,
        /// Optional 10-digit App Store Connect Apple ID if already created.
        #[arg(long)]
        app_id: Option<String>,
        /// Distribution region mode: overseas | global_cn | cn_only.
        #[arg(long, default_value = "overseas")]
        region: String,
    },

    /// Validate .p8 ES256 private key and test live connectivity to App Store Connect API.
    AuthCheck {
        #[command(flatten)]
        auth: AuthArgs,
        /// Only validate .p8 PEM & JWT generation locally without calling Apple servers.
        #[arg(long)]
        dry_run: bool,
    },

    /// Ensure Explicit Bundle ID exists and enable required capabilities via official API.
    EnsureBundleId {
        #[command(flatten)]
        auth: AuthArgs,
        /// Explicit iOS Bundle ID (e.g. com.gamescilite.g.anubischain).
        #[arg(long)]
        bundle_id: String,
        /// Human-readable description registered in Apple Developer Identifiers.
        #[arg(long)]
        name: String,
        /// Comma-separated capabilities (e.g. SIGN_IN_WITH_APPLE,GAME_CENTER).
        #[arg(long, default_value = "SIGN_IN_WITH_APPLE")]
        capabilities: String,
        /// Preview planned API calls without mutating Apple Developer portal.
        #[arg(long)]
        dry_run: bool,
    },

    /// Inspect App Store Connect app record, versions, builds, and review submissions.
    InspectApp {
        #[command(flatten)]
        auth: AuthArgs,
        /// 10-digit App Store Connect Apple ID.
        #[arg(long)]
        app_id: Option<String>,
        /// Explicit iOS Bundle ID (used to look up app_id when --app-id is omitted).
        #[arg(long)]
        bundle_id: Option<String>,
        /// App Name hint for manual Create-App instructions if record does not exist yet.
        #[arg(long)]
        app_name: Option<String>,
        /// SKU hint for manual Create-App instructions if record does not exist yet.
        #[arg(long)]
        sku: Option<String>,
    },

    /// Sync localized store metadata & App Review notes via official App Store Connect API.
    SyncMetadata(Box<SyncMetadataArgs>),

    /// Validate RGB zero-alpha PNGs and upload iPhone/iPhone Duo/iPad screenshots + Header/Search creative placements via official API.
    SyncScreenshots {
        #[command(flatten)]
        auth: AuthArgs,
        /// Directory containing store screenshot & creative asset PNGs (e.g. dist/ios_store/en_us).
        #[arg(long)]
        assets_dir: PathBuf,
        /// 10-digit App Store Connect Apple ID.
        #[arg(long)]
        app_id: Option<String>,
        /// Explicit iOS Bundle ID.
        #[arg(long)]
        bundle_id: Option<String>,
        /// Target iOS marketing version (e.g. 1.0.0).
        #[arg(long = "app-version", default_value = "1.0.0")]
        app_version: String,
        /// Target locale (e.g. en-US).
        #[arg(long, default_value = "en-US")]
        locale: String,
        /// Delete existing screenshots/placements in each matched slot before uploading.
        #[arg(long)]
        replace: bool,
        /// Validate local PNG files & display-type/placement mapping without uploading.
        #[arg(long)]
        dry_run: bool,
    },

    /// Set distribution territories via official /v2/appAvailabilities & /v1/territoryAvailabilities API.
    SetAvailability {
        #[command(flatten)]
        auth: AuthArgs,
        /// 10-digit App Store Connect Apple ID.
        #[arg(long)]
        app_id: Option<String>,
        /// Explicit iOS Bundle ID.
        #[arg(long)]
        bundle_id: Option<String>,
        /// Region mode: north_america (USA/CAN/MEX) | us_only | us_ca | overseas (all excl. CHN) | global_cn | cn_only | custom:USA,CAN,...
        #[arg(long, default_value = "overseas")]
        region: String,
        /// Preview planned territory update without mutating App Store Connect.
        #[arg(long)]
        dry_run: bool,
    },

    /// Upload or validate an .ipa build to App Store Connect / TestFlight via official API Key.
    UploadBuild {
        #[command(flatten)]
        auth: AuthArgs,
        /// Path to signed .ipa archive.
        #[arg(long)]
        ipa: PathBuf,
        /// Only run Apple server validation without uploading.
        #[arg(long)]
        validate_only: bool,
        /// Preview assembled upload command without executing.
        #[arg(long)]
        dry_run: bool,
    },

    /// Attach build and submit iOS version to Apple App Review via /v1/reviewSubmissions API.
    SubmitReview {
        #[command(flatten)]
        auth: AuthArgs,
        /// 10-digit App Store Connect Apple ID.
        #[arg(long)]
        app_id: Option<String>,
        /// Explicit iOS Bundle ID.
        #[arg(long)]
        bundle_id: Option<String>,
        /// Target iOS marketing version (e.g. 1.0.0).
        #[arg(long = "app-version", default_value = "1.0.0")]
        app_version: String,
        /// Explicit Build resource ID (defaults to latest VALID build for this app).
        #[arg(long)]
        build_id: Option<String>,
        /// Actually commit submission to Apple Review (defaults to dry-run preflight without --confirm).
        #[arg(long)]
        confirm: bool,
    },

    /// Show live App Store Connect review status, versions, and recent builds.
    Status {
        #[command(flatten)]
        auth: AuthArgs,
        /// 10-digit App Store Connect Apple ID.
        #[arg(long)]
        app_id: Option<String>,
        /// Explicit iOS Bundle ID.
        #[arg(long)]
        bundle_id: Option<String>,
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

async fn run(cmd: Commands) -> Result<serde_json::Value> {
    match cmd {
        Commands::ManualChecklist {
            bundle_id,
            app_name,
            sku,
            app_id,
            region,
        } => {
            let rep = manual::build_manual_checklist(
                &bundle_id,
                &app_name,
                &sku,
                app_id.as_deref(),
                &region,
            );
            Ok(serde_json::to_value(rep)?)
        }
        Commands::AuthCheck { auth, dry_run } => {
            let creds = AscCredentials::load(auth.key_id, auth.issuer_id, auth.p8_file)?;
            ops::op_auth_check(creds, dry_run).await
        }
        Commands::EnsureBundleId {
            auth,
            bundle_id,
            name,
            capabilities,
            dry_run,
        } => {
            let creds = if dry_run {
                AscCredentials::load(auth.key_id, auth.issuer_id, auth.p8_file).ok()
            } else {
                Some(AscCredentials::load(auth.key_id, auth.issuer_id, auth.p8_file)?)
            };
            let caps: Vec<String> = capabilities
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            ops::op_ensure_bundle_id(creds, &bundle_id, &name, &caps, dry_run).await
        }
        Commands::InspectApp {
            auth,
            app_id,
            bundle_id,
            app_name,
            sku,
        } => {
            let creds = AscCredentials::load(auth.key_id, auth.issuer_id, auth.p8_file)?;
            ops::op_inspect_app(
                creds,
                app_id.as_deref(),
                bundle_id.as_deref(),
                app_name.as_deref(),
                sku.as_deref(),
            )
            .await
        }
        Commands::SyncMetadata(boxed) => {
            let SyncMetadataArgs {
                auth,
                manifest,
                app_id,
                bundle_id,
                app_version,
                locale,
                name,
                subtitle,
                promo_text,
                description,
                keywords,
                privacy_url,
                support_url,
                copyright,
                review_notes,
                contact_first_name,
                contact_last_name,
                contact_email,
                contact_phone,
                dry_run,
            } = *boxed;
            let mut meta = match manifest {
                Some(p) => ops::load_metadata_manifest(&p)?,
                None => ReleaseMetadata::default(),
            };
            if app_id.is_some() { meta.app_id = app_id; }
            if bundle_id.is_some() { meta.bundle_id = bundle_id; }
            if app_version.is_some() { meta.version = app_version; }
            if locale.is_some() { meta.locale = locale; }
            if name.is_some() { meta.name = name; }
            if subtitle.is_some() { meta.subtitle = subtitle; }
            if promo_text.is_some() { meta.promotional_text = promo_text; }
            if description.is_some() { meta.description = description; }
            if keywords.is_some() { meta.keywords = keywords; }
            if privacy_url.is_some() { meta.privacy_policy_url = privacy_url; }
            if support_url.is_some() { meta.support_url = support_url; }
            if copyright.is_some() { meta.copyright = copyright; }
            if review_notes.is_some() { meta.review_notes = review_notes; }
            if contact_first_name.is_some() { meta.contact_first_name = contact_first_name; }
            if contact_last_name.is_some() { meta.contact_last_name = contact_last_name; }
            if contact_email.is_some() { meta.contact_email = contact_email; }
            if contact_phone.is_some() { meta.contact_phone = contact_phone; }

            let creds = if dry_run {
                AscCredentials::load(auth.key_id, auth.issuer_id, auth.p8_file).ok()
            } else {
                Some(AscCredentials::load(auth.key_id, auth.issuer_id, auth.p8_file)?)
            };
            ops::op_sync_metadata(creds, meta, dry_run).await
        }
        Commands::SyncScreenshots {
            auth,
            assets_dir,
            app_id,
            bundle_id,
            app_version,
            locale,
            replace,
            dry_run,
        } => {
            let creds = if dry_run {
                AscCredentials::load(auth.key_id, auth.issuer_id, auth.p8_file).ok()
            } else {
                Some(AscCredentials::load(auth.key_id, auth.issuer_id, auth.p8_file)?)
            };
            ops::op_sync_screenshots(
                creds,
                app_id.as_deref(),
                bundle_id.as_deref(),
                &app_version,
                &locale,
                &assets_dir,
                replace,
                dry_run,
            )
            .await
        }
        Commands::SetAvailability {
            auth,
            app_id,
            bundle_id,
            region,
            dry_run,
        } => {
            let creds = if dry_run {
                AscCredentials::load(auth.key_id, auth.issuer_id, auth.p8_file).ok()
            } else {
                Some(AscCredentials::load(auth.key_id, auth.issuer_id, auth.p8_file)?)
            };
            ops::op_set_availability(creds, app_id.as_deref(), bundle_id.as_deref(), &region, dry_run)
                .await
        }
        Commands::UploadBuild {
            auth,
            ipa,
            validate_only,
            dry_run,
        } => {
            let creds = AscCredentials::load(auth.key_id, auth.issuer_id, auth.p8_file)?;
            ops::op_upload_build(creds, &ipa, validate_only, dry_run).await
        }
        Commands::SubmitReview {
            auth,
            app_id,
            bundle_id,
            app_version,
            build_id,
            confirm,
        } => {
            let creds = AscCredentials::load(auth.key_id, auth.issuer_id, auth.p8_file)?;
            ops::op_submit_review(
                creds,
                app_id.as_deref(),
                bundle_id.as_deref(),
                &app_version,
                build_id.as_deref(),
                confirm,
            )
            .await
        }
        Commands::Status {
            auth,
            app_id,
            bundle_id,
        } => {
            let creds = AscCredentials::load(auth.key_id, auth.issuer_id, auth.p8_file)?;
            ops::op_inspect_app(creds, app_id.as_deref(), bundle_id.as_deref(), None, None).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    use p256::ecdsa::SigningKey;
    use p256::pkcs8::{EncodePrivateKey, LineEnding};

    #[test]
    fn rlit_cli_contract_is_valid() {
        rlit_cli::check_contract(&CONTRACT, &Cli::command());
        let schema = rlit_cli::schema_for(&CONTRACT, &Cli::command());
        assert_eq!(schema["contract"], 1);
        assert_eq!(schema["tool"], "ios-release");
        assert_eq!(schema["commands"].as_array().map(|a| a.len()), Some(10));
    }

    #[test]
    fn es256_jwt_signs_valid_three_part_token() {
        // Generate an ephemeral P-256 test key in memory (no real secret)
        let bytes = [7u8; 32];
        let sk = SigningKey::from_slice(&bytes).unwrap();
        let pem = sk.to_pkcs8_pem(LineEnding::LF).unwrap();
        let token = asc::sign_es256_jwt("TESTKEY123", "00000000-0000-0000-0000-000000000000", &pem, 300)
            .unwrap();
        let parts: Vec<&str> = token.split('.').collect();
        assert_eq!(parts.len(), 3);
        assert!(!parts[2].is_empty());
    }

    #[test]
    fn manual_checklist_surfaces_direct_urls_and_exempts_cn_for_overseas() {
        let rep = manual::build_manual_checklist(
            "com.gamescilite.g.anubischain",
            "Anubis Chain",
            "anubis-chain-ios",
            None,
            "overseas",
        );
        assert_eq!(rep.manual_gates.len(), 3);
        assert!(rep.manual_gates.iter().any(|g| g.portal_url == "https://appstoreconnect.apple.com/apps"));
        let rep_cn = manual::build_manual_checklist(
            "com.gamescilite.g.anubischain",
            "Anubis Chain",
            "anubis-chain-ios",
            Some("1234567890"),
            "global_cn",
        );
        assert_eq!(rep_cn.manual_gates.len(), 4);
        assert!(rep_cn.manual_gates[2].portal_url.contains("1234567890/distribution/privacy"));
    }

    #[test]
    fn metadata_validator_enforces_apple_limits_and_guideline_rules() {
        let good = ReleaseMetadata {
            name: Some("Anubis Chain".into()),
            subtitle: Some("Ancient Marble Match Puzzle".into()),
            keywords: Some("shooter,temple,egypt,combo".into()),
            description: Some("Explore ancient Egyptian temples and spark combos.".into()),
            privacy_policy_url: Some("https://www.gamesci-lite.com/privacy/zuma-ios/".into()),
            support_url: Some("https://www.gamesci-lite.com/en/".into()),
            ..Default::default()
        };
        let v = ops::validate_metadata(&good);
        assert!(v.ok, "unexpected errors: {:?}", v.errors);

        let bad = ReleaseMetadata {
            name: Some("A".repeat(31)),
            description: Some("Best game on Android and iOS!".into()),
            keywords: Some("zuma, shooter".into()),
            ..Default::default()
        };
        let v2 = ops::validate_metadata(&bad);
        assert!(!v2.ok);
        assert!(v2.errors.len() >= 2);
        assert!(!v2.warnings.is_empty());
    }

    #[test]
    fn png_screenshot_validator_accepts_rgb_and_rejects_alpha() {
        let dir = tempfile::tempdir().unwrap();
        let rgb_path = dir.path().join("shot_rgb.png");
        {
            let f = std::fs::File::create(&rgb_path).unwrap();
            let mut enc = png::Encoder::new(f, 1290, 2796);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            // tiny test buffer: wait — use 1290*2796*3 only if fast (~10MB, <50ms in memory)
            let data = vec![0u8; 1290 * 2796 * 3];
            w.write_image_data(&data).unwrap();
        }
        let ok = ops::validate_png_screenshot(&rgb_path).unwrap();
        assert_eq!(ok.display_type, "APP_IPHONE_67");
        assert!(!ok.has_alpha);

        let rgba_path = dir.path().join("shot_rgba.png");
        {
            let f = std::fs::File::create(&rgba_path).unwrap();
            let mut enc = png::Encoder::new(f, 1290, 2796);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            let data = vec![255u8; 1290 * 2796 * 4];
            w.write_image_data(&data).unwrap();
        }
        assert!(ops::validate_png_screenshot(&rgba_path).is_err());
    }

    #[test]
    fn apple_asset_classifier_routes_duo_header_and_search_slots() {
        use ops::{AppleAssetRoute, classify_apple_asset};
        assert_eq!(
            classify_apple_asset(1290, 2796),
            Some((AppleAssetRoute::ScreenshotSet, "APP_IPHONE_67"))
        );
        assert_eq!(
            classify_apple_asset(2048, 2732),
            Some((AppleAssetRoute::ScreenshotSet, "APP_IPAD_PRO_3GEN_129"))
        );
        assert_eq!(
            classify_apple_asset(2007, 2853),
            Some((AppleAssetRoute::ScreenshotSet, "APP_IPHONE_DUO"))
        );
        assert_eq!(
            classify_apple_asset(2853, 2007),
            Some((AppleAssetRoute::ScreenshotSet, "APP_IPHONE_DUO"))
        );
        assert_eq!(
            classify_apple_asset(3840, 1646),
            Some((AppleAssetRoute::CreativePlacement, "PRODUCT_PAGE_HEADER_ASSET"))
        );
        assert_eq!(
            classify_apple_asset(3840, 2560),
            Some((
                AppleAssetRoute::CreativePlacement,
                "APP_STORE_SEARCH_RESULTS_ASSET"
            ))
        );
        assert_eq!(classify_apple_asset(1024, 1024), None);
    }

    #[test]
    fn region_mode_parser_supports_north_america_and_custom_lists() {
        let na = ops::parse_region_mode("north_america").unwrap();
        assert!(na.includes("USA"));
        assert!(na.includes("CAN"));
        assert!(na.includes("MEX"));
        assert!(!na.includes("CHN"));
        assert!(!na.includes("DEU"));
        assert!(!na.available_in_new_territories());

        let custom = ops::parse_region_mode("custom:usa, sau, are").unwrap();
        assert!(custom.includes("USA"));
        assert!(custom.includes("SAU"));
        assert!(custom.includes("ARE"));
        assert!(!custom.includes("CAN"));

        assert!(ops::parse_region_mode("custom:").is_err());
        assert!(ops::parse_region_mode("custom:US").is_err());
        assert!(ops::parse_region_mode("unknown_region").is_err());
    }
}
