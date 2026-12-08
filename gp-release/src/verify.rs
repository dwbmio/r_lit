//! Pure-Rust Google Play AAB compliance & production purity verifier.
//! Zero external dependency on bundletool / aapt2 / readelf / keytool / Python:
//! - Parses `BundleConfig.pb` protobuf wire format for `PAGE_ALIGNMENT_16K`
//! - Parses `base/manifest/AndroidManifest.xml` proto-XML for package/versionCode/versionName/minSdk/targetSdk/permissions
//! - Parses 64-bit ELF `PT_LOAD` headers directly for `p_align >= 16384` (16 KB)
//! - Extracts X.509 certificates from `META-INF/*.{RSA,EC,DSA}` PKCS#7 DER and computes SHA-256
//! - Verifies `ARCRATE_PROD_CLEAN=1`, zero debug markers, `runtime.env` prod purity, MJPlatform DEX, and Zuma i18n assets

use crate::error::{ReleaseError, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use zip::ZipArchive;

pub const PAGE_SIZE_16K: u64 = 16_384;

const FORBIDDEN_BINARY_MARKERS: &[&[u8]] = &[
    b"ARCRATE_DEV_TOOLS=1",
    b"MJDebugHud",
    b"MJDevComponent",
    b"MJPerfOverlay",
    b"MJNetOverlay",
    b"PerfDumpTimer",
    b"DrawAuditTimer",
    b"DevTouchDriver",
    b"MJ_DEV_TOUCH_SCRIPT",
];

const CLEAN_BINARY_MARKER: &[u8] = b"ARCRATE_PROD_CLEAN=1";
const PLUGIN_DEX_MARKER: &[u8] = b"com/hungrystudio/mjplatform/MJPlatformPlugin";
const PGS_DEX_MARKER: &[u8] = b"com/google/android/gms/games/provider/PlayGamesInitProvider";
const FIREBASE_MESSAGING_DEX_MARKER: &[u8] = b"com/google/firebase/messaging/FirebaseMessaging";
const FIREBASE_CRASHLYTICS_DEX_MARKER: &[u8] = b"com/google/firebase/crashlytics/FirebaseCrashlytics";
const FIREBASE_FORBIDDEN_DEX_MARKERS: &[&[u8]] = &[
    b"com/google/firebase/analytics/FirebaseAnalytics",
    b"com/google/android/gms/measurement/AppMeasurement",
    b"com/google/firebase/perf/FirebasePerformance",
];
const AD_ID_PERMISSION: &str = "com.google.android.gms.permission.AD_ID";
const POST_NOTIFICATIONS_PERMISSION: &str = "android.permission.POST_NOTIFICATIONS";

const FORBIDDEN_TRUE_ENV_KEYS: &[&str] = &[
    "MJ_DEV_TRAFFIC_LIGHT",
    "MJ_DEV_NET_HUD",
    "MJ_DEV_SKIP_SPLASH",
    "MJ_DEV_SKIP_MENU",
    "MJ_DEV_SKIP_GUIDE",
    "MJ_DEV_PERF_DUMP",
    "MJ_DEV_DRAW_AUDIT",
    "MJ_DEV_FAKE_OPT_SECS",
    "MJ_DEV_TOUCH_SCRIPT",
    "MJ_SHOT",
    "MJ_LEADERBOARD_MOCK",
    "MJ_CLASSROOM_WX_DEBUG",
    "MJ_SKIP_CONFIG_SYNC",
    "MJ_ZUMA_AUTOPLAY",
    "MJ_ZUMA_PAUSE_AT",
    "MJ_ZUMA_DEMO_PACK_UI",
    "MJ_ZUMA_AD_SLOTS",
    "MJ_ZUMA_TUTORIAL",
    "MJ_AUDIO_MUTE",
    "MJ_VERBOSE_LOG",
    "MJ_ZUMA_VERBOSE_LOG",
    "MJ_RACING_VERBOSE_LOG",
    "MJ_DOWN100_VERBOSE_LOG",
    "MJ_TUNG_VERBOSE_LOG",
];

#[derive(Debug, Clone, Default)]
pub struct VerifyAabOptions {
    pub expected_package_name: Option<String>,
    pub expected_version_name: Option<String>,
    pub expected_version_code: Option<i64>,
    pub min_target_sdk: u32,
    pub stage: String,
    pub expect_cert_sha256: Option<String>,
    pub require_plugin: bool,
    pub require_zuma_i18n: bool,
    pub require_firebase: bool,
    pub forbid_ad_id: bool,
    pub forbid_firebase_analytics: bool,
    pub expect_env: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ElfLibCheck {
    pub path: String,
    pub abi: String,
    pub load_alignments: Vec<u64>,
    pub aligned_16k: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct BundleConfigInfo {
    pub bundletool_version: Option<String>,
    pub uncompress_native_libs: bool,
    pub page_alignment: String,
    pub page_alignment_16k: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ManifestInfo {
    pub package_name: Option<String>,
    pub version_code: Option<i64>,
    pub version_name: Option<String>,
    pub min_sdk: Option<u32>,
    pub target_sdk: Option<u32>,
    pub permissions: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AabVerifyReport {
    pub ok: bool,
    pub aab_path: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub stage: String,
    pub entry_count: usize,
    pub manifest: ManifestInfo,
    pub bundle_config: BundleConfigInfo,
    pub abis: Vec<String>,
    pub native_libs: Vec<ElfLibCheck>,
    pub signing_certs_sha256: Vec<String>,
    pub plugin_present: bool,
    pub pgs_linked: bool,
    pub firebase_messaging_linked: bool,
    pub firebase_crashlytics_linked: bool,
    pub firebase_analytics_linked: bool,
    pub firebase_resources_present: bool,
    pub ad_id_permission_present: bool,
    pub prod_clean_marker: Option<bool>,
    pub runtime_env_path: Option<String>,
    pub runtime_env_summary: BTreeMap<String, String>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn verify_aab_file(path: &Path, opts: &VerifyAabOptions) -> Result<AabVerifyReport> {
    if !path.is_file() {
        return Err(ReleaseError::Verify(format!(
            "AAB 文件不存在: {}",
            path.display()
        )));
    }
    let meta = std::fs::metadata(path)?;
    let size_bytes = meta.len();
    let sha256 = sha256_file_hex(path)?;

    let file = File::open(path)?;
    let mut zip = ZipArchive::new(file).map_err(|e| {
        ReleaseError::Verify(format!("AAB 不是合法 ZIP 归档 {}: {e}", path.display()))
    })?;

    let entry_count = zip.len();
    let mut names: Vec<String> = Vec::with_capacity(entry_count);
    for i in 0..entry_count {
        if let Ok(entry) = zip.by_index(i) {
            names.push(entry.name().to_string());
        }
    }
    let name_set: BTreeSet<&str> = names.iter().map(String::as_str).collect();

    let mut errors = Vec::new();
    let mut warnings = Vec::new();

    // 1. BundleConfig.pb
    let bundle_config = if name_set.contains("BundleConfig.pb") {
        let bytes = read_zip_entry(&mut zip, "BundleConfig.pb")?;
        parse_bundle_config_pb(&bytes)
    } else {
        errors.push("AAB 缺少顶层 BundleConfig.pb".into());
        BundleConfigInfo::default()
    };
    if !bundle_config.page_alignment_16k {
        errors.push(format!(
            "AAB BundleConfig.pb 未启用 PAGE_ALIGNMENT_16K（当前: {}）",
            bundle_config.page_alignment
        ));
    }

    // 2. base/manifest/AndroidManifest.xml (proto-XML)
    let manifest = if name_set.contains("base/manifest/AndroidManifest.xml") {
        let bytes = read_zip_entry(&mut zip, "base/manifest/AndroidManifest.xml")?;
        parse_manifest_pb(&bytes)
    } else {
        errors.push("AAB 缺少 base/manifest/AndroidManifest.xml".into());
        ManifestInfo::default()
    };

    if let Some(exp_pkg) = opts.expected_package_name.as_deref().filter(|s| !s.is_empty())
        && manifest.package_name.as_deref() != Some(exp_pkg)
    {
        errors.push(format!(
            "包名不匹配: got={:?} want={exp_pkg:?}",
            manifest.package_name
        ));
    }
    if let Some(exp_vn) = opts.expected_version_name.as_deref().filter(|s| !s.is_empty())
        && manifest.version_name.as_deref() != Some(exp_vn)
    {
        errors.push(format!(
            "versionName 不匹配: got={:?} want={exp_vn:?}",
            manifest.version_name
        ));
    }
    if let Some(exp_vc) = opts.expected_version_code
        && manifest.version_code != Some(exp_vc)
    {
        errors.push(format!(
            "versionCode 不匹配: got={:?} want={exp_vc}",
            manifest.version_code
        ));
    }
    if opts.min_target_sdk > 0 {
        match manifest.target_sdk {
            Some(ts) if ts >= opts.min_target_sdk => {}
            other => errors.push(format!(
                "targetSdkVersion 不达标: got={other:?} want>={}",
                opts.min_target_sdk
            )),
        }
    }

    // 3. Signing certificates (META-INF/*.RSA / *.EC / *.DSA)
    let mut signing_certs_sha256 = Vec::new();
    for name in &names {
        if name.starts_with("META-INF/")
            && (name.ends_with(".RSA") || name.ends_with(".EC") || name.ends_with(".DSA"))
        {
            let bytes = read_zip_entry(&mut zip, name)?;
            for cert_der in extract_pkcs7_certificates(&bytes) {
                let fp = format_sha256_colon(&Sha256::digest(&cert_der));
                if !signing_certs_sha256.contains(&fp) {
                    signing_certs_sha256.push(fp);
                }
            }
        }
    }
    if signing_certs_sha256.is_empty() {
        errors.push("AAB 未签名或无法从 META-INF/*.{RSA,EC,DSA} 提取签名证书".into());
    }
    if let Some(exp_fp) = opts.expect_cert_sha256.as_deref().filter(|s| !s.trim().is_empty()) {
        let want = normalize_hex(exp_fp);
        let matched = signing_certs_sha256
            .iter()
            .any(|fp| normalize_hex(fp) == want);
        if !matched {
            errors.push(format!(
                "上传签名证书 SHA-256 不匹配: got={signing_certs_sha256:?} want={exp_fp}"
            ));
        }
    }

    // 4. Native ELF libraries (arm64-v8a / x86_64 16 KB alignment + prod clean marker)
    let mut abi_set = BTreeSet::new();
    let mut native_libs = Vec::new();
    let mut prod_clean_marker = None;
    let is_prod = opts.stage.eq_ignore_ascii_case("prod");

    for name in &names {
        if !name.ends_with(".so") {
            continue;
        }
        let Some(abi) = extract_so_abi(name) else {
            continue;
        };
        abi_set.insert(abi.to_string());
        let bytes = read_zip_entry(&mut zip, name)?;

        if abi == "arm64-v8a" || abi == "x86_64" {
            match parse_elf64_load_alignments(&bytes) {
                Ok(aligns) => {
                    let aligned_16k =
                        !aligns.is_empty() && aligns.iter().all(|&a| a >= PAGE_SIZE_16K);
                    if !aligned_16k {
                        errors.push(format!(
                            "16 KB ELF 对齐失败: {name} (PT_LOAD p_align={aligns:?})"
                        ));
                    }
                    native_libs.push(ElfLibCheck {
                        path: name.clone(),
                        abi: abi.to_string(),
                        load_alignments: aligns,
                        aligned_16k,
                    });
                }
                Err(e) => {
                    errors.push(format!("无法解析 ELF64 {name}: {e}"));
                }
            }
        }

        if name.ends_with("libgd_main_extension.so") {
            let has_clean = find_subslice(&bytes, CLEAN_BINARY_MARKER);
            prod_clean_marker = Some(has_clean);
            if is_prod {
                if !has_clean {
                    errors.push(format!(
                        "{name}: 缺少正式纯净编译标记 ARCRATE_PROD_CLEAN=1"
                    ));
                }
                for marker in FORBIDDEN_BINARY_MARKERS {
                    if find_subslice(&bytes, marker) {
                        errors.push(format!(
                            "{name}: prod 二进制严禁包含调试标记 {:?}",
                            String::from_utf8_lossy(marker)
                        ));
                    }
                }
            }
        }
    }
    let abis: Vec<String> = abi_set.into_iter().collect();
    if !abis.iter().any(|a| a == "arm64-v8a") {
        errors.push("AAB 缺少 arm64-v8a 原生库".into());
    }
    if native_libs.is_empty() {
        errors.push("AAB 未找到任何 64 位 .so 原生库".into());
    }

    // 5. DEX markers (MJPlatformPlugin & PGS)
    let mut dex_bytes = Vec::new();
    for name in &names {
        if name.ends_with(".dex") && name.contains("/dex/classes") {
            dex_bytes.extend_from_slice(&read_zip_entry(&mut zip, name)?);
        }
    }
    let plugin_present = find_subslice(&dex_bytes, PLUGIN_DEX_MARKER);
    let pgs_linked = find_subslice(&dex_bytes, PGS_DEX_MARKER);
    let firebase_messaging_linked = find_subslice(&dex_bytes, FIREBASE_MESSAGING_DEX_MARKER);
    let firebase_crashlytics_linked = find_subslice(&dex_bytes, FIREBASE_CRASHLYTICS_DEX_MARKER);
    let forbidden_fb_hits: Vec<&str> = FIREBASE_FORBIDDEN_DEX_MARKERS
        .iter()
        .filter(|m| find_subslice(&dex_bytes, m))
        .map(|m| std::str::from_utf8(m).unwrap_or("unknown"))
        .collect();
    let firebase_analytics_linked = !forbidden_fb_hits.is_empty();
    let firebase_resources_present = if name_set.contains("base/resources.pb") {
        let res_bytes = read_zip_entry(&mut zip, "base/resources.pb")?;
        find_subslice(&res_bytes, b"google_app_id")
    } else {
        false
    };
    if opts.require_plugin && !plugin_present {
        errors.push("DEX 中缺少 MJPlatformPlugin（Godot Android plugin v2 未打包生效）".into());
    }
    if opts.require_firebase {
        if !firebase_messaging_linked {
            errors.push("DEX 中缺少 FirebaseMessaging（未接入 FCM 推送模块）".into());
        }
        if !firebase_crashlytics_linked {
            errors.push("DEX 中缺少 FirebaseCrashlytics（未接入 Crashlytics 崩溃监控模块）".into());
        }
        if !manifest
            .permissions
            .iter()
            .any(|p| p == POST_NOTIFICATIONS_PERMISSION)
        {
            errors.push(format!(
                "Manifest 缺少 Android 13+ 通知权限 {POST_NOTIFICATIONS_PERMISSION}"
            ));
        }
        if name_set.contains("base/resources.pb") && !firebase_resources_present {
            errors.push(
                "base/resources.pb 缺少 google_app_id（google-services Gradle 插件未生效或缺失 google-services.json）"
                    .into(),
            );
        }
    }
    if opts.forbid_firebase_analytics && firebase_analytics_linked {
        errors.push(format!(
            "DEX 严禁包含 Firebase Analytics / Measurement / Performance 模块: {}",
            forbidden_fb_hits.join(", ")
        ));
    }

    // 6. runtime.env & Zuma i18n assets
    let runtime_env_path = names
        .iter()
        .find(|n| n.ends_with("assets/env/runtime.env"))
        .cloned();
    let mut runtime_env_summary = BTreeMap::new();
    if let Some(ref env_path) = runtime_env_path {
        let env_text = String::from_utf8_lossy(&read_zip_entry(&mut zip, env_path)?).to_string();
        let parsed = parse_env_text(&env_text);
        for (k, v) in &parsed {
            if k.contains("KEY") || k.contains("SECRET") || k.contains("TOKEN") {
                runtime_env_summary.insert(
                    k.clone(),
                    if v.is_empty() {
                        "".into()
                    } else {
                        format!("<REDACTED:{}B>", v.len())
                    },
                );
            } else {
                runtime_env_summary.insert(k.clone(), v.clone());
            }
        }
        if is_prod {
            check_prod_env(&parsed, env_path, &mut errors);
        }
        for spec in &opts.expect_env {
            if let Some((k, want)) = spec.split_once('=') {
                let got = parsed.get(k.trim()).map(String::as_str).unwrap_or("");
                if got != want.trim() {
                    errors.push(format!(
                        "runtime.env 期望 {}={:?}，实际为 {:?}",
                        k.trim(),
                        want.trim(),
                        got
                    ));
                }
            } else {
                errors.push(format!("无效的 --expect-env 格式（需 KEY=VAL）: {spec}"));
            }
        }
    } else if is_prod || opts.require_zuma_i18n || !opts.expect_env.is_empty() {
        errors.push("AAB 缺少内嵌 assets/env/runtime.env".into());
    }

    if opts.require_zuma_i18n {
        let has_csv = names.iter().any(|n| n.ends_with("assets/zuma/i18n/zuma_text.csv"));
        let has_woff2 = names.iter().any(|n| n.ends_with("assets/zuma/fonts/zuma_ui.woff2"));
        let has_tres = names.iter().any(|n| {
            n.ends_with("assets/zuma/fonts/zuma_ui.tres")
                || n.ends_with("assets/zuma/fonts/zuma_ui.tres.remap")
        });
        if !has_csv {
            errors.push("AAB 缺少 assets/zuma/i18n/zuma_text.csv".into());
        }
        if !has_woff2 {
            errors.push("AAB 缺少 assets/zuma/fonts/zuma_ui.woff2".into());
        }
        if !has_tres {
            errors.push("AAB 缺少 assets/zuma/fonts/zuma_ui.tres[.remap]".into());
        }
    }

    let ad_id_permission_present = manifest
        .permissions
        .iter()
        .any(|p| p == AD_ID_PERMISSION);
    if ad_id_permission_present {
        if opts.forbid_ad_id {
            errors.push(format!(
                "Manifest 严禁包含广告 ID 权限 {AD_ID_PERMISSION}（已启用 --forbid-ad-id 门禁）"
            ));
        } else {
            warnings.push("Manifest 包含 AD_ID 权限，请在 Play Console 广告 ID 声明中如实勾选".into());
        }
    }

    let ok = errors.is_empty();
    Ok(AabVerifyReport {
        ok,
        aab_path: path.display().to_string(),
        size_bytes,
        sha256,
        stage: opts.stage.clone(),
        entry_count,
        manifest,
        bundle_config,
        abis,
        native_libs,
        signing_certs_sha256,
        plugin_present,
        pgs_linked,
        firebase_messaging_linked,
        firebase_crashlytics_linked,
        firebase_analytics_linked,
        firebase_resources_present,
        ad_id_permission_present,
        prod_clean_marker,
        runtime_env_path,
        runtime_env_summary,
        errors,
        warnings,
    })
}

fn read_zip_entry(zip: &mut ZipArchive<File>, name: &str) -> Result<Vec<u8>> {
    let mut entry = zip
        .by_name(name)
        .map_err(|e| ReleaseError::Verify(format!("读取 AAB 条目 {name} 失败: {e}")))?;
    let mut buf = Vec::with_capacity(entry.size() as usize);
    entry.read_to_end(&mut buf)?;
    Ok(buf)
}

fn sha256_file_hex(path: &Path) -> Result<String> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn format_sha256_colon(digest: &[u8]) -> String {
    digest
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

fn normalize_hex(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect::<String>()
        .to_ascii_lowercase()
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn extract_so_abi(path: &str) -> Option<&str> {
    let parts: Vec<&str> = path.split('/').collect();
    for i in 0..parts.len().saturating_sub(2) {
        if parts[i] == "lib" {
            return Some(parts[i + 1]);
        }
    }
    None
}

fn parse_env_text(text: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            map.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    map
}

fn is_truthy(val: &str) -> bool {
    let v = val.trim().to_ascii_lowercase();
    !v.is_empty() && !matches!(v.as_str(), "0" | "false" | "no" | "off")
}

fn check_prod_env(kv: &BTreeMap<String, String>, label: &str, errors: &mut Vec<String>) {
    let env_name = kv.get("MJ_ENV_NAME").map(String::as_str).unwrap_or("");
    if !env_name.starts_with("prod-") {
        errors.push(format!(
            "{label}: prod 档位要求 MJ_ENV_NAME 以 'prod-' 开头，实际为 {env_name:?}"
        ));
    }
    for (k, v) in kv {
        if (k.starts_with("MJ_DEV_") || FORBIDDEN_TRUE_ENV_KEYS.contains(&k.as_str()))
            && is_truthy(v)
        {
            errors.push(format!("{label}: prod 禁止开启调试/开发开关 {k}={v:?}"));
        }
        let lower = v.to_ascii_lowercase();
        if lower.contains("127.0.0.1")
            || lower.contains("localhost")
            || lower.contains("10.254.")
            || lower.contains("/env-dev")
        {
            errors.push(format!("{label}: prod 禁止包含本地/内网/dev 地址 {k}={v:?}"));
        }
    }
    for req_zero in [
        "MJ_DEV_TRAFFIC_LIGHT",
        "MJ_DEV_NET_HUD",
        "MJ_DEV_TOUCH_SCRIPT",
        "MJ_LEADERBOARD_MOCK",
    ] {
        match kv.get(req_zero) {
            Some(v) if !is_truthy(v) => {}
            _ => errors.push(format!("{label}: prod 必须显式关闭 {req_zero}（0 或空）")),
        }
    }
}

// ---------------------------------------------------------------------------
// Pure-Rust 64-bit ELF PT_LOAD alignment parser
// ---------------------------------------------------------------------------

pub fn parse_elf64_load_alignments(bytes: &[u8]) -> std::result::Result<Vec<u64>, String> {
    if bytes.len() < 64 || &bytes[0..4] != b"\x7fELF" {
        return Err("不是有效 ELF 文件".into());
    }
    if bytes[4] != 2 {
        return Err(format!("非 64 位 ELF (EI_CLASS={})", bytes[4]));
    }
    if bytes[5] != 1 {
        return Err(format!("仅支持小端 ELF64 (EI_DATA={})", bytes[5]));
    }
    let e_phoff = u64::from_le_bytes(bytes[32..40].try_into().unwrap()) as usize;
    let e_phentsize = u16::from_le_bytes(bytes[54..56].try_into().unwrap()) as usize;
    let e_phnum = u16::from_le_bytes(bytes[56..58].try_into().unwrap()) as usize;
    if e_phentsize < 56 || e_phnum == 0 {
        return Err("ELF Program Header 表为空或条目长度异常".into());
    }
    let mut aligns = Vec::new();
    for i in 0..e_phnum {
        let off = e_phoff
            .checked_add(i * e_phentsize)
            .ok_or_else(|| "ELF Program Header 偏移溢出".to_string())?;
        if off + 56 > bytes.len() {
            return Err("ELF Program Header 超出文件长度".into());
        }
        let p_type = u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
        if p_type == 1 {
            // PT_LOAD
            let p_align = u64::from_le_bytes(bytes[off + 48..off + 56].try_into().unwrap());
            aligns.push(p_align);
        }
    }
    Ok(aligns)
}

// ---------------------------------------------------------------------------
// Minimal Pure-Rust Protobuf Wire Decoder (BundleConfig.pb & AndroidManifest.xml)
// ---------------------------------------------------------------------------

enum PbVal<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Skip,
}

fn read_pb_varint(buf: &[u8], pos: &mut usize) -> Option<u64> {
    let mut shift = 0u32;
    let mut out = 0u64;
    while *pos < buf.len() && shift < 64 {
        let b = buf[*pos];
        *pos += 1;
        out |= ((b & 0x7f) as u64) << shift;
        if (b & 0x80) == 0 {
            return Some(out);
        }
        shift += 7;
    }
    None
}

fn iter_pb_fields(buf: &[u8]) -> Vec<(u32, PbVal<'_>)> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < buf.len() {
        let Some(tag) = read_pb_varint(buf, &mut pos) else {
            break;
        };
        let field_num = (tag >> 3) as u32;
        let wire_type = (tag & 0x7) as u8;
        match wire_type {
            0 => {
                let Some(v) = read_pb_varint(buf, &mut pos) else {
                    break;
                };
                out.push((field_num, PbVal::Varint(v)));
            }
            1 => {
                if pos + 8 > buf.len() {
                    break;
                }
                pos += 8;
                out.push((field_num, PbVal::Skip));
            }
            2 => {
                let Some(len) = read_pb_varint(buf, &mut pos) else {
                    break;
                };
                let len = len as usize;
                if pos.saturating_add(len) > buf.len() {
                    break;
                }
                let slice = &buf[pos..pos + len];
                pos += len;
                out.push((field_num, PbVal::Bytes(slice)));
            }
            5 => {
                if pos + 4 > buf.len() {
                    break;
                }
                pos += 4;
                out.push((field_num, PbVal::Skip));
            }
            _ => break,
        }
    }
    out
}

pub fn parse_bundle_config_pb(bytes: &[u8]) -> BundleConfigInfo {
    let mut info = BundleConfigInfo {
        bundletool_version: None,
        uncompress_native_libs: false,
        page_alignment: "PAGE_ALIGNMENT_UNSPECIFIED".into(),
        page_alignment_16k: false,
    };
    for (fnum, val) in iter_pb_fields(bytes) {
        match (fnum, val) {
            (1, PbVal::Bytes(bt)) => {
                for (bf, bval) in iter_pb_fields(bt) {
                    if bf == 2
                        && let PbVal::Bytes(s) = bval
                    {
                        info.bundletool_version =
                            Some(String::from_utf8_lossy(s).to_string());
                    }
                }
            }
            (2, PbVal::Bytes(opt)) => {
                for (of, oval) in iter_pb_fields(opt) {
                    if of == 2
                        && let PbVal::Bytes(uncomp) = oval
                    {
                        for (uf, uval) in iter_pb_fields(uncomp) {
                            match (uf, uval) {
                                (1, PbVal::Varint(v)) => info.uncompress_native_libs = v != 0,
                                (2, PbVal::Varint(align)) => {
                                    info.page_alignment = match align {
                                        1 => "PAGE_ALIGNMENT_4K".into(),
                                        2 => "PAGE_ALIGNMENT_16K".into(),
                                        other => format!("PAGE_ALIGNMENT_UNKNOWN({other})"),
                                    };
                                    info.page_alignment_16k = align == 2;
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    info
}

pub fn parse_manifest_pb(bytes: &[u8]) -> ManifestInfo {
    let mut info = ManifestInfo::default();
    let mut perms = BTreeSet::new();
    walk_xml_node(bytes, &mut info, &mut perms);
    info.permissions = perms.into_iter().collect();
    info
}

fn walk_xml_node(node_bytes: &[u8], info: &mut ManifestInfo, perms: &mut BTreeSet<String>) {
    for (fnum, val) in iter_pb_fields(node_bytes) {
        if fnum == 1
            && let PbVal::Bytes(elem_bytes) = val
        {
            walk_xml_element(elem_bytes, info, perms);
        }
    }
}

fn walk_xml_element(elem_bytes: &[u8], info: &mut ManifestInfo, perms: &mut BTreeSet<String>) {
    let mut tag_name = String::new();
    let mut attrs: Vec<(String, String)> = Vec::new();
    let mut children: Vec<&[u8]> = Vec::new();

    for (fnum, val) in iter_pb_fields(elem_bytes) {
        match (fnum, val) {
            (3, PbVal::Bytes(s)) => tag_name = String::from_utf8_lossy(s).to_string(),
            (4, PbVal::Bytes(attr_bytes)) => {
                let mut aname = String::new();
                let mut aval = String::new();
                for (af, av) in iter_pb_fields(attr_bytes) {
                    match (af, av) {
                        (2, PbVal::Bytes(s)) => aname = String::from_utf8_lossy(s).to_string(),
                        (3, PbVal::Bytes(s)) => aval = String::from_utf8_lossy(s).to_string(),
                        _ => {}
                    }
                }
                if !aname.is_empty() {
                    attrs.push((aname, aval));
                }
            }
            (5, PbVal::Bytes(child)) => children.push(child),
            _ => {}
        }
    }

    match tag_name.as_str() {
        "manifest" => {
            for (k, v) in &attrs {
                match k.as_str() {
                    "package" if !v.is_empty() => info.package_name = Some(v.clone()),
                    "versionCode" => {
                        if let Ok(n) = v.parse::<i64>() {
                            info.version_code = Some(n);
                        }
                    }
                    "versionName" if !v.is_empty() => info.version_name = Some(v.clone()),
                    _ => {}
                }
            }
        }
        "uses-sdk" => {
            for (k, v) in &attrs {
                match k.as_str() {
                    "minSdkVersion" => {
                        if let Ok(n) = v.parse::<u32>() {
                            info.min_sdk = Some(n);
                        }
                    }
                    "targetSdkVersion" => {
                        if let Ok(n) = v.parse::<u32>() {
                            info.target_sdk = Some(n);
                        }
                    }
                    _ => {}
                }
            }
        }
        "uses-permission" | "uses-permission-sdk-23" => {
            for (k, v) in &attrs {
                if k == "name" && !v.is_empty() {
                    perms.insert(v.clone());
                }
            }
        }
        _ => {}
    }

    for child in children {
        walk_xml_node(child, info, perms);
    }
}

// ---------------------------------------------------------------------------
// Minimal Pure-Rust ASN.1 DER PKCS#7 SignedData X.509 Certificate Extractor
// ---------------------------------------------------------------------------

struct DerTlv<'a> {
    tag: u8,
    raw: &'a [u8],
    value: &'a [u8],
}

fn read_der_tlv<'a>(buf: &'a [u8], pos: &mut usize) -> Option<DerTlv<'a>> {
    let start = *pos;
    if *pos + 2 > buf.len() {
        return None;
    }
    let tag = buf[*pos];
    *pos += 1;
    let first_len = buf[*pos];
    *pos += 1;
    let len = if (first_len & 0x80) == 0 {
        first_len as usize
    } else {
        let num_bytes = (first_len & 0x7f) as usize;
        if num_bytes == 0 || num_bytes > 4 || *pos + num_bytes > buf.len() {
            return None;
        }
        let mut v = 0usize;
        for _ in 0..num_bytes {
            v = (v << 8) | (buf[*pos] as usize);
            *pos += 1;
        }
        v
    };
    if *pos + len > buf.len() {
        return None;
    }
    let value = &buf[*pos..*pos + len];
    *pos += len;
    let raw = &buf[start..*pos];
    Some(DerTlv { tag, raw, value })
}

pub fn extract_pkcs7_certificates(der: &[u8]) -> Vec<Vec<u8>> {
    let mut certs = Vec::new();
    let mut pos = 0;
    let Some(content_info) = read_der_tlv(der, &mut pos) else {
        return certs;
    };
    if content_info.tag != 0x30 {
        return certs;
    }
    // Inside ContentInfo: OID (0x06), then [0] EXPLICIT (0xA0) wrapping SignedData SEQUENCE
    let mut cpos = 0;
    let mut signed_data_bytes = None;
    while let Some(elem) = read_der_tlv(content_info.value, &mut cpos) {
        if elem.tag == 0xA0 {
            let mut inner_pos = 0;
            if let Some(sd) = read_der_tlv(elem.value, &mut inner_pos)
                && sd.tag == 0x30
            {
                signed_data_bytes = Some(sd.value);
            }
            break;
        }
    }
    let Some(sd_val) = signed_data_bytes else {
        return certs;
    };
    // Inside SignedData: version (0x02), digestAlgorithms (0x31), encapContentInfo (0x30),
    // optional [0] IMPLICIT certificates (0xA0) containing one or more X.509 Certificate SEQUENCEs (0x30).
    let mut spos = 0;
    while let Some(elem) = read_der_tlv(sd_val, &mut spos) {
        if elem.tag == 0xA0 {
            let mut cert_pos = 0;
            while let Some(cert) = read_der_tlv(elem.value, &mut cert_pos) {
                if cert.tag == 0x30 {
                    certs.push(cert.raw.to_vec());
                }
            }
            break;
        }
    }
    certs
}
