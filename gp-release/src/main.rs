//! `gp-release` — Pure-Rust Google Play Android Publisher API v3 release automation CLI
//! (`crates/rlit_cli` contract v1).
//!
//! Automates every operation supported by Google Play Android Publisher API v3 (RS256 Service
//! Account JSON, gcloud SA impersonation, or Bearer token) plus zero-dependency pure-Rust AAB
//! compliance gates (16 KB ELF + BundleConfig.pb + proto-XML Manifest + PKCS#7 upload cert
//! SHA-256 + ARCRATE_PROD_CLEAN=1 + runtime.env), while explicitly surfacing direct Play Console
//! URLs & copy-paste values for the manual web-UI gates Google's API does not cover.

mod error;
mod firebase;
mod gp;
mod manual;
mod ops;
mod verify;

use clap::{Args, Parser, Subcommand};
use error::Result;
use firebase::FirebaseSetupParams;
use gp::GpAuth;
use ops::{StoreMetadata, SubmitReviewParams, UpdateTrackParams, UploadAabParams};
use rlit_cli::{CommandSpec, Contract, Effects, Io};
use std::path::PathBuf;
use verify::VerifyAabOptions;

const AUTH_ENV_VARS: &[&str] = &[
    "GP_SERVICE_ACCOUNT_PATH",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "GP_IMPERSONATE_SERVICE_ACCOUNT",
    "GOOGLE_IMPERSONATE_SERVICE_ACCOUNT",
    "GP_ACCESS_TOKEN",
    "FIREBASE_ACCESS_TOKEN",
];

static CONTRACT: Contract = Contract {
    tool: env!("CARGO_PKG_NAME"),
    version: env!("CARGO_PKG_VERSION"),
    commands: &[
        CommandSpec::new("manual-checklist", Effects::ReadOnly)
            .note("Outputs direct Google Play Console URLs & pre-filled values for manual web-UI gates (Trader status, Target Age 13+, Data Safety, Production countries, SA permissions, Managed Publishing release)"),
        CommandSpec::new("auth-check", Effects::ReadOnly)
            .io(&[("service_account", Io::InputFile)])
            .env(AUTH_ENV_VARS)
            .note("Validates Google Service Account JSON (RS256 PKCS#8), gcloud SA impersonation, or access token, and optionally verifies live edits.insert/delete permissions"),
        CommandSpec::new("firebase-setup", Effects::External)
            .io(&[
                ("out", Io::OutputFile),
                ("verify_existing", Io::InputFile),
                ("service_account", Io::InputFile),
            ])
            .env(AUTH_ENV_VARS)
            .note("Idempotently creates/finds a Firebase Android app via official Firebase Management REST API v1beta1, registers SHA-1/SHA-256 upload cert fingerprints, and downloads validated google-services.json (mode 0600)"),
        CommandSpec::new("verify-aab", Effects::ReadOnly)
            .io(&[("aab", Io::InputFile)])
            .note("Pure-Rust AAB compliance gate: BundleConfig PAGE_ALIGNMENT_16K, 64-bit ELF PT_LOAD>=16KB, proto-XML Manifest targetSdk/package/version/AD_ID, PKCS#7 upload cert SHA-256, ARCRATE_PROD_CLEAN=1, runtime.env, MJPlatform & minimal Firebase DEX"),
        CommandSpec::new("inspect-app", Effects::ReadOnly)
            .io(&[("service_account", Io::InputFile)])
            .env(AUTH_ENV_VARS)
            .note("Reads live Google Play tracks, uploaded AAB bundles, highest versionCode, store details, and localized listings via official Publisher API v3"),
        CommandSpec::new("sync-metadata", Effects::External)
            .io(&[("manifest", Io::InputPath), ("service_account", Io::InputFile)])
            .env(AUTH_ENV_VARS)
            .note("Validates Google Play char limits & IP rules and syncs localized store listing copy & contact details via official edits.listings/details API"),
        CommandSpec::new("sync-graphics", Effects::External)
            .io(&[("assets_dir", Io::InputDir), ("service_account", Io::InputFile)])
            .env(AUTH_ENV_VARS)
            .note("Validates 512x512 icon, 1024x500 featureGraphic, and phone/tablet screenshots then uploads via official edits.images API"),
        CommandSpec::new("upload-aab", Effects::External)
            .io(&[
                ("aab", Io::InputFile),
                ("symbols_zip", Io::InputFile),
                ("mapping_file", Io::InputFile),
                ("service_account", Io::InputFile),
            ])
            .env(AUTH_ENV_VARS)
            .note("Runs pure-Rust AAB preflight checks and uploads signed .aab (+ optional native debug symbols/mapping) via edits.bundles.upload, optionally binding to a track in the same atomic edit"),
        CommandSpec::new("update-track", Effects::External)
            .io(&[("service_account", Io::InputFile)])
            .env(AUTH_ENV_VARS)
            .note("Promotes or updates an already uploaded versionCode on internal/alpha/beta/production track with releaseNotes and optional staged rollout userFraction"),
        CommandSpec::new("submit-review", Effects::External)
            .io(&[("service_account", Io::InputFile)])
            .env(AUTH_ENV_VARS)
            .note("Validates uploaded bundle + store listings + track update via edits.validate and commits for Google Play review (dry-run preflight unless --confirm is passed)"),
        CommandSpec::new("status", Effects::ReadOnly)
            .io(&[("service_account", Io::InputFile)])
            .env(AUTH_ENV_VARS)
            .note("Shows live Google Play track release states, uploaded bundles, next minimum versionCode, and direct Play Console URLs"),
    ],
};

#[derive(Args, Debug, Clone)]
struct AuthArgs {
    /// Path to Google Cloud Service Account JSON key (or env GP_SERVICE_ACCOUNT_PATH / GOOGLE_APPLICATION_CREDENTIALS).
    #[arg(long)]
    service_account: Option<PathBuf>,
    /// Service Account email for `gcloud auth print-access-token --impersonate-service-account=...` (or env GP_IMPERSONATE_SERVICE_ACCOUNT).
    #[arg(long)]
    impersonate_sa: Option<String>,
    /// Pre-minted OAuth2 Bearer access token (or env GP_ACCESS_TOKEN).
    #[arg(long)]
    access_token: Option<String>,
}

#[derive(Args, Debug)]
struct SyncMetadataArgs {
    #[command(flatten)]
    auth: AuthArgs,
    /// Android package name (e.g. com.gamescilite.g.anubischain).
    #[arg(long)]
    package_name: Option<String>,
    /// JSON manifest file or store_listing/<locale>/ directory.
    #[arg(long)]
    manifest: Option<PathBuf>,
    /// Play Store locale code (e.g. en-US or zh-CN).
    #[arg(long)]
    locale: Option<String>,
    /// App Title (<=30 chars).
    #[arg(long)]
    title: Option<String>,
    /// Short Description (<=80 chars).
    #[arg(long)]
    short_description: Option<String>,
    /// Full Description (<=4000 chars).
    #[arg(long)]
    full_description: Option<String>,
    /// Optional YouTube promo video URL.
    #[arg(long)]
    video: Option<String>,
    /// Default listing language (updates app details).
    #[arg(long)]
    default_language: Option<String>,
    /// Public support contact email (updates app details).
    #[arg(long)]
    contact_email: Option<String>,
    /// Public support contact phone (updates app details).
    #[arg(long)]
    contact_phone: Option<String>,
    /// Public website URL (updates app details).
    #[arg(long)]
    contact_website: Option<String>,
    /// Stage changes into Play Console Publishing Overview without immediately sending for review.
    #[arg(long)]
    changes_not_sent_for_review: bool,
    /// Validate metadata & preview planned API calls without mutating Google Play.
    #[arg(long)]
    dry_run: bool,
}

#[derive(Args, Debug)]
struct UploadAabArgs {
    #[command(flatten)]
    auth: AuthArgs,
    /// Android package name (e.g. com.gamescilite.g.anubischain).
    #[arg(long)]
    package_name: String,
    /// Path to signed .aab archive.
    #[arg(long)]
    aab: PathBuf,
    /// Optional native debug symbols .zip (uploaded as deobfuscationFiles/nativeCode).
    #[arg(long)]
    symbols_zip: Option<PathBuf>,
    /// Optional ProGuard/R8 mapping.txt (uploaded as deobfuscationFiles/proguard).
    #[arg(long)]
    mapping_file: Option<PathBuf>,
    /// Optional expected Android versionCode to cross-check locally and against API response.
    #[arg(long)]
    expected_version_code: Option<i64>,
    /// Optional pinned upload certificate SHA-256 fingerprint for local preflight gate.
    #[arg(long)]
    expect_cert_sha256: Option<String>,
    /// Build stage for local preflight purity gate (prod | dev).
    #[arg(long, default_value = "prod")]
    stage: String,
    /// Require minimal Firebase dual-kit (FCM + Crashlytics + POST_NOTIFICATIONS) during preflight.
    #[arg(long)]
    require_firebase: bool,
    /// Hard-reject AD_ID permission in AAB manifest during preflight.
    #[arg(long)]
    forbid_ad_id: bool,
    /// Hard-reject Firebase Analytics / Measurement / Performance DEX markers during preflight.
    #[arg(long)]
    forbid_firebase_analytics: bool,
    /// Skip local pure-Rust AAB compliance preflight checks (not recommended).
    #[arg(long)]
    skip_verify: bool,
    /// Optional track to bind immediately in the same atomic edit (internal | alpha | beta | production).
    #[arg(long)]
    track: Option<String>,
    /// Human-readable release name (e.g. "1.4.1").
    #[arg(long)]
    release_name: Option<String>,
    /// Release status when --track is set: draft | completed | inProgress.
    #[arg(long, default_value = "completed")]
    release_status: String,
    /// Staged rollout user fraction (0.0..1.0) when release-status=inProgress.
    #[arg(long)]
    user_fraction: Option<f64>,
    /// English (en-US) release notes.
    #[arg(long)]
    release_notes_en: Option<String>,
    /// Simplified Chinese (zh-CN) release notes.
    #[arg(long)]
    release_notes_zh: Option<String>,
    /// Explicit guardrail required when --track=production.
    #[arg(long)]
    allow_production: bool,
    /// Stage changes into Play Console Publishing Overview without immediately sending for review.
    #[arg(long)]
    changes_not_sent_for_review: bool,
    /// Run local AAB verification & preview upload plan without calling Google Play API.
    #[arg(long)]
    dry_run: bool,
}

#[derive(Args, Debug)]
struct UpdateTrackArgs {
    #[command(flatten)]
    auth: AuthArgs,
    /// Android package name.
    #[arg(long)]
    package_name: String,
    /// Target track: internal | alpha | beta | production.
    #[arg(long)]
    track: String,
    /// Already uploaded Android versionCode.
    #[arg(long)]
    version_code: i64,
    /// Human-readable release name (e.g. "1.4.1").
    #[arg(long)]
    release_name: Option<String>,
    /// Release status: draft | completed | inProgress | halted.
    #[arg(long, default_value = "completed")]
    status: String,
    /// Staged rollout user fraction (0.0..1.0) when status=inProgress.
    #[arg(long)]
    user_fraction: Option<f64>,
    /// English (en-US) release notes.
    #[arg(long)]
    release_notes_en: Option<String>,
    /// Simplified Chinese (zh-CN) release notes.
    #[arg(long)]
    release_notes_zh: Option<String>,
    /// Explicit guardrail required when --track=production.
    #[arg(long)]
    allow_production: bool,
    /// Stage changes into Publishing Overview without immediately sending for review.
    #[arg(long)]
    changes_not_sent_for_review: bool,
    /// Preview planned track payload without mutating Google Play.
    #[arg(long)]
    dry_run: bool,
}

#[derive(Args, Debug)]
struct SubmitReviewArgs {
    #[command(flatten)]
    auth: AuthArgs,
    /// Android package name.
    #[arg(long)]
    package_name: String,
    /// Target track to commit for review (default: production).
    #[arg(long, default_value = "production")]
    track: String,
    /// Uploaded versionCode to submit (defaults to highest uploaded bundle versionCode).
    #[arg(long)]
    version_code: Option<i64>,
    /// Human-readable release name (e.g. "1.4.1").
    #[arg(long)]
    release_name: Option<String>,
    /// Release status: completed | inProgress | draft.
    #[arg(long, default_value = "completed")]
    status: String,
    /// Staged rollout user fraction (0.0..1.0) when status=inProgress.
    #[arg(long)]
    user_fraction: Option<f64>,
    /// English (en-US) release notes.
    #[arg(long)]
    release_notes_en: Option<String>,
    /// Simplified Chinese (zh-CN) release notes.
    #[arg(long)]
    release_notes_zh: Option<String>,
    /// Explicit guardrail required when --track=production.
    #[arg(long)]
    allow_production: bool,
    /// Stage into Publishing Overview without triggering immediate Google review.
    #[arg(long)]
    changes_not_sent_for_review: bool,
    /// Actually execute edits.commit (without --confirm runs edits.validate preflight and deletes edit).
    #[arg(long)]
    confirm: bool,
    /// Optional Play Console numeric Developer ID for direct links.
    #[arg(long)]
    developer_id: Option<String>,
    /// Optional Play Console numeric App ID for direct links.
    #[arg(long)]
    app_id: Option<String>,
}

#[derive(Parser, Debug)]
#[command(
    name = "gp-release",
    version,
    about = "Pure-Rust Google Play Android Publisher API v3 release automation + AAB compliance gate + manual console checklist",
    long_about = "Automates Google Play Android Publisher API v3 workflows (auth check, pure-Rust AAB 16KB/signing/prod-clean verification, \
        store listings, graphics, AAB/symbols upload, tracks, and review commit) with zero Python/Java dependency, \
        and emits direct Play Console URLs & copy-paste values for the manual web-UI gates."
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
    /// Emit direct Google Play Console URLs & pre-filled guides for manual web-UI gates.
    ManualChecklist {
        /// Android package name (e.g. com.gamescilite.g.anubischain).
        #[arg(long)]
        package_name: String,
        /// Primary App Name (e.g. Anubis Chain).
        #[arg(long)]
        app_name: String,
        /// Optional Play Console Developer Account numeric ID.
        #[arg(long)]
        developer_id: Option<String>,
        /// Optional Play Console App numeric ID.
        #[arg(long)]
        app_id: Option<String>,
        /// Target region mode: us_only | eu_us | global.
        #[arg(long, default_value = "us_only")]
        region: String,
        /// Release network mode: online | offline.
        #[arg(long, default_value = "online")]
        online_mode: String,
        /// Target audience age bracket: 13+ | 18+.
        #[arg(long, default_value = "13+")]
        target_age: String,
    },

    /// Validate Google Play API credentials and test live edits.insert/delete permissions.
    AuthCheck {
        #[command(flatten)]
        auth: AuthArgs,
        /// Optional Android package name to run a live read-only edit insert/delete probe against.
        #[arg(long)]
        package_name: Option<String>,
        /// Only validate credentials locally without network calls.
        #[arg(long)]
        dry_run: bool,
    },

    /// Provision/find a Firebase Android app via Management REST API v1beta1, register SHA-1/SHA-256, and download google-services.json (mode 0600).
    FirebaseSetup {
        #[command(flatten)]
        auth: AuthArgs,
        /// Firebase project ID (e.g. anubis-chain).
        #[arg(long)]
        project_id: String,
        /// Android package name (e.g. com.gamescilite.g.anubischain).
        #[arg(long)]
        package_name: String,
        /// Optional Firebase Android app display nickname (used when creating a new app).
        #[arg(long)]
        display_name: Option<String>,
        /// Optional Upload/Signing certificate SHA-1 fingerprint (colon-separated or plain hex).
        #[arg(long)]
        sha1: Option<String>,
        /// Optional Upload/Signing certificate SHA-256 fingerprint (colon-separated or plain hex).
        #[arg(long)]
        sha256: Option<String>,
        /// Output path to write validated google-services.json (written with 0600 permissions).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Offline mode: validate an already-downloaded google-services.json against project-id & package-name without calling API.
        #[arg(long)]
        verify_existing: Option<PathBuf>,
        /// Validate arguments & preview planned Firebase REST API calls without network mutations.
        #[arg(long)]
        dry_run: bool,
    },

    /// Pure-Rust AAB compliance & production purity verification gate (16 KB ELF + BundleConfig + Manifest + cert SHA-256 + prod-clean + Firebase).
    VerifyAab {
        /// Path to signed .aab file.
        #[arg(long)]
        aab: PathBuf,
        /// Expected Android package name.
        #[arg(long)]
        package_name: Option<String>,
        /// Expected versionName.
        #[arg(long)]
        version_name: Option<String>,
        /// Expected versionCode.
        #[arg(long)]
        version_code: Option<i64>,
        /// Minimum required targetSdkVersion (default: 36).
        #[arg(long, default_value_t = 36)]
        min_target_sdk: u32,
        /// Release stage: prod | dev (prod enforces ARCRATE_PROD_CLEAN=1 and runtime.env purity).
        #[arg(long, default_value = "prod")]
        stage: String,
        /// Optional pinned upload signing certificate SHA-256 fingerprint.
        #[arg(long)]
        expect_cert_sha256: Option<String>,
        /// Require MJPlatformPlugin marker inside classes*.dex.
        #[arg(long)]
        require_plugin: bool,
        /// Require Zuma i18n CSV + subset font inside AAB assets.
        #[arg(long)]
        require_zuma_i18n: bool,
        /// Require minimal Firebase dual-kit (FirebaseMessaging + FirebaseCrashlytics + POST_NOTIFICATIONS + google_app_id).
        #[arg(long)]
        require_firebase: bool,
        /// Hard-reject com.google.android.gms.permission.AD_ID in AAB manifest.
        #[arg(long)]
        forbid_ad_id: bool,
        /// Hard-reject Firebase Analytics / AppMeasurement / Performance markers in AAB DEX.
        #[arg(long)]
        forbid_firebase_analytics: bool,
        /// Assert exact baked runtime.env entry (repeatable: --expect-env KEY=VAL).
        #[arg(long = "expect-env")]
        expect_env: Vec<String>,
    },

    /// Inspect live Google Play tracks, bundles, details, and store listings via Publisher API v3.
    InspectApp {
        #[command(flatten)]
        auth: AuthArgs,
        /// Android package name.
        #[arg(long)]
        package_name: String,
        /// Optional Play Console numeric Developer ID for direct links.
        #[arg(long)]
        developer_id: Option<String>,
        /// Optional Play Console numeric App ID for direct links.
        #[arg(long)]
        app_id: Option<String>,
    },

    /// Validate and sync localized Google Play store metadata & app contact details.
    SyncMetadata(Box<SyncMetadataArgs>),

    /// Validate and upload Google Play store graphics (512x512 icon, 1024x500 featureGraphic, screenshots).
    SyncGraphics {
        #[command(flatten)]
        auth: AuthArgs,
        /// Android package name.
        #[arg(long)]
        package_name: String,
        /// Directory containing store kit graphics (e.g. dist/googleplay/store_kit).
        #[arg(long)]
        assets_dir: PathBuf,
        /// Target Play Store locale (e.g. en-US or zh-CN).
        #[arg(long, default_value = "en-US")]
        locale: String,
        /// Clear existing images of each matched imageType before uploading.
        #[arg(long)]
        replace: bool,
        /// Stage changes into Publishing Overview without immediately sending for review.
        #[arg(long)]
        changes_not_sent_for_review: bool,
        /// Validate image dimensions/sizes locally without uploading.
        #[arg(long)]
        dry_run: bool,
    },

    /// Verify and upload signed .aab (+ optional debug symbols) and optionally bind to a track.
    UploadAab(Box<UploadAabArgs>),

    /// Update or promote an already uploaded versionCode on a Google Play track.
    UpdateTrack(Box<UpdateTrackArgs>),

    /// Run live edits.validate preflight and commit a track release for Google Play review.
    SubmitReview(Box<SubmitReviewArgs>),

    /// Show live Google Play release status across tracks, bundles, and direct portal URLs.
    Status {
        #[command(flatten)]
        auth: AuthArgs,
        /// Android package name.
        #[arg(long)]
        package_name: String,
        /// Optional Play Console numeric Developer ID for direct links.
        #[arg(long)]
        developer_id: Option<String>,
        /// Optional Play Console numeric App ID for direct links.
        #[arg(long)]
        app_id: Option<String>,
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
            package_name,
            app_name,
            developer_id,
            app_id,
            region,
            online_mode,
            target_age,
        } => {
            ops::validate_package_name(&package_name)?;
            let rep = manual::build_manual_checklist(
                &package_name,
                &app_name,
                developer_id.as_deref(),
                app_id.as_deref(),
                &region,
                &online_mode,
                &target_age,
            );
            Ok(serde_json::to_value(rep)?)
        }
        Commands::AuthCheck {
            auth,
            package_name,
            dry_run,
        } => {
            let loaded = GpAuth::load(auth.service_account, auth.impersonate_sa, auth.access_token)?;
            ops::op_auth_check(loaded, package_name.as_deref(), dry_run).await
        }
        Commands::FirebaseSetup {
            auth,
            project_id,
            package_name,
            display_name,
            sha1,
            sha256,
            out,
            verify_existing,
            dry_run,
        } => {
            let loaded = if verify_existing.is_some() || dry_run {
                GpAuth::load_with_gcloud_fallback(
                    auth.service_account,
                    auth.impersonate_sa,
                    auth.access_token,
                )
                .ok()
            } else {
                Some(GpAuth::load_with_gcloud_fallback(
                    auth.service_account,
                    auth.impersonate_sa,
                    auth.access_token,
                )?)
            };
            firebase::op_firebase_setup(
                loaded,
                FirebaseSetupParams {
                    project_id,
                    package_name,
                    display_name,
                    sha1,
                    sha256,
                    out,
                    verify_existing,
                    dry_run,
                },
            )
            .await
        }
        Commands::VerifyAab {
            aab,
            package_name,
            version_name,
            version_code,
            min_target_sdk,
            stage,
            expect_cert_sha256,
            require_plugin,
            require_zuma_i18n,
            require_firebase,
            forbid_ad_id,
            forbid_firebase_analytics,
            expect_env,
        } => ops::op_verify_aab(
            &aab,
            &VerifyAabOptions {
                expected_package_name: package_name,
                expected_version_name: version_name,
                expected_version_code: version_code,
                min_target_sdk,
                stage,
                expect_cert_sha256,
                require_plugin,
                require_zuma_i18n,
                require_firebase,
                forbid_ad_id,
                forbid_firebase_analytics,
                expect_env,
            },
        ),
        Commands::InspectApp {
            auth,
            package_name,
            developer_id,
            app_id,
        }
        | Commands::Status {
            auth,
            package_name,
            developer_id,
            app_id,
        } => {
            let loaded = GpAuth::load(auth.service_account, auth.impersonate_sa, auth.access_token)?;
            ops::op_inspect_app(&loaded, &package_name, developer_id.as_deref(), app_id.as_deref())
                .await
        }
        Commands::SyncMetadata(boxed) => {
            let SyncMetadataArgs {
                auth,
                package_name,
                manifest,
                locale,
                title,
                short_description,
                full_description,
                video,
                default_language,
                contact_email,
                contact_phone,
                contact_website,
                changes_not_sent_for_review,
                dry_run,
            } = *boxed;
            let mut meta = match manifest {
                Some(ref p) => ops::load_metadata_manifest(p)?,
                None => StoreMetadata::default(),
            };
            if package_name.is_some() {
                meta.package_name = package_name;
            }
            if locale.is_some() {
                meta.locale = locale;
            }
            if title.is_some() {
                meta.title = title;
            }
            if short_description.is_some() {
                meta.short_description = short_description;
            }
            if full_description.is_some() {
                meta.full_description = full_description;
            }
            if video.is_some() {
                meta.video = video;
            }
            if default_language.is_some() {
                meta.default_language = default_language;
            }
            if contact_email.is_some() {
                meta.contact_email = contact_email;
            }
            if contact_phone.is_some() {
                meta.contact_phone = contact_phone;
            }
            if contact_website.is_some() {
                meta.contact_website = contact_website;
            }
            let loaded = if dry_run {
                GpAuth::load(auth.service_account, auth.impersonate_sa, auth.access_token).ok()
            } else {
                Some(GpAuth::load(
                    auth.service_account,
                    auth.impersonate_sa,
                    auth.access_token,
                )?)
            };
            ops::op_sync_metadata(loaded, meta, dry_run, changes_not_sent_for_review).await
        }
        Commands::SyncGraphics {
            auth,
            package_name,
            assets_dir,
            locale,
            replace,
            changes_not_sent_for_review,
            dry_run,
        } => {
            let loaded = if dry_run {
                GpAuth::load(auth.service_account, auth.impersonate_sa, auth.access_token).ok()
            } else {
                Some(GpAuth::load(
                    auth.service_account,
                    auth.impersonate_sa,
                    auth.access_token,
                )?)
            };
            ops::op_sync_graphics(
                loaded,
                &package_name,
                &locale,
                &assets_dir,
                replace,
                dry_run,
                changes_not_sent_for_review,
            )
            .await
        }
        Commands::UploadAab(boxed) => {
            let UploadAabArgs {
                auth,
                package_name,
                aab,
                symbols_zip,
                mapping_file,
                expected_version_code,
                expect_cert_sha256,
                stage,
                require_firebase,
                forbid_ad_id,
                forbid_firebase_analytics,
                skip_verify,
                track,
                release_name,
                release_status,
                user_fraction,
                release_notes_en,
                release_notes_zh,
                allow_production,
                changes_not_sent_for_review,
                dry_run,
            } = *boxed;
            let loaded = if dry_run {
                GpAuth::load(auth.service_account, auth.impersonate_sa, auth.access_token).ok()
            } else {
                Some(GpAuth::load(
                    auth.service_account,
                    auth.impersonate_sa,
                    auth.access_token,
                )?)
            };
            ops::op_upload_aab(
                loaded,
                UploadAabParams {
                    package_name,
                    aab,
                    symbols_zip,
                    mapping_file,
                    expected_version_code,
                    expect_cert_sha256,
                    stage,
                    require_firebase,
                    forbid_ad_id,
                    forbid_firebase_analytics,
                    skip_verify,
                    track,
                    release_name,
                    release_status,
                    user_fraction,
                    release_notes_en,
                    release_notes_zh,
                    allow_production,
                    changes_not_sent_for_review,
                    dry_run,
                },
            )
            .await
        }
        Commands::UpdateTrack(boxed) => {
            let UpdateTrackArgs {
                auth,
                package_name,
                track,
                version_code,
                release_name,
                status,
                user_fraction,
                release_notes_en,
                release_notes_zh,
                allow_production,
                changes_not_sent_for_review,
                dry_run,
            } = *boxed;
            let loaded = if dry_run {
                GpAuth::load(auth.service_account, auth.impersonate_sa, auth.access_token).ok()
            } else {
                Some(GpAuth::load(
                    auth.service_account,
                    auth.impersonate_sa,
                    auth.access_token,
                )?)
            };
            ops::op_update_track(
                loaded,
                UpdateTrackParams {
                    package_name,
                    track,
                    version_code,
                    release_name,
                    status,
                    user_fraction,
                    release_notes_en,
                    release_notes_zh,
                    allow_production,
                    changes_not_sent_for_review,
                    dry_run,
                },
            )
            .await
        }
        Commands::SubmitReview(boxed) => {
            let SubmitReviewArgs {
                auth,
                package_name,
                track,
                version_code,
                release_name,
                status,
                user_fraction,
                release_notes_en,
                release_notes_zh,
                allow_production,
                changes_not_sent_for_review,
                confirm,
                developer_id,
                app_id,
            } = *boxed;
            let loaded = GpAuth::load(auth.service_account, auth.impersonate_sa, auth.access_token)?;
            ops::op_submit_review(
                &loaded,
                SubmitReviewParams {
                    package_name,
                    track,
                    version_code,
                    release_name,
                    status,
                    user_fraction,
                    release_notes_en,
                    release_notes_zh,
                    allow_production,
                    changes_not_sent_for_review,
                    confirm,
                    developer_id,
                    app_id,
                },
            )
            .await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    use rsa::RsaPrivateKey;
    use rsa::pkcs8::{EncodePrivateKey, LineEnding};
    use std::io::Write;

    #[test]
    fn rlit_cli_contract_is_valid() {
        rlit_cli::check_contract(&CONTRACT, &Cli::command());
        let schema = rlit_cli::schema_for(&CONTRACT, &Cli::command());
        assert_eq!(schema["contract"], 1);
        assert_eq!(schema["tool"], "gp-release");
        assert_eq!(schema["commands"].as_array().map(|a| a.len()), Some(11));
    }

    #[test]
    fn rs256_jwt_signs_valid_three_part_token() {
        let mut rng = rsa::rand_core::OsRng;
        let sk = RsaPrivateKey::new(&mut rng, 2048).unwrap();
        let pem = sk.to_pkcs8_pem(LineEnding::LF).unwrap();
        let jwt = gp::sign_rs256_jwt(
            "anubis-play@test.iam.gserviceaccount.com",
            gp::PLAY_SCOPE,
            gp::OAUTH_TOKEN_URL,
            &pem,
            300,
        )
        .unwrap();
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        assert!(!parts[2].is_empty());
    }

    #[test]
    fn manual_checklist_generates_direct_play_console_urls() {
        let rep = manual::build_manual_checklist(
            "com.gamescilite.g.anubischain",
            "Anubis Chain",
            Some("5355567320769326401"),
            Some("4976037134105456936"),
            "us_only",
            "online",
            "13+",
        );
        assert_eq!(rep.manual_gates.len(), 5);
        assert!(
            rep.manual_gates[1]
                .portal_url
                .ends_with("/app/4976037134105456936/app-content/overview")
        );
        assert!(
            rep.manual_gates[2]
                .portal_url
                .ends_with("/tracks/production?tab=countryAvailability")
        );
        assert!(!rep.manual_gates[3].required); // us_only doesn't block on EU trader immediately
    }

    #[test]
    fn metadata_validator_enforces_google_play_rules() {
        let good = StoreMetadata {
            package_name: Some("com.gamescilite.g.anubischain".into()),
            title: Some("Anubis Chain".into()),
            short_description: Some(
                "Match marbles, trigger chain reactions, and seal ancient temple gates.".into(),
            ),
            full_description: Some(
                "Two explorer brothers journey through ancient Egyptian and Mesoamerican temples, firing stone marbles to seal the gate before sunset.".into(),
            ),
            contact_email: Some("googleplay@gamesci-lite.com".into()),
            contact_website: Some("https://www.gamesci-lite.com/".into()),
            ..Default::default()
        };
        let v = ops::validate_metadata(&good);
        assert!(v.ok, "unexpected errors: {:?}", v.errors);

        let bad = StoreMetadata {
            title: Some("A".repeat(31)),
            short_description: Some("B".repeat(81)),
            full_description: Some("Classic Zuma marble shooter on iPhone App Store.".into()),
            ..Default::default()
        };
        let v2 = ops::validate_metadata(&bad);
        assert!(!v2.ok);
        assert!(v2.errors.len() >= 3);
        assert!(!v2.warnings.is_empty());
    }

    #[test]
    fn bundle_config_and_elf64_parsers_verify_16k_alignment() {
        // Real BundleConfig.pb prefix with PAGE_ALIGNMENT_16K (alignment = 2)
        let bc_hex = "0a081206312e31372e31120c0a0012040801100232020801";
        let bc_bytes = hex::decode(bc_hex).unwrap();
        let info = verify::parse_bundle_config_pb(&bc_bytes);
        assert_eq!(info.bundletool_version.as_deref(), Some("1.17.1"));
        assert!(info.uncompress_native_libs);
        assert!(info.page_alignment_16k);
        assert_eq!(info.page_alignment, "PAGE_ALIGNMENT_16K");

        // Minimal synthetic ELF64 with one PT_LOAD at p_align = 16384
        let mut elf = vec![0u8; 128];
        elf[0..4].copy_from_slice(b"\x7fELF");
        elf[4] = 2; // 64-bit
        elf[5] = 1; // little-endian
        elf[32..40].copy_from_slice(&64u64.to_le_bytes()); // e_phoff
        elf[54..56].copy_from_slice(&56u16.to_le_bytes()); // e_phentsize
        elf[56..58].copy_from_slice(&1u16.to_le_bytes()); // e_phnum
        elf[64..68].copy_from_slice(&1u32.to_le_bytes()); // PT_LOAD
        elf[64 + 48..64 + 56].copy_from_slice(&16384u64.to_le_bytes());
        let aligns = verify::parse_elf64_load_alignments(&elf).unwrap();
        assert_eq!(aligns, vec![16384]);
    }

    #[test]
    fn graphics_validator_accepts_icon_feature_and_phone_shots() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("icons")).unwrap();
        std::fs::create_dir_all(dir.path().join("images")).unwrap();
        std::fs::create_dir_all(dir.path().join("screenshots/phone")).unwrap();

        let make_png = |p: PathBuf, w: u32, h: u32| {
            let img = image::RgbImage::new(w, h);
            img.save(&p).unwrap();
        };
        make_png(dir.path().join("icons/icon_512x512.png"), 512, 512);
        make_png(dir.path().join("icons/icon_1024x1024.png"), 1024, 1024);
        make_png(
            dir.path().join("images/feature-graphic-1024x500.jpg"),
            1024,
            500,
        );
        make_png(dir.path().join("screenshots/phone/01.jpg"), 1080, 1920);
        make_png(dir.path().join("screenshots/phone/02.jpg"), 1080, 1920);

        let got = ops::discover_and_validate_graphics(dir.path()).unwrap();
        assert_eq!(got.len(), 4);
        assert!(got.iter().any(|g| g.image_type == "icon"));
        assert!(got.iter().any(|g| g.image_type == "featureGraphic"));
        assert_eq!(
            got.iter().filter(|g| g.image_type == "phoneScreenshots").count(),
            2
        );
    }

    #[test]
    fn synthetic_aab_verifier_detects_missing_clean_marker_in_prod() {
        let dir = tempfile::tempdir().unwrap();
        let aab_path = dir.path().join("test.aab");
        {
            let f = std::fs::File::create(&aab_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opt = zip::write::SimpleFileOptions::default();
            zw.start_file("BundleConfig.pb", opt).unwrap();
            zw.write_all(&hex::decode("0a081206312e31372e31120c0a0012040801100232020801").unwrap())
                .unwrap();
            zw.finish().unwrap();
        }
        let rep = verify::verify_aab_file(
            &aab_path,
            &VerifyAabOptions {
                stage: "prod".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!rep.ok);
        assert!(rep.bundle_config.page_alignment_16k);
        assert!(!rep.errors.is_empty());
    }

    #[test]
    fn firebase_google_services_validator_and_sha_normalizer_work() {
        let sha1 = firebase::normalize_sha_fingerprint(
            "54:0E:7A:37:DC:19:DA:DF:E5:9A:13:FC:9A:76:6A:8C:B6:58:71:FD",
            40,
            "SHA-1",
        )
        .unwrap();
        assert_eq!(sha1, "540e7a37dc19dadfe59a13fc9a766a8cb65871fd");
        assert!(firebase::normalize_sha_fingerprint("deadbeef", 40, "SHA-1").is_err());

        let sample = br#"{
            "project_info": {"project_id": "anubis-chain", "project_number": "1062640475591"},
            "client": [{
                "client_info": {
                    "mobilesdk_app_id": "1:1062640475591:android:64de783760754b13258de2",
                    "android_client_info": {"package_name": "com.gamescilite.g.anubischain"}
                }
            }]
        }"#;
        let ok = firebase::validate_google_services_json_bytes(
            sample,
            Some("anubis-chain"),
            Some("com.gamescilite.g.anubischain"),
        )
        .unwrap();
        assert_eq!(ok.project_id, "anubis-chain");
        assert_eq!(
            ok.mobilesdk_app_id,
            "1:1062640475591:android:64de783760754b13258de2"
        );
        assert!(
            firebase::validate_google_services_json_bytes(
                sample,
                Some("anubis-chain"),
                Some("com.wrong.app")
            )
            .is_err()
        );
    }

    #[test]
    fn aab_verifier_enforces_minimal_firebase_and_forbids_analytics() {
        let dir = tempfile::tempdir().unwrap();
        let aab_path = dir.path().join("fb.aab");
        {
            let f = std::fs::File::create(&aab_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opt = zip::write::SimpleFileOptions::default();
            zw.start_file("BundleConfig.pb", opt).unwrap();
            zw.write_all(&hex::decode("0a081206312e31372e31120c0a0012040801100232020801").unwrap())
                .unwrap();
            zw.start_file("base/dex/classes.dex", opt).unwrap();
            zw.write_all(
                b"com/google/firebase/messaging/FirebaseMessaging\0\
                  com/google/firebase/crashlytics/FirebaseCrashlytics\0\
                  com/google/firebase/analytics/FirebaseAnalytics",
            )
            .unwrap();
            zw.start_file("base/resources.pb", opt).unwrap();
            zw.write_all(b"google_app_id").unwrap();
            zw.finish().unwrap();
        }
        let rep = verify::verify_aab_file(
            &aab_path,
            &VerifyAabOptions {
                stage: "dev".into(),
                require_firebase: true,
                forbid_ad_id: true,
                forbid_firebase_analytics: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(rep.firebase_messaging_linked);
        assert!(rep.firebase_crashlytics_linked);
        assert!(rep.firebase_analytics_linked);
        assert!(rep.firebase_resources_present);
        assert!(
            rep.errors
                .iter()
                .any(|e| e.contains("Firebase Analytics"))
        );
        assert!(
            rep.errors
                .iter()
                .any(|e| e.contains("POST_NOTIFICATIONS"))
        );
    }
}
