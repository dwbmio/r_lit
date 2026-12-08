//! Official Google Play Android Publisher API v3 release operations.

use crate::error::{ReleaseError, Result};
use crate::gp::{GpAuth, GpClient, url_encode_segment};
use crate::manual::console_app_url;
use crate::verify::{VerifyAabOptions, verify_aab_file};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// 1. Metadata Manifest & Strict Google Play Validation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StoreMetadata {
    pub package_name: Option<String>,
    pub locale: Option<String>,
    pub title: Option<String>,
    pub short_description: Option<String>,
    pub full_description: Option<String>,
    pub video: Option<String>,
    pub default_language: Option<String>,
    pub contact_email: Option<String>,
    pub contact_phone: Option<String>,
    pub contact_website: Option<String>,
}

/// Accepts:
/// 1) JSON manifest (`gp-release` schema or `titan-wall` `cert_materials` export)
/// 2) Directory containing `title.txt`, `short_description.txt`, `full_description.txt`
///    (matching `channels/googleplay/store_listing/<locale>/`)
pub fn load_metadata_manifest(path: &Path) -> Result<StoreMetadata> {
    if path.is_dir() {
        let read_opt = |name: &str| -> Option<String> {
            std::fs::read_to_string(path.join(name))
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };
        let locale = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| s.contains('-'))
            .map(ToString::to_string);
        return Ok(StoreMetadata {
            locale,
            title: read_opt("title.txt"),
            short_description: read_opt("short_description.txt"),
            full_description: read_opt("full_description.txt"),
            ..Default::default()
        });
    }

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

    Ok(StoreMetadata {
        package_name: pick(&["package_name", "packageName", "gp_package_name"]),
        locale: pick(&["locale", "language"]),
        title: pick(&["title", "app_name", "gp_app_name"]),
        short_description: pick(&["short_description", "shortDescription", "gp_short_description"]),
        full_description: pick(&["full_description", "fullDescription", "gp_full_description"]),
        video: pick(&["video", "video_url"]),
        default_language: pick(&["default_language", "defaultLanguage"]),
        contact_email: pick(&["contact_email", "contactEmail"]),
        contact_phone: pick(&["contact_phone", "contactPhone"]),
        contact_website: pick(&["contact_website", "contactWebsite"]),
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct MetadataValidation {
    pub ok: bool,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn validate_package_name(pkg: &str) -> Result<()> {
    let valid = !pkg.is_empty()
        && pkg.contains('.')
        && pkg.split('.').all(|seg| {
            let mut chars = seg.chars();
            match chars.next() {
                Some(c) if c.is_ascii_alphabetic() => {
                    chars.all(|x| x.is_ascii_alphanumeric() || x == '_')
                }
                _ => false,
            }
        });
    if !valid {
        return Err(ReleaseError::InvalidArgs(format!(
            "非法 Android 包名: {pkg:?}"
        )));
    }
    Ok(())
}

pub fn validate_metadata(m: &StoreMetadata) -> MetadataValidation {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();

    if let Some(t) = m.title.as_deref() {
        let len = t.chars().count();
        if len == 0 || len > 30 {
            errors.push(format!("Title 必须在 1..=30 字符内（当前 {len} 字符）"));
        }
        let lower = t.to_ascii_lowercase();
        for spam in ["#1", "free download", "best game"] {
            if lower.contains(spam) {
                warnings.push(format!("Title 疑似触发 Play 商店元数据 spam 规则: {spam:?}"));
            }
        }
    }
    if let Some(s) = m.short_description.as_deref() {
        let len = s.chars().count();
        if len == 0 || len > 80 {
            errors.push(format!(
                "Short Description 必须在 1..=80 字符内（当前 {len} 字符）"
            ));
        }
    }
    if let Some(f) = m.full_description.as_deref() {
        let len = f.chars().count();
        if len > 4000 {
            errors.push(format!(
                "Full Description 超过 Google Play 4000 字符上限（当前 {len} 字符）"
            ));
        }
        if len < 50 {
            warnings.push(format!("Full Description 较短（{len} 字符，建议 >=50 字符）"));
        }
        let lower = f.to_ascii_lowercase();
        for ip_term in ["zuma", "luxor"] {
            if lower.contains(ip_term) {
                errors.push(format!(
                    "Full Description 包含第三方商标词 {ip_term:?}，严禁提审"
                ));
            }
        }
        for other_plat in ["app store", "iphone", "ipad", "testflight"] {
            if lower.contains(other_plat) {
                warnings.push(format!(
                    "Full Description 提及非 Android 平台词 {other_plat:?}，建议移除"
                ));
            }
        }
    }
    if let Some(email) = m.contact_email.as_deref()
        && !email.contains('@')
    {
        errors.push(format!("contact_email 格式无效: {email:?}"));
    }
    if let Some(url) = m.contact_website.as_deref()
        && !(url.starts_with("https://") || url.starts_with("http://"))
    {
        errors.push(format!("contact_website 须为 http(s):// URL: {url:?}"));
    }

    MetadataValidation {
        ok: errors.is_empty(),
        errors,
        warnings,
    }
}

// ---------------------------------------------------------------------------
// 2. Store Graphics Discovery & Strict Validation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct ValidatedGraphic {
    pub path: String,
    pub file_name: String,
    pub image_type: String,
    pub width: u32,
    pub height: u32,
    pub size_bytes: u64,
    pub mime_type: String,
    pub sha256: String,
}

pub fn discover_and_validate_graphics(assets_dir: &Path) -> Result<Vec<ValidatedGraphic>> {
    if !assets_dir.is_dir() {
        return Err(ReleaseError::InvalidArgs(format!(
            "素材目录不存在: {}",
            assets_dir.display()
        )));
    }
    let mut files = Vec::new();
    collect_image_files(assets_dir, &mut files)?;
    files.sort();

    let mut out = Vec::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for path in files {
        let rel = path
            .strip_prefix(assets_dir)
            .unwrap_or(&path)
            .to_string_lossy()
            .to_ascii_lowercase();
        let Some(image_type) = classify_gp_image_type(&rel) else {
            continue;
        };
        let g = validate_single_graphic(&path, image_type)?;
        *counts.entry(g.image_type.clone()).or_insert(0) += 1;
        out.push(g);
    }

    if out.is_empty() {
        return Err(ReleaseError::Verify(format!(
            "在 {} 中未识别到任何 Google Play 商店素材（支持 icons/*icon*.png、images/*feature*.jpg/png、screenshots/phone/*、screenshots/tablet7/*、screenshots/tablet10/*）",
            assets_dir.display()
        )));
    }
    for (img_type, cnt) in &counts {
        if img_type == "phoneScreenshots" && (*cnt < 2 || *cnt > 8) {
            return Err(ReleaseError::Verify(format!(
                "phoneScreenshots 数量必须在 2..=8 张内（当前 {cnt} 张）"
            )));
        }
        if matches!(
            img_type.as_str(),
            "sevenInchScreenshots" | "tenInchScreenshots"
        ) && *cnt > 8
        {
            return Err(ReleaseError::Verify(format!(
                "{img_type} 最多 8 张（当前 {cnt} 张）"
            )));
        }
        if matches!(img_type.as_str(), "icon" | "featureGraphic") && *cnt > 1 {
            return Err(ReleaseError::Verify(format!(
                "{img_type} 只允许 1 张（当前匹配到 {cnt} 张，请清理重复文件）"
            )));
        }
    }
    Ok(out)
}

fn collect_image_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_dir() {
            collect_image_files(&p, out)?;
        } else if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
            let ext = ext.to_ascii_lowercase();
            if matches!(ext.as_str(), "png" | "jpg" | "jpeg") {
                out.push(p);
            }
        }
    }
    Ok(())
}

fn classify_gp_image_type(rel_lower: &str) -> Option<&'static str> {
    if rel_lower.contains("tablet10") || rel_lower.contains("ten_inch") || rel_lower.contains("10inch")
    {
        return Some("tenInchScreenshots");
    }
    if rel_lower.contains("tablet7") || rel_lower.contains("seven_inch") || rel_lower.contains("7inch")
    {
        return Some("sevenInchScreenshots");
    }
    if rel_lower.contains("screenshots/phone")
        || rel_lower.contains("phone_screenshot")
        || rel_lower.starts_with("phone/")
    {
        return Some("phoneScreenshots");
    }
    if rel_lower.contains("feature-graphic")
        || rel_lower.contains("feature_graphic")
        || rel_lower.contains("1024x500")
    {
        return Some("featureGraphic");
    }
    if rel_lower.contains("icon_512")
        || rel_lower.contains("512x512")
        || rel_lower.ends_with("icons/icon.png")
        || rel_lower.ends_with("icons/play_icon.png")
    {
        return Some("icon");
    }
    None
}

pub fn validate_single_graphic(path: &Path, image_type: &str) -> Result<ValidatedGraphic> {
    let bytes = std::fs::read(path)?;
    let size_bytes = bytes.len() as u64;
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mime_type = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        _ => {
            return Err(ReleaseError::Verify(format!(
                "Google Play 仅支持 PNG / JPEG 素材: {}",
                path.display()
            )));
        }
    };
    let (width, height) = image::image_dimensions(path).map_err(|e| {
        ReleaseError::Verify(format!("读取图片尺寸失败 {}: {e}", path.display()))
    })?;

    match image_type {
        "icon" => {
            if mime_type != "image/png" {
                return Err(ReleaseError::Verify(format!(
                    "Play Icon 必须是 32-bit PNG: {}",
                    path.display()
                )));
            }
            if width != 512 || height != 512 {
                return Err(ReleaseError::Verify(format!(
                    "Play Icon 尺寸必须为 512x512，实际为 {width}x{height}: {}",
                    path.display()
                )));
            }
            if size_bytes > 1_048_576 {
                return Err(ReleaseError::Verify(format!(
                    "Play Icon 超过 1 MiB 上限 ({size_bytes} B): {}",
                    path.display()
                )));
            }
        }
        "featureGraphic" => {
            if width != 1024 || height != 500 {
                return Err(ReleaseError::Verify(format!(
                    "Feature Graphic 尺寸必须为 1024x500，实际为 {width}x{height}: {}",
                    path.display()
                )));
            }
            if size_bytes > 15 * 1024 * 1024 {
                return Err(ReleaseError::Verify(format!(
                    "Feature Graphic 超过 15 MiB 上限: {}",
                    path.display()
                )));
            }
        }
        "phoneScreenshots" | "sevenInchScreenshots" | "tenInchScreenshots" => {
            let min_side = width.min(height);
            let max_side = width.max(height);
            if min_side < 320 || max_side > 3840 {
                return Err(ReleaseError::Verify(format!(
                    "截图边长须在 320..=3840px 内，实际为 {width}x{height}: {}",
                    path.display()
                )));
            }
            if max_side > min_side * 2 {
                return Err(ReleaseError::Verify(format!(
                    "截图宽高比不能超过 2:1，实际为 {width}x{height}: {}",
                    path.display()
                )));
            }
            if size_bytes > 8 * 1024 * 1024 {
                return Err(ReleaseError::Verify(format!(
                    "单张截图超过 8 MiB 上限 ({size_bytes} B): {}",
                    path.display()
                )));
            }
        }
        _ => {}
    }

    let sha256 = hex::encode(Sha256::digest(&bytes));
    Ok(ValidatedGraphic {
        path: path.display().to_string(),
        file_name: path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string(),
        image_type: image_type.to_string(),
        width,
        height,
        size_bytes,
        mime_type: mime_type.to_string(),
        sha256,
    })
}

// ---------------------------------------------------------------------------
// 3. Publisher API Operations
// ---------------------------------------------------------------------------

pub async fn op_auth_check(
    auth: GpAuth,
    package_name: Option<&str>,
    dry_run: bool,
) -> Result<Value> {
    let local = auth.validate_local()?;
    if dry_run {
        return Ok(json!({
            "dry_run": true,
            "auth": auth.summary_json(),
            "local_check": local,
            "note": "仅本地校验凭据结构与签名能力；去掉 --dry-run 可测试 Google OAuth2 与 Play API 连通性",
        }));
    }
    let client = GpClient::connect(&auth).await?;
    let mut app_probe = Value::Null;
    if let Some(pkg) = package_name.map(str::trim).filter(|s| !s.is_empty()) {
        validate_package_name(pkg)?;
        let edit_id = client.insert_edit(pkg).await?;
        let tracks_url = format!("{}/tracks", client.edit_base(pkg, &edit_id));
        let tracks = client.get_url(&tracks_url).await;
        client.delete_edit_best_effort(pkg, &edit_id).await;
        let tracks_val = tracks?;
        let track_names: Vec<&str> = tracks_val["tracks"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|t| t["track"].as_str())
                    .collect()
            })
            .unwrap_or_default();
        app_probe = json!({
            "package_name": pkg,
            "edit_insert_delete_ok": true,
            "visible_tracks": track_names,
        });
    }
    Ok(json!({
        "dry_run": false,
        "auth": auth.summary_json(),
        "oauth_token_acquired": true,
        "app_probe": app_probe,
    }))
}

pub fn op_verify_aab(path: &Path, opts: &VerifyAabOptions) -> Result<Value> {
    let report = verify_aab_file(path, opts)?;
    let val = serde_json::to_value(&report)?;
    if !report.ok {
        rlit_cli::set_data(&val);
        return Err(ReleaseError::Verify(format!(
            "AAB 校验未通过（{} 项失败）: {}",
            report.errors.len(),
            report.errors.join(" | ")
        )));
    }
    Ok(val)
}

pub async fn op_inspect_app(
    auth: &GpAuth,
    package_name: &str,
    developer_id: Option<&str>,
    app_id: Option<&str>,
) -> Result<Value> {
    validate_package_name(package_name)?;
    let client = GpClient::connect(auth).await?;
    let edit_id = client.insert_edit(package_name).await?;
    let base = client.edit_base(package_name, &edit_id);

    let details_res = client.get_url(&format!("{base}/details")).await;
    let listings_res = client.get_url(&format!("{base}/listings")).await;
    let bundles_res = client.get_url(&format!("{base}/bundles")).await;
    let tracks_res = client.get_url(&format!("{base}/tracks")).await;
    client.delete_edit_best_effort(package_name, &edit_id).await;

    let details = details_res?;
    let listings = listings_res?;
    let bundles = bundles_res?;
    let tracks = tracks_res?;

    let mut highest_code: i64 = 0;
    if let Some(arr) = bundles["bundles"].as_array() {
        for b in arr {
            if let Some(c) = b["versionCode"].as_i64() {
                highest_code = highest_code.max(c);
            }
        }
    }
    if let Some(arr) = tracks["tracks"].as_array() {
        for t in arr {
            if let Some(rels) = t["releases"].as_array() {
                for r in rels {
                    if let Some(vcs) = r["versionCodes"].as_array() {
                        for vc in vcs {
                            let parsed = vc
                                .as_i64()
                                .or_else(|| vc.as_str().and_then(|s| s.parse::<i64>().ok()));
                            if let Some(c) = parsed {
                                highest_code = highest_code.max(c);
                            }
                        }
                    }
                }
            }
        }
    }

    let listing_summaries: Vec<Value> = listings["listings"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|l| {
                    json!({
                        "language": l["language"],
                        "title": l["title"],
                        "short_description_chars": l["shortDescription"].as_str().map(|s| s.chars().count()).unwrap_or(0),
                        "full_description_chars": l["fullDescription"].as_str().map(|s| s.chars().count()).unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    Ok(json!({
        "package_name": package_name,
        "details": details,
        "listings": listing_summaries,
        "bundles": bundles["bundles"].clone(),
        "tracks": tracks["tracks"].clone(),
        "highest_version_code": highest_code,
        "next_min_version_code": highest_code + 1,
        "portal_urls": {
            "publishing": console_app_url(developer_id, app_id, "publishing"),
            "dashboard": console_app_url(developer_id, app_id, "app-dashboard"),
            "releases_overview": console_app_url(developer_id, app_id, "releases/overview"),
            "production": console_app_url(developer_id, app_id, "tracks/production"),
            "app_content": console_app_url(developer_id, app_id, "app-content/overview"),
        },
    }))
}

pub async fn op_sync_metadata(
    auth: Option<GpAuth>,
    meta: StoreMetadata,
    dry_run: bool,
    changes_not_sent_for_review: bool,
) -> Result<Value> {
    let package_name = meta
        .package_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ReleaseError::InvalidArgs("缺少 --package-name".into()))?
        .to_string();
    validate_package_name(&package_name)?;

    let validation = validate_metadata(&meta);
    if !validation.ok {
        return Err(ReleaseError::Verify(format!(
            "商店元数据校验未通过: {}",
            validation.errors.join(" | ")
        )));
    }

    let locale = meta
        .locale
        .clone()
        .unwrap_or_else(|| "en-US".to_string());

    let mut listing_body = Map::new();
    listing_body.insert("language".into(), json!(locale));
    if let Some(ref v) = meta.title {
        listing_body.insert("title".into(), json!(v));
    }
    if let Some(ref v) = meta.short_description {
        listing_body.insert("shortDescription".into(), json!(v));
    }
    if let Some(ref v) = meta.full_description {
        listing_body.insert("fullDescription".into(), json!(v));
    }
    if let Some(ref v) = meta.video {
        listing_body.insert("video".into(), json!(v));
    }
    let has_listing_fields = meta.title.is_some()
        || meta.short_description.is_some()
        || meta.full_description.is_some()
        || meta.video.is_some();

    let mut details_body = Map::new();
    if let Some(ref v) = meta.default_language {
        details_body.insert("defaultLanguage".into(), json!(v));
    }
    if let Some(ref v) = meta.contact_email {
        details_body.insert("contactEmail".into(), json!(v));
    }
    if let Some(ref v) = meta.contact_phone {
        details_body.insert("contactPhone".into(), json!(v));
    }
    if let Some(ref v) = meta.contact_website {
        details_body.insert("contactWebsite".into(), json!(v));
    }
    let has_details_fields = !details_body.is_empty();

    if !has_listing_fields && !has_details_fields {
        return Err(ReleaseError::InvalidArgs(
            "未提供任何可同步的文案或联系信息字段（请传 --manifest 或 --title/--short-description/--full-description/--contact-email 等）"
                .into(),
        ));
    }

    if dry_run {
        return Ok(json!({
            "dry_run": true,
            "package_name": package_name,
            "locale": locale,
            "changes_not_sent_for_review": changes_not_sent_for_review,
            "validation": validation,
            "planned_listing_payload": if has_listing_fields { Value::Object(listing_body) } else { Value::Null },
            "planned_details_payload": if has_details_fields { Value::Object(details_body) } else { Value::Null },
        }));
    }

    let auth = auth.ok_or_else(|| ReleaseError::Auth("执行写操作必须提供 Google Play API 凭据".into()))?;
    let client = GpClient::connect(&auth).await?;
    let edit_id = client.insert_edit(&package_name).await?;
    let base = client.edit_base(&package_name, &edit_id);

    let res: Result<Value> = async {
        let mut listing_resp = Value::Null;
        if has_listing_fields {
            let url = format!("{base}/listings/{}", url_encode_segment(&locale));
            // Merge over existing listing when partial fields are provided
            let mut merged = match client.get_url(&url).await {
                Ok(Value::Object(existing)) => existing,
                _ => Map::new(),
            };
            for (k, v) in listing_body {
                merged.insert(k, v);
            }
            listing_resp = client.put_json(&url, &Value::Object(merged)).await?;
        }
        let mut details_resp = Value::Null;
        if has_details_fields {
            let url = format!("{base}/details");
            let mut merged = match client.get_url(&url).await {
                Ok(Value::Object(existing)) => existing,
                _ => Map::new(),
            };
            for (k, v) in details_body {
                merged.insert(k, v);
            }
            details_resp = client.put_json(&url, &Value::Object(merged)).await?;
        }
        client.validate_edit(&package_name, &edit_id).await?;
        let commit_resp = client
            .commit_edit(&package_name, &edit_id, changes_not_sent_for_review)
            .await?;
        Ok(json!({
            "dry_run": false,
            "package_name": package_name,
            "locale": locale,
            "edit_id": edit_id,
            "changes_not_sent_for_review": changes_not_sent_for_review,
            "validation": validation,
            "listing_updated": listing_resp,
            "details_updated": details_resp,
            "commit": commit_resp,
        }))
    }
    .await;

    if res.is_err() {
        client.delete_edit_best_effort(&package_name, &edit_id).await;
    }
    res
}

pub async fn op_sync_graphics(
    auth: Option<GpAuth>,
    package_name: &str,
    locale: &str,
    assets_dir: &Path,
    replace: bool,
    dry_run: bool,
    changes_not_sent_for_review: bool,
) -> Result<Value> {
    validate_package_name(package_name)?;
    let graphics = discover_and_validate_graphics(assets_dir)?;

    if dry_run {
        return Ok(json!({
            "dry_run": true,
            "package_name": package_name,
            "locale": locale,
            "replace": replace,
            "changes_not_sent_for_review": changes_not_sent_for_review,
            "validated_count": graphics.len(),
            "graphics": graphics,
        }));
    }

    let auth = auth.ok_or_else(|| ReleaseError::Auth("上传素材必须提供 Google Play API 凭据".into()))?;
    let client = GpClient::connect(&auth).await?;
    let edit_id = client.insert_edit(package_name).await?;
    let base = client.edit_base(package_name, &edit_id);
    let upload_base = client.upload_edit_base(package_name, &edit_id);

    let res: Result<Value> = async {
        let mut deleted_types = Vec::new();
        if replace {
            let mut types: Vec<String> = graphics.iter().map(|g| g.image_type.clone()).collect();
            types.sort();
            types.dedup();
            for img_type in types {
                let del_url = format!(
                    "{base}/listings/{}/{}",
                    url_encode_segment(locale),
                    url_encode_segment(&img_type)
                );
                let _ = client.delete_url(&del_url).await?;
                deleted_types.push(img_type);
            }
        }

        let mut uploaded = Vec::new();
        for g in &graphics {
            let bytes = std::fs::read(&g.path)?;
            let up_url = format!(
                "{upload_base}/listings/{}/{}?uploadType=media",
                url_encode_segment(locale),
                url_encode_segment(&g.image_type)
            );
            let resp = client.upload_media(&up_url, &g.mime_type, bytes).await?;
            uploaded.push(json!({
                "file_name": g.file_name,
                "image_type": g.image_type,
                "width": g.width,
                "height": g.height,
                "sha256": g.sha256,
                "api_response": resp,
            }));
        }
        client.validate_edit(package_name, &edit_id).await?;
        let commit_resp = client
            .commit_edit(package_name, &edit_id, changes_not_sent_for_review)
            .await?;
        Ok(json!({
            "dry_run": false,
            "package_name": package_name,
            "locale": locale,
            "edit_id": edit_id,
            "replace": replace,
            "deleted_types": deleted_types,
            "uploaded_count": uploaded.len(),
            "uploaded": uploaded,
            "changes_not_sent_for_review": changes_not_sent_for_review,
            "commit": commit_resp,
        }))
    }
    .await;

    if res.is_err() {
        client.delete_edit_best_effort(package_name, &edit_id).await;
    }
    res
}

pub struct UploadAabParams {
    pub package_name: String,
    pub aab: PathBuf,
    pub symbols_zip: Option<PathBuf>,
    pub mapping_file: Option<PathBuf>,
    pub expected_version_code: Option<i64>,
    pub expect_cert_sha256: Option<String>,
    pub stage: String,
    pub require_firebase: bool,
    pub forbid_ad_id: bool,
    pub forbid_firebase_analytics: bool,
    pub skip_verify: bool,
    pub track: Option<String>,
    pub release_name: Option<String>,
    pub release_status: String,
    pub user_fraction: Option<f64>,
    pub release_notes_en: Option<String>,
    pub release_notes_zh: Option<String>,
    pub allow_production: bool,
    pub changes_not_sent_for_review: bool,
    pub dry_run: bool,
}

fn validate_track_and_status(
    track: &str,
    status: &str,
    user_fraction: Option<f64>,
    allow_production: bool,
) -> Result<()> {
    if !matches!(track, "internal" | "alpha" | "beta" | "production") {
        return Err(ReleaseError::InvalidArgs(format!(
            "不支持的轨道 {track:?}（允许: internal | alpha | beta | production）"
        )));
    }
    if track == "production" && !allow_production {
        return Err(ReleaseError::InvalidArgs(
            "向 production 正式轨道写入必须显式传 --allow-production".into(),
        ));
    }
    if !matches!(status, "draft" | "completed" | "inProgress" | "halted") {
        return Err(ReleaseError::InvalidArgs(format!(
            "不支持的发布状态 {status:?}（允许: draft | completed | inProgress | halted）"
        )));
    }
    if status == "inProgress" {
        match user_fraction {
            Some(f) if (0.0001..1.0).contains(&f) => {}
            _ => {
                return Err(ReleaseError::InvalidArgs(
                    "status=inProgress 时必须传合法 --user-fraction (0 < f < 1)".into(),
                ));
            }
        }
    }
    Ok(())
}

fn build_track_release_payload(
    track: &str,
    version_code: i64,
    release_name: Option<&str>,
    status: &str,
    user_fraction: Option<f64>,
    notes_en: Option<&str>,
    notes_zh: Option<&str>,
) -> Value {
    let mut rel = Map::new();
    if let Some(name) = release_name.map(str::trim).filter(|s| !s.is_empty()) {
        rel.insert("name".into(), json!(name));
    }
    rel.insert("versionCodes".into(), json!([version_code.to_string()]));
    rel.insert("status".into(), json!(status));
    if status == "inProgress"
        && let Some(frac) = user_fraction
    {
        rel.insert("userFraction".into(), json!(frac));
    }
    let mut notes = Vec::new();
    if let Some(en) = notes_en.map(str::trim).filter(|s| !s.is_empty()) {
        notes.push(json!({ "language": "en-US", "text": en }));
    }
    if let Some(zh) = notes_zh.map(str::trim).filter(|s| !s.is_empty()) {
        notes.push(json!({ "language": "zh-CN", "text": zh }));
    }
    if !notes.is_empty() {
        rel.insert("releaseNotes".into(), Value::Array(notes));
    }
    json!({
        "track": track,
        "releases": [Value::Object(rel)],
    })
}

pub async fn op_upload_aab(auth: Option<GpAuth>, params: UploadAabParams) -> Result<Value> {
    validate_package_name(&params.package_name)?;
    if let Some(ref trk) = params.track {
        validate_track_and_status(
            trk,
            &params.release_status,
            params.user_fraction,
            params.allow_production,
        )?;
    }

    let verify_report = if params.skip_verify {
        None
    } else {
        let rep = verify_aab_file(
            &params.aab,
            &VerifyAabOptions {
                expected_package_name: Some(params.package_name.clone()),
                expected_version_name: None,
                expected_version_code: params.expected_version_code,
                min_target_sdk: 36,
                stage: params.stage.clone(),
                expect_cert_sha256: params.expect_cert_sha256.clone(),
                require_plugin: false,
                require_zuma_i18n: false,
                require_firebase: params.require_firebase,
                forbid_ad_id: params.forbid_ad_id,
                forbid_firebase_analytics: params.forbid_firebase_analytics,
                expect_env: vec![],
            },
        )?;
        if !rep.ok {
            let val = serde_json::to_value(&rep)?;
            rlit_cli::set_data(&val);
            return Err(ReleaseError::Verify(format!(
                "上传前 AAB 守门校验未通过（可用 --skip-verify 跳过，不建议）: {}",
                rep.errors.join(" | ")
            )));
        }
        Some(rep)
    };

    if params.dry_run {
        return Ok(json!({
            "dry_run": true,
            "package_name": params.package_name,
            "aab": params.aab.display().to_string(),
            "symbols_zip": params.symbols_zip.as_ref().map(|p| p.display().to_string()),
            "mapping_file": params.mapping_file.as_ref().map(|p| p.display().to_string()),
            "track": params.track,
            "release_name": params.release_name,
            "release_status": params.release_status,
            "changes_not_sent_for_review": params.changes_not_sent_for_review,
            "verify_report": verify_report,
        }));
    }

    let auth = auth.ok_or_else(|| ReleaseError::Auth("上传 AAB 必须提供 Google Play API 凭据".into()))?;
    let aab_bytes = std::fs::read(&params.aab)?;
    let client = GpClient::connect(&auth).await?;
    let edit_id = client.insert_edit(&params.package_name).await?;
    let base = client.edit_base(&params.package_name, &edit_id);
    let upload_base = client.upload_edit_base(&params.package_name, &edit_id);

    let res: Result<Value> = async {
        let bundle_url =
            format!("{upload_base}/bundles?uploadType=media&ackBundleInstallationWarning=true");
        let bundle_resp = client
            .upload_media(&bundle_url, "application/octet-stream", aab_bytes)
            .await?;
        let uploaded_code = bundle_resp["versionCode"].as_i64().ok_or_else(|| {
            ReleaseError::Api {
                status: 500,
                message: format!("bundles.upload 未返回 versionCode: {bundle_resp}"),
            }
        })?;
        if let Some(exp) = params.expected_version_code
            && uploaded_code != exp
        {
            return Err(ReleaseError::Verify(format!(
                "上传后 API 返回 versionCode={uploaded_code} 与期望 {exp} 不一致"
            )));
        }

        let mut symbols_resp = Value::Null;
        if let Some(ref sym) = params.symbols_zip {
            let bytes = std::fs::read(sym)?;
            let url = format!(
                "{upload_base}/apks/{uploaded_code}/deobfuscationFiles/nativeCode?uploadType=media"
            );
            symbols_resp = client
                .upload_media(&url, "application/octet-stream", bytes)
                .await?;
        }
        let mut mapping_resp = Value::Null;
        if let Some(ref map) = params.mapping_file {
            let bytes = std::fs::read(map)?;
            let url = format!(
                "{upload_base}/apks/{uploaded_code}/deobfuscationFiles/proguard?uploadType=media"
            );
            mapping_resp = client
                .upload_media(&url, "application/octet-stream", bytes)
                .await?;
        }

        let mut track_resp = Value::Null;
        if let Some(ref trk) = params.track {
            let payload = build_track_release_payload(
                trk,
                uploaded_code,
                params.release_name.as_deref(),
                &params.release_status,
                params.user_fraction,
                params.release_notes_en.as_deref(),
                params.release_notes_zh.as_deref(),
            );
            let url = format!("{base}/tracks/{}", url_encode_segment(trk));
            track_resp = client.put_json(&url, &payload).await?;
        }

        client.validate_edit(&params.package_name, &edit_id).await?;
        let commit_resp = client
            .commit_edit(
                &params.package_name,
                &edit_id,
                params.changes_not_sent_for_review,
            )
            .await?;

        Ok(json!({
            "dry_run": false,
            "package_name": params.package_name,
            "edit_id": edit_id,
            "uploaded_version_code": uploaded_code,
            "bundle": bundle_resp,
            "symbols_upload": symbols_resp,
            "mapping_upload": mapping_resp,
            "track_update": track_resp,
            "changes_not_sent_for_review": params.changes_not_sent_for_review,
            "commit": commit_resp,
        }))
    }
    .await;

    if res.is_err() {
        client
            .delete_edit_best_effort(&params.package_name, &edit_id)
            .await;
    }
    res
}

pub struct UpdateTrackParams {
    pub package_name: String,
    pub track: String,
    pub version_code: i64,
    pub release_name: Option<String>,
    pub status: String,
    pub user_fraction: Option<f64>,
    pub release_notes_en: Option<String>,
    pub release_notes_zh: Option<String>,
    pub allow_production: bool,
    pub changes_not_sent_for_review: bool,
    pub dry_run: bool,
}

pub async fn op_update_track(auth: Option<GpAuth>, params: UpdateTrackParams) -> Result<Value> {
    validate_package_name(&params.package_name)?;
    validate_track_and_status(
        &params.track,
        &params.status,
        params.user_fraction,
        params.allow_production,
    )?;
    if !(1..=2_100_000_000).contains(&params.version_code) {
        return Err(ReleaseError::InvalidArgs(format!(
            "version_code 超出 Android 有效范围: {}",
            params.version_code
        )));
    }
    let payload = build_track_release_payload(
        &params.track,
        params.version_code,
        params.release_name.as_deref(),
        &params.status,
        params.user_fraction,
        params.release_notes_en.as_deref(),
        params.release_notes_zh.as_deref(),
    );

    if params.dry_run {
        return Ok(json!({
            "dry_run": true,
            "package_name": params.package_name,
            "track": params.track,
            "changes_not_sent_for_review": params.changes_not_sent_for_review,
            "planned_payload": payload,
        }));
    }

    let auth = auth.ok_or_else(|| ReleaseError::Auth("更新轨道必须提供 Google Play API 凭据".into()))?;
    let client = GpClient::connect(&auth).await?;
    let edit_id = client.insert_edit(&params.package_name).await?;
    let base = client.edit_base(&params.package_name, &edit_id);

    let res: Result<Value> = async {
        let url = format!("{base}/tracks/{}", url_encode_segment(&params.track));
        let track_resp = client.put_json(&url, &payload).await?;
        client.validate_edit(&params.package_name, &edit_id).await?;
        let commit_resp = client
            .commit_edit(
                &params.package_name,
                &edit_id,
                params.changes_not_sent_for_review,
            )
            .await?;
        Ok(json!({
            "dry_run": false,
            "package_name": params.package_name,
            "edit_id": edit_id,
            "track": params.track,
            "track_update": track_resp,
            "changes_not_sent_for_review": params.changes_not_sent_for_review,
            "commit": commit_resp,
        }))
    }
    .await;

    if res.is_err() {
        client
            .delete_edit_best_effort(&params.package_name, &edit_id)
            .await;
    }
    res
}

pub struct SubmitReviewParams {
    pub package_name: String,
    pub track: String,
    pub version_code: Option<i64>,
    pub release_name: Option<String>,
    pub status: String,
    pub user_fraction: Option<f64>,
    pub release_notes_en: Option<String>,
    pub release_notes_zh: Option<String>,
    pub allow_production: bool,
    pub changes_not_sent_for_review: bool,
    pub confirm: bool,
    pub developer_id: Option<String>,
    pub app_id: Option<String>,
}

pub async fn op_submit_review(auth: &GpAuth, params: SubmitReviewParams) -> Result<Value> {
    validate_package_name(&params.package_name)?;
    validate_track_and_status(
        &params.track,
        &params.status,
        params.user_fraction,
        params.allow_production,
    )?;

    let client = GpClient::connect(auth).await?;
    let edit_id = client.insert_edit(&params.package_name).await?;
    let base = client.edit_base(&params.package_name, &edit_id);

    let res: Result<Value> = async {
        let bundles = client.get_url(&format!("{base}/bundles")).await?;
        let listings = client.get_url(&format!("{base}/listings")).await?;
        let available_codes: Vec<i64> = bundles["bundles"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|b| b["versionCode"].as_i64())
                    .collect()
            })
            .unwrap_or_default();

        let target_code = match params.version_code {
            Some(c) => {
                if !available_codes.is_empty() && !available_codes.contains(&c) {
                    return Err(ReleaseError::Verify(format!(
                        "指定的 versionCode={c} 不在 Play Console 已上传 Bundle 列表中（现有: {available_codes:?}），请先执行 `gp-release upload-aab`"
                    )));
                }
                c
            }
            None => available_codes.iter().copied().max().ok_or_else(|| {
                ReleaseError::Verify(
                    "Play Console 上没有任何已上传 AAB，请先执行 `gp-release upload-aab`".into(),
                )
            })?,
        };

        let listing_count = listings["listings"]
            .as_array()
            .map(|a| a.len())
            .unwrap_or(0);
        if listing_count == 0 {
            return Err(ReleaseError::Verify(
                "未检测到任何语言商店商品详情，请先同步商店文案（sync-metadata）".into(),
            ));
        }

        let payload = build_track_release_payload(
            &params.track,
            target_code,
            params.release_name.as_deref(),
            &params.status,
            params.user_fraction,
            params.release_notes_en.as_deref(),
            params.release_notes_zh.as_deref(),
        );
        let track_url = format!("{base}/tracks/{}", url_encode_segment(&params.track));
        let track_resp = client.put_json(&track_url, &payload).await?;
        let validate_resp = client.validate_edit(&params.package_name, &edit_id).await?;

        if !params.confirm {
            client
                .delete_edit_best_effort(&params.package_name, &edit_id)
                .await;
            return Ok(json!({
                "confirmed": false,
                "preflight_passed": true,
                "package_name": params.package_name,
                "track": params.track,
                "version_code": target_code,
                "listing_locales_count": listing_count,
                "planned_track_payload": payload,
                "validate_response": validate_resp,
                "next_step": "预检全部通过！追加 --confirm 即可调用 edits.commit 正式送交 Google Play 审核。",
                "publishing_url": console_app_url(params.developer_id.as_deref(), params.app_id.as_deref(), "publishing"),
            }));
        }

        let commit_resp = client
            .commit_edit(
                &params.package_name,
                &edit_id,
                params.changes_not_sent_for_review,
            )
            .await?;

        Ok(json!({
            "confirmed": true,
            "submitted_for_review": !params.changes_not_sent_for_review,
            "package_name": params.package_name,
            "edit_id": edit_id,
            "track": params.track,
            "version_code": target_code,
            "track_update": track_resp,
            "commit": commit_resp,
            "publishing_url": console_app_url(params.developer_id.as_deref(), params.app_id.as_deref(), "publishing"),
        }))
    }
    .await;

    if res.is_err() {
        client
            .delete_edit_best_effort(&params.package_name, &edit_id)
            .await;
    }
    res
}
