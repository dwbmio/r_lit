//! Official Apple App Store Connect REST API v1 + CLI automation operations.

use crate::asc::{AscClient, AscCredentials, md5_hex_file};
use crate::error::{ReleaseError, Result};
use crate::manual::build_manual_checklist;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use tokio::process::Command;

// ---------------------------------------------------------------------------
// 1. Metadata Manifest & Strict Apple Limit Validation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReleaseMetadata {
    pub bundle_id: Option<String>,
    pub app_id: Option<String>,
    pub version: Option<String>,
    pub locale: Option<String>,
    pub name: Option<String>,
    pub subtitle: Option<String>,
    pub promotional_text: Option<String>,
    pub description: Option<String>,
    pub keywords: Option<String>,
    pub whats_new: Option<String>,
    pub privacy_policy_url: Option<String>,
    pub support_url: Option<String>,
    pub marketing_url: Option<String>,
    pub copyright: Option<String>,
    pub review_notes: Option<String>,
    pub contact_first_name: Option<String>,
    pub contact_last_name: Option<String>,
    pub contact_email: Option<String>,
    pub contact_phone: Option<String>,
    pub demo_account_required: Option<bool>,
}

/// Also accepts a `titan-wall` `cert_materials` JSON export (keys like `ios_bundle_id`, `app_name_ios`, ...).
pub fn load_metadata_manifest(path: &Path) -> Result<ReleaseMetadata> {
    let raw = std::fs::read_to_string(path)?;
    let v: Value = serde_json::from_str(&raw)?;
    let obj = v
        .get("output_payload")
        .or_else(|| v.get("outputPayload"))
        .unwrap_or(&v);

    let pick = |keys: &[&str]| -> Option<String> {
        for k in keys {
            if let Some(s) = obj.get(*k).and_then(|x| x.as_str()) {
                let t = s.trim();
                if !t.is_empty() {
                    return Some(t.to_string());
                }
            }
        }
        None
    };

    // Extract first HTTP(S) URL for privacy/support/marketing when stored inside multi-line `support_privacy_urls_ios`
    let (mut priv_url, mut sup_url, mut mkt_url) = (
        pick(&["privacy_policy_url", "privacyPolicyUrl"]),
        pick(&["support_url", "supportUrl"]),
        pick(&["marketing_url", "marketingUrl"]),
    );
    if (priv_url.is_none() || sup_url.is_none() || mkt_url.is_none())
        && let Some(combined) = pick(&["support_privacy_urls_ios"])
    {
        for line in combined.lines() {
            let lower = line.to_ascii_lowercase();
            if let Some(u) = extract_first_https_url(line) {
                if priv_url.is_none() && (lower.contains("privacy") || lower.contains("隐私")) {
                    priv_url = Some(u);
                } else if sup_url.is_none() && (lower.contains("support") || lower.contains("技术支持")) {
                    sup_url = Some(u);
                } else if mkt_url.is_none() && (lower.contains("marketing") || lower.contains("营销")) {
                    mkt_url = Some(u);
                }
            }
        }
    }

    Ok(ReleaseMetadata {
        bundle_id: pick(&["bundle_id", "ios_bundle_id"]),
        app_id: pick(&["app_id", "asc_app_id"]),
        version: pick(&["version", "asc_release_version"]),
        locale: pick(&["locale"]),
        name: pick(&["name", "app_name_ios"]),
        subtitle: pick(&["subtitle", "app_subtitle_ios"]),
        promotional_text: pick(&["promotional_text", "promotionalText", "promo_text_ios"]),
        description: pick(&["description", "app_description_ios"]),
        keywords: pick(&["keywords", "app_keywords_ios"]),
        whats_new: pick(&["whats_new", "whatsNew"]),
        privacy_policy_url: priv_url,
        support_url: sup_url,
        marketing_url: mkt_url,
        copyright: pick(&["copyright"]),
        review_notes: pick(&["review_notes", "notes", "ios_review_notes"]),
        contact_first_name: pick(&["contact_first_name", "contactFirstName"]),
        contact_last_name: pick(&["contact_last_name", "contactLastName"]),
        contact_email: pick(&["contact_email", "contactEmail"]),
        contact_phone: pick(&["contact_phone", "contactPhone"]),
        demo_account_required: obj
            .get("demo_account_required")
            .or_else(|| obj.get("demoAccountRequired"))
            .and_then(|x| x.as_bool()),
    })
}

fn extract_first_https_url(s: &str) -> Option<String> {
    let idx = s.find("https://").or_else(|| s.find("http://"))?;
    let tail = &s[idx..];
    let end = tail
        .find(|c: char| c.is_whitespace() || matches!(c, ')' | '）' | ']' | '>' | '"' | '\'' | ',' | ';'))
        .unwrap_or(tail.len());
    let u = tail[..end].trim_end_matches('.');
    if u.len() > 10 {
        Some(u.to_string())
    } else {
        None
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct MetadataValidation {
    pub ok: bool,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn validate_metadata(m: &ReleaseMetadata) -> MetadataValidation {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();

    if let Some(n) = m.name.as_deref()
        && n.chars().count() > 30
    {
        errors.push(format!("App Name 超过 30 字符上限（当前 {} 字符）", n.chars().count()));
    }
    if let Some(sub) = m.subtitle.as_deref()
        && sub.chars().count() > 30
    {
        errors.push(format!("Subtitle 超过 30 字符上限（当前 {} 字符）", sub.chars().count()));
    }
    if let Some(p) = m.promotional_text.as_deref()
        && p.chars().count() > 170
    {
        errors.push(format!("Promotional Text 超过 170 字符上限（当前 {} 字符）", p.chars().count()));
    }
    if let Some(d) = m.description.as_deref() {
        let len = d.chars().count();
        if len > 4000 {
            errors.push(format!("Description 超过 4000 字符上限（当前 {len} 字符）"));
        }
        let lower = d.to_ascii_lowercase();
        for forbidden in ["android", "google play", "wechat"] {
            if lower.contains(forbidden) {
                errors.push(format!(
                    "Description 含苹果 Guideline 2.3.10 禁词 '{forbidden}'，请移除其他平台名称"
                ));
            }
        }
    }
    if let Some(kw) = m.keywords.as_deref() {
        let len = kw.chars().count();
        if len > 100 {
            errors.push(format!("Keywords 超过 100 字符上限（当前 {len} 字符）"));
        }
        if kw.contains(", ") {
            warnings.push("Keywords 英文逗号后建议不要加空格，避免浪费 100 字符配额".into());
        }
        let lower = kw.to_ascii_lowercase();
        for tm in ["zuma", "candy crush", "tetris"] {
            if lower.contains(tm) {
                warnings.push(format!(
                    "Keywords 包含第三方注册商标词 '{tm}'，易触发 Apple Guideline 4.1 退回"
                ));
            }
        }
    }
    for (label, url_opt) in [
        ("Privacy Policy URL", m.privacy_policy_url.as_deref()),
        ("Support URL", m.support_url.as_deref()),
    ] {
        if let Some(u) = url_opt
            && !(u.starts_with("https://") || u.starts_with("http://"))
        {
            errors.push(format!("{label} 必须为公网 http(s):// URL，当前: {u}"));
        }
    }
    if m.contact_first_name.is_none() || m.contact_phone.is_none() {
        warnings.push(
            "App Review 审核联系人姓名或电话未填（可在 --contact-first-name/--contact-last-name/--contact-phone 传入，或在 ASC 网页 App Review Information 补填）"
                .into(),
        );
    }

    MetadataValidation {
        ok: errors.is_empty(),
        errors,
        warnings,
    }
}

// ---------------------------------------------------------------------------
// 2. Store Asset Pre-flight Validator (Screenshots + iPhone Duo + Header/Search)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AppleAssetRoute {
    /// Traditional `appScreenshotSets` / `appScreenshots` (iPhone 6.9"/6.5"/Duo, iPad 13").
    ScreenshotSet,
    /// Modern App Asset Library `appAssetLibraryImages` (`CREATIVE_ASSETS`) + `appAssetLibraryPlacements`
    /// (`PRODUCT_PAGE_HEADER_ASSET` 3840x1646, `APP_STORE_SEARCH_RESULTS_ASSET` 3840x2560).
    CreativePlacement,
}

#[derive(Debug, Clone, Serialize)]
pub struct ValidatedScreenshot {
    pub path: String,
    pub file_name: String,
    pub width: u32,
    pub height: u32,
    pub has_alpha: bool,
    pub route: AppleAssetRoute,
    pub display_type: String,
    pub size_bytes: u64,
    pub md5_hex: String,
}

pub fn classify_apple_asset(w: u32, h: u32) -> Option<(AppleAssetRoute, &'static str)> {
    match (w, h) {
        // iPhone 6.9" & 6.7" (App Store Connect accepts 1320x2868 / 1290x2796 / 1260x2736 under APP_IPHONE_67)
        (1320, 2868) | (2868, 1320) | (1290, 2796) | (2796, 1290) | (1260, 2736) | (2736, 1260) => {
            Some((AppleAssetRoute::ScreenshotSet, "APP_IPHONE_67"))
        }
        // iPhone 6.5"
        (1284, 2778) | (2778, 1284) | (1242, 2688) | (2688, 1242) => {
            Some((AppleAssetRoute::ScreenshotSet, "APP_IPHONE_65"))
        }
        // iPhone Duo (foldable iPhone unfolded: 2007x2853 portrait / 2853x2007 landscape)
        (2007, 2853) | (2853, 2007) => Some((AppleAssetRoute::ScreenshotSet, "APP_IPHONE_DUO")),
        // iPad Pro 13" / 12.9" (3rd gen+)
        (2064, 2752) | (2752, 2064) | (2048, 2732) | (2732, 2048) => {
            Some((AppleAssetRoute::ScreenshotSet, "APP_IPAD_PRO_3GEN_129"))
        }
        // App Store Product Page Header (21:9, 3840x1646)
        (3840, 1646) => Some((
            AppleAssetRoute::CreativePlacement,
            "PRODUCT_PAGE_HEADER_ASSET",
        )),
        // App Store Search Results (3:2, 3840x2560)
        (3840, 2560) => Some((
            AppleAssetRoute::CreativePlacement,
            "APP_STORE_SEARCH_RESULTS_ASSET",
        )),
        _ => None,
    }
}

pub fn validate_png_screenshot(path: &Path) -> Result<ValidatedScreenshot> {
    let f = std::fs::File::open(path)?;
    let decoder = png::Decoder::new(f);
    let reader = decoder
        .read_info()
        .map_err(|e| ReleaseError::InvalidArgs(format!("{} 不是合法 PNG: {e}", path.display())))?;
    let info = reader.info();
    let w = info.width;
    let h = info.height;
    let has_alpha = matches!(
        info.color_type,
        png::ColorType::Rgba | png::ColorType::GrayscaleAlpha
    );
    if has_alpha {
        return Err(ReleaseError::InvalidArgs(format!(
            "{} 包含 Alpha 透明通道（Apple App Store Connect 会拒收），请转为纯 RGB PNG",
            path.display()
        )));
    }
    let (route, display_type) = classify_apple_asset(w, h).ok_or_else(|| {
        ReleaseError::InvalidArgs(format!(
            "{} 尺寸 {}x{} 不符合 Apple 官方商店素材分辨率（iPhone 6.9\"/6.7\" 1290x2796/1320x2868；iPhone Duo 2007x2853；iPad 13\" 2048x2732/2064x2752；产品页标题 Header 3840x1646；搜索结果 Search 3840x2560）",
            path.display(),
            w,
            h
        ))
    })?;
    let (md5_hex, size_bytes) = md5_hex_file(path)?;
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("screenshot.png")
        .to_string();
    Ok(ValidatedScreenshot {
        path: path.display().to_string(),
        file_name,
        width: w,
        height: h,
        has_alpha,
        route,
        display_type: display_type.to_string(),
        size_bytes,
        md5_hex,
    })
}

pub fn collect_screenshots_from_dir(dir: &Path) -> Result<Vec<ValidatedScreenshot>> {
    if !dir.is_dir() {
        return Err(ReleaseError::InvalidArgs(format!(
            "截图目录不存在: {}",
            dir.display()
        )));
    }
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| {
            let name = p
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            name.ends_with(".png")
                && !name.contains("app_icon")
                && !name.contains("splash")
                && !name.contains("launch_screen")
                && !name.contains("character_bible")
        })
        .collect();
    paths.sort();

    let mut out = Vec::new();
    for p in paths {
        out.push(validate_png_screenshot(&p)?);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 3. Official ASC REST API Operations
// ---------------------------------------------------------------------------

pub async fn op_auth_check(creds: AscCredentials, dry_run: bool) -> Result<Value> {
    let jwt = creds.sign_jwt(600)?;
    if dry_run {
        return Ok(json!({
            "ok": true,
            "dry_run": true,
            "key_id": creds.key_id,
            "issuer_id": creds.issuer_id,
            "p8_path": creds.p8_path.display().to_string(),
            "jwt_preview": format!("{}...({} chars)", &jwt[..jwt.len().min(32)], jwt.len()),
            "note": "ES256 .p8 私钥格式与 JWT 签发本地校验通过（--dry-run 未发起网络请求）",
        }));
    }
    let client = AscClient::new(creds.clone())?;
    let resp = client.get("/v1/apps?limit=5").await?;
    let apps: Vec<Value> = resp["data"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|a| {
            json!({
                "id": a["id"],
                "name": a["attributes"]["name"],
                "bundle_id": a["attributes"]["bundleId"],
                "sku": a["attributes"]["sku"],
            })
        })
        .collect();
    Ok(json!({
        "ok": true,
        "dry_run": false,
        "key_id": creds.key_id,
        "issuer_id": creds.issuer_id,
        "visible_apps_count": apps.len(),
        "visible_apps": apps,
    }))
}

pub async fn op_ensure_bundle_id(
    creds: Option<AscCredentials>,
    bundle_id: &str,
    name: &str,
    capabilities: &[String],
    dry_run: bool,
) -> Result<Value> {
    if dry_run {
        return Ok(json!({
            "ok": true,
            "dry_run": true,
            "bundle_id": bundle_id,
            "name": name,
            "platform": "IOS",
            "planned_capabilities": capabilities,
            "planned_requests": [
                format!("GET /v1/bundleIds?filter[identifier]={bundle_id}"),
                "POST /v1/bundleIds (if missing)",
                "POST /v1/bundleIdCapabilities (for each capability not yet enabled)",
            ],
        }));
    }
    let client = AscClient::new(
        creds.ok_or_else(|| ReleaseError::Auth("执行官方 API 需要有效 .p8 凭证".into()))?,
    )?;
    let list = client
        .get(&format!("/v1/bundleIds?filter[identifier]={bundle_id}"))
        .await?;
    let existing = list["data"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["attributes"]["identifier"].as_str() == Some(bundle_id)))
        .cloned();

    let (bid_resource_id, created) = if let Some(ex) = existing {
        (ex["id"].as_str().unwrap_or("").to_string(), false)
    } else {
        let body = json!({
            "data": {
                "type": "bundleIds",
                "attributes": {
                    "identifier": bundle_id,
                    "name": name,
                    "platform": "IOS",
                }
            }
        });
        let created_resp = client.post("/v1/bundleIds", &body).await?;
        (
            created_resp["data"]["id"]
                .as_str()
                .unwrap_or("")
                .to_string(),
            true,
        )
    };

    // Inspect & enable requested capabilities
    let cur_caps_resp = client
        .get(&format!("/v1/bundleIds/{bid_resource_id}/bundleIdCapabilities"))
        .await?;
    let cur_caps: Vec<String> = cur_caps_resp["data"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|c| c["attributes"]["capabilityType"].as_str().map(ToString::to_string))
        .collect();

    let mut newly_enabled = Vec::new();
    for cap in capabilities {
        let cap_u = cap.trim().to_ascii_uppercase();
        if cap_u.is_empty() || cur_caps.iter().any(|x| x == &cap_u) {
            continue;
        }
        let body = json!({
            "data": {
                "type": "bundleIdCapabilities",
                "attributes": {
                    "capabilityType": cap_u,
                },
                "relationships": {
                    "bundleId": {
                        "data": { "type": "bundleIds", "id": bid_resource_id }
                    }
                }
            }
        });
        let _ = client.post("/v1/bundleIdCapabilities", &body).await?;
        newly_enabled.push(cap_u);
    }

    Ok(json!({
        "ok": true,
        "bundle_id": bundle_id,
        "resource_id": bid_resource_id,
        "created": created,
        "existing_capabilities": cur_caps,
        "newly_enabled_capabilities": newly_enabled,
        "portal_url": format!("https://developer.apple.com/account/resources/identifiers/bundleId/edit/{bid_resource_id}"),
    }))
}

pub async fn resolve_app_id(
    client: &AscClient,
    app_id: Option<&str>,
    bundle_id: Option<&str>,
) -> Result<(String, Value)> {
    if let Some(aid) = app_id.map(str::trim).filter(|s| !s.is_empty()) {
        let resp = client.get(&format!("/v1/apps/{aid}")).await?;
        return Ok((aid.to_string(), resp["data"].clone()));
    }
    let bid = bundle_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ReleaseError::InvalidArgs("必须提供 --app-id 或 --bundle-id".into()))?;
    let resp = client
        .get(&format!("/v1/apps?filter[bundleId]={bid}"))
        .await?;
    let app = resp["data"]
        .as_array()
        .and_then(|a| a.first())
        .cloned()
        .ok_or_else(|| {
            ReleaseError::Api {
                status: 404,
                message: format!(
                    "App Store Connect 尚未找到 bundleId={bid} 的 App 记录。Apple 公开 API 无新建 App 接口，请先前往 https://appstoreconnect.apple.com/apps 点击 '+' -> New App 建壳（或运行 `ios-release manual-checklist --bundle-id {bid}` 查看精确预填值）。"
                ),
            }
        })?;
    let aid = app["id"].as_str().unwrap_or("").to_string();
    Ok((aid, app))
}

pub async fn op_inspect_app(
    creds: AscCredentials,
    app_id: Option<&str>,
    bundle_id: Option<&str>,
    app_name_hint: Option<&str>,
    sku_hint: Option<&str>,
) -> Result<Value> {
    let client = AscClient::new(creds)?;
    match resolve_app_id(&client, app_id, bundle_id).await {
        Ok((aid, app_obj)) => {
            let versions = client
                .get(&format!("/v1/apps/{aid}/appStoreVersions?limit=5"))
                .await
                .unwrap_or_else(|_| json!({"data": []}));
            let builds = client
                .get(&format!("/v1/builds?filter[app]={aid}&limit=5&sort=-uploadedDate"))
                .await
                .unwrap_or_else(|_| json!({"data": []}));
            let subs = client
                .get(&format!("/v1/apps/{aid}/reviewSubmissions?limit=5"))
                .await
                .unwrap_or_else(|_| json!({"data": []}));

            let ver_summary: Vec<Value> = versions["data"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|v| {
                    json!({
                        "id": v["id"],
                        "version": v["attributes"]["versionString"],
                        "state": v["attributes"]["appStoreState"],
                        "platform": v["attributes"]["platform"],
                    })
                })
                .collect();
            let build_summary: Vec<Value> = builds["data"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|b| {
                    json!({
                        "id": b["id"],
                        "version": b["attributes"]["version"],
                        "processing_state": b["attributes"]["processingState"],
                        "uploaded_date": b["attributes"]["uploadedDate"],
                    })
                })
                .collect();
            let sub_summary: Vec<Value> = subs["data"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|s| {
                    json!({
                        "id": s["id"],
                        "state": s["attributes"]["state"],
                        "submitted_date": s["attributes"]["submittedDate"],
                    })
                })
                .collect();

            Ok(json!({
                "ok": true,
                "exists": true,
                "app_id": aid,
                "name": app_obj["attributes"]["name"],
                "bundle_id": app_obj["attributes"]["bundleId"],
                "sku": app_obj["attributes"]["sku"],
                "primary_locale": app_obj["attributes"]["primaryLocale"],
                "portal_urls": {
                    "overview": format!("https://appstoreconnect.apple.com/apps/{aid}/appstore"),
                    "app_info": format!("https://appstoreconnect.apple.com/apps/{aid}/appstore/info"),
                    "privacy_labels": format!("https://appstoreconnect.apple.com/apps/{aid}/distribution/privacy"),
                    "inflight_version": format!("https://appstoreconnect.apple.com/apps/{aid}/distribution/ios/version/inflight"),
                    "testflight": format!("https://appstoreconnect.apple.com/apps/{aid}/testflight/ios"),
                },
                "versions": ver_summary,
                "recent_builds": build_summary,
                "review_submissions": sub_summary,
            }))
        }
        Err(ReleaseError::Api { status: 404, .. }) => {
            let bid = bundle_id.unwrap_or("com.example.app");
            let name = app_name_hint.unwrap_or("Your App");
            let sku = sku_hint.unwrap_or("your-app-ios");
            let checklist = build_manual_checklist(bid, name, sku, None, "overseas");
            Ok(json!({
                "ok": true,
                "exists": false,
                "bundle_id": bid,
                "action_required": "manual_create_app_record",
                "manual_checklist": checklist,
            }))
        }
        Err(e) => Err(e),
    }
}

fn is_editable_app_store_state(st: &str) -> bool {
    matches!(
        st,
        "PREPARE_FOR_SUBMISSION" | "DEVELOPER_REJECTED" | "REJECTED" | "METADATA_REJECTED"
    )
}

async fn find_or_create_editable_version(
    client: &AscClient,
    app_id: &str,
    version_str: &str,
) -> Result<(String, bool)> {
    let list = client
        .get(&format!(
            "/v1/apps/{app_id}/appStoreVersions?filter[platform]=IOS&limit=20"
        ))
        .await?;
    if let Some(arr) = list["data"].as_array() {
        // 1. Exact version match that is editable
        for v in arr {
            let st = v["attributes"]["appStoreState"].as_str().unwrap_or("");
            let vs = v["attributes"]["versionString"].as_str().unwrap_or("");
            if vs == version_str && is_editable_app_store_state(st) {
                return Ok((v["id"].as_str().unwrap_or("").to_string(), false));
            }
        }
        // 2. Reject if the explicitly requested version is already locked (e.g. READY_FOR_SALE / WAITING_FOR_REVIEW)
        for v in arr {
            let st = v["attributes"]["appStoreState"].as_str().unwrap_or("");
            let vs = v["attributes"]["versionString"].as_str().unwrap_or("");
            if vs == version_str && !is_editable_app_store_state(st) {
                return Err(ReleaseError::InvalidArgs(format!(
                    "版本 {version_str} 当前状态为 {st}（已锁定不可编辑）。请将 --app-version 升至新版本号以创建可编辑草稿版本。"
                )));
            }
        }
        // 3. Reuse an existing editable draft version if one already exists (Apple allows only one editable iOS version per app)
        for v in arr {
            let st = v["attributes"]["appStoreState"].as_str().unwrap_or("");
            if is_editable_app_store_state(st) {
                return Ok((v["id"].as_str().unwrap_or("").to_string(), false));
            }
        }
    }
    let body = json!({
        "data": {
            "type": "appStoreVersions",
            "attributes": {
                "platform": "IOS",
                "versionString": version_str,
            },
            "relationships": {
                "app": {
                    "data": { "type": "apps", "id": app_id }
                }
            }
        }
    });
    let created = client.post("/v1/appStoreVersions", &body).await?;
    Ok((
        created["data"]["id"].as_str().unwrap_or("").to_string(),
        true,
    ))
}

pub async fn op_sync_metadata(
    creds: Option<AscCredentials>,
    meta: ReleaseMetadata,
    dry_run: bool,
) -> Result<Value> {
    let val = validate_metadata(&meta);
    if !val.ok {
        return Err(ReleaseError::InvalidArgs(format!(
            "元数据预检未通过: {}",
            val.errors.join("; ")
        )));
    }
    let locale = meta.locale.clone().unwrap_or_else(|| "en-US".to_string());
    let version = meta.version.clone().unwrap_or_else(|| "1.0.0".to_string());

    if dry_run {
        return Ok(json!({
            "ok": true,
            "dry_run": true,
            "locale": locale,
            "version": version,
            "validation": val,
            "metadata_preview": meta,
            "planned_api_calls": [
                "GET/POST /v1/apps/{app_id}/appStoreVersions",
                "PATCH /v1/appInfoLocalizations/{id} (name, subtitle, privacyPolicyUrl)",
                "PATCH /v1/appStoreVersionLocalizations/{id} (promotionalText, description, keywords, supportUrl, whatsNew)",
                "POST/PATCH /v1/appStoreReviewDetails (notes, contact, demoAccountRequired)",
            ],
        }));
    }

    let client = AscClient::new(
        creds.ok_or_else(|| ReleaseError::Auth("执行官方 API 需要有效 .p8 凭证".into()))?,
    )?;
    let (app_id, _) =
        resolve_app_id(&client, meta.app_id.as_deref(), meta.bundle_id.as_deref()).await?;
    let (version_id, ver_created) =
        find_or_create_editable_version(&client, &app_id, &version).await?;

    let mut val = val;
    // 1. Update AppInfoLocalization (name, subtitle, privacyPolicyUrl)
    let mut updated_sections = Vec::new();
    let app_infos = client.get(&format!("/v1/apps/{app_id}/appInfos?limit=10")).await?;
    let selected_info = app_infos["data"].as_array().and_then(|arr| {
        arr.iter()
            .find(|x| {
                let st = x["attributes"]["appStoreState"].as_str().unwrap_or("");
                is_editable_app_store_state(st)
            })
            .or_else(|| arr.first())
    });
    if let Some(info_id) = selected_info.and_then(|x| x["id"].as_str()) {
        let locs = client
            .get(&format!("/v1/appInfos/{info_id}/appInfoLocalizations"))
            .await?;
        let mut attrs = Map::new();
        if let Some(n) = &meta.name {
            attrs.insert("name".into(), json!(n));
        }
        if let Some(s) = &meta.subtitle {
            attrs.insert("subtitle".into(), json!(s));
        }
        if let Some(p) = &meta.privacy_policy_url {
            attrs.insert("privacyPolicyUrl".into(), json!(p));
        }
        if !attrs.is_empty() {
            let existing_loc = locs["data"]
                .as_array()
                .and_then(|a| a.iter().find(|x| x["attributes"]["locale"].as_str() == Some(locale.as_str())));
            let info_res = if let Some(el) = existing_loc {
                let lid = el["id"].as_str().unwrap_or("");
                let body = json!({
                    "data": { "type": "appInfoLocalizations", "id": lid, "attributes": attrs }
                });
                client
                    .patch(&format!("/v1/appInfoLocalizations/{lid}"), &body)
                    .await
            } else {
                attrs.insert("locale".into(), json!(locale));
                let body = json!({
                    "data": {
                        "type": "appInfoLocalizations",
                        "attributes": attrs,
                        "relationships": {
                            "appInfo": { "data": { "type": "appInfos", "id": info_id } }
                        }
                    }
                });
                client.post("/v1/appInfoLocalizations", &body).await
            };
            match info_res {
                Ok(_) => updated_sections.push("appInfoLocalizations"),
                Err(ReleaseError::Api { status: 409, message }) => {
                    val.warnings.push(format!(
                        "appInfoLocalizations（name/subtitle/privacyPolicyUrl）在当前 App 状态被锁定（HTTP 409），已跳过并继续同步版本元数据：{message}"
                    ));
                }
                Err(e) => return Err(e),
            }
        }
    }

    // 2. Update AppStoreVersionLocalization (promotionalText, description, keywords, supportUrl, whatsNew)
    let vlocs = client
        .get(&format!(
            "/v1/appStoreVersions/{version_id}/appStoreVersionLocalizations"
        ))
        .await?;
    let mut vattrs = Map::new();
    if let Some(p) = &meta.promotional_text {
        vattrs.insert("promotionalText".into(), json!(p));
    }
    if let Some(d) = &meta.description {
        vattrs.insert("description".into(), json!(d));
    }
    if let Some(k) = &meta.keywords {
        vattrs.insert("keywords".into(), json!(k));
    }
    if let Some(s) = &meta.support_url {
        vattrs.insert("supportUrl".into(), json!(s));
    }
    if let Some(m) = &meta.marketing_url {
        vattrs.insert("marketingUrl".into(), json!(m));
    }
    if let Some(w) = &meta.whats_new {
        vattrs.insert("whatsNew".into(), json!(w));
    }
    if !vattrs.is_empty() {
        let existing_vloc = vlocs["data"].as_array().and_then(|a| {
            a.iter()
                .find(|x| x["attributes"]["locale"].as_str() == Some(locale.as_str()))
        });
        if let Some(el) = existing_vloc {
            let lid = el["id"].as_str().unwrap_or("");
            let body = json!({
                "data": {
                    "type": "appStoreVersionLocalizations",
                    "id": lid,
                    "attributes": vattrs,
                }
            });
            let _ = client
                .patch(&format!("/v1/appStoreVersionLocalizations/{lid}"), &body)
                .await?;
        } else {
            vattrs.insert("locale".into(), json!(locale));
            let body = json!({
                "data": {
                    "type": "appStoreVersionLocalizations",
                    "attributes": vattrs,
                    "relationships": {
                        "appStoreVersion": { "data": { "type": "appStoreVersions", "id": version_id } }
                    }
                }
            });
            let _ = client.post("/v1/appStoreVersionLocalizations", &body).await?;
        }
        updated_sections.push("appStoreVersionLocalizations");
    }

    // 3. Update copyright on AppStoreVersion if supplied
    if let Some(cp) = &meta.copyright {
        let body = json!({
            "data": {
                "type": "appStoreVersions",
                "id": version_id,
                "attributes": { "copyright": cp }
            }
        });
        let _ = client
            .patch(&format!("/v1/appStoreVersions/{version_id}"), &body)
            .await?;
        updated_sections.push("copyright");
    }

    // 4. Update AppStoreReviewDetails (notes & reviewer contact)
    let mut rattrs = Map::new();
    if let Some(n) = &meta.review_notes {
        rattrs.insert("notes".into(), json!(n));
    }
    if let Some(f) = &meta.contact_first_name {
        rattrs.insert("contactFirstName".into(), json!(f));
    }
    if let Some(l) = &meta.contact_last_name {
        rattrs.insert("contactLastName".into(), json!(l));
    }
    if let Some(e) = &meta.contact_email {
        rattrs.insert("contactEmail".into(), json!(e));
    }
    if let Some(p) = &meta.contact_phone {
        rattrs.insert("contactPhone".into(), json!(p));
    }
    rattrs.insert(
        "demoAccountRequired".into(),
        json!(meta.demo_account_required.unwrap_or(false)),
    );
    if !rattrs.is_empty() {
        let existing_rd = client
            .get(&format!(
                "/v1/appStoreVersions/{version_id}/appStoreReviewDetail"
            ))
            .await
            .ok();
        if let Some(rd_id) = existing_rd
            .as_ref()
            .and_then(|v| v["data"]["id"].as_str())
            .filter(|s| !s.is_empty())
        {
            let body = json!({
                "data": { "type": "appStoreReviewDetails", "id": rd_id, "attributes": rattrs }
            });
            let _ = client
                .patch(&format!("/v1/appStoreReviewDetails/{rd_id}"), &body)
                .await?;
        } else {
            let body = json!({
                "data": {
                    "type": "appStoreReviewDetails",
                    "attributes": rattrs,
                    "relationships": {
                        "appStoreVersion": { "data": { "type": "appStoreVersions", "id": version_id } }
                    }
                }
            });
            let _ = client.post("/v1/appStoreReviewDetails", &body).await?;
        }
        updated_sections.push("appStoreReviewDetails");
    }

    Ok(json!({
        "ok": true,
        "app_id": app_id,
        "version_id": version_id,
        "version_created": ver_created,
        "locale": locale,
        "updated_sections": updated_sections,
        "warnings": val.warnings,
        "portal_url": format!("https://appstoreconnect.apple.com/apps/{app_id}/distribution/ios/version/inflight"),
    }))
}

async fn upload_presigned_chunks(
    client: &AscClient,
    upload_ops: &Value,
    raw_bytes: &[u8],
) -> Result<()> {
    if let Some(ops) = upload_ops.as_array() {
        for op in ops {
            let method = op["method"].as_str().unwrap_or("PUT");
            let url = op["url"].as_str().unwrap_or("");
            let offset = op["offset"].as_u64().unwrap_or(0) as usize;
            let length = op["length"].as_u64().unwrap_or(raw_bytes.len() as u64) as usize;
            let headers: Vec<(String, String)> = op["requestHeaders"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|h| {
                    Some((
                        h["name"].as_str()?.to_string(),
                        h["value"].as_str()?.to_string(),
                    ))
                })
                .collect();
            let end = (offset + length).min(raw_bytes.len());
            let chunk = raw_bytes[offset..end].to_vec();
            client.upload_chunk(method, url, &headers, chunk).await?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn op_sync_screenshots(
    creds: Option<AscCredentials>,
    app_id: Option<&str>,
    bundle_id: Option<&str>,
    version: &str,
    locale: &str,
    assets_dir: &Path,
    replace_existing: bool,
    dry_run: bool,
) -> Result<Value> {
    let validated = collect_screenshots_from_dir(assets_dir)?;
    if validated.is_empty() {
        return Err(ReleaseError::InvalidArgs(format!(
            "目录 {} 中未找到合法的 Apple 商店截图/宣传素材 PNG（会自动跳过 app_icon、splash、character_bible 文件）",
            assets_dir.display()
        )));
    }
    let screenshot_count = validated
        .iter()
        .filter(|s| s.route == AppleAssetRoute::ScreenshotSet)
        .count();
    let creative_count = validated
        .iter()
        .filter(|s| s.route == AppleAssetRoute::CreativePlacement)
        .count();
    if dry_run {
        return Ok(json!({
            "ok": true,
            "dry_run": true,
            "locale": locale,
            "version": version,
            "replace_existing": replace_existing,
            "validated_count": validated.len(),
            "screenshot_sets_assets_count": screenshot_count,
            "creative_placements_assets_count": creative_count,
            "screenshots": validated,
            "note": "全部商店素材（iPhone 6.9\"/6.5\"/iPhone Duo/iPad 13\" + 产品页 Header 3840x1646 + 搜索结果 Search 3840x2560）已通过 RGB 无 Alpha 通道与 Apple 官方分辨率校验（--dry-run 未上传）",
        }));
    }

    let client = AscClient::new(
        creds.ok_or_else(|| ReleaseError::Auth("执行官方 API 需要有效 .p8 凭证".into()))?,
    )?;
    let (aid, _) = resolve_app_id(&client, app_id, bundle_id).await?;
    let (version_id, version_created) =
        find_or_create_editable_version(&client, &aid, version).await?;

    let vlocs = client
        .get(&format!(
            "/v1/appStoreVersions/{version_id}/appStoreVersionLocalizations"
        ))
        .await?;
    let loc_id = vlocs["data"]
        .as_array()
        .and_then(|a| {
            a.iter()
                .find(|x| x["attributes"]["locale"].as_str() == Some(locale))
        })
        .and_then(|x| x["id"].as_str())
        .map(ToString::to_string)
        .ok_or_else(|| {
            ReleaseError::Api {
                status: 404,
                message: format!("版本 {version} 尚未创建 locale={locale}，请先运行 `ios-release sync-metadata`"),
            }
        })?;

    // Split validated assets into ScreenshotSet vs CreativePlacement groups
    let mut screenshot_by_type: std::collections::BTreeMap<String, Vec<ValidatedScreenshot>> =
        std::collections::BTreeMap::new();
    let mut creative_by_type: std::collections::BTreeMap<String, Vec<ValidatedScreenshot>> =
        std::collections::BTreeMap::new();
    for s in validated {
        match s.route {
            AppleAssetRoute::ScreenshotSet => {
                screenshot_by_type
                    .entry(s.display_type.clone())
                    .or_default()
                    .push(s);
            }
            AppleAssetRoute::CreativePlacement => {
                creative_by_type
                    .entry(s.display_type.clone())
                    .or_default()
                    .push(s);
            }
        }
    }

    // Part 1: Classic appScreenshotSets / appScreenshots (iPhone 6.9"/6.5"/iPhone Duo, iPad 13")
    let sets_resp = client
        .get(&format!(
            "/v1/appStoreVersionLocalizations/{loc_id}/appScreenshotSets"
        ))
        .await?;
    let existing_sets = sets_resp["data"].as_array().cloned().unwrap_or_default();

    let mut uploaded_report = Vec::new();
    for (display_type, shots) in screenshot_by_type {
        // 1. Find or create appScreenshotSet
        let set_id = if let Some(s) = existing_sets
            .iter()
            .find(|x| x["attributes"]["screenshotDisplayType"].as_str() == Some(display_type.as_str()))
        {
            s["id"].as_str().unwrap_or("").to_string()
        } else {
            let body = json!({
                "data": {
                    "type": "appScreenshotSets",
                    "attributes": { "screenshotDisplayType": display_type },
                    "relationships": {
                        "appStoreVersionLocalization": {
                            "data": { "type": "appStoreVersionLocalizations", "id": loc_id }
                        }
                    }
                }
            });
            let created = client.post("/v1/appScreenshotSets", &body).await?;
            created["data"]["id"].as_str().unwrap_or("").to_string()
        };

        // 2. Clean FAILED screenshots (always) or all existing (when replace_existing=true)
        let cur_shots = client
            .get(&format!("/v1/appScreenshotSets/{set_id}/appScreenshots"))
            .await?;
        let mut deleted_ids = Vec::new();
        for cs in cur_shots["data"].as_array().cloned().unwrap_or_default() {
            let sid = cs["id"].as_str().unwrap_or("");
            let state = cs["attributes"]["assetDeliveryState"]["state"]
                .as_str()
                .unwrap_or("");
            if !sid.is_empty() && (replace_existing || state == "FAILED") {
                let _ = client.delete(&format!("/v1/appScreenshots/{sid}")).await;
                deleted_ids.push(sid.to_string());
            }
        }

        // 3. Reserve -> PUT chunks -> Commit uploaded=true + MD5
        let mut uploaded_ids = Vec::new();
        for shot in shots {
            let reserve_body = json!({
                "data": {
                    "type": "appScreenshots",
                    "attributes": {
                        "fileName": shot.file_name,
                        "fileSize": shot.size_bytes,
                    },
                    "relationships": {
                        "appScreenshotSet": {
                            "data": { "type": "appScreenshotSets", "id": set_id }
                        }
                    }
                }
            });
            let reserved = client.post("/v1/appScreenshots", &reserve_body).await?;
            let shot_id = reserved["data"]["id"].as_str().unwrap_or("").to_string();
            let raw_bytes = std::fs::read(&shot.path)?;
            upload_presigned_chunks(
                &client,
                &reserved["data"]["attributes"]["uploadOperations"],
                &raw_bytes,
            )
            .await?;

            let commit_body = json!({
                "data": {
                    "type": "appScreenshots",
                    "id": shot_id,
                    "attributes": {
                        "uploaded": true,
                        "sourceFileChecksum": shot.md5_hex,
                    }
                }
            });
            let _ = client
                .patch(&format!("/v1/appScreenshots/{shot_id}"), &commit_body)
                .await?;
            uploaded_ids.push(json!({
                "id": shot_id,
                "file": shot.file_name,
                "size": format!("{}x{}", shot.width, shot.height),
            }));
        }

        uploaded_report.push(json!({
            "display_type": display_type,
            "set_id": set_id,
            "purged_count": deleted_ids.len(),
            "uploaded": uploaded_ids,
        }));
    }

    // Part 2: Modern App Asset Library Creative Placements (Product Page Header 3840x1646 & Search Results 3840x2560)
    let mut placements_report = Vec::new();
    if !creative_by_type.is_empty() {
        let asset_library_id = client
            .get(&format!("/v1/apps/{aid}/assetLibrary"))
            .await
            .ok()
            .and_then(|v| v["data"]["id"].as_str().map(ToString::to_string))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| aid.clone());

        let existing_placements = client
            .get(&format!(
                "/v1/appStoreVersionLocalizations/{loc_id}/placements?limit=50"
            ))
            .await
            .ok()
            .and_then(|v| v["data"].as_array().cloned())
            .unwrap_or_default();

        for (placement_type, shots) in creative_by_type {
            let mut deleted_placement_ids = Vec::new();
            if replace_existing {
                for ep in &existing_placements {
                    let pt = ep["attributes"]["placementType"].as_str().unwrap_or("");
                    let pid = ep["id"].as_str().unwrap_or("");
                    if pt == placement_type && !pid.is_empty() {
                        let _ = client
                            .delete(&format!("/v1/appAssetLibraryPlacements/{pid}"))
                            .await;
                        deleted_placement_ids.push(pid.to_string());
                    }
                }
            }

            let mut uploaded_placements = Vec::new();
            for shot in shots {
                // 1. Reserve image in appAssetLibraries
                let reserve_body = json!({
                    "data": {
                        "type": "appAssetLibraryImages",
                        "attributes": {
                            "category": "CREATIVE_ASSETS",
                            "fileName": shot.file_name,
                            "fileSize": shot.size_bytes,
                        },
                        "relationships": {
                            "assetLibrary": {
                                "data": { "type": "appAssetLibraries", "id": asset_library_id }
                            }
                        }
                    }
                });
                let reserved = client
                    .post("/v1/appAssetLibraryImages", &reserve_body)
                    .await?;
                let image_id = reserved["data"]["id"].as_str().unwrap_or("").to_string();
                let raw_bytes = std::fs::read(&shot.path)?;

                // 2. Upload S3 presigned chunks
                upload_presigned_chunks(
                    &client,
                    &reserved["data"]["attributes"]["uploadOperations"],
                    &raw_bytes,
                )
                .await?;

                // 3. Commit upload (`uploaded: true`)
                let commit_body = json!({
                    "data": {
                        "type": "appAssetLibraryImages",
                        "id": image_id,
                        "attributes": {
                            "uploaded": true,
                        }
                    }
                });
                let _ = client
                    .patch(&format!("/v1/appAssetLibraryImages/{image_id}"), &commit_body)
                    .await?;

                // 4. Poll processing state briefly so placement bind succeeds cleanly
                let mut img_state = String::new();
                for _ in 0..20 {
                    if let Ok(st_resp) = client
                        .get(&format!("/v1/appAssetLibraryImages/{image_id}"))
                        .await
                    {
                        img_state = st_resp["data"]["attributes"]["state"]
                            .as_str()
                            .unwrap_or("")
                            .to_string();
                        if img_state == "FAILED" {
                            return Err(ReleaseError::Api {
                                status: 422,
                                message: format!(
                                    "Apple App Asset Library 处理素材 {} 失败 (image_id={image_id}, state=FAILED)",
                                    shot.file_name
                                ),
                            });
                        }
                        if matches!(
                            img_state.as_str(),
                            "COMPLETE" | "APPROVED" | "READY" | "PREPARE_FOR_SUBMISSION"
                        ) {
                            break;
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                }

                // 5. Bind placement to AppStoreVersionLocalization
                let place_body = json!({
                    "data": {
                        "type": "appAssetLibraryPlacements",
                        "attributes": {
                            "placementType": placement_type,
                        },
                        "relationships": {
                            "appStoreVersionLocalization": {
                                "data": { "type": "appStoreVersionLocalizations", "id": loc_id }
                            },
                            "image": {
                                "data": { "type": "appAssetLibraryImages", "id": image_id }
                            }
                        }
                    }
                });
                let placed = client
                    .post("/v1/appAssetLibraryPlacements", &place_body)
                    .await?;
                let placement_id = placed["data"]["id"].as_str().unwrap_or("").to_string();

                uploaded_placements.push(json!({
                    "placement_id": placement_id,
                    "image_id": image_id,
                    "image_state": img_state,
                    "file": shot.file_name,
                    "size": format!("{}x{}", shot.width, shot.height),
                }));
            }

            placements_report.push(json!({
                "placement_type": placement_type,
                "purged_count": deleted_placement_ids.len(),
                "uploaded": uploaded_placements,
            }));
        }
    }

    Ok(json!({
        "ok": true,
        "app_id": aid,
        "version_id": version_id,
        "version_created": version_created,
        "locale": locale,
        "sets": uploaded_report,
        "placements": placements_report,
        "portal_url": format!("https://appstoreconnect.apple.com/apps/{aid}/distribution/ios/version/inflight"),
    }))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerritorySelection {
    AllExceptChina,
    AllIncludingChina,
    AllowList(Vec<String>),
}

impl TerritorySelection {
    pub fn includes(&self, code: &str) -> bool {
        match self {
            Self::AllExceptChina => code != "CHN",
            Self::AllIncludingChina => true,
            Self::AllowList(list) => list.iter().any(|x| x == code),
        }
    }

    pub fn available_in_new_territories(&self) -> bool {
        matches!(self, Self::AllExceptChina | Self::AllIncludingChina)
    }
}

pub fn parse_region_mode(region_mode: &str) -> Result<TerritorySelection> {
    let trimmed = region_mode.trim();
    match trimmed {
        "overseas" => Ok(TerritorySelection::AllExceptChina),
        "global_cn" => Ok(TerritorySelection::AllIncludingChina),
        "cn_only" => Ok(TerritorySelection::AllowList(vec!["CHN".into()])),
        "north_america" => Ok(TerritorySelection::AllowList(vec![
            "USA".into(),
            "CAN".into(),
            "MEX".into(),
        ])),
        "us_only" => Ok(TerritorySelection::AllowList(vec!["USA".into()])),
        "us_ca" => Ok(TerritorySelection::AllowList(vec!["USA".into(), "CAN".into()])),
        other if other.starts_with("custom:") => {
            let codes: Vec<String> = other["custom:".len()..]
                .split(',')
                .map(|s| s.trim().to_ascii_uppercase())
                .filter(|s| !s.is_empty())
                .collect();
            if codes.is_empty() {
                return Err(ReleaseError::InvalidArgs(
                    "custom: 后必须提供至少一个 3 字母 ISO 国家/地区码（例如 custom:USA,CAN,MEX）".into(),
                ));
            }
            for c in &codes {
                if c.len() != 3 || !c.chars().all(|ch| ch.is_ascii_uppercase()) {
                    return Err(ReleaseError::InvalidArgs(format!(
                        "非法地区码 '{c}'，须为 3 位大写 ISO 国家/地区码（如 USA、CAN、MEX、SAU、ARE）"
                    )));
                }
            }
            Ok(TerritorySelection::AllowList(codes))
        }
        _ => Err(ReleaseError::InvalidArgs(format!(
            "不支持的 --region 值 '{region_mode}'（可选：north_america | us_only | us_ca | overseas | global_cn | cn_only | custom:USA,CAN,...）"
        ))),
    }
}

pub async fn op_set_availability(
    creds: Option<AscCredentials>,
    app_id: Option<&str>,
    bundle_id: Option<&str>,
    region_mode: &str,
    dry_run: bool,
) -> Result<Value> {
    let selection = parse_region_mode(region_mode)?;
    let cn_enabled = selection.includes("CHN");
    if dry_run {
        return Ok(json!({
            "ok": true,
            "dry_run": true,
            "region_mode": region_mode,
            "excludes_china_mainland": !cn_enabled,
            "available_in_new_territories": selection.available_in_new_territories(),
            "planned_api_calls": [
                "GET /v1/apps/{app_id}/appAvailabilityV2 (detect existing vs new)",
                "PATCH /v1/territoryAvailabilities/{id} (if already initialized) OR POST /v2/appAvailabilities (first time)",
            ],
        }));
    }

    let client = AscClient::new(
        creds.ok_or_else(|| ReleaseError::Auth("执行官方 API 需要有效 .p8 凭证".into()))?,
    )?;
    let (aid, _) = resolve_app_id(&client, app_id, bundle_id).await?;

    // Check if AppAvailabilityV2 already exists (common on live / already-configured apps; POST /v2/appAvailabilities would 409)
    let existing_avail = client
        .get(&format!("/v1/apps/{aid}/appAvailabilityV2"))
        .await
        .ok()
        .and_then(|v| v["data"]["id"].as_str().map(ToString::to_string))
        .filter(|s| !s.is_empty());

    if let Some(avail_id) = existing_avail {
        let mut next_path: Option<String> = Some(format!(
            "/v2/appAvailabilities/{avail_id}/territoryAvailabilities?limit=200&include=territory"
        ));
        let mut total_cnt = 0usize;
        let mut enabled_codes = Vec::new();
        let mut patched_cnt = 0usize;

        while let Some(path) = next_path.take() {
            let page = client.get(&path).await?;
            for item in page["data"].as_array().cloned().unwrap_or_default() {
                total_cnt += 1;
                let ta_id = item["id"].as_str().unwrap_or("");
                let cur_avail = item["attributes"]["available"].as_bool().unwrap_or(false);
                let tid = item["relationships"]["territory"]["data"]["id"]
                    .as_str()
                    .unwrap_or("");
                if ta_id.is_empty() || tid.is_empty() {
                    continue;
                }
                let desired = selection.includes(tid);
                if desired {
                    enabled_codes.push(tid.to_string());
                }
                if cur_avail != desired {
                    let body = json!({
                        "data": {
                            "type": "territoryAvailabilities",
                            "id": ta_id,
                            "attributes": { "available": desired }
                        }
                    });
                    let _ = client
                        .patch(&format!("/v1/territoryAvailabilities/{ta_id}"), &body)
                        .await?;
                    patched_cnt += 1;
                }
            }
            next_path = page["links"]["next"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
        }
        enabled_codes.sort();
        return Ok(json!({
            "ok": true,
            "app_id": aid,
            "region_mode": region_mode,
            "mode": "patch_existing_territory_availabilities",
            "total_territories": total_cnt,
            "patched_territories": patched_cnt,
            "enabled_territories": enabled_codes.len(),
            "enabled_territory_codes": enabled_codes,
            "china_mainland_enabled": cn_enabled,
        }));
    }

    // First-time setup via POST /v2/appAvailabilities
    let terr_resp = client.get("/v1/territories?limit=200").await?;
    let terr_ids: Vec<String> = terr_resp["data"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|t| t["id"].as_str().map(ToString::to_string))
        .collect();

    let mut included = Vec::new();
    let mut rel_data = Vec::new();
    let mut enabled_codes = Vec::new();
    for tid in &terr_ids {
        let available = selection.includes(tid);
        if available {
            enabled_codes.push(tid.clone());
        }
        let local_id = format!("${{{tid}}}");
        rel_data.push(json!({ "type": "territoryAvailabilities", "id": local_id }));
        included.push(json!({
            "type": "territoryAvailabilities",
            "id": local_id,
            "attributes": { "available": available },
            "relationships": {
                "territory": { "data": { "type": "territories", "id": tid } }
            }
        }));
    }

    let body = json!({
        "data": {
            "type": "appAvailabilities",
            "attributes": {
                "availableInNewTerritories": selection.available_in_new_territories(),
            },
            "relationships": {
                "app": { "data": { "type": "apps", "id": aid } },
                "territoryAvailabilities": { "data": rel_data },
            }
        },
        "included": included,
    });
    let _ = client.post("/v2/appAvailabilities", &body).await?;
    enabled_codes.sort();

    Ok(json!({
        "ok": true,
        "app_id": aid,
        "region_mode": region_mode,
        "mode": "create_app_availability_v2",
        "total_territories": terr_ids.len(),
        "enabled_territories": enabled_codes.len(),
        "enabled_territory_codes": enabled_codes,
        "china_mainland_enabled": cn_enabled,
    }))
}

pub async fn op_upload_build(
    creds: AscCredentials,
    ipa_path: &Path,
    validate_only: bool,
    dry_run: bool,
) -> Result<Value> {
    if !ipa_path.is_file() {
        return Err(ReleaseError::InvalidArgs(format!(
            "IPA 文件不存在: {}",
            ipa_path.display()
        )));
    }
    // Check official uploader binary preference: iTMSTransporter -> xcrun altool (API key mode)
    let itms_candidates = [
        "/Applications/Transporter.app/Contents/itms/bin/iTMSTransporter",
        "/usr/local/itms/bin/iTMSTransporter",
    ];
    let itms = itms_candidates
        .iter()
        .find(|p| Path::new(p).is_file())
        .copied();

    let (program, args, mode_label) = if let Some(bin) = itms {
        let mut a = vec![
            "-m".to_string(),
            if validate_only { "verify" } else { "upload" }.to_string(),
            "-assetFile".to_string(),
            ipa_path.display().to_string(),
            "-apiKey".to_string(),
            creds.key_id.clone(),
            "-apiIssuer".to_string(),
            creds.issuer_id.clone(),
        ];
        if let Some(parent) = creds.p8_path.parent() {
            a.push("-apiKeyDir".to_string());
            a.push(parent.display().to_string());
        }
        (bin.to_string(), a, "iTMSTransporter (API Key)")
    } else {
        // Fallback to `xcrun altool` with API Key (modern Xcode still ships altool --upload-package for IPA)
        let action = if validate_only {
            "--validate-app"
        } else {
            "--upload-app"
        };
        let a = vec![
            "altool".to_string(),
            action.to_string(),
            "-f".to_string(),
            ipa_path.display().to_string(),
            "-t".to_string(),
            "ios".to_string(),
            "--apiKey".to_string(),
            creds.key_id.clone(),
            "--apiIssuer".to_string(),
            creds.issuer_id.clone(),
            "--output-format".to_string(),
            "json".to_string(),
        ];
        ("xcrun".to_string(), a, "xcrun altool (API Key)")
    };

    if dry_run {
        return Ok(json!({
            "ok": true,
            "dry_run": true,
            "uploader": mode_label,
            "command": format!("{program} {}", args.join(" ")),
            "ipa_path": ipa_path.display().to_string(),
            "ipa_bytes": std::fs::metadata(ipa_path)?.len(),
            "note": "API Key 鉴权上传命令已组装就绪（--dry-run 未执行上传）",
        }));
    }

    // Ensure Apple's standard API key lookup dir (~/.appstoreconnect/private_keys/AuthKey_<ID>.p8) or API_PRIVATE_KEYS_DIR is set
    let mut cmd = Command::new(&program);
    cmd.args(&args);
    if let Some(parent) = creds.p8_path.parent() {
        cmd.env("API_PRIVATE_KEYS_DIR", parent);
    }
    let output = cmd.output().await.map_err(|e| {
        ReleaseError::External(format!("无法启动 {program}: {e}"))
    })?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if !output.status.success() {
        return Err(ReleaseError::External(format!(
            "{mode_label} 失败 (exit={:?}): {} {}",
            output.status.code(),
            stderr.trim(),
            stdout.trim()
        )));
    }
    Ok(json!({
        "ok": true,
        "uploader": mode_label,
        "validate_only": validate_only,
        "ipa_path": ipa_path.display().to_string(),
        "stdout_tail": stdout.chars().take(1200).collect::<String>(),
    }))
}

pub async fn op_submit_review(
    creds: AscCredentials,
    app_id: Option<&str>,
    bundle_id: Option<&str>,
    version: &str,
    build_id: Option<&str>,
    confirm: bool,
) -> Result<Value> {
    let client = AscClient::new(creds)?;
    let (aid, _) = resolve_app_id(&client, app_id, bundle_id).await?;
    let (version_id, _) = find_or_create_editable_version(&client, &aid, version).await?;

    // Resolve build_id: explicit or latest VALID build for this app
    let chosen_build_id = if let Some(bid) = build_id.map(str::trim).filter(|s| !s.is_empty()) {
        bid.to_string()
    } else {
        let builds = client
            .get(&format!(
                "/v1/builds?filter[app]={aid}&filter[processingState]=VALID&limit=5&sort=-uploadedDate"
            ))
            .await?;
        builds["data"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(|b| b["id"].as_str())
            .map(ToString::to_string)
            .ok_or_else(|| {
                ReleaseError::Api {
                    status: 404,
                    message: format!(
                        "App {aid} 暂无状态为 VALID 的可用 Build；请先执行 `ios-release upload-build --ipa <file.ipa>` 并等待苹果处理完成。"
                    ),
                }
            })?
    };

    let privacy_reminder_url =
        format!("https://appstoreconnect.apple.com/apps/{aid}/distribution/privacy");
    if !confirm {
        return Ok(json!({
            "ok": true,
            "dry_run": true,
            "app_id": aid,
            "version_id": version_id,
            "version": version,
            "build_id": chosen_build_id,
            "manual_prerequisite_check": {
                "title": "请确认已完成首次 App Privacy 营养标签 Publish",
                "url": privacy_reminder_url,
            },
            "note": "预检通过！加上 `--confirm` 才会真正调用 Apple reviewSubmissions API 提交审核。",
        }));
    }

    // 1. Attach build to AppStoreVersion
    let link_body = json!({
        "data": { "type": "builds", "id": chosen_build_id }
    });
    let _ = client
        .patch(
            &format!("/v1/appStoreVersions/{version_id}/relationships/build"),
            &link_body,
        )
        .await?;

    // 2. Create ReviewSubmission (modern reviewSubmissions v1 flow)
    let sub_body = json!({
        "data": {
            "type": "reviewSubmissions",
            "relationships": {
                "app": { "data": { "type": "apps", "id": aid } }
            }
        }
    });
    let sub_resp = client.post("/v1/reviewSubmissions", &sub_body).await?;
    let sub_id = sub_resp["data"]["id"].as_str().unwrap_or("").to_string();

    // 3. Add AppStoreVersion as ReviewSubmissionItem
    let item_body = json!({
        "data": {
            "type": "reviewSubmissionItems",
            "relationships": {
                "reviewSubmission": { "data": { "type": "reviewSubmissions", "id": sub_id } },
                "appStoreVersion": { "data": { "type": "appStoreVersions", "id": version_id } },
            }
        }
    });
    let _ = client.post("/v1/reviewSubmissionItems", &item_body).await?;

    // 4. Commit submission (`submitted: true`)
    let commit_body = json!({
        "data": {
            "type": "reviewSubmissions",
            "id": sub_id,
            "attributes": { "submitted": true }
        }
    });
    let final_resp = client
        .patch(&format!("/v1/reviewSubmissions/{sub_id}"), &commit_body)
        .await?;

    Ok(json!({
        "ok": true,
        "submitted": true,
        "app_id": aid,
        "version_id": version_id,
        "build_id": chosen_build_id,
        "review_submission_id": sub_id,
        "state": final_resp["data"]["attributes"]["state"],
        "portal_url": format!("https://appstoreconnect.apple.com/apps/{aid}/distribution/ios/version/inflight"),
    }))
}
