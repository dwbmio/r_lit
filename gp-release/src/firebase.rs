//! Official Firebase Management REST API v1beta1 automation (`gp-release firebase-setup`).
//!
//! Covers:
//! - Offline validation of an existing `google-services.json` (`--verify-existing`)
//! - Listing or creating an Android app under a Firebase project (`projects/{id}/androidApps`)
//! - Idempotently registering Upload Key SHA-1 / SHA-256 fingerprints (`.../sha`)
//! - Downloading, validating, and writing `google-services.json` with `0600` permissions (never printing API keys)

use crate::error::{ReleaseError, Result};
use crate::gp::{CLOUD_PLATFORM_SCOPE, GpAuth, GpClient, url_encode_segment};
use crate::ops::validate_package_name;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const FIREBASE_API_BASE: &str = "https://firebase.googleapis.com/v1beta1";

pub struct FirebaseSetupParams {
    pub project_id: String,
    pub package_name: String,
    pub display_name: Option<String>,
    pub sha1: Option<String>,
    pub sha256: Option<String>,
    pub out: Option<PathBuf>,
    pub verify_existing: Option<PathBuf>,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct GoogleServicesSummary {
    pub project_id: String,
    pub project_number: Option<String>,
    pub package_name: String,
    pub mobilesdk_app_id: String,
    pub client_count: usize,
    pub sha256: String,
    pub size_bytes: usize,
}

pub fn validate_project_id(project_id: &str) -> Result<()> {
    let ok = !project_id.is_empty()
        && project_id.len() <= 64
        && project_id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && project_id
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_lowercase);
    if !ok {
        return Err(ReleaseError::InvalidArgs(format!(
            "非法 Firebase project_id: {project_id:?}（仅允许小写字母、数字和连字符，且以字母开头）"
        )));
    }
    Ok(())
}

pub fn normalize_sha_fingerprint(raw: &str, expected_hex_len: usize, label: &str) -> Result<String> {
    let hex_only: String = raw
        .chars()
        .filter(|c| !matches!(c, ':' | ' ' | '-' | '\t' | '\r' | '\n'))
        .collect();
    if hex_only.len() != expected_hex_len || !hex_only.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(ReleaseError::InvalidArgs(format!(
            "非法 {label} 指纹（期望 {expected_hex_len} 位十六进制，实际 {} 位）",
            hex_only.len()
        )));
    }
    Ok(hex_only.to_ascii_lowercase())
}

pub fn validate_google_services_json_bytes(
    bytes: &[u8],
    expected_project_id: Option<&str>,
    expected_package: Option<&str>,
) -> Result<GoogleServicesSummary> {
    let doc: Value = serde_json::from_slice(bytes).map_err(|e| {
        ReleaseError::Verify(format!("google-services.json 不是合法 JSON: {e}"))
    })?;
    let project_id = doc["project_info"]["project_id"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            ReleaseError::Verify("google-services.json 缺少 project_info.project_id".into())
        })?
        .to_string();
    let project_number = doc["project_info"]["project_number"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    if let Some(exp_proj) = expected_project_id.map(str::trim).filter(|s| !s.is_empty())
        && project_id != exp_proj
    {
        return Err(ReleaseError::Verify(format!(
            "google-services.json project_id 不匹配: got={project_id:?} want={exp_proj:?}"
        )));
    }

    let clients = doc["client"].as_array().ok_or_else(|| {
        ReleaseError::Verify("google-services.json 缺少 client 数组".into())
    })?;
    if clients.is_empty() {
        return Err(ReleaseError::Verify(
            "google-services.json client 数组为空".into(),
        ));
    }

    let mut matched_client: Option<(String, String)> = None;
    let mut all_pkgs: Vec<String> = Vec::new();
    for c in clients {
        let info = &c["client_info"];
        let pkg = info["android_client_info"]["package_name"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let app_id = info["mobilesdk_app_id"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(p) = pkg {
            all_pkgs.push(p.to_string());
            if expected_package.is_none() || expected_package == Some(p) {
                matched_client = Some((p.to_string(), app_id.unwrap_or("").to_string()));
                if expected_package == Some(p) {
                    break;
                }
            }
        }
    }

    let (package_name, mobilesdk_app_id) = matched_client.ok_or_else(|| {
        ReleaseError::Verify(format!(
            "google-services.json 未包含目标包名 {:?}（文件内包名: {:?}）",
            expected_package, all_pkgs
        ))
    })?;
    if mobilesdk_app_id.is_empty() {
        return Err(ReleaseError::Verify(format!(
            "google-services.json 中包名 {package_name} 缺少 mobilesdk_app_id"
        )));
    }

    let sha256 = hex::encode(Sha256::digest(bytes));
    Ok(GoogleServicesSummary {
        project_id,
        project_number,
        package_name,
        mobilesdk_app_id,
        client_count: clients.len(),
        sha256,
        size_bytes: bytes.len(),
    })
}

fn console_urls(project_id: &str) -> Value {
    json!({
        "settings": format!("https://console.firebase.google.com/project/{project_id}/settings/general"),
        "crashlytics": format!("https://console.firebase.google.com/project/{project_id}/crashlytics"),
        "messaging": format!("https://console.firebase.google.com/project/{project_id}/messaging"),
    })
}

fn write_secret_file_0600(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    std::fs::write(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

pub async fn op_firebase_setup(
    auth: Option<GpAuth>,
    params: FirebaseSetupParams,
) -> Result<Value> {
    validate_project_id(&params.project_id)?;
    validate_package_name(&params.package_name)?;
    let sha1 = params
        .sha1
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| normalize_sha_fingerprint(s, 40, "SHA-1"))
        .transpose()?;
    let sha256 = params
        .sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| normalize_sha_fingerprint(s, 64, "SHA-256"))
        .transpose()?;

    if let Some(ref existing) = params.verify_existing {
        let bytes = std::fs::read(existing).map_err(|e| {
            ReleaseError::Verify(format!("无法读取 {}: {e}", existing.display()))
        })?;
        let summary = validate_google_services_json_bytes(
            &bytes,
            Some(&params.project_id),
            Some(&params.package_name),
        )?;
        return Ok(json!({
            "mode": "verify_existing",
            "ok": true,
            "path": existing.display().to_string(),
            "google_services": summary,
            "console_urls": console_urls(&params.project_id),
        }));
    }

    let proj_enc = url_encode_segment(&params.project_id);
    let apps_url = format!("{FIREBASE_API_BASE}/projects/{proj_enc}/androidApps?pageSize=100");
    if params.dry_run {
        let auth_check = match auth {
            Some(ref a) => json!({ "configured": true, "summary": a.summary_json() }),
            None => json!({ "configured": false }),
        };
        return Ok(json!({
            "dry_run": true,
            "project_id": params.project_id,
            "package_name": params.package_name,
            "display_name": params.display_name,
            "sha1": sha1,
            "sha256": sha256,
            "out": params.out.as_ref().map(|p| p.display().to_string()),
            "auth": auth_check,
            "planned_calls": [
                format!("GET {apps_url}"),
                format!("POST {FIREBASE_API_BASE}/projects/{proj_enc}/androidApps (if package missing)"),
                format!("GET/POST {FIREBASE_API_BASE}/projects/{proj_enc}/androidApps/<app_id>/sha (for provided fingerprints)"),
                format!("GET {FIREBASE_API_BASE}/projects/{proj_enc}/androidApps/<app_id>/config (when --out is set)"),
            ],
            "console_urls": console_urls(&params.project_id),
        }));
    }

    let auth = auth.ok_or_else(|| {
        ReleaseError::Auth(
            "firebase-setup 需要凭据：请提供 --service-account / --impersonate-sa / --access-token，或先在本机运行 `gcloud auth login`".into(),
        )
    })?;
    let client = GpClient::connect_with_scope(&auth, CLOUD_PLATFORM_SCOPE).await?;

    // 1. Find or create Android app in Firebase project.
    let list_resp = client.get_url(&apps_url).await?;
    let existing_app = list_resp["apps"].as_array().and_then(|arr| {
        arr.iter()
            .find(|a| a["packageName"].as_str() == Some(params.package_name.as_str()))
            .cloned()
    });

    let (app_id, created) = if let Some(app) = existing_app {
        let id = app["appId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ReleaseError::Api {
                status: 500,
                message: format!("Firebase androidApps.list 返回对象缺少 appId: {app}"),
            })?
            .to_string();
        (id, false)
    } else {
        let create_url = format!("{FIREBASE_API_BASE}/projects/{proj_enc}/androidApps");
        let mut body = json!({ "packageName": params.package_name });
        if let Some(ref dn) = params.display_name
            && !dn.trim().is_empty()
        {
            body["displayName"] = json!(dn.trim());
        }
        let op = client.post_json(&create_url, &body).await?;
        let app_obj = poll_firebase_lro(&client, op).await?;
        let id = app_obj["appId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ReleaseError::Api {
                status: 500,
                message: format!("Firebase androidApps.create 完成响应缺少 appId: {app_obj}"),
            })?
            .to_string();
        (id, true)
    };

    // 2. Register SHA-1 / SHA-256 fingerprints idempotently.
    let mut sha_results = Vec::new();
    let wanted_shas: Vec<(&str, String)> = [
        sha1.map(|h| ("SHA_1", h)),
        sha256.map(|h| ("SHA_256", h)),
    ]
    .into_iter()
    .flatten()
    .collect();

    if !wanted_shas.is_empty() {
        let sha_url = format!(
            "{FIREBASE_API_BASE}/projects/{proj_enc}/androidApps/{}/sha",
            url_encode_segment(&app_id)
        );
        let existing_shas = client.get_url(&sha_url).await?;
        let existing_set: Vec<String> = existing_shas["certificates"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|c| c["shaHash"].as_str())
                    .map(|s| s.to_ascii_lowercase())
                    .collect()
            })
            .unwrap_or_default();

        for (cert_type, hash) in wanted_shas {
            if existing_set.iter().any(|e| e == &hash) {
                sha_results.push(json!({
                    "cert_type": cert_type,
                    "sha_hash": hash,
                    "action": "already_registered",
                }));
            } else {
                let resp = client
                    .post_json(
                        &sha_url,
                        &json!({
                            "shaHash": hash,
                            "certType": cert_type,
                        }),
                    )
                    .await?;
                sha_results.push(json!({
                    "cert_type": cert_type,
                    "sha_hash": hash,
                    "action": "registered",
                    "name": resp["name"],
                }));
            }
        }
    }

    // 3. Download, validate & write google-services.json when --out is given.
    let mut written_config = Value::Null;
    if let Some(ref out_path) = params.out {
        let cfg_url = format!(
            "{FIREBASE_API_BASE}/projects/{proj_enc}/androidApps/{}/config",
            url_encode_segment(&app_id)
        );
        let cfg_resp = client.get_url(&cfg_url).await?;
        let b64 = cfg_resp["configFileContents"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ReleaseError::Api {
                status: 500,
                message: "Firebase androidApps.getConfig 未返回 configFileContents".into(),
            })?;
        let decoded = STANDARD.decode(b64).map_err(|e| {
            ReleaseError::Api {
                status: 500,
                message: format!("解码 google-services.json base64 失败: {e}"),
            }
        })?;
        let summary = validate_google_services_json_bytes(
            &decoded,
            Some(&params.project_id),
            Some(&params.package_name),
        )?;
        write_secret_file_0600(out_path, &decoded)?;
        written_config = json!({
            "path": out_path.display().to_string(),
            "mode_octal": "0600",
            "summary": summary,
        });
    }

    Ok(json!({
        "dry_run": false,
        "project_id": params.project_id,
        "package_name": params.package_name,
        "app_id": app_id,
        "created": created,
        "sha_certificates": sha_results,
        "google_services_file": written_config,
        "console_urls": console_urls(&params.project_id),
    }))
}

async fn poll_firebase_lro(client: &GpClient, mut op: Value) -> Result<Value> {
    if op["done"].as_bool() == Some(true) {
        return extract_lro_response(&op);
    }
    let name = op["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ReleaseError::Api {
            status: 500,
            message: format!("Firebase LRO 缺少 name 字段: {op}"),
        })?
        .to_string();
    let poll_url = format!("{FIREBASE_API_BASE}/{}", name.trim_start_matches('/'));
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        op = client.get_url(&poll_url).await?;
        if op["done"].as_bool() == Some(true) {
            return extract_lro_response(&op);
        }
    }
    Err(ReleaseError::Api {
        status: 504,
        message: format!("等待 Firebase 创建 Android 应用超时 (20s): {name}"),
    })
}

fn extract_lro_response(op: &Value) -> Result<Value> {
    if let Some(err) = op.get("error") {
        let code = err["code"].as_u64().unwrap_or(500) as u16;
        let msg = err["message"]
            .as_str()
            .unwrap_or("Firebase LRO failed")
            .to_string();
        return Err(ReleaseError::Api { status: code, message: msg });
    }
    Ok(op.get("response").cloned().unwrap_or_else(|| op.clone()))
}
