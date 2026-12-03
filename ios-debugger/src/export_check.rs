//! Full static & App Store compliance gate for Godot iOS Xcode exports (`.export/ios`) and `.ipa` archives.

use crate::binary_check::{extract_pck_file, scan_prod_clean_markers};
use crate::error::{Error, Result};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

const EMPTY_USAGE_KEYS: &[&str] = &[
    "NSCameraUsageDescription",
    "NSPhotoLibraryUsageDescription",
    "NSMicrophoneUsageDescription",
];

const FORBIDDEN_TRUE_KEYS: &[&str] = &[
    "MJ_DEV_TRAFFIC_LIGHT",
    "MJ_DEV_NET_HUD",
    "MJ_DEV_SKIP_SPLASH",
    "MJ_DEV_SKIP_MENU",
    "MJ_DEV_SKIP_GUIDE",
    "MJ_DEV_PERF_DUMP",
    "MJ_DEV_DRAW_AUDIT",
    "MJ_DEV_FAKE_OPT_SECS",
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
];

#[derive(Debug, Clone, Serialize)]
pub struct ExportVerifyReport {
    pub target: String,
    pub mode: String,
    pub stage: String,
    pub bundle_id: Option<String>,
    pub env_name: Option<String>,
    pub apple_signin_entitlement: Option<bool>,
    pub privacy_tracking: Option<bool>,
    pub export_compliance_exempt: Option<bool>,
    pub has_icon_1024: Option<bool>,
    pub prod_clean: Option<bool>,
    pub dev_tool_markers: Vec<String>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl ExportVerifyReport {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

fn parse_env(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            out.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    out
}

fn is_truthy(val: &str) -> bool {
    let v = val.trim().to_ascii_lowercase();
    !(v.is_empty() || matches!(v.as_str(), "0" | "false" | "no" | "off"))
}

fn validate_prod_ios_env(text: &str, label: &str, errors: &mut Vec<String>) -> Option<String> {
    let kv = parse_env(text);
    let env_name = kv.get("MJ_ENV_NAME").cloned();
    if env_name.as_deref() != Some("prod-ios") {
        errors.push(format!(
            "{label}: prod iOS 期望 MJ_ENV_NAME='prod-ios'，实际为 {:?}",
            env_name
        ));
    }
    for (k, v) in &kv {
        if (k.starts_with("MJ_DEV_") || FORBIDDEN_TRUE_KEYS.contains(&k.as_str())) && is_truthy(v) {
            errors.push(format!("{label}: prod 禁止开启调试开关 {k}={v:?}"));
        }
        if k == "MJ_ZUMA_GATE" && v.trim() == "0" {
            errors.push(format!("{label}: prod 禁止关闭 {k}=0"));
        }
        let lower = v.to_ascii_lowercase();
        if lower.contains("127.0.0.1")
            || lower.contains("localhost")
            || lower.contains("10.254.")
            || lower.contains("/env-dev")
        {
            errors.push(format!("{label}: prod 禁止出现本地/内网/dev-CDN 地址 ({k}={v:?})"));
        }
    }
    for req_zero in ["MJ_DEV_TRAFFIC_LIGHT", "MJ_DEV_NET_HUD", "MJ_LEADERBOARD_MOCK"] {
        match kv.get(req_zero) {
            Some(v) if !is_truthy(v) => {}
            _ => errors.push(format!("{label}: prod 必须显式配置 {req_zero}=0")),
        }
    }
    if let Some(tcp) = kv.get("MJ_TITAN_FORGE_SERVER_ADDR")
        && !tcp.trim().is_empty() {
            errors.push(format!(
                "{label}: prod iOS 禁止配置裸 IPv4 TCP 探测地址 MJ_TITAN_FORGE_SERVER_ADDR={tcp:?}"
            ));
        }
    for url_key in ["MJ_TITAN_ADMIN_BASE", "MJ_CONFIG_CDN_BASE"] {
        if let Some(val) = kv.get(url_key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() && !trimmed.starts_with("https://") {
                errors.push(format!(
                    "{label}: prod iOS 要求 {url_key} 使用 https:// (ATS)，实际为 {trimmed:?}"
                ));
            }
        }
    }
    if let Some(ws) = kv.get("MJ_ZUMA_SERVER_ADDR") {
        for addr in ws.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if !addr.starts_with("wss://") {
                errors.push(format!(
                    "{label}: prod iOS 联机地址必须使用 wss:// (ATS/IPv6)，实际为 {addr:?}"
                ));
            }
        }
    }
    env_name
}

fn check_info_plist_dict(
    dict: &plist::Dictionary,
    label: &str,
    errors: &mut Vec<String>,
) -> Option<bool> {
    for key in EMPTY_USAGE_KEYS {
        if let Some(val) = dict.get(key).and_then(|v| v.as_string())
            && val.trim().is_empty() {
                errors.push(format!(
                    "{label}: 含空隐私权限键 {key}（会触发 App Store Connect ITMS-90683 拒审）"
                ));
            }
    }
    let exempt = dict
        .get("ITSAppUsesNonExemptEncryption")
        .and_then(|v| v.as_boolean());
    if exempt != Some(false) {
        errors.push(format!(
            "{label}: ITSAppUsesNonExemptEncryption 必须为 false，实际为 {exempt:?}"
        ));
    }
    exempt
}

fn is_pure_numeric_version(v: &str) -> bool {
    let parts: Vec<&str> = v.split('.').collect();
    !parts.is_empty()
        && parts.len() <= 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

pub fn verify_ios_export_dir(
    export_dir: &Path,
    proj: &str,
    stage: &str,
    expected_bundle_id: Option<&str>,
    require_apple_signin: bool,
    expect_clean_marker: bool,
) -> Result<ExportVerifyReport> {
    if !export_dir.is_dir() {
        return Err(Error::Input(format!(
            "iOS 导出目录不存在: {}",
            export_dir.display()
        )));
    }
    let is_prod = stage.eq_ignore_ascii_case("prod");
    let app_dir = export_dir.join(proj);
    let mut errors = Vec::new();
    let warnings = Vec::new();

    // 1. Info.plist
    let plist_path = app_dir.join(format!("{proj}-Info.plist"));
    let mut export_compliance_exempt = None;
    if !plist_path.is_file() {
        errors.push(format!("缺失 {}", plist_path.display()));
    } else if let Ok(val) = plist::Value::from_file(&plist_path) {
        if let Some(d) = val.as_dictionary() {
            export_compliance_exempt =
                check_info_plist_dict(d, &format!("{proj}-Info.plist"), &mut errors);
        }
    } else {
        errors.push(format!("无法解析 {}", plist_path.display()));
    }

    // 2. Entitlements
    let ent_path = app_dir.join(format!("{proj}.entitlements"));
    let mut apple_signin_entitlement = None;
    if !ent_path.is_file() {
        errors.push(format!("缺失 {}", ent_path.display()));
    } else if let Ok(val) = plist::Value::from_file(&ent_path) {
        let has_siwa = val
            .as_dictionary()
            .and_then(|d| d.get("com.apple.developer.applesignin"))
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().any(|x| x.as_string() == Some("Default")))
            .unwrap_or(false);
        apple_signin_entitlement = Some(has_siwa);
        if require_apple_signin && !has_siwa {
            errors.push(format!(
                "{proj}.entitlements: 缺失 com.apple.developer.applesignin=['Default']"
            ));
        }
    }

    // 3. PrivacyInfo.xcprivacy
    let priv_path = [
        export_dir.join("PrivacyInfo.xcprivacy"),
        app_dir.join("PrivacyInfo.xcprivacy"),
    ]
    .into_iter()
    .find(|p| p.is_file());
    let mut privacy_tracking = None;
    match priv_path {
        None => errors.push("缺失 PrivacyInfo.xcprivacy（App Store 强制隐私清单）".to_string()),
        Some(pp) => {
            if let Ok(val) = plist::Value::from_file(&pp)
                && let Some(d) = val.as_dictionary() {
                    privacy_tracking = d.get("NSPrivacyTracking").and_then(|v| v.as_boolean());
                    if privacy_tracking != Some(false) {
                        errors.push("PrivacyInfo.xcprivacy: NSPrivacyTracking 必须为 false".to_string());
                    }
                    let has_apis = d
                        .get("NSPrivacyAccessedAPITypes")
                        .and_then(|v| v.as_array())
                        .map(|a| !a.is_empty())
                        .unwrap_or(false);
                    if !has_apis {
                        errors.push("PrivacyInfo.xcprivacy: NSPrivacyAccessedAPITypes 为空".to_string());
                    }
                }
        }
    }

    // 4. project.pbxproj
    let pbx_path = export_dir.join(format!("{proj}.xcodeproj/project.pbxproj"));
    let mut detected_bundle_id = None;
    if !pbx_path.is_file() {
        errors.push(format!("缺失 {}", pbx_path.display()));
    } else {
        let pbx = fs::read_to_string(&pbx_path)?;
        for line in pbx.lines() {
            let s = line.trim();
            if let Some(rest) = s.strip_prefix("PRODUCT_BUNDLE_IDENTIFIER = ") {
                let bid = rest.trim_end_matches(';').trim().trim_matches('"');
                if !bid.is_empty() && detected_bundle_id.is_none() {
                    detected_bundle_id = Some(bid.to_string());
                }
            }
            if let Some(rest) = s.strip_prefix("MARKETING_VERSION = ") {
                let ver = rest.trim_end_matches(';').trim().trim_matches('"');
                if !is_pure_numeric_version(ver) {
                    errors.push(format!(
                        "project.pbxproj: MARKETING_VERSION={ver:?} 非纯数字三段式（App Store 拒收预发布后缀）"
                    ));
                }
            }
        }
        if let Some(want_bid) = expected_bundle_id
            && detected_bundle_id.as_deref() != Some(want_bid) {
                errors.push(format!(
                    "project.pbxproj: PRODUCT_BUNDLE_IDENTIFIER={:?} 非预期 {want_bid:?}",
                    detected_bundle_id
                ));
            }
        if !pbx.contains("TARGETED_DEVICE_FAMILY = \"1,2\";") {
            errors.push("project.pbxproj: TARGETED_DEVICE_FAMILY 不是 Universal (\"1,2\")".to_string());
        }
        if require_apple_signin && !pbx.contains("-framework AuthenticationServices") {
            errors.push("project.pbxproj: OTHER_LDFLAGS 缺少 -framework AuthenticationServices".to_string());
        }
    }

    // 5. 1024 AppIcon
    let icon_1024 = app_dir.join("Images.xcassets/AppIcon.appiconset/Icon-1024.png");
    let has_icon_1024 = Some(icon_1024.is_file());
    if !icon_1024.is_file() {
        errors.push(format!("缺失 1024x1024 AppIcon: {}", icon_1024.display()));
    }

    // 6. PCK embedded env/runtime.env
    let mut env_name = None;
    let pcks: Vec<_> = fs::read_dir(export_dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("pck"))
        .collect();
    if pcks.is_empty() {
        errors.push(format!("{} 内未找到导出的 .pck 文件", export_dir.display()));
    }
    for pck in &pcks {
        let raw = fs::read(pck)?;
        let pname = pck.file_name().unwrap_or_default().to_string_lossy();
        match extract_pck_file(&raw, "env/runtime.env") {
            None => {
                if is_prod {
                    errors.push(format!("{pname}: PCK 内未找到 env/runtime.env（prod 严禁裸包）"));
                }
            }
            Some(env_bytes) => {
                let text = String::from_utf8_lossy(&env_bytes);
                if is_prod {
                    env_name = validate_prod_ios_env(&text, &format!("{pname}:env/runtime.env"), &mut errors);
                } else {
                    env_name = parse_env(&text).get("MJ_ENV_NAME").cloned();
                }
            }
        }
    }

    // 7. Static Rust library libgd_main_extension.a prod cleanliness
    let mut prod_clean = None;
    let mut dev_tool_markers = Vec::new();
    let static_lib = find_file_recursive(export_dir, "libgd_main_extension.a");
    match static_lib {
        None => {
            if is_prod {
                errors.push("导出目录内未找到 libgd_main_extension.a".to_string());
            }
        }
        Some(lib_path) => {
            let bytes = fs::read(&lib_path)?;
            let (clean, _offline, devs) = scan_prod_clean_markers(&bytes);
            prod_clean = Some(clean);
            dev_tool_markers = devs.clone();
            if is_prod {
                if !devs.is_empty() {
                    errors.push(format!(
                        "libgd_main_extension.a 含调试符号: {}",
                        devs.join(", ")
                    ));
                }
                if expect_clean_marker && !clean {
                    errors.push("libgd_main_extension.a 缺少 ARCRATE_PROD_CLEAN=1 标记".to_string());
                }
            }
        }
    }

    Ok(ExportVerifyReport {
        target: export_dir.display().to_string(),
        mode: "xcode-export".to_string(),
        stage: stage.to_string(),
        bundle_id: detected_bundle_id,
        env_name,
        apple_signin_entitlement,
        privacy_tracking,
        export_compliance_exempt,
        has_icon_1024,
        prod_clean,
        dev_tool_markers,
        errors,
        warnings,
    })
}

pub fn verify_ipa_archive(
    ipa_path: &Path,
    stage: &str,
    expected_bundle_id: Option<&str>,
    expect_clean_marker: bool,
) -> Result<ExportVerifyReport> {
    if !ipa_path.is_file() {
        return Err(Error::Input(format!("IPA 文件不存在: {}", ipa_path.display())));
    }
    let is_prod = stage.eq_ignore_ascii_case("prod");
    let file = File::open(ipa_path)?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|e| Error::Input(format!("打开 IPA 归档失败: {e}")))?;

    let mut errors = Vec::new();
    let warnings = Vec::new();
    let mut bundle_id = None;
    let mut env_name = None;
    let mut export_compliance_exempt = None;
    let mut privacy_tracking = None;
    let mut prod_clean = None;
    let mut dev_tool_markers = Vec::new();
    let mut exe_entry_path: Option<String> = None;

    let names: Vec<String> = (0..zip.len())
        .filter_map(|i| zip.by_index(i).ok().map(|f| f.name().to_string()))
        .collect();

    // 1. Info.plist
    let info_entry = names
        .iter()
        .find(|n| n.starts_with("Payload/") && n.ends_with(".app/Info.plist") && n.matches('/').count() == 2)
        .cloned();
    match info_entry {
        None => errors.push("IPA 缺少 Payload/*.app/Info.plist".to_string()),
        Some(entry_name) => {
            let mut buf = Vec::new();
            zip.by_name(&entry_name)
                .map_err(|e| Error::Input(e.to_string()))?
                .read_to_end(&mut buf)?;
            let val = plist::Value::from_reader(std::io::Cursor::new(&buf))
                .map_err(|e| Error::Input(format!("解析 IPA Info.plist 失败: {e}")))?;
            if let Some(d) = val.as_dictionary() {
                bundle_id = d
                    .get("CFBundleIdentifier")
                    .and_then(|v| v.as_string())
                    .map(String::from);
                if let Some(want_bid) = expected_bundle_id
                    && bundle_id.as_deref() != Some(want_bid) {
                        errors.push(format!(
                            "IPA CFBundleIdentifier={:?} 非预期 {want_bid:?}",
                            bundle_id
                        ));
                    }
                export_compliance_exempt = check_info_plist_dict(d, &entry_name, &mut errors);
                if let Some(exe) = d.get("CFBundleExecutable").and_then(|v| v.as_string()) {
                    let prefix = entry_name.trim_end_matches("Info.plist");
                    exe_entry_path = Some(format!("{prefix}{exe}"));
                }
            }
        }
    }

    // 2. PrivacyInfo.xcprivacy
    let priv_entry = names
        .iter()
        .find(|n| n.starts_with("Payload/") && n.ends_with("/PrivacyInfo.xcprivacy"))
        .cloned();
    if let Some(pe) = priv_entry {
        let mut buf = Vec::new();
        if let Ok(mut f) = zip.by_name(&pe) {
            let _ = f.read_to_end(&mut buf);
            if let Ok(val) = plist::Value::from_reader(std::io::Cursor::new(&buf)) {
                privacy_tracking = val
                    .as_dictionary()
                    .and_then(|d| d.get("NSPrivacyTracking"))
                    .and_then(|v| v.as_boolean());
                if privacy_tracking != Some(false) {
                    errors.push(format!("{pe}: NSPrivacyTracking 必须为 false"));
                }
            }
        }
    } else {
        errors.push("IPA 缺少 PrivacyInfo.xcprivacy".to_string());
    }

    // 3. PCK runtime.env
    let pck_entries: Vec<String> = names
        .iter()
        .filter(|n| n.starts_with("Payload/") && n.ends_with(".pck"))
        .cloned()
        .collect();
    if pck_entries.is_empty() {
        errors.push("IPA 未找到 Payload/*.app/*.pck".to_string());
    }
    for pe in pck_entries {
        let mut buf = Vec::new();
        zip.by_name(&pe)
            .map_err(|e| Error::Input(e.to_string()))?
            .read_to_end(&mut buf)?;
        match extract_pck_file(&buf, "env/runtime.env") {
            None => {
                if is_prod {
                    errors.push(format!("{pe}: PCK 内未找到 env/runtime.env"));
                }
            }
            Some(env_bytes) => {
                let text = String::from_utf8_lossy(&env_bytes);
                if is_prod {
                    env_name = validate_prod_ios_env(&text, &format!("{pe}:env/runtime.env"), &mut errors);
                } else {
                    env_name = parse_env(&text).get("MJ_ENV_NAME").cloned();
                }
            }
        }
    }

    // 4. Main Mach-O executable prod cleanliness
    if let Some(exe_path) = exe_entry_path {
        if let Ok(mut f) = zip.by_name(&exe_path) {
            let mut buf = Vec::new();
            f.read_to_end(&mut buf)?;
            let (clean, _offline, devs) = scan_prod_clean_markers(&buf);
            prod_clean = Some(clean);
            dev_tool_markers = devs.clone();
            if is_prod {
                if !devs.is_empty() {
                    errors.push(format!("{exe_path} 含调试符号: {}", devs.join(", ")));
                }
                if expect_clean_marker && !clean {
                    errors.push(format!("{exe_path} 缺少 ARCRATE_PROD_CLEAN=1 标记"));
                }
            }
        } else {
            errors.push(format!("IPA 未找到主可执行文件 {exe_path}"));
        }
    }

    Ok(ExportVerifyReport {
        target: ipa_path.display().to_string(),
        mode: "ipa".to_string(),
        stage: stage.to_string(),
        bundle_id,
        env_name,
        apple_signin_entitlement: None,
        privacy_tracking,
        export_compliance_exempt,
        has_icon_1024: None,
        prod_clean,
        dev_tool_markers,
        errors,
        warnings,
    })
}

fn find_file_recursive(dir: &Path, file_name: &str) -> Option<std::path::PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() && p.file_name().and_then(|s| s.to_str()) == Some(file_name) {
            return Some(p);
        }
        if p.is_dir()
            && let Some(found) = find_file_recursive(&p, file_name) {
                return Some(found);
            }
    }
    None
}
