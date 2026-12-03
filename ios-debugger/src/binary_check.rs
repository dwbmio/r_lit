//! iOS binary (`.a` / Mach-O executable / `.xcarchive`) and Godot GDPC PCK verification.

use crate::error::{Error, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const CLEAN_BINARY_MARKER: &[u8] = b"ARCRATE_PROD_CLEAN=1";
pub const OFFLINE_ONLY_MARKER: &[u8] = b"ARCRATE_OFFLINE_ONLY=1";
pub const FORBIDDEN_BINARY_MARKERS: &[&[u8]] = &[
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

pub const GODOT_DEV_TOUCH_DRIVER_MARKER: &[u8] = b"DevTouchDriver";
pub const DEV_TOOLS_MARKER: &[u8] = b"ARCRATE_DEV_TOOLS=1";

#[derive(Debug, Clone, Serialize)]
pub struct BinaryVerifyReport {
    pub path: String,
    pub resolved_binary: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub file_info: String,
    pub is_arm64: bool,
    pub linked_frameworks: Vec<String>,
    pub missing_frameworks: Vec<String>,
    pub prod_clean: bool,
    pub offline_only: bool,
    pub dev_tool_markers: Vec<String>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl BinaryVerifyReport {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

pub fn bytes_contains(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

pub fn scan_prod_clean_markers(data: &[u8]) -> (bool, bool, Vec<String>) {
    let prod_clean = bytes_contains(data, CLEAN_BINARY_MARKER);
    let offline_only = bytes_contains(data, OFFLINE_ONLY_MARKER);
    let dev_tools: Vec<String> = FORBIDDEN_BINARY_MARKERS
        .iter()
        .filter(|m| bytes_contains(data, m))
        .map(|m| String::from_utf8_lossy(m).to_string())
        .collect();
    (prod_clean, offline_only, dev_tools)
}

/// Godot Only 门禁检查：核验 `.app` / `.xcarchive` / Mach-O 是否已编入 `dev-tools` 与 `DevTouchDriver`，
/// 且不含 `ARCRATE_PROD_CLEAN=1`（正式发布包已物理剥离模拟点击驱动）。
pub fn check_godot_dev_touch_capable(path: &Path) -> Result<(bool, Vec<String>)> {
    let resolved = resolve_ios_binary(path)?;
    let data = fs::read(&resolved)?;
    let has_prod_clean = bytes_contains(&data, CLEAN_BINARY_MARKER);
    let has_dev_tools = bytes_contains(&data, DEV_TOOLS_MARKER);
    let has_touch_driver = bytes_contains(&data, GODOT_DEV_TOUCH_DRIVER_MARKER);

    let mut errors = Vec::new();
    if has_prod_clean {
        errors.push(format!(
            "[Godot Only 门禁拦截] {} 包含 ARCRATE_PROD_CLEAN=1（正式发布包已物理剥离 dev-tools / DevTouchDriver），严禁在 prod 包上启用 --touch-script；请使用 --features dev-tools 编译开发包后再压测",
            resolved.display()
        ));
    }
    if !has_dev_tools || !has_touch_driver {
        errors.push(format!(
            "[Godot Only 门禁拦截] {} 未编入 Godot dev-tools 触摸驱动（ARCRATE_DEV_TOOLS=1={}, DevTouchDriver={}）；--touch-script 仅适用于启用 dev-tools 的 Godot 引擎构建，其他引擎/平台请按对应平台调试器执行",
            resolved.display(),
            has_dev_tools,
            has_touch_driver
        ));
    }
    Ok((errors.is_empty(), errors))
}

/// Resolve an `.xcarchive` or `.app` directory down to its main Mach-O executable,
/// or return the file itself for `.a` / raw Mach-O binaries.
pub fn resolve_ios_binary(path: &Path) -> Result<PathBuf> {
    if !path.exists() {
        return Err(Error::Input(format!("二进制或归档路径不存在: {}", path.display())));
    }
    if path.is_file() {
        return Ok(path.to_path_buf());
    }
    // .xcarchive -> Products/Applications/*.app
    let apps_dir = path.join("Products/Applications");
    let app_bundle = if apps_dir.is_dir() {
        fs::read_dir(&apps_dir)?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .find(|p| p.extension().and_then(|s| s.to_str()) == Some("app"))
            .ok_or_else(|| {
                Error::Input(format!("xcarchive 内未找到 .app: {}", apps_dir.display()))
            })?
    } else if path.extension().and_then(|s| s.to_str()) == Some("app") {
        path.to_path_buf()
    } else {
        return Err(Error::Input(format!(
            "目录不是 .app 或 .xcarchive: {}",
            path.display()
        )));
    };

    let info_plist = app_bundle.join("Info.plist");
    let val = plist::Value::from_file(&info_plist).map_err(|e| {
        Error::Input(format!("读取 {} 失败: {e}", info_plist.display()))
    })?;
    let exe_name = val
        .as_dictionary()
        .and_then(|d| d.get("CFBundleExecutable"))
        .and_then(|v| v.as_string())
        .ok_or_else(|| {
            Error::Input(format!("{} 缺少 CFBundleExecutable", info_plist.display()))
        })?;
    let bin = app_bundle.join(exe_name);
    if !bin.is_file() {
        return Err(Error::Input(format!("主可执行文件不存在: {}", bin.display())));
    }
    Ok(bin)
}

pub fn verify_binary(
    path: &Path,
    require_frameworks: &[String],
    expect_prod_clean: bool,
    forbid_dev_tools: bool,
    expect_offline: bool,
) -> Result<BinaryVerifyReport> {
    let resolved = resolve_ios_binary(path)?;
    let data = fs::read(&resolved)?;
    let size_bytes = data.len() as u64;
    let sha256 = sha256_hex(&data);
    let (prod_clean, offline_only, dev_tool_markers) = scan_prod_clean_markers(&data);

    let file_info = Command::new("file")
        .arg(&resolved)
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();

    let is_static_lib = resolved.extension().and_then(|s| s.to_str()) == Some("a");
    let is_arm64 = if is_static_lib {
        // `file` on a static archive reports `current ar archive`; check via `lipo -info`
        let lipo = Command::new("lipo")
            .args(["-info"])
            .arg(&resolved)
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        lipo.contains("arm64") || file_info.contains("arm64")
    } else {
        file_info.contains("arm64")
    };

    let mut linked_frameworks = Vec::new();
    let mut missing_frameworks = Vec::new();
    if !is_static_lib {
        if let Ok(out) = Command::new("otool").arg("-L").arg(&resolved).output() {
            let txt = String::from_utf8_lossy(&out.stdout);
            for line in txt.lines().skip(1) {
                let trimmed = line.trim();
                if let Some(idx) = trimmed.find(".framework/") {
                    let before = &trimmed[..idx];
                    if let Some(name) = before.rsplit('/').next()
                        && !linked_frameworks.iter().any(|x| x == name) {
                            linked_frameworks.push(name.to_string());
                        }
                }
            }
        }
        for req in require_frameworks {
            if !linked_frameworks.iter().any(|f| f == req) {
                missing_frameworks.push(req.clone());
            }
        }
    }

    let mut errors = Vec::new();
    let mut warnings = Vec::new();

    if !is_arm64 {
        errors.push(format!("目标二进制不含 arm64 架构 ({file_info})"));
    }
    if !missing_frameworks.is_empty() {
        errors.push(format!(
            "Mach-O 未链接必需系统 Framework: {}",
            missing_frameworks.join(", ")
        ));
    } else if is_static_lib && !require_frameworks.is_empty() {
        warnings.push("输入为静态库 (.a)，跳过 otool -L framework 链接检查（请在 .app/.xcarchive/.ipa 阶段核验）".to_string());
    }
    if expect_prod_clean && !prod_clean {
        errors.push("未找到正式纯净编译标记 ARCRATE_PROD_CLEAN=1".to_string());
    }
    if forbid_dev_tools && !dev_tool_markers.is_empty() {
        errors.push(format!(
            "prod 二进制严禁包含调试标记/类名: {}",
            dev_tool_markers.join(", ")
        ));
    }
    if expect_offline && !offline_only {
        errors.push("未找到离线锁定编译标记 ARCRATE_OFFLINE_ONLY=1".to_string());
    }

    Ok(BinaryVerifyReport {
        path: path.display().to_string(),
        resolved_binary: resolved.display().to_string(),
        size_bytes,
        sha256,
        file_info,
        is_arm64,
        linked_frameworks,
        missing_frameworks,
        prod_clean,
        offline_only,
        dev_tool_markers,
        errors,
        warnings,
    })
}

/// Extract a file by suffix from Godot 4 GDPC PCK bytes (supports format-2 and format-3).
pub fn extract_pck_file(pck: &[u8], target_suffix: &str) -> Option<Vec<u8>> {
    if pck.len() < 40 || &pck[..4] != b"GDPC" {
        return None;
    }
    let read_u32 = |off: usize| -> Option<u32> {
        let b: [u8; 4] = pck.get(off..off + 4)?.try_into().ok()?;
        Some(u32::from_le_bytes(b))
    };
    let read_u64 = |off: usize| -> Option<u64> {
        let b: [u8; 8] = pck.get(off..off + 8)?.try_into().ok()?;
        Some(u64::from_le_bytes(b))
    };
    let pack_format = read_u32(4)?;
    let file_base = read_u64(24)?;
    let dir_off = if pack_format >= 3 {
        read_u64(32)?
    } else {
        read_u32(32)? as u64
    };
    if dir_off < 64 || dir_off as usize >= pck.len().saturating_sub(4) {
        return None;
    }
    let file_count = read_u32(dir_off as usize)? as usize;
    if file_count == 0 || file_count > 200_000 {
        return None;
    }
    let mut off = dir_off as usize + 4;
    for _ in 0..file_count {
        let slen = read_u32(off)? as usize;
        off += 4;
        if slen > 4096 || off + slen + 36 > pck.len() {
            break;
        }
        let rel = String::from_utf8_lossy(&pck[off..off + slen])
            .trim_end_matches('\0')
            .to_string();
        off += slen;
        let foff = read_u64(off)?;
        let fsize = read_u64(off + 8)?;
        off += 36;
        if rel == target_suffix || rel.ends_with(&format!("/{target_suffix}")) {
            let abs_off = if pack_format >= 3 && file_base > 0 {
                file_base.saturating_add(foff)
            } else {
                foff
            } as usize;
            let len = fsize as usize;
            if let Some(slice) = pck.get(abs_off..abs_off.saturating_add(len)) {
                return Some(slice.to_vec());
            }
            if let Some(slice) = pck.get(foff as usize..(foff as usize).saturating_add(len)) {
                return Some(slice.to_vec());
            }
        }
    }
    None
}
