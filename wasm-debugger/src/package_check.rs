//! Static release-gate checks for WeChat Mini-Game / WASM packages (pure Rust, zero Node deps).

use crate::error::{Error, Result};
use crate::pck_check::{verify_pck_file, PckVerifyReport};
use crate::wasm_check::{read_maybe_brotli, verify_wasm_file, WasmVerifyReport};
use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::path::{Component, Path, PathBuf};

const MIB: f64 = 1024.0 * 1024.0;
const MAIN_PKG_LIMIT: u64 = 4 * 1024 * 1024;
const SUB_DATA_LIMIT: u64 = 4 * 1024 * 1024;
const TOTAL_PKG_LIMIT: u64 = 30 * 1024 * 1024;
const DEFAULT_FIRST_LAUNCH_MAX_MIB: f64 = 8.5;

const REQUIRED_WX_FILES: &[&str] = &[
    "game.js",
    "game.json",
    "project.config.json",
    "godot.js",
    "godot-wx-shim.js",
    "js/wechat-adapter-godot.js",
    "js/wx-dom-shim.js",
    "js/wx-monolith-boot.js",
    "js/wx-monolith-env.js",
    "js/wx-pck-extract.js",
    "splash-loader/renderer.js",
    "vendor/brotli/decompress.js",
    "subpkg_engine/game.js",
    "subpkg_engine/godot.wasm.br",
    "subpkg_data/game.js",
];

const REQUIRED_DY_FILES: &[&str] = &[
    "game.js",
    "game.json",
    "project.config.json",
    "godot-dy-shim.js",
    "js/douyin-adapter-godot.js",
    "js/dy-dom-shim.js",
    "js/dy-monolith-boot.js",
    "js/dy-monolith-env.js",
    "js/dy-pck-extract.js",
    "splash-loader/renderer.js",
    "vendor/brotli/decompress.js",
    "subpkg_engine/game.js",
    "subpkg_data/game.js",
];

const REQUIRED_TIKTOK_FILES: &[&str] = &[
    "game.js",
    "game.json",
    "project.config.json",
    "splash-loader/renderer.js",
    "subpkg_engine/game.js",
    "subpkg_data/game.js",
];

/// Detected or requested WASM Mini-Game host platform (pure JS capability bridge, no binary SDK).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WasmPlatform {
    Wx,
    Dy,
    Tiktok,
}

impl WasmPlatform {
    pub fn parse_or_detect(raw: &str, pkg_dir: &Path) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "wx" | "wechat" | "wx_minigame" => Self::Wx,
            "dy" | "douyin" | "dy_minigame" => Self::Dy,
            "tiktok" | "tt" | "tiktok_minigame" => Self::Tiktok,
            _ => Self::detect(pkg_dir),
        }
    }

    pub fn detect(pkg_dir: &Path) -> Self {
        if pkg_dir.join("godot-dy-shim.js").exists()
            || pkg_dir.join("js/douyin-adapter-godot.js").exists()
        {
            return Self::Dy;
        }
        if let Ok(raw) = fs::read_to_string(pkg_dir.join("project.config.json"))
            && let Ok(v) = serde_json::from_str::<Value>(&raw)
            && let Some(appid) = v.get("appid").and_then(Value::as_str)
        {
            if appid.starts_with("tt") {
                return Self::Dy;
            }
            if appid.starts_with("wx") {
                return Self::Wx;
            }
        }
        Self::Wx
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Wx => "微信小游戏 (wx)",
            Self::Dy => "抖音小游戏 (dy)",
            Self::Tiktok => "TikTok Mini Games (tiktok)",
        }
    }

    pub fn required_files(self) -> &'static [&'static str] {
        match self {
            Self::Wx => REQUIRED_WX_FILES,
            Self::Dy => REQUIRED_DY_FILES,
            Self::Tiktok => REQUIRED_TIKTOK_FILES,
        }
    }

    pub fn shim_file(self) -> &'static str {
        match self {
            Self::Wx => "godot-wx-shim.js",
            Self::Dy => "godot-dy-shim.js",
            Self::Tiktok => "godot-dy-shim.js",
        }
    }

    pub fn bridge_note(self) -> &'static str {
        match self {
            Self::Wx => "WASM 无传统二进制 SDK：通过 wx-lib JS Bridge (wx.* / WXWebAssembly) 桥接 kv/audio/login/ws/广告/分享能力",
            Self::Dy => "WASM 无传统二进制 SDK：通过 dy-lib JS Bridge (tt.* / 标准 WebAssembly + .br) 复用同份 godot.wasm，扩展抖音侧边栏复访与录屏能力",
            Self::Tiktok => "WASM 无传统二进制 SDK：通过 TikTok JS Bridge (tt.* / WebAssembly) 对接海外小游戏宿主能力",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PackageSizes {
    pub main_bytes: u64,
    pub main_mib: f64,
    pub engine_bytes: u64,
    pub engine_mib: f64,
    pub data_bytes: u64,
    pub data_mib: f64,
    pub total_bytes: u64,
    pub total_mib: f64,
    pub hot_pck_bytes: u64,
    pub first_launch_bytes: u64,
    pub first_launch_mib: f64,
    pub first_launch_budget_mib: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PackageVerifyReport {
    pub pkg_dir: String,
    pub platform: WasmPlatform,
    pub platform_label: String,
    pub bridge_architecture: String,
    pub game: String,
    pub prod_mode: bool,
    pub hot_update_mode: bool,
    pub checked_js_files: usize,
    pub checked_requires: usize,
    pub subpackages: Vec<String>,
    pub sizes: PackageSizes,
    pub wasm: Option<WasmVerifyReport>,
    pub pck: Option<PckVerifyReport>,
    pub hot_manifest_ok: Option<bool>,
    pub passed_checks: Vec<String>,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
}

impl PackageVerifyReport {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            total = total.saturating_add(dir_size(&p));
        } else if let Ok(md) = entry.metadata() {
            total = total.saturating_add(md.len());
        }
    }
    total
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c.as_os_str()),
        }
    }
    out
}

fn resolve_js_target(base_dir: &Path, req: &str) -> bool {
    let joined = normalize_path(&base_dir.join(req));
    if joined.is_file() {
        return true;
    }
    let with_js = PathBuf::from(format!("{}.js", joined.display()));
    if with_js.is_file() {
        return true;
    }
    if joined.join("index.js").is_file() {
        return true;
    }
    false
}

pub fn collect_relative_requires(src: &str) -> Vec<String> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut cleaned = Vec::with_capacity(len);
    let mut i = 0;
    let mut in_str: Option<u8> = None;

    while i < len {
        let b = bytes[i];
        if let Some(q) = in_str {
            cleaned.push(b);
            if b == b'\\' && i + 1 < len {
                cleaned.push(bytes[i + 1]);
                i += 2;
                continue;
            }
            if b == q {
                in_str = None;
            }
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }
        if b == b'\'' || b == b'"' || b == b'`' {
            in_str = Some(b);
        }
        cleaned.push(b);
        i += 1;
    }

    let text = String::from_utf8_lossy(&cleaned);
    let tb = text.as_bytes();
    let mut out = Vec::new();
    let needle = b"require";
    let mut pos = 0;
    while pos + needle.len() < tb.len() {
        let Some(rel_idx) = tb[pos..].windows(needle.len()).position(|w| w == needle) else {
            break;
        };
        let idx = pos + rel_idx;
        pos = idx + needle.len();
        if idx > 0 {
            let prev = tb[idx - 1];
            if prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'$' || prev == b'.' {
                continue;
            }
        }
        let mut c = pos;
        while c < tb.len() && tb[c].is_ascii_whitespace() {
            c += 1;
        }
        if c >= tb.len() || tb[c] != b'(' {
            continue;
        }
        c += 1;
        while c < tb.len() && tb[c].is_ascii_whitespace() {
            c += 1;
        }
        if c >= tb.len() || (tb[c] != b'\'' && tb[c] != b'"') {
            continue;
        }
        let q = tb[c];
        c += 1;
        let start = c;
        while c < tb.len() && tb[c] != q {
            if tb[c] == b'\\' {
                c += 1;
            }
            c += 1;
        }
        if c < tb.len() && tb[c] == q {
            let spec = &text[start..c];
            if spec.starts_with("./") || spec.starts_with("../") {
                out.push(spec.to_string());
            }
        }
    }
    out
}

pub fn verify_wx_package(
    pkg_dir: &Path,
    game: &str,
    platform_raw: &str,
    hotupdate_dir: Option<&Path>,
    prod_mode: bool,
    expect_offline: bool,
    first_launch_max_mib: Option<f64>,
) -> Result<PackageVerifyReport> {
    if !pkg_dir.is_dir() {
        return Err(Error::Input(format!(
            "渠道包目录不存在: {}",
            pkg_dir.display()
        )));
    }
    let platform = WasmPlatform::parse_or_detect(platform_raw, pkg_dir);
    let hot_mode = !pkg_dir.join("subpkg_data/index.bin.br").exists();
    let budget_mib = first_launch_max_mib.unwrap_or(DEFAULT_FIRST_LAUNCH_MAX_MIB);

    let mut passed = Vec::new();
    let mut warnings = Vec::new();
    let mut errors = Vec::new();

    passed.push(format!(
        "识别平台: {}（{}）",
        platform.label(),
        platform.bridge_note()
    ));

    // 1. Required shell files (platform-aware)
    let required_files = platform.required_files();
    let mut missing_files = Vec::new();
    for rel in required_files {
        if !pkg_dir.join(rel).exists() {
            missing_files.push(*rel);
        }
    }
    if missing_files.is_empty() {
        passed.push(format!(
            "{} 必需核心壳文件齐全（{} 项）",
            platform.label(),
            required_files.len()
        ));
    } else {
        for m in missing_files {
            errors.push(format!("缺失必需壳文件 ({}): {m}", platform.label()));
        }
    }
    // 抖音 / TikTok 正式包需额外确认已组装 godot.wasm.br（纯壳模板在非 prod 模式下仅给警告）
    if platform != WasmPlatform::Wx {
        let has_wasm = pkg_dir.join("subpkg_engine/godot.wasm.br").exists()
            || pkg_dir.join("subpkg_engine/godot.wasm").exists();
        if !has_wasm {
            if prod_mode {
                errors.push("prod 模式下缺失 subpkg_engine/godot.wasm.br（请先执行引擎产物组装）".into());
            } else {
                warnings.push("当前为通用调试壳目录（尚未组装 subpkg_engine/godot.wasm.br）；发版前请先组装引擎产物".into());
            }
        } else {
            passed.push("已组装 subpkg_engine/godot.wasm(.br)".into());
        }
    }

    // 2. Relative require() resolution
    let mut scan_files: Vec<String> = vec!["game.js".into(), platform.shim_file().into()];
    if let Ok(rd) = fs::read_dir(pkg_dir.join("js")) {
        let mut js_names: Vec<String> = rd
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if p.extension().and_then(|s| s.to_str()) == Some("js") {
                    e.file_name().to_str().map(|n| format!("js/{n}"))
                } else {
                    None
                }
            })
            .collect();
        js_names.sort();
        scan_files.extend(js_names);
    }
    for extra in [
        "subpkg_engine/game.js",
        "subpkg_data/game.js",
        "splash-loader/renderer.js",
    ] {
        scan_files.push(extra.into());
    }
    scan_files.retain(|f| pkg_dir.join(f).is_file());

    let mut checked_requires = 0usize;
    let mut bad_requires = 0usize;
    for rel in &scan_files {
        let full = pkg_dir.join(rel);
        if let Ok(src) = fs::read_to_string(&full) {
            let parent = full.parent().unwrap_or(pkg_dir);
            for r in collect_relative_requires(&src) {
                checked_requires += 1;
                if !resolve_js_target(parent, &r) {
                    bad_requires += 1;
                    errors.push(format!("{rel} 中 require({r:?}) 无法解析到目标文件"));
                }
            }
        }
    }
    if bad_requires == 0 {
        passed.push(format!(
            "相对 require 解析通过（{} 个文件 / {} 条引用）",
            scan_files.len(),
            checked_requires
        ));
    }

    // 3. game.json subpackages & iOS High-Performance Mode check
    let mut subpackages = Vec::new();
    match fs::read_to_string(pkg_dir.join("game.json"))
        .map_err(|e| e.to_string())
        .and_then(|s| serde_json::from_str::<Value>(&s).map_err(|e| e.to_string()))
    {
        Ok(gj) => {
            let subs = gj
                .get("subPackages")
                .or_else(|| gj.get("subpackages"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for s in subs {
                if let Some(root) = s.get("root").and_then(Value::as_str) {
                    subpackages.push(root.to_string());
                    if !pkg_dir.join(root).exists() {
                        errors.push(format!("game.json 声明的分包目录不存在: {root}"));
                    }
                }
            }
            if !subpackages.is_empty() {
                passed.push(format!("game.json 分包校验通过: {}", subpackages.join(", ")));
            }
            match platform {
                WasmPlatform::Wx => {
                    if gj.get("iOSHighPerformance").and_then(Value::as_bool) == Some(true) {
                        passed.push("game.json 已开启 iOSHighPerformance=true（微信 iOS 高性能模式）".into());
                    } else {
                        warnings.push("game.json 未开启 iOSHighPerformance=true，iOS 微信真机 WASM 帧率可能偏低".into());
                    }
                }
                WasmPlatform::Dy | WasmPlatform::Tiktok => {
                    if gj.get("enableIOSHighPerformanceModePlus").and_then(Value::as_bool) == Some(true) {
                        passed.push("game.json 已开启 enableIOSHighPerformanceModePlus=true（抖音/TT iOS 高性能+模式）".into());
                    } else {
                        warnings.push("game.json 未开启 enableIOSHighPerformanceModePlus=true，建议开启以提升 iOS 真机性能".into());
                    }
                }
            }
        }
        Err(e) => errors.push(format!("game.json 解析失败: {e}")),
    }

    // 4. Size budgets (excluding subpackages, node_modules, .git)
    let mut main_bytes = 0u64;
    if let Ok(rd) = fs::read_dir(pkg_dir) {
        for entry in rd.flatten() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str == "subpkg_engine"
                || name_str == "subpkg_data"
                || name_str == "node_modules"
                || name_str == ".git"
            {
                continue;
            }
            let p = entry.path();
            main_bytes = main_bytes.saturating_add(if p.is_dir() {
                dir_size(&p)
            } else {
                entry.metadata().map(|m| m.len()).unwrap_or(0)
            });
        }
    }
    let engine_bytes = dir_size(&pkg_dir.join("subpkg_engine"));
    let data_bytes = dir_size(&pkg_dir.join("subpkg_data"));
    let total_bytes = main_bytes
        .saturating_add(engine_bytes)
        .saturating_add(data_bytes);

    if main_bytes > MAIN_PKG_LIMIT {
        errors.push(format!(
            "主包体积 {:.2} MiB 超过微信红线 4.00 MiB",
            main_bytes as f64 / MIB
        ));
    } else {
        passed.push(format!(
            "主包体积 {:.2} MiB / 4.00 MiB",
            main_bytes as f64 / MIB
        ));
    }
    if engine_bytes > SUB_DATA_LIMIT {
        warnings.push(format!(
            "subpkg_engine 体积 {:.2} MiB（普通分包不限 4MiB，但需关注首启增量）",
            engine_bytes as f64 / MIB
        ));
    } else {
        passed.push(format!(
            "subpkg_engine 体积 {:.2} MiB",
            engine_bytes as f64 / MIB
        ));
    }
    if data_bytes > SUB_DATA_LIMIT {
        errors.push(format!(
            "subpkg_data 体积 {:.2} MiB 超过微信红线 4.00 MiB",
            data_bytes as f64 / MIB
        ));
    } else {
        passed.push(format!(
            "subpkg_data 体积 {:.2} MiB / 4.00 MiB",
            data_bytes as f64 / MIB
        ));
    }
    if total_bytes > TOTAL_PKG_LIMIT {
        errors.push(format!(
            "代码包总计 {:.2} MiB 超过微信上限 30.00 MiB",
            total_bytes as f64 / MIB
        ));
    } else {
        passed.push(format!(
            "代码包总计 {:.2} MiB / 30.00 MiB",
            total_bytes as f64 / MIB
        ));
    }

    // 5. WASM check
    let wasm_path = pkg_dir.join("subpkg_engine/godot.wasm.br");
    let wasm_report = if wasm_path.exists() {
        match verify_wasm_file(&wasm_path, game, None, expect_offline, prod_mode, prod_mode) {
            Ok(rep) => {
                if rep.ok() {
                    passed.push(format!(
                        "WASM 校验通过 (game={game}, raw={:.2} MiB)",
                        rep.raw_bytes as f64 / MIB
                    ));
                } else {
                    for e in &rep.errors {
                        errors.push(format!("WASM: {e}"));
                    }
                }
                for w in &rep.warnings {
                    warnings.push(format!("WASM: {w}"));
                }
                Some(rep)
            }
            Err(e) => {
                errors.push(format!("WASM 校验异常: {e}"));
                None
            }
        }
    } else {
        None
    };

    // 5b. Unreplaced placeholder check
    if let Ok(gjs) = fs::read_to_string(pkg_dir.join("game.js")) {
        for ph in [
            "'__ANALYTICS_ENDPOINT__'",
            "'__BI_WRITE_KEY__'",
            "'__PKG_VERSION__'",
        ] {
            if gjs.contains(ph) {
                if prod_mode {
                    errors.push(format!("game.js 仍残留未替换占位符 {ph}"));
                } else {
                    warnings.push(format!("dev 壳 game.js 含未注入占位符 {ph}（正式 CI 发版须替换）"));
                }
            }
        }
        if hot_mode && gjs.contains("__PCK_GAME__") {
            errors.push("热更模式但 game.js 仍残留 __PCK_GAME__ 占位符".to_string());
        }
    }

    // 6 & 7. PCK & hot-update manifest
    let mut hot_pck_bytes = 0u64;
    let mut hot_manifest_ok = None;
    let pck_target = if hot_mode {
        hotupdate_dir.map(|d| d.join("index.bin.br"))
    } else {
        Some(pkg_dir.join("subpkg_data/index.bin.br"))
    };

    let pck_report = if let Some(ref pck_path) = pck_target {
        if pck_path.exists() {
            if hot_mode {
                hot_pck_bytes = fs::metadata(pck_path).map(|m| m.len()).unwrap_or(0);
            }
            match verify_pck_file(pck_path, None, None) {
                Ok(rep) => {
                    if rep.ok() {
                        passed.push(format!(
                            "PCK 校验通过 (GDPC format-3, {} 条目, raw={:.2} MiB)",
                            rep.entry_count,
                            rep.raw_bytes as f64 / MIB
                        ));
                    } else {
                        for e in &rep.errors {
                            errors.push(format!("PCK: {e}"));
                        }
                    }
                    Some(rep)
                }
                Err(e) => {
                    errors.push(format!("PCK 校验异常: {e}"));
                    None
                }
            }
        } else if hot_mode {
            errors.push(format!("热更模式缺少 {}", pck_path.display()));
            None
        } else {
            None
        }
    } else {
        warnings.push("当前为热更模式（subpkg_data 无 index.bin.br）且未传 --hotupdate-dir，跳过热更 PCK/manifest 核验".to_string());
        None
    };

    if hot_mode
        && let Some(hdir) = hotupdate_dir
    {
        let mf_path = hdir.join("manifest.json");
        let br_path = hdir.join("index.bin.br");
        if !mf_path.is_file() || !br_path.is_file() {
            errors.push("热更目录缺少 manifest.json 或 index.bin.br".to_string());
            hot_manifest_ok = Some(false);
        } else if let (Ok(mf_str), Ok(br_bytes)) =
            (fs::read_to_string(&mf_path), fs::read(&br_path))
        {
            match serde_json::from_str::<Value>(&mf_str) {
                Ok(m) => {
                    let mut mok = true;
                    let sz = m.get("size").and_then(Value::as_u64).unwrap_or(0);
                    let crc_exp = m
                        .get("crc32")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let url = m.get("url").and_then(Value::as_str).unwrap_or("");
                    if sz != br_bytes.len() as u64 {
                        errors.push(format!(
                            "热更 manifest.size ({sz}) != 实际 index.bin.br ({})",
                            br_bytes.len()
                        ));
                        mok = false;
                    }
                    let crc_act = format!("{:08x}", crc32fast::hash(&br_bytes));
                    if crc_exp != crc_act {
                        errors.push(format!(
                            "热更 manifest.crc32 ({crc_exp}) != 实际 ({crc_act})"
                        ));
                        mok = false;
                    }
                    if !url.contains("/pck/") {
                        errors.push(format!("热更 manifest.url 非 /pck/ 路径: {url}"));
                        mok = false;
                    }
                    if (m.get("raw_crc32").is_some() || m.get("raw_size").is_some())
                        && let Ok((_, raw_buf)) = read_maybe_brotli(&br_path)
                    {
                        let raw_sz = m.get("raw_size").and_then(Value::as_u64).unwrap_or(0);
                        let raw_crc_exp = m
                            .get("raw_crc32")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        let raw_crc_act = format!("{:08x}", crc32fast::hash(&raw_buf));
                        if raw_sz != raw_buf.len() as u64 || raw_crc_exp != raw_crc_act {
                            errors.push("热更 manifest raw_size/raw_crc32 与解压后 PCK 不一致".to_string());
                            mok = false;
                        }
                    }
                    if mok {
                        passed.push(format!(
                            "热更 manifest 核验通过 (size={} B, crc32={crc_act})",
                            br_bytes.len()
                        ));
                    }
                    hot_manifest_ok = Some(mok);
                }
                Err(e) => {
                    errors.push(format!("热更 manifest.json 解析失败: {e}"));
                    hot_manifest_ok = Some(false);
                }
            }
        }
    }

    let first_launch_bytes = total_bytes.saturating_add(hot_pck_bytes);
    let first_launch_mib = first_launch_bytes as f64 / MIB;
    if first_launch_mib > budget_mib {
        warnings.push(format!(
            "首启总下载 {first_launch_mib:.2} MiB 超过参考预算 {budget_mib:.2} MiB"
        ));
    } else {
        passed.push(format!(
            "首启总下载 {first_launch_mib:.2} MiB / 预算 {budget_mib:.2} MiB"
        ));
    }

    Ok(PackageVerifyReport {
        pkg_dir: pkg_dir.display().to_string(),
        platform,
        platform_label: platform.label().to_string(),
        bridge_architecture: platform.bridge_note().to_string(),
        game: game.to_string(),
        prod_mode,
        hot_update_mode: hot_mode,
        checked_js_files: scan_files.len(),
        checked_requires,
        subpackages,
        sizes: PackageSizes {
            main_bytes,
            main_mib: (main_bytes as f64 / MIB * 100.0).round() / 100.0,
            engine_bytes,
            engine_mib: (engine_bytes as f64 / MIB * 100.0).round() / 100.0,
            data_bytes,
            data_mib: (data_bytes as f64 / MIB * 100.0).round() / 100.0,
            total_bytes,
            total_mib: (total_bytes as f64 / MIB * 100.0).round() / 100.0,
            hot_pck_bytes,
            first_launch_bytes,
            first_launch_mib: (first_launch_mib * 100.0).round() / 100.0,
            first_launch_budget_mib: budget_mib,
        },
        wasm: wasm_report,
        pck: pck_report,
        hot_manifest_ok,
        passed_checks: passed,
        warnings,
        errors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_relative_requires_ignoring_comments() {
        let src = r#"
            // require('./ignored_line.js')
            /* require('./ignored_block.js') */
            const a = require('./js/wx-monolith-env');
            const b = require("../vendor/brotli/decompress.js");
            const c = require('fs');
            obj.require('./not_global.js');
        "#;
        let reqs = collect_relative_requires(src);
        assert_eq!(
            reqs,
            vec![
                "./js/wx-monolith-env".to_string(),
                "../vendor/brotli/decompress.js".to_string()
            ]
        );
    }
}
