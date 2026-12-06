use crate::error::{Error, Result};
use crate::platform::WasmPlatform;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use tokio::process::Command;

const MIB: f64 = 1024.0 * 1024.0;
const MAIN_LIMIT_BYTES: u64 = 4 * 1024 * 1024;
const SUBPKG_LIMIT_BYTES: u64 = 4 * 1024 * 1024;
const WX_TOTAL_LIMIT_BYTES: u64 = 30 * 1024 * 1024;
const DY_TOTAL_LIMIT_BYTES: u64 = 20 * 1024 * 1024;
const SHOT_MIN_BYTES: u64 = 60 * 1024;
const SHOT_MAX_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct EnvCheckReport {
    pub platform: WasmPlatform,
    pub platform_label: String,
    pub bridge_architecture: String,
    pub node_available: bool,
    pub primary_cli_available: bool,
    pub primary_cli_path: Option<String>,
    pub devtools_cli_available: bool,
    pub devtools_cli_path: Option<String>,
    pub credentials_present: bool,
    pub portal_url: String,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ShotCheckItem {
    pub file: String,
    pub bytes: u64,
    pub format: String,
    pub sha256: String,
    pub duplicate: bool,
    pub size_ok: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReleaseVerifyReport {
    pub ok: bool,
    pub platform: WasmPlatform,
    pub platform_label: String,
    pub bridge_architecture: String,
    pub project_dir: String,
    pub appid: Option<String>,
    pub main_bytes: u64,
    pub main_mb: f64,
    pub total_bytes: u64,
    pub total_mb: f64,
    pub subpackages: Vec<String>,
    pub ios_high_perf_enabled: Option<bool>,
    pub shots_checked: usize,
    pub shots_unique: usize,
    pub shots: Vec<ShotCheckItem>,
    pub passed: Vec<String>,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
}

fn dir_size(dir: &Path) -> u64 {
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    let mut sum = 0u64;
    for ent in rd.flatten() {
        let p = ent.path();
        if p.is_dir() {
            sum = sum.saturating_add(dir_size(&p));
        } else if let Ok(md) = ent.metadata() {
            sum = sum.saturating_add(md.len());
        }
    }
    sum
}

fn extra_bin_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ];
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(PathBuf::from(&home).join(".local/bin"));
        dirs.push(PathBuf::from(&home).join(".snappywatt/bin"));
    }
    dirs
}

fn enriched_path_string() -> String {
    let mut parts: Vec<PathBuf> = extra_bin_dirs()
        .into_iter()
        .filter(|d| d.is_dir())
        .collect();
    if let Some(existing) = std::env::var_os("PATH") {
        for p in std::env::split_paths(&existing) {
            if !parts.contains(&p) {
                parts.push(p);
            }
        }
    }
    std::env::join_paths(parts)
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn which_sync(bin: &str) -> Option<String> {
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join(bin);
            if cand.is_file() {
                return Some(cand.display().to_string());
            }
        }
    }
    for dir in extra_bin_dirs() {
        let cand = dir.join(bin);
        if cand.is_file() {
            return Some(cand.display().to_string());
        }
    }
    None
}

fn detect_devtools_cli(platform: WasmPlatform) -> Option<String> {
    match platform {
        WasmPlatform::Wx => {
            if let Ok(env_p) = std::env::var("WECHAT_DEVTOOLS_CLI")
                && Path::new(&env_p).is_file()
            {
                return Some(env_p);
            }
            let mac = "/Applications/wechatwebdevtools.app/Contents/MacOS/cli";
            if Path::new(mac).is_file() {
                return Some(mac.into());
            }
            None
        }
        WasmPlatform::Dy => {
            if let Ok(env_p) = std::env::var("DOUYIN_DEVTOOLS_CLI")
                && Path::new(&env_p).is_file()
            {
                return Some(env_p);
            }
            if let Some(di) = which_sync("douyinide") {
                return Some(di);
            }
            for cand in [
                "/Applications/抖音开发者工具.app/Contents/Resources/douyin-ide-skill/douyinide",
                "/Applications/bytedanceide.app/Contents/MacOS/cli",
                "/Applications/抖音开发者工具.app/Contents/MacOS/cli",
                "/Applications/抖音开发者工具.app/Contents/MacOS/抖音开发者工具",
            ] {
                if Path::new(cand).is_file() {
                    return Some(cand.into());
                }
            }
            None
        }
        WasmPlatform::Tiktok => std::env::var("TIKTOK_DEVTOOLS_CLI")
            .ok()
            .filter(|p| Path::new(p).is_file()),
    }
}

fn dy_cli_token() -> Option<String> {
    for key in ["DY_CLI_TOKEN", "TT_CLI_TOKEN", "TT_OPEN_ACCESS_TOKEN"] {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

pub fn run_env_check(platform: WasmPlatform) -> EnvCheckReport {
    let node_path = which_sync("node");
    let devtools_path = detect_devtools_cli(platform);
    let (primary_cli_path, creds_present, notes) = match platform {
        WasmPlatform::Wx => {
            let ci = which_sync("miniprogram-ci");
            let has_key = std::env::var("WX_PRIVATE_KEY_PATH")
                .ok()
                .filter(|p| Path::new(p).is_file())
                .is_some();
            let mut n = vec![platform.bridge_note().to_string()];
            if ci.is_none() && devtools_path.is_none() {
                n.push("未检测到 miniprogram-ci 或微信开发者工具 CLI；可安装 `npm i -g miniprogram-ci` 或打开微信开发者工具服务端口。".into());
            }
            if !has_key {
                n.push("未配置 WX_PRIVATE_KEY_PATH（使用 miniprogram-ci 上传时必填；若走微信开发者工具 CLI 登录态可省略）。".into());
            }
            (ci, has_key, n)
        }
        WasmPlatform::Dy => {
            // 抖音小游戏专用官方 CLI 为 `tmg` (tt-minigame-ide-cli)，`tma` (tt-ide-cli) 仅限小程序/直播小玩法
            let tmg = which_sync("tmg");
            let has_tok = dy_cli_token().is_some() || std::env::var("DY_CLI_EMAIL").is_ok();
            let mut n = vec![platform.bridge_note().to_string()];
            if tmg.is_none() && devtools_path.is_none() {
                n.push("未检测到抖音小游戏专用 CLI `tmg` 或 `douyinide`；请安装 `npm i -g tt-minigame-ide-cli`（注意：不要用小程序版 `tma`）。".into());
            } else {
                n.push("抖音小游戏请用 `tmg login`（tt-minigame-ide-cli）或本机已登录的 `douyinide`（抖音开发者工具内置 CLI）执行预览与上传。".into());
            }
            (tmg, has_tok, n)
        }
        WasmPlatform::Tiktok => {
            let tt = which_sync("tiktok-cli").or_else(|| which_sync("tma"));
            let has_tok = std::env::var("TIKTOK_ACCESS_TOKEN").is_ok();
            let n = vec![
                platform.bridge_note().to_string(),
                "海外 TikTok Mini Games 需在 Partner Portal 开通合作权限。".into(),
            ];
            (tt, has_tok, n)
        }
    };

    EnvCheckReport {
        platform,
        platform_label: platform.label().into(),
        bridge_architecture: platform.bridge_note().into(),
        node_available: node_path.is_some(),
        primary_cli_available: primary_cli_path.is_some(),
        primary_cli_path,
        devtools_cli_available: devtools_path.is_some(),
        devtools_cli_path: devtools_path,
        credentials_present: creds_present,
        portal_url: platform.portal_url().into(),
        notes,
    }
}

fn sniff_image_format(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        Some("PNG")
    } else if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        Some("JPG")
    } else {
        None
    }
}

pub fn run_verify_release(
    project_dir: &Path,
    platform_raw: &str,
    screenshots_dir: Option<&Path>,
    strict_prod: bool,
) -> Result<ReleaseVerifyReport> {
    if !project_dir.is_dir() {
        return Err(Error::Input(format!(
            "小游戏项目目录不存在: {}",
            project_dir.display()
        )));
    }
    let platform = WasmPlatform::parse_or_detect(platform_raw, Some(project_dir), None);
    let mut passed = Vec::new();
    let mut warnings = Vec::new();
    let mut errors = Vec::new();

    passed.push(format!(
        "识别平台: {}（{}）",
        platform.label(),
        platform.bridge_note()
    ));

    // 1) Required shell files
    for rel in platform.required_shell_files() {
        if !project_dir.join(rel).exists() {
            errors.push(format!("缺失平台壳文件: {rel}"));
        }
    }
    if errors.is_empty() {
        passed.push(format!(
            "核心 JS Bridge 壳文件齐全（{} 项）",
            platform.required_shell_files().len()
        ));
    }

    // 2) Read appid from project.config.json
    let appid = fs::read_to_string(project_dir.join("project.config.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("appid").and_then(Value::as_str).map(String::from));
    if let Some(ref id) = appid {
        passed.push(format!("project.config.json appid = {id}"));
    } else {
        warnings.push("project.config.json 未读取到 appid".into());
    }

    // 3) Parse game.json subpackages & iOS High-Performance flag
    let mut subpackages = Vec::new();
    let mut sub_roots: HashSet<String> = HashSet::new();
    let mut ios_hp: Option<bool> = None;
    match fs::read_to_string(project_dir.join("game.json"))
        .map_err(|e| e.to_string())
        .and_then(|s| serde_json::from_str::<Value>(&s).map_err(|e| e.to_string()))
    {
        Ok(gj) => {
            if let Some(arr) = gj
                .get("subPackages")
                .or_else(|| gj.get("subpackages"))
                .and_then(Value::as_array)
            {
                for item in arr {
                    if let Some(root) = item.get("root").and_then(Value::as_str) {
                        let clean = root.trim_matches('/').to_string();
                        subpackages.push(root.to_string());
                        if !project_dir.join(&clean).exists() {
                            errors.push(format!("game.json 声明的分包目录不存在: {root}"));
                        }
                        if let Some(top) = clean.split('/').next() {
                            sub_roots.insert(top.to_string());
                        }
                    }
                }
            }
            ios_hp = match platform {
                WasmPlatform::Wx => gj.get("iOSHighPerformance").and_then(Value::as_bool),
                WasmPlatform::Dy | WasmPlatform::Tiktok => gj
                    .get("enableIOSHighPerformanceModePlus")
                    .and_then(Value::as_bool),
            };
            if ios_hp == Some(true) {
                passed.push("game.json 已启用 iOS 高性能 WASM 模式".into());
            } else {
                warnings.push("game.json 未启用 iOS 高性能 WASM 模式（iOSHighPerformance / enableIOSHighPerformanceModePlus）".into());
            }
        }
        Err(e) => errors.push(format!("game.json 解析失败: {e}")),
    }

    // 4) Package sizes (4 MiB main; Dy: 4 MiB per subpackage / 20 MiB total; Wx: 30 MiB total)
    let mut main_bytes = 0u64;
    let mut sub_bytes = 0u64;
    if let Ok(rd) = fs::read_dir(project_dir) {
        for ent in rd.flatten() {
            let name = ent.file_name().to_string_lossy().to_string();
            if name == "node_modules" || name == ".git" || name.starts_with('.') {
                continue;
            }
            let p = ent.path();
            let sz = if p.is_dir() {
                dir_size(&p)
            } else {
                ent.metadata().map(|m| m.len()).unwrap_or(0)
            };
            if sub_roots.contains(&name) || name == "subpkg_engine" || name == "subpkg_data" {
                sub_bytes = sub_bytes.saturating_add(sz);
                if matches!(platform, WasmPlatform::Dy) && sz > SUBPKG_LIMIT_BYTES {
                    let sub_mb = (sz as f64 / MIB * 100.0).round() / 100.0;
                    errors.push(format!(
                        "抖音单分包 {name} 体积 {sub_mb:.2} MiB 超过 4.00 MiB 硬红线"
                    ));
                }
            } else {
                main_bytes = main_bytes.saturating_add(sz);
            }
        }
    }
    let total_bytes = main_bytes.saturating_add(sub_bytes);
    let main_mb = (main_bytes as f64 / MIB * 100.0).round() / 100.0;
    let total_mb = (total_bytes as f64 / MIB * 100.0).round() / 100.0;
    let total_limit = match platform {
        WasmPlatform::Dy => DY_TOTAL_LIMIT_BYTES,
        WasmPlatform::Wx | WasmPlatform::Tiktok => WX_TOTAL_LIMIT_BYTES,
    };
    let total_limit_mb = total_limit as f64 / MIB;

    if main_bytes > MAIN_LIMIT_BYTES {
        errors.push(format!("主包体积 {main_mb:.2} MiB 超过 4.00 MiB 红线"));
    } else {
        passed.push(format!("主包体积 {main_mb:.2} MiB / 4.00 MiB"));
    }
    if total_bytes > total_limit {
        errors.push(format!(
            "总包体积 {total_mb:.2} MiB 超过 {total_limit_mb:.2} MiB 上限"
        ));
    } else {
        passed.push(format!(
            "总包体积 {total_mb:.2} MiB / {total_limit_mb:.2} MiB"
        ));
    }

    let has_wasm = project_dir.join("subpkg_engine/godot.wasm.br").exists()
        || project_dir.join("subpkg_engine/godot.wasm").exists();
    if !has_wasm {
        if strict_prod {
            errors.push("strict_prod 模式下缺失 subpkg_engine/godot.wasm(.br)".into());
        } else {
            warnings.push("未检测到 subpkg_engine/godot.wasm(.br)（当前为通用调试壳，发版前须先组装引擎产物）".into());
        }
    } else {
        passed.push("引擎产物 subpkg_engine/godot.wasm(.br) 已就位".into());
    }

    // 5) Optional filing screenshots validation (SHA-256 uniqueness + 60KB..5MB + PNG/JPG)
    let mut shots = Vec::new();
    let mut seen_hashes: HashSet<String> = HashSet::new();
    if let Some(sdir) = screenshots_dir {
        if !sdir.is_dir() {
            errors.push(format!("截图目录不存在: {}", sdir.display()));
        } else {
            let mut img_files: Vec<PathBuf> = Vec::new();
            collect_images_recursive(sdir, &mut img_files);
            img_files.sort();
            for fp in img_files {
                let bytes = fs::read(&fp)?;
                let Some(fmt) = sniff_image_format(&bytes) else {
                    continue;
                };
                let sz = bytes.len() as u64;
                let digest = hex::encode(Sha256::digest(&bytes));
                let dup = !seen_hashes.insert(digest.clone());
                let size_ok = (SHOT_MIN_BYTES..=SHOT_MAX_BYTES).contains(&sz);
                if dup {
                    errors.push(format!("发现重复备案截图 (SHA-256 冲突): {}", fp.display()));
                }
                if !size_ok {
                    errors.push(format!(
                        "备案截图体积超限 ({} KB，要求 60KB–5MB): {}",
                        sz / 1024,
                        fp.display()
                    ));
                }
                shots.push(ShotCheckItem {
                    file: fp.file_name().unwrap_or_default().to_string_lossy().into(),
                    bytes: sz,
                    format: fmt.into(),
                    sha256: digest[..12].into(),
                    duplicate: dup,
                    size_ok,
                });
            }
            if !shots.is_empty() && shots.iter().all(|s| !s.duplicate && s.size_ok) {
                passed.push(format!(
                    "备案实机截图校验通过：{}/{} 张互不重样且体积合规",
                    seen_hashes.len(),
                    shots.len()
                ));
            }
        }
    }

    Ok(ReleaseVerifyReport {
        ok: errors.is_empty(),
        platform,
        platform_label: platform.label().into(),
        bridge_architecture: platform.bridge_note().into(),
        project_dir: project_dir.display().to_string(),
        appid,
        main_bytes,
        main_mb,
        total_bytes,
        total_mb,
        subpackages,
        ios_high_perf_enabled: ios_hp,
        shots_checked: shots.len(),
        shots_unique: seen_hashes.len(),
        shots,
        passed,
        warnings,
        errors,
    })
}

fn collect_images_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        let p = ent.path();
        if p.is_dir() {
            collect_images_recursive(&p, out);
        } else if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
            let e = ext.to_ascii_lowercase();
            if matches!(e.as_str(), "png" | "jpg" | "jpeg") {
                out.push(p);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn run_preview_or_upload(
    action: &str,
    platform: WasmPlatform,
    project_dir: &Path,
    appid: Option<&str>,
    app_version: &str,
    desc: &str,
    qr_output: Option<&Path>,
    dry_run: bool,
    confirm: bool,
) -> Result<Value> {
    if !project_dir.is_dir() {
        return Err(Error::Input(format!(
            "小游戏项目目录不存在: {}",
            project_dir.display()
        )));
    }
    if action == "upload" && !dry_run && !confirm {
        return Err(Error::Input(
            "upload 属于写入平台后台操作，请显式传入 --confirm 或先用 --dry-run 演练".into(),
        ));
    }

    let env_rep = run_env_check(platform);
    let resolved_appid = appid
        .map(String::from)
        .or_else(|| {
            fs::read_to_string(project_dir.join("project.config.json"))
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v.get("appid").and_then(Value::as_str).map(String::from))
        })
        .unwrap_or_default();

    let (cmd_bin, cmd_args, engine_label): (String, Vec<String>, String) = match platform {
        WasmPlatform::Wx => {
            if let Some(ci) = env_rep.primary_cli_path.clone()
                && let Ok(key_path) = std::env::var("WX_PRIVATE_KEY_PATH")
                && Path::new(&key_path).is_file()
            {
                let mut a = vec![
                    action.to_string(),
                    "--pp".into(),
                    project_dir.display().to_string(),
                    "--pkp".into(),
                    key_path,
                    "--appid".into(),
                    resolved_appid.clone(),
                    "--uv".into(),
                    app_version.into(),
                    "--ud".into(),
                    desc.into(),
                    "--type".into(),
                    "miniGame".into(),
                ];
                if action == "preview"
                    && let Some(qr) = qr_output
                {
                    a.push("--qrcode-format".into());
                    a.push("image".into());
                    a.push("--qrcode-output-dest".into());
                    a.push(qr.display().to_string());
                }
                (ci, a, "miniprogram-ci".into())
            } else if let Some(dev) = env_rep.devtools_cli_path.clone() {
                let mut a = vec![
                    action.to_string(),
                    "--project".into(),
                    project_dir.display().to_string(),
                ];
                if action == "upload" {
                    a.push("--version".into());
                    a.push(app_version.into());
                    a.push("--desc".into());
                    a.push(desc.into());
                } else if let Some(qr) = qr_output {
                    a.push("--qr-format".into());
                    a.push("image".into());
                    a.push("--qr-output".into());
                    a.push(qr.display().to_string());
                }
                (dev, a, "wechat-devtools-cli".into())
            } else {
                return Err(Error::External(
                    "未找到可用的微信上传 CLI（miniprogram-ci + WX_PRIVATE_KEY_PATH 或微信开发者工具 CLI）".into(),
                ));
            }
        }
        WasmPlatform::Dy => {
            if let Some(tmg) = env_rep.primary_cli_path.clone() {
                let mut a = vec![action.to_string()];
                if action == "preview" {
                    a.push("--disable-cache".into());
                    if let Some(qr) = qr_output {
                        a.push("-o".into());
                        a.push(qr.display().to_string());
                    }
                } else if action == "upload" {
                    a.push("-v".into());
                    a.push(app_version.into());
                    a.push("-c".into());
                    a.push(desc.into());
                    if let Some(qr) = qr_output {
                        a.push("-o".into());
                        a.push(qr.display().to_string());
                        a.push("-b".into());
                        a.push("#ffffffff".into());
                    }
                }
                a.push(project_dir.display().to_string());
                (tmg, a, "tt-minigame-ide-cli (tmg)".into())
            } else if let Some(di) = env_rep.devtools_cli_path.clone()
                && di.ends_with("douyinide")
            {
                let mut a = if action == "preview" {
                    let mut v = vec![
                        "create-preview-qrcode".into(),
                        "-c".into(),
                        "titan-wall".into(),
                        "--path".into(),
                        project_dir.display().to_string(),
                        "--disable-cache".into(),
                    ];
                    if let Some(qr) = qr_output {
                        v.push("--output".into());
                        v.push(qr.display().to_string());
                    }
                    v
                } else {
                    vec![
                        "upload".into(),
                        "-c".into(),
                        "titan-wall".into(),
                        "--path".into(),
                        project_dir.display().to_string(),
                        "--app-version".into(),
                        app_version.into(),
                        "--app-changelog".into(),
                        desc.into(),
                    ]
                };
                if a.is_empty() {
                    a.push("--help".into());
                }
                (di, a, "douyinide".into())
            } else {
                let fallback = format!(
                    "npx tmg {} {} {}",
                    action,
                    if action == "upload" {
                        format!("-v {app_version} -c \"{desc}\"")
                    } else {
                        "--disable-cache".into()
                    },
                    project_dir.display(),
                );
                if dry_run {
                    return Ok(json!({
                        "mode": "dry_run",
                        "platform": platform.code(),
                        "platform_label": platform.label(),
                        "appid": resolved_appid,
                        "cli_installed": false,
                        "recommended_command": fallback.trim(),
                        "portal_url": platform.portal_url(),
                        "note": "本机暂未安装抖音小游戏 CLI `tmg`；执行 `npm i -g tt-minigame-ide-cli` 后即可直接运行。"
                    }));
                }
                return Err(Error::External(format!(
                    "未检测到抖音小游戏 CLI（tmg / douyinide）；请安装 `npm i -g tt-minigame-ide-cli` 后重试，或使用抖音开发者工具导入目录 {}",
                    project_dir.display()
                )));
            }
        }
        WasmPlatform::Tiktok => {
            return Ok(json!({
                "mode": if dry_run { "dry_run" } else { "manual_handoff" },
                "platform": platform.code(),
                "platform_label": platform.label(),
                "appid": resolved_appid,
                "portal_url": platform.portal_url(),
                "note": "TikTok Mini Games 需通过官方 Partner Portal 上传发布包并提审。"
            }));
        }
    };

    if dry_run {
        return Ok(json!({
            "mode": "dry_run",
            "action": action,
            "platform": platform.code(),
            "platform_label": platform.label(),
            "engine": engine_label,
            "appid": resolved_appid,
            "app_version": app_version,
            "command": cmd_bin,
            "args": cmd_args,
            "portal_url": platform.portal_url(),
        }));
    }

    let path_env = enriched_path_string();
    let output = Command::new(&cmd_bin)
        .env("PATH", &path_env)
        .args(&cmd_args)
        .output()
        .await
        .map_err(|e| Error::External(format!("执行 {cmd_bin} 失败: {e}")))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let combined = format!("{stdout}\n{stderr}");
    // 字节系 CLI（tmg / tma）在业务报错时经常返回退出码 0，必须扫描输出正文识别真实失败
    let soft_err = combined.contains("Project Error:")
        || combined.contains("检测到本地无 Cookie")
        || combined.contains("permission deny")
        || combined.contains("Error: ")
        || combined.contains("❌");
    if !output.status.success() || soft_err {
        let msg = if stderr.trim().is_empty() {
            stdout.trim().to_string()
        } else {
            stderr.trim().to_string()
        };
        return Err(Error::External(format!(
            "{engine_label} {action} 失败 (code={:?}): {}",
            output.status.code(),
            msg.lines().take(6).collect::<Vec<_>>().join(" | ")
        )));
    }

    Ok(json!({
        "mode": "executed",
        "action": action,
        "platform": platform.code(),
        "platform_label": platform.label(),
        "engine": engine_label,
        "appid": resolved_appid,
        "app_version": app_version,
        "portal_url": platform.portal_url(),
        "stdout_tail": stdout.lines().rev().take(20).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n"),
        "next_manual_step": format!("开发/测试版上传成功后，请前往 {} → 版本管理点击提交审核与发布。", platform.portal_url()),
    }))
}

pub fn build_domain_audit(platform: WasmPlatform, request_domains: &[String], ws_domains: &[String]) -> Value {
    let default_req = if request_domains.is_empty() {
        vec![
            "https://gamesci-lite.online".to_string(),
            "https://r2.gamesci-lite.com".to_string(),
            "https://www.gamesci-lite.com".to_string(),
        ]
    } else {
        request_domains.to_vec()
    };
    let default_ws = if ws_domains.is_empty() {
        vec!["wss://gamesci-lite.online".to_string()]
    } else {
        ws_domains.to_vec()
    };
    let mut map = BTreeMap::new();
    map.insert("request_domains", default_req);
    map.insert("download_domains", vec!["https://r2.gamesci-lite.com".to_string(), "https://gamesci-lite.online".to_string()]);
    map.insert("socket_domains", default_ws);
    json!({
        "platform": platform.code(),
        "platform_label": platform.label(),
        "portal_url": platform.portal_url(),
        "domains": map,
        "mode": "audit_and_handoff",
        "note": format!("请确保以上 HTTPS/WSS 域名已在 {} 开发配置 → 服务器域名中登记，并注意主包与热更资源 CDN 域名一致。", platform.portal_url()),
    })
}

pub async fn run_submit_audit(
    platform: WasmPlatform,
    appid: &str,
    app_version: &str,
    hosts: &str,
    auto_publish: bool,
    dry_run: bool,
    confirm: bool,
) -> Result<Value> {
    if !matches!(platform, WasmPlatform::Dy) {
        return Ok(build_portal_handoff("submit-audit", platform, appid, app_version));
    }
    if appid.trim().is_empty() {
        return Err(Error::Input("抖音提审须提供 --appid（如 tta3e3d55e3d987cc802）".into()));
    }
    if !dry_run && !confirm {
        return Err(Error::Input(
            "抖音 submit-audit 将调用 `tma audit` 正式提交平台审核，请显式传 --confirm 或先用 --dry-run 演练（首次上架须先在 developer.open-douyin.com 手动填完资质）".into(),
        ));
    }
    let Some(tma) = which_sync("tma") else {
        return Ok(build_portal_handoff("submit-audit", platform, appid, app_version));
    };
    let host_arg = if hosts.trim().is_empty() { "douyin" } else { hosts.trim() };
    let args = vec![
        "audit".to_string(),
        "--host".to_string(),
        host_arg.to_string(),
        "--auto-publish".to_string(),
        if auto_publish { "true" } else { "false" }.to_string(),
        appid.to_string(),
    ];
    if dry_run {
        return Ok(json!({
            "mode": "dry_run",
            "action": "submit-audit",
            "platform": platform.code(),
            "platform_label": platform.label(),
            "engine": "tt-ide-cli (tma)",
            "appid": appid,
            "app_version": app_version,
            "command": tma,
            "args": args,
            "portal_url": platform.portal_url(),
            "note": "首次提审须先在抖音开放平台手动提交一次补齐资质截图；从第 2 版起 `tma audit` 可全自动复用资质提审。"
        }));
    }
    let path_env = enriched_path_string();
    if let Some(token) = dy_cli_token() {
        let _ = Command::new(&tma)
            .env("PATH", &path_env)
            .args(["set-app-config", appid, "--token", &token])
            .output()
            .await;
    }
    let output = Command::new(&tma)
        .env("PATH", &path_env)
        .args(&args)
        .output()
        .await
        .map_err(|e| Error::External(format!("执行 tma audit 失败: {e}")))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if !output.status.success() {
        return Err(Error::External(format!(
            "tma audit 退出码 {:?}: {}",
            output.status.code(),
            if stderr.trim().is_empty() { stdout } else { stderr }
        )));
    }
    Ok(json!({
        "mode": "executed",
        "action": "submit-audit",
        "platform": platform.code(),
        "platform_label": platform.label(),
        "engine": "tt-ide-cli (tma)",
        "appid": appid,
        "app_version": app_version,
        "portal_url": platform.portal_url(),
        "stdout_tail": stdout.lines().rev().take(20).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n"),
    }))
}

pub fn build_portal_handoff(action: &str, platform: WasmPlatform, appid: &str, app_version: &str) -> Value {
    json!({
        "action": action,
        "mode": "manual_portal_handoff",
        "platform": platform.code(),
        "platform_label": platform.label(),
        "appid": appid,
        "app_version": app_version,
        "portal_url": platform.portal_url(),
        "reason": match platform {
            WasmPlatform::Wx => "微信自研小游戏未提供免第三方授权的 submit_audit/release OpenAPI，须在 MP 后台版本管理页点击确认。",
            WasmPlatform::Dy => "抖音开放平台提交审核与全量发布须在 developer.open-douyin.com 版本管理页确认版本说明与合规材料。",
            WasmPlatform::Tiktok => "TikTok Mini Games 提审与发布须在 developers.tiktok.com Partner Portal 完成。",
        },
    })
}
