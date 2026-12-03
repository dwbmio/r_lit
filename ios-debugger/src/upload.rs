//! App Store Connect / TestFlight delivery driver (`upload-appstore`) via Xcode's built-in
//! `xcrun altool` (replaces manual GUI Transporter.app).
//!
//! Enforces local `verify-export --ipa` prod gate before contacting Apple servers,
//! keeps credentials strictly out of process argv (`.p8` file path or `-p @env:<VAR>`),
//! and parses `altool --output-format json` into structured receipts & remediation hints.

use crate::devices::resolve_developer_dir;
use crate::error::{Error, Result};
use crate::export_check::{ExportVerifyReport, verify_ipa_archive};
use serde::Serialize;
use serde_json::Value;
use std::path::Path;
use tokio::process::Command;

#[derive(Debug, Clone, Serialize)]
pub struct UploadAppStoreReport {
    pub action: String,
    pub developer_dir: String,
    pub altool_version: String,
    pub auth_mode: String,
    pub ipa: Option<String>,
    pub delivery_id: Option<String>,
    pub local_gate: Option<ExportVerifyReport>,
    pub command_preview: Vec<String>,
    pub exit_code: Option<i32>,
    pub altool_json: Option<Value>,
    pub product_errors: Vec<String>,
    pub stdout_tail: String,
    pub stderr_tail: String,
    pub remediation: Vec<String>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl UploadAppStoreReport {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

fn tail_lines(text: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join("\n")
}

pub fn diagnose_altool_error(combined: &str) -> Vec<String> {
    let mut tips = Vec::new();
    if combined.contains("No suitable application records were found") {
        tips.push("App Store Connect 后台尚未创建对应 Bundle ID 的 App 记录：请先在 App Store Connect → Apps → + New App 建档后再上传".to_string());
    }
    if combined.contains("CFBundleVersion") && (combined.contains("higher") || combined.contains("already exists") || combined.contains("redundant")) {
        tips.push("该版本号（CFBundleVersion）已上传过：请递增版本号重新打包后再上传".to_string());
    }
    if combined.contains("app-specific password") || combined.contains("Invalid username and password") {
        tips.push("Apple ID 需使用应用专用密码（appleid.apple.com → 登录和安全 → App 专用密码），通过环境变量传入，勿使用账户主密码".to_string());
    }
    if combined.contains("Unable to authenticate") || combined.contains("JWT") || combined.contains("AuthKey") {
        tips.push("App Store Connect API Key 鉴权失败：请核对 --api-key、--api-issuer 与 --p8-file（AuthKey_<KEY_ID>.p8）是否同属当前 Team 且具备 App Manager/Admin 权限".to_string());
    }
    if combined.contains("ITMS-") {
        tips.push("Apple 返回 ITMS 合规错误：请查看 product_errors 明细，先修复 Info.plist / PrivacyInfo / 图标 / 签名后重打 .ipa".to_string());
    }
    tips
}

fn extract_altool_json(stdout: &str) -> Option<Value> {
    let trimmed = stdout.trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        return Some(v);
    }
    // altool occasionally prints a banner line before the JSON object
    if let Some(start) = trimmed.find('{')
        && let Ok(v) = serde_json::from_str::<Value>(&trimmed[start..])
    {
        return Some(v);
    }
    None
}

fn extract_delivery_id(doc: &Value) -> Option<String> {
    doc.get("delivery-uuid")
        .and_then(|v| v.as_str())
        .or_else(|| doc.pointer("/os-version/delivery-uuid").and_then(|v| v.as_str()))
        .or_else(|| doc.pointer("/result/delivery-uuid").and_then(|v| v.as_str()))
        .map(String::from)
}

fn extract_product_errors(doc: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(arr) = doc.get("product-errors").and_then(|v| v.as_array()) {
        for item in arr {
            let code = item.get("code").and_then(|v| v.as_i64()).unwrap_or(0);
            let msg = item
                .get("message")
                .and_then(|v| v.as_str())
                .or_else(|| item.pointer("/userInfo/NSLocalizedDescription").and_then(|v| v.as_str()))
                .unwrap_or("unknown altool error");
            out.push(format!("[{code}] {msg}"));
        }
    }
    out
}

pub fn build_auth_args(
    api_key: Option<&str>,
    api_issuer: Option<&str>,
    p8_file: Option<&Path>,
    apple_id: Option<&str>,
    password_env: &str,
) -> Result<(String, Vec<String>, Vec<String>)> {
    let env_key = std::env::var("ASC_API_KEY_ID").ok().filter(|s| !s.trim().is_empty());
    let env_issuer = std::env::var("ASC_API_ISSUER_ID").ok().filter(|s| !s.trim().is_empty());
    let env_p8 = std::env::var("ASC_API_KEY_PATH").ok().filter(|s| !s.trim().is_empty());
    let env_apple_id = std::env::var("APPLE_ID").ok().filter(|s| !s.trim().is_empty());

    let eff_key = api_key.map(String::from).or(env_key);
    let eff_issuer = api_issuer.map(String::from).or(env_issuer);
    let eff_p8 = p8_file
        .map(|p| p.display().to_string())
        .or(env_p8);
    let eff_apple_id = apple_id.map(String::from).or(env_apple_id);

    let mut warnings = Vec::new();
    if let (Some(k), Some(iss)) = (eff_key, eff_issuer) {
        let mut args = vec![
            "--api-key".to_string(),
            k,
            "--api-issuer".to_string(),
            iss,
        ];
        if let Some(p8) = eff_p8 {
            if !Path::new(&p8).is_file() {
                return Err(Error::Input(format!("ASC API Key .p8 文件不存在: {p8}")));
            }
            args.push("--p8-file-path".to_string());
            args.push(p8);
        } else {
            warnings.push("未指定 --p8-file / ASC_API_KEY_PATH，altool 将按默认路径查找 AuthKey_<KEY_ID>.p8（~/.appstoreconnect/private_keys/ 等）".to_string());
        }
        return Ok(("asc-api-key".to_string(), args, warnings));
    }

    if let Some(uid) = eff_apple_id {
        if std::env::var(password_env).unwrap_or_default().trim().is_empty() {
            return Err(Error::Usage(format!(
                "使用 --apple-id 时必须通过环境变量 `{password_env}` 传入 Apple App-Specific Password（勿放命令行参数）"
            )));
        }
        let args = vec![
            "-u".to_string(),
            uid,
            "-p".to_string(),
            format!("@env:{password_env}"),
        ];
        return Ok(("apple-id-env".to_string(), args, warnings));
    }

    Err(Error::Usage(
        "缺少 App Store Connect 鉴权信息：请提供 (--api-key + --api-issuer [+ --p8-file] 或 ASC_API_KEY_ID/ASC_API_ISSUER_ID/ASC_API_KEY_PATH)，或 (--apple-id + 环境变量 APPLE_APP_SPECIFIC_PASSWORD)".to_string(),
    ))
}

#[allow(clippy::too_many_arguments)]
pub async fn run_upload_appstore(
    action: &str,
    ipa: Option<&Path>,
    expected_bundle_id: Option<&str>,
    api_key: Option<&str>,
    api_issuer: Option<&str>,
    p8_file: Option<&Path>,
    apple_id: Option<&str>,
    password_env: &str,
    delivery_id: Option<&str>,
    wait: bool,
    skip_local_gate: bool,
    explicit_dev_dir: Option<&str>,
) -> Result<UploadAppStoreReport> {
    if !matches!(action, "validate" | "upload" | "status" | "list-apps" | "dry-run") {
        return Err(Error::Usage(format!(
            "不支持的 action `{action}`，可选: validate | upload | status | list-apps | dry-run"
        )));
    }

    let dev_dir = resolve_developer_dir(explicit_dev_dir);
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut remediation = Vec::new();

    // Check altool version
    let altool_version = Command::new("xcrun")
        .env("DEVELOPER_DIR", &dev_dir)
        .args(["altool", "--version"])
        .output()
        .await
        .ok()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty() && !l.starts_with("Running altool"))
                .unwrap_or_default()
                .to_string()
        })
        .unwrap_or_default();

    // Step 1: Local prod IPA static gate before contacting Apple
    let mut local_gate = None;
    if matches!(action, "validate" | "upload" | "dry-run") {
        let ipa_path = ipa.ok_or_else(|| {
            Error::Usage(format!("action `{action}` 必须提供 --ipa <path/to/app.ipa>"))
        })?;
        if !ipa_path.is_file() {
            return Err(Error::Input(format!("IPA 文件不存在: {}", ipa_path.display())));
        }
        if !skip_local_gate {
            let gate = verify_ipa_archive(ipa_path, "prod", expected_bundle_id, true)?;
            if !gate.ok() {
                errors.push(format!(
                    "本地 prod IPA 门禁未通过，已拦截上传: {}",
                    gate.errors.join("; ")
                ));
            }
            local_gate = Some(gate);
        } else {
            warnings.push("已通过 --skip-local-gate 跳过本地 prod IPA 门禁".to_string());
        }
    }

    // Step 2: Build altool invocation
    let (auth_mode, auth_args, auth_warns) = if action == "dry-run" {
        match build_auth_args(api_key, api_issuer, p8_file, apple_id, password_env) {
            Ok(v) => v,
            Err(e) => {
                warnings.push(format!("dry-run 鉴权未配置（实际上传前需补齐）: {e}"));
                ("unconfigured".to_string(), Vec::new(), Vec::new())
            }
        }
    } else {
        build_auth_args(api_key, api_issuer, p8_file, apple_id, password_env)?
    };
    warnings.extend(auth_warns);

    let mut args = vec!["altool".to_string()];
    match action {
        "validate" => {
            args.push("--validate-app".to_string());
            args.push(ipa.unwrap().display().to_string());
        }
        "upload" | "dry-run" => {
            args.push("--upload-package".to_string());
            args.push(ipa.unwrap().display().to_string());
            if wait {
                args.push("--wait".to_string());
            }
        }
        "status" => {
            let did = delivery_id.ok_or_else(|| {
                Error::Usage("action `status` 必须提供 --delivery-id <UUID>".to_string())
            })?;
            args.push("--build-status".to_string());
            args.push("--delivery-id".to_string());
            args.push(did.to_string());
            if wait {
                args.push("--wait".to_string());
            }
        }
        "list-apps" => {
            args.push("--list-apps".to_string());
            if let Some(bid) = expected_bundle_id {
                args.push("--filter-bundle-id".to_string());
                args.push(bid.to_string());
            }
        }
        _ => unreachable!(),
    }
    args.extend(auth_args);
    args.push("--output-format".to_string());
    args.push("json".to_string());

    let mut command_preview = vec!["xcrun".to_string()];
    command_preview.extend(args.clone());

    if action == "dry-run" || !errors.is_empty() {
        return Ok(UploadAppStoreReport {
            action: action.to_string(),
            developer_dir: dev_dir,
            altool_version,
            auth_mode,
            ipa: ipa.map(|p| p.display().to_string()),
            delivery_id: delivery_id.map(String::from),
            local_gate,
            command_preview,
            exit_code: Some(if errors.is_empty() { 0 } else { 2 }),
            altool_json: None,
            product_errors: Vec::new(),
            stdout_tail: String::new(),
            stderr_tail: String::new(),
            remediation,
            errors,
            warnings,
        });
    }

    // Step 3: Execute xcrun altool
    let out = Command::new("xcrun")
        .env("DEVELOPER_DIR", &dev_dir)
        .args(&args)
        .output()
        .await
        .map_err(|e| Error::External(format!("执行 xcrun altool 失败: {e}")))?;

    let code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let altool_json = extract_altool_json(&stdout);
    let resolved_delivery_id = altool_json
        .as_ref()
        .and_then(extract_delivery_id)
        .or_else(|| delivery_id.map(String::from));
    let product_errors = altool_json
        .as_ref()
        .map(extract_product_errors)
        .unwrap_or_default();

    if code != 0 || !product_errors.is_empty() {
        let combined = format!("{stdout}\n{stderr}\n{}", product_errors.join("\n"));
        remediation.extend(diagnose_altool_error(&combined));
        if !product_errors.is_empty() {
            errors.push(format!(
                "altool {action} 返回错误: {}",
                product_errors.join("; ")
            ));
        } else {
            errors.push(format!("xcrun altool {action} 失败 (exit={code})"));
        }
    }

    Ok(UploadAppStoreReport {
        action: action.to_string(),
        developer_dir: dev_dir,
        altool_version,
        auth_mode,
        ipa: ipa.map(|p| p.display().to_string()),
        delivery_id: resolved_delivery_id,
        local_gate,
        command_preview,
        exit_code: Some(code),
        altool_json,
        product_errors,
        stdout_tail: tail_lines(&stdout, 40),
        stderr_tail: tail_lines(&stderr, 40),
        remediation,
        errors,
        warnings,
    })
}
