//! Official WeChat Mini-Game release operations:
//! - Hard local release gate (4MB main package / 30MB total / game.json / filing screenshots audit)
//! - Official `miniprogram-ci` & WeChat DevTools CLI drivers (`preview`, `upload`)
//! - Official WeChat Server OpenAPI (`stable_token`, `modify_domain`, `submit_audit`, `get_latest_auditstatus`, `release`)

use crate::error::{ReleaseErrorAlias, Result};
use crate::manual::build_wx_manual_checklist;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use tokio::process::Command;

pub const DEFAULT_DEVTOOLS_CLI: &str =
    "/Applications/wechatwebdevtools.app/Contents/MacOS/cli";
pub const WX_MAIN_PKG_LIMIT_BYTES: u64 = 4 * 1024 * 1024; // 4 MB
pub const WX_TOTAL_PKG_LIMIT_BYTES: u64 = 30 * 1024 * 1024; // 30 MB
pub const WX_SHOT_MIN_BYTES: u64 = 60 * 1024; // 60 KB
pub const WX_SHOT_MAX_BYTES: u64 = 5 * 1024 * 1024; // 5 MB

// ---------------------------------------------------------------------------
// 1. Environment Check
// ---------------------------------------------------------------------------

pub async fn op_env_check(
    devtools_cli: Option<&Path>,
    private_key: Option<&Path>,
) -> Result<Value> {
    let cli_path = devtools_cli
        .map(PathBuf::from)
        .or_else(|| std::env::var("WX_DEVTOOLS_CLI").ok().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(DEFAULT_DEVTOOLS_CLI));
    let devtools_ok = cli_path.is_file();

    let miniprogram_ci_in_path = Command::new("which")
        .arg("miniprogram-ci")
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);
    let npx_in_path = Command::new("which")
        .arg("npx")
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);

    let key_path = private_key
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("WX_UPLOAD_KEY_PATH")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
        });
    let key_exists = key_path.as_ref().map(|p| p.is_file()).unwrap_or(false);
    let has_appid = std::env::var("WX_APPID")
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let has_appsecret = std::env::var("WX_APPSECRET")
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let has_authorizer_token = std::env::var("WX_AUTHORIZER_TOKEN")
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);

    let preferred_uploader = if key_exists && (miniprogram_ci_in_path || npx_in_path) {
        "miniprogram-ci (headless CI key)"
    } else if devtools_ok {
        "wechatwebdevtools CLI (local logged-in session)"
    } else {
        "none_available"
    };

    Ok(json!({
        "ok": devtools_ok || (key_exists && (miniprogram_ci_in_path || npx_in_path)),
        "preferred_uploader": preferred_uploader,
        "devtools_cli": {
            "path": cli_path.display().to_string(),
            "installed": devtools_ok,
        },
        "miniprogram_ci": {
            "in_path": miniprogram_ci_in_path,
            "npx_available": npx_in_path,
            "private_key_path": key_path.map(|p| p.display().to_string()),
            "private_key_exists": key_exists,
        },
        "openapi_env": {
            "WX_APPID_set": has_appid,
            "WX_APPSECRET_set": has_appsecret,
            "WX_AUTHORIZER_TOKEN_set": has_authorizer_token,
            "audit_submit_mode": if has_authorizer_token {
                "third_party_api_auto"
            } else {
                "self_owned_manual_mp_after_upload"
            },
        },
    }))
}

// ---------------------------------------------------------------------------
// 2. Hard Pre-Upload Package & Filing Screenshots Gate (`verify-release`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct PackageAudit {
    pub ok: bool,
    pub project_dir: String,
    pub detected_appid: Option<String>,
    pub compile_type: Option<String>,
    pub subpackage_roots: Vec<String>,
    pub main_pkg_bytes: u64,
    pub main_pkg_mb: f64,
    pub main_pkg_limit_mb: f64,
    pub total_pkg_bytes: u64,
    pub total_pkg_mb: f64,
    pub total_pkg_limit_mb: f64,
    pub file_count: usize,
    pub screenshots_audit: Option<Value>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

fn walk_dir_sizes(
    root: &Path,
    cur: &Path,
    sub_roots: &[String],
    main_bytes: &mut u64,
    total_bytes: &mut u64,
    file_count: &mut usize,
) -> Result<()> {
    for entry in std::fs::read_dir(cur)? {
        let entry = entry?;
        let path = entry.path();
        let fname = entry.file_name().to_string_lossy().to_string();
        if matches!(fname.as_str(), ".git" | "node_modules" | ".DS_Store") {
            continue;
        }
        let meta = entry.metadata()?;
        if meta.is_dir() {
            walk_dir_sizes(root, &path, sub_roots, main_bytes, total_bytes, file_count)?;
        } else if meta.is_file() {
            let sz = meta.len();
            *total_bytes += sz;
            *file_count += 1;
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let in_subpkg = sub_roots
                .iter()
                .any(|sr| rel == *sr || rel.starts_with(&format!("{sr}/")));
            if !in_subpkg {
                *main_bytes += sz;
            }
        }
    }
    Ok(())
}

fn audit_filing_screenshots(dir: &Path) -> Result<Value> {
    if !dir.is_dir() {
        return Err(ReleaseErrorAlias::InvalidArgs(format!(
            "备案截图目录不存在: {}",
            dir.display()
        )));
    }
    let mut files = Vec::new();
    fn collect_imgs(cur: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
        for e in std::fs::read_dir(cur)? {
            let e = e?;
            let p = e.path();
            if p.is_dir() {
                collect_imgs(&p, out)?;
            } else if p.is_file() {
                let low = p
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(low.as_str(), "jpg" | "jpeg" | "png") {
                    out.push(p);
                }
            }
        }
        Ok(())
    }
    collect_imgs(dir, &mut files)?;
    files.sort();

    let mut seen_hashes: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut size_violations = Vec::new();
    for fp in &files {
        let bytes = std::fs::read(fp)?;
        let sz = bytes.len() as u64;
        let rel = fp
            .strip_prefix(dir)
            .unwrap_or(fp)
            .to_string_lossy()
            .to_string();
        if !(WX_SHOT_MIN_BYTES..=WX_SHOT_MAX_BYTES).contains(&sz) {
            size_violations.push(format!(
                "{rel}: {} KB（微信备案要求 60KB–5MB）",
                sz / 1024
            ));
        }
        let sha = hex::encode(Sha256::digest(&bytes));
        seen_hashes.entry(sha).or_default().push(rel);
    }

    let duplicates: Vec<Vec<String>> = seen_hashes
        .values()
        .filter(|v| v.len() > 1)
        .cloned()
        .collect();
    let unique_count = seen_hashes.len();
    let ok = files.len() >= 9 && duplicates.is_empty() && size_violations.is_empty();

    Ok(json!({
        "ok": ok,
        "total_images": files.len(),
        "unique_images": unique_count,
        "duplicate_groups": duplicates,
        "size_violations": size_violations,
    }))
}

pub fn op_verify_release(
    project_dir: &Path,
    expected_appid: Option<&str>,
    screenshots_dir: Option<&Path>,
) -> Result<PackageAudit> {
    if !project_dir.is_dir() {
        return Err(ReleaseErrorAlias::InvalidArgs(format!(
            "小游戏目录不存在: {}",
            project_dir.display()
        )));
    }
    let mut errors = Vec::new();
    let mut warnings = Vec::new();

    // 1. Check game.js & game.json
    if !project_dir.join("game.js").is_file() {
        errors.push("缺少入口文件 game.js".into());
    }
    let mut subpackage_roots = Vec::new();
    let game_json_path = project_dir.join("game.json");
    if !game_json_path.is_file() {
        errors.push("缺少配置文件 game.json".into());
    } else {
        match std::fs::read_to_string(&game_json_path)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        {
            Some(gj) => {
                if let Some(subs) = gj["subpackages"]
                    .as_array()
                    .or_else(|| gj["subPackages"].as_array())
                {
                    for s in subs {
                        if let Some(r) = s["root"].as_str() {
                            let clean = r.trim().trim_matches('/').to_string();
                            if !clean.is_empty() {
                                subpackage_roots.push(clean);
                            }
                        }
                    }
                }
            }
            None => errors.push("game.json 不是合法 JSON".into()),
        }
    }

    // 2. Check project.config.json (appid & compileType)
    let mut detected_appid = None;
    let mut compile_type = None;
    let proj_cfg_path = project_dir.join("project.config.json");
    if proj_cfg_path.is_file() {
        if let Ok(raw) = std::fs::read_to_string(&proj_cfg_path)
            && let Ok(pc) = serde_json::from_str::<Value>(&raw)
        {
            detected_appid = pc["appid"].as_str().map(ToString::to_string);
            compile_type = pc["compileType"].as_str().map(ToString::to_string);
            if compile_type.as_deref() != Some("game") {
                warnings.push(format!(
                    "project.config.json 的 compileType={:?}，小游戏应为 \"game\"",
                    compile_type
                ));
            }
        }
    } else {
        warnings.push("未发现 project.config.json（miniprogram-ci 可通过 --appid 显式传入）".into());
    }

    if let Some(exp) = expected_appid.map(str::trim).filter(|s| !s.is_empty())
        && let Some(det) = detected_appid.as_deref()
        && det != exp
    {
        errors.push(format!(
            "project.config.json 中 appid={det} 与预期 {exp} 不一致"
        ));
    }

    // 3. Size budgets (4MB main package / 30MB total package)
    let mut main_bytes = 0u64;
    let mut total_bytes = 0u64;
    let mut file_count = 0usize;
    walk_dir_sizes(
        project_dir,
        project_dir,
        &subpackage_roots,
        &mut main_bytes,
        &mut total_bytes,
        &mut file_count,
    )?;

    if main_bytes > WX_MAIN_PKG_LIMIT_BYTES {
        errors.push(format!(
            "主包体积 {:.2} MB 超出微信小游戏 4.00 MB 硬上限（请将重资源/WASM/PCK 移入 subpackages 或远端 CDN）",
            main_bytes as f64 / (1024.0 * 1024.0)
        ));
    }
    if total_bytes > WX_TOTAL_PKG_LIMIT_BYTES {
        errors.push(format!(
            "总包体积 {:.2} MB 超出微信小游戏 30.00 MB 硬上限",
            total_bytes as f64 / (1024.0 * 1024.0)
        ));
    }

    // 4. Optional filing screenshots audit
    let screenshots_audit = if let Some(sdir) = screenshots_dir {
        let sa = audit_filing_screenshots(sdir)?;
        if sa["ok"].as_bool() != Some(true) {
            errors.push("备案实机截图校验未通过（存在重复图、数量不足或体积不在 60KB–5MB）".into());
        }
        Some(sa)
    } else {
        None
    };

    Ok(PackageAudit {
        ok: errors.is_empty(),
        project_dir: project_dir.display().to_string(),
        detected_appid,
        compile_type,
        subpackage_roots,
        main_pkg_bytes: main_bytes,
        main_pkg_mb: (main_bytes as f64 / (1024.0 * 1024.0) * 100.0).round() / 100.0,
        main_pkg_limit_mb: 4.0,
        total_pkg_bytes: total_bytes,
        total_pkg_mb: (total_bytes as f64 / (1024.0 * 1024.0) * 100.0).round() / 100.0,
        total_pkg_limit_mb: 30.0,
        file_count,
        screenshots_audit,
        errors,
        warnings,
    })
}

// ---------------------------------------------------------------------------
// 3. Official WeChat Upload / Preview Drivers (`miniprogram-ci` & DevTools CLI)
// ---------------------------------------------------------------------------

fn resolve_appid(explicit: Option<&str>, project_dir: &Path) -> Result<String> {
    if let Some(a) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(a.to_string());
    }
    if let Ok(env_a) = std::env::var("WX_APPID")
        && !env_a.trim().is_empty()
    {
        return Ok(env_a.trim().to_string());
    }
    let pc = project_dir.join("project.config.json");
    if let Ok(raw) = std::fs::read_to_string(pc)
        && let Ok(v) = serde_json::from_str::<Value>(&raw)
        && let Some(a) = v["appid"].as_str().map(str::trim).filter(|s| !s.is_empty())
    {
        return Ok(a.to_string());
    }
    Err(ReleaseErrorAlias::Auth(
        "缺少微信小游戏 AppID（请传 --appid、设置 WX_APPID 或确保 project.config.json 含 appid）"
            .into(),
    ))
}

#[allow(clippy::too_many_arguments)]
pub async fn op_preview(
    project_dir: &Path,
    appid: Option<&str>,
    private_key: Option<&Path>,
    qr_output: &Path,
    desc: &str,
    robot: u8,
    devtools_cli: Option<&Path>,
    dry_run: bool,
) -> Result<Value> {
    let resolved_appid = resolve_appid(appid, project_dir)?;
    let key_path = private_key
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("WX_UPLOAD_KEY_PATH")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
        });
    let cli_path = devtools_cli
        .map(PathBuf::from)
        .or_else(|| std::env::var("WX_DEVTOOLS_CLI").ok().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(DEFAULT_DEVTOOLS_CLI));

    let (program, args, driver) = if let Some(kp) = key_path.filter(|p| p.is_file()) {
        let a = vec![
            "--yes".into(),
            "miniprogram-ci".into(),
            "preview".into(),
            "--pp".into(),
            project_dir.display().to_string(),
            "--pkp".into(),
            kp.display().to_string(),
            "--appid".into(),
            resolved_appid.clone(),
            "--type".into(),
            "miniGame".into(),
            "--qrcode-format".into(),
            "image".into(),
            "--qrcode-output-dest".into(),
            qr_output.display().to_string(),
            "--desc".into(),
            desc.to_string(),
            "-r".into(),
            robot.clamp(1, 30).to_string(),
        ];
        ("npx".to_string(), a, "miniprogram-ci preview")
    } else if cli_path.is_file() {
        let a = vec![
            "preview".into(),
            "--project".into(),
            project_dir.display().to_string(),
            "--qr-format".into(),
            "image".into(),
            "--qr-output".into(),
            qr_output.display().to_string(),
        ];
        (
            cli_path.display().to_string(),
            a,
            "wechatwebdevtools CLI preview",
        )
    } else {
        return Err(ReleaseErrorAlias::Auth(
            "未检测到可用的微信上传驱动：请配置 --private-key / WX_UPLOAD_KEY_PATH（供 miniprogram-ci 使用）或安装微信开发者工具".into(),
        ));
    };

    if dry_run {
        return Ok(json!({
            "ok": true,
            "dry_run": true,
            "appid": resolved_appid,
            "driver": driver,
            "qr_output": qr_output.display().to_string(),
            "command": format!("{program} {}", args.join(" ")),
        }));
    }

    let out = Command::new(&program).args(&args).output().await?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    if !out.status.success() {
        return Err(ReleaseErrorAlias::External(format!(
            "{driver} 失败 (exit={:?}): {} {}",
            out.status.code(),
            stderr.trim(),
            stdout.trim()
        )));
    }
    Ok(json!({
        "ok": true,
        "appid": resolved_appid,
        "driver": driver,
        "qr_output": qr_output.display().to_string(),
        "stdout_tail": stdout.chars().take(1200).collect::<String>(),
    }))
}

#[allow(clippy::too_many_arguments)]
pub async fn op_upload(
    project_dir: &Path,
    appid: Option<&str>,
    app_version: &str,
    desc: &str,
    private_key: Option<&Path>,
    robot: u8,
    devtools_cli: Option<&Path>,
    skip_gate: bool,
    dry_run: bool,
) -> Result<Value> {
    let resolved_appid = resolve_appid(appid, project_dir)?;
    let gate = if skip_gate {
        None
    } else {
        let g = op_verify_release(project_dir, Some(&resolved_appid), None)?;
        if !g.ok {
            return Err(ReleaseErrorAlias::InvalidArgs(format!(
                "上传前守门校验未通过: {}",
                g.errors.join("; ")
            )));
        }
        Some(g)
    };

    let key_path = private_key
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("WX_UPLOAD_KEY_PATH")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
        });
    let cli_path = devtools_cli
        .map(PathBuf::from)
        .or_else(|| std::env::var("WX_DEVTOOLS_CLI").ok().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(DEFAULT_DEVTOOLS_CLI));

    let (program, args, driver) = if let Some(kp) = key_path.filter(|p| p.is_file()) {
        let a = vec![
            "--yes".into(),
            "miniprogram-ci".into(),
            "upload".into(),
            "--pp".into(),
            project_dir.display().to_string(),
            "--pkp".into(),
            kp.display().to_string(),
            "--appid".into(),
            resolved_appid.clone(),
            "--type".into(),
            "miniGame".into(),
            "--uv".into(),
            app_version.to_string(),
            "--ud".into(),
            desc.to_string(),
            "-r".into(),
            robot.clamp(1, 30).to_string(),
        ];
        ("npx".to_string(), a, "miniprogram-ci upload")
    } else if cli_path.is_file() {
        let a = vec![
            "upload".into(),
            "--project".into(),
            project_dir.display().to_string(),
            "-v".into(),
            app_version.to_string(),
            "-d".into(),
            desc.to_string(),
        ];
        (
            cli_path.display().to_string(),
            a,
            "wechatwebdevtools CLI upload",
        )
    } else {
        return Err(ReleaseErrorAlias::Auth(
            "未检测到可用的微信上传驱动：请配置 --private-key / WX_UPLOAD_KEY_PATH 或安装微信开发者工具".into(),
        ));
    };

    if dry_run {
        return Ok(json!({
            "ok": true,
            "dry_run": true,
            "appid": resolved_appid,
            "app_version": app_version,
            "desc": desc,
            "driver": driver,
            "command": format!("{program} {}", args.join(" ")),
            "gate": gate,
            "next_manual_step": {
                "title": "上传成功后，前往微信公众平台版本管理选为体验版 / 提交审核",
                "url": "https://mp.weixin.qq.com/",
                "mp_path": "管理 -> 版本管理",
            },
        }));
    }

    let out = Command::new(&program).args(&args).output().await?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    if !out.status.success() {
        return Err(ReleaseErrorAlias::External(format!(
            "{driver} 失败 (exit={:?}): {} {}",
            out.status.code(),
            stderr.trim(),
            stdout.trim()
        )));
    }
    Ok(json!({
        "ok": true,
        "uploaded": true,
        "appid": resolved_appid,
        "app_version": app_version,
        "driver": driver,
        "gate": gate,
        "stdout_tail": stdout.chars().take(1200).collect::<String>(),
        "next_manual_step": {
            "title": "开发版本已上传！请前往微信公众平台「管理 -> 版本管理」设为体验版并提交审核",
            "url": "https://mp.weixin.qq.com/",
        },
    }))
}

// ---------------------------------------------------------------------------
// 4. Official WeChat Server OpenAPI (`modify_domain`, `audit`, `release`)
// ---------------------------------------------------------------------------

async fn fetch_wx_stable_token(
    http: &reqwest::Client,
    appid: &str,
    secret: &str,
) -> Result<String> {
    let resp = http
        .post("https://api.weixin.qq.com/cgi-bin/stable_token")
        .json(&json!({
            "grant_type": "client_credential",
            "appid": appid,
            "secret": secret,
            "force_refresh": false,
        }))
        .send()
        .await?;
    let v: Value = resp.json().await?;
    if let Some(tok) = v["access_token"].as_str().filter(|s| !s.is_empty()) {
        return Ok(tok.to_string());
    }
    Err(ReleaseErrorAlias::Api {
        errcode: v["errcode"].as_i64().unwrap_or(-1),
        errmsg: v["errmsg"]
            .as_str()
            .unwrap_or("获取 stable_token 失败")
            .to_string(),
    })
}

fn check_wx_api_ok(v: &Value) -> Result<()> {
    let code = v["errcode"].as_i64().unwrap_or(0);
    if code == 0 {
        Ok(())
    } else {
        Err(ReleaseErrorAlias::Api {
            errcode: code,
            errmsg: v["errmsg"].as_str().unwrap_or("unknown error").to_string(),
        })
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn op_sync_domains(
    action: &str,
    request_domains: &[String],
    ws_domains: &[String],
    download_domains: &[String],
    authorizer_token: Option<&str>,
    appid: Option<&str>,
    appsecret: Option<&str>,
    dry_run: bool,
) -> Result<Value> {
    if !matches!(action, "get" | "add" | "set") {
        return Err(ReleaseErrorAlias::InvalidArgs(format!(
            "不支持的 --action '{action}'（可选：get | add | set）"
        )));
    }
    let body = if action == "get" {
        json!({ "action": "get" })
    } else {
        json!({
            "action": action,
            "requestdomain": request_domains,
            "wsrequestdomain": ws_domains,
            "uploaddomain": request_domains,
            "downloaddomain": download_domains,
        })
    };
    if dry_run {
        return Ok(json!({
            "ok": true,
            "dry_run": true,
            "endpoint": "POST https://api.weixin.qq.com/wxa/modify_domain",
            "payload": body,
        }));
    }

    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let token = if let Some(t) = authorizer_token
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| {
            std::env::var("WX_AUTHORIZER_TOKEN")
                .ok()
                .filter(|s| !s.trim().is_empty())
        }) {
        t
    } else {
        let aid = appid
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| std::env::var("WX_APPID").ok())
            .ok_or_else(|| ReleaseErrorAlias::Auth("缺少 WX_APPID 或 WX_AUTHORIZER_TOKEN".into()))?;
        let sec = appsecret
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| std::env::var("WX_APPSECRET").ok())
            .ok_or_else(|| {
                ReleaseErrorAlias::Auth("缺少 WX_APPSECRET 或 WX_AUTHORIZER_TOKEN".into())
            })?;
        fetch_wx_stable_token(&http, &aid, &sec).await?
    };

    let resp = http
        .post(format!(
            "https://api.weixin.qq.com/wxa/modify_domain?access_token={token}"
        ))
        .json(&body)
        .send()
        .await?;
    let v: Value = resp.json().await?;
    check_wx_api_ok(&v)?;
    Ok(json!({
        "ok": true,
        "action": action,
        "response": v,
    }))
}

pub async fn op_audit_status(
    authorizer_token: Option<&str>,
    appid: Option<&str>,
) -> Result<Value> {
    let tok = authorizer_token
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| {
            std::env::var("WX_AUTHORIZER_TOKEN")
                .ok()
                .filter(|s| !s.trim().is_empty())
        });
    let Some(token) = tok else {
        let aid = appid.unwrap_or("your-wx-appid");
        return Ok(json!({
            "ok": true,
            "mode": "self_owned_manual_mp",
            "reason": "未配置第三方平台 WX_AUTHORIZER_TOKEN；普通自研微信小游戏需在公众平台「管理 -> 版本管理」查看审核状态。",
            "portal_url": "https://mp.weixin.qq.com/",
            "mp_path": "管理 -> 版本管理",
            "manual_checklist": build_wx_manual_checklist(aid, "MiniGame", "iaa", false),
        }));
    };
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let resp = http
        .get(format!(
            "https://api.weixin.qq.com/wxa/get_latest_auditstatus?access_token={token}"
        ))
        .send()
        .await?;
    let v: Value = resp.json().await?;
    check_wx_api_ok(&v)?;
    let status_label = match v["status"].as_i64() {
        Some(0) => "审核成功 (APPROVED)",
        Some(1) => "审核被拒绝 (REJECTED)",
        Some(2) => "审核中 (IN_REVIEW)",
        Some(3) => "已撤回 (WITHDRAWN)",
        Some(4) => "审核延后 (DELAYED)",
        _ => "UNKNOWN",
    };
    Ok(json!({
        "ok": true,
        "mode": "third_party_api",
        "status_label": status_label,
        "auditid": v["auditid"],
        "reason": v["reason"],
        "raw": v,
    }))
}

pub async fn op_submit_or_release(
    is_release: bool,
    authorizer_token: Option<&str>,
    appid: Option<&str>,
    version_desc: Option<&str>,
    confirm: bool,
) -> Result<Value> {
    let tok = authorizer_token
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| {
            std::env::var("WX_AUTHORIZER_TOKEN")
                .ok()
                .filter(|s| !s.trim().is_empty())
        });
    let action_name = if is_release { "release" } else { "submit_audit" };
    let endpoint = if is_release {
        "https://api.weixin.qq.com/wxa/release"
    } else {
        "https://api.weixin.qq.com/wxa/submit_audit"
    };

    let Some(token) = tok else {
        let aid = appid.unwrap_or("your-wx-appid");
        return Ok(json!({
            "ok": true,
            "mode": "self_owned_manual_mp",
            "action": action_name,
            "manual_required": true,
            "reason": "微信官方仅向第三方平台服务商（WX_AUTHORIZER_TOKEN）开放 /wxa/submit_audit 与 /wxa/release 接口；普通自研主体请在 `wx-release upload` 后前往微信公众平台「管理 -> 版本管理」点击提交审核/发布。",
            "portal_url": "https://mp.weixin.qq.com/",
            "mp_path": "管理 -> 版本管理",
            "manual_checklist": build_wx_manual_checklist(aid, "MiniGame", "iaa", false),
        }));
    };

    let body = if is_release {
        json!({})
    } else {
        let mut m = serde_json::Map::new();
        if let Some(d) = version_desc.map(str::trim).filter(|s| !s.is_empty()) {
            m.insert("version_desc".into(), json!(d));
        }
        Value::Object(m)
    };

    if !confirm {
        return Ok(json!({
            "ok": true,
            "dry_run": true,
            "action": action_name,
            "endpoint": endpoint,
            "payload": body,
            "note": "预检就绪！加上 `--confirm` 才会真正调用微信官方接口执行提审/发布。",
        }));
    }

    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let resp = http
        .post(format!("{endpoint}?access_token={token}"))
        .json(&body)
        .send()
        .await?;
    let v: Value = resp.json().await?;
    check_wx_api_ok(&v)?;
    Ok(json!({
        "ok": true,
        "action": action_name,
        "confirmed": true,
        "response": v,
    }))
}

#[allow(dead_code)]
fn _keep_btreeset_imported(_: BTreeSet<String>) {}
