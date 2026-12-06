//! WASM binary verification (`.wasm` / `.wasm.br` native Brotli decompression, game marker,
//! production cleanliness, and WASM Memory section inspection).

use crate::error::{Error, Result};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::Path;

pub const DEV_TOOL_MARKERS: &[&str] = &[
    "ARCRATE_DEV_TOOLS=1",
    "MJDebugHud",
    "MJDevComponent",
    "MJPerfOverlay",
    "MJNetOverlay",
    "PerfDumpTimer",
    "DrawAuditTimer",
];

#[derive(Debug, Clone, Serialize)]
pub struct WasmMemoryInfo {
    pub initial_pages: u32,
    pub initial_mib: f64,
    pub max_pages: Option<u32>,
    pub max_mib: Option<f64>,
    pub growable: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct WasmVerifyReport {
    pub file: String,
    pub compressed_bytes: u64,
    pub raw_bytes: u64,
    pub is_valid_wasm_magic: bool,
    pub expected_game: String,
    pub expected_markers: Vec<String>,
    pub marker_matched: bool,
    pub detected_games: BTreeMap<String, bool>,
    pub offline_only: bool,
    pub prod_clean: bool,
    pub dev_tool_markers: Vec<String>,
    pub memory: Option<WasmMemoryInfo>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl WasmVerifyReport {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

pub fn game_markers(game: &str) -> Option<&'static [&'static str]> {
    match game {
        "tung" => Some(&["inner_game_tung"]),
        "racing" => Some(&["inner_game_racing"]),
        "down100" => Some(&["inner_game_down100"]),
        "emoji" => Some(&["inner_game_emoji"]),
        "classroom" => Some(&["inner_game_classroom"]),
        "zuma" => Some(&["inner_game_zuma"]),
        "busy-bus" => Some(&["inner_game"]),
        _ => None,
    }
}

pub fn all_known_games() -> &'static [&'static str] {
    &[
        "tung",
        "racing",
        "down100",
        "emoji",
        "classroom",
        "zuma",
        "busy-bus",
    ]
}

/// Decompress `.br` via native Rust Brotli, or return raw file bytes as-is.
pub fn read_maybe_brotli(path: &Path) -> Result<(u64, Vec<u8>)> {
    let raw_disk =
        fs::read(path).map_err(|e| Error::Input(format!("读取文件失败 {}: {e}", path.display())))?;
    let disk_len = raw_disk.len() as u64;
    let is_br = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.eq_ignore_ascii_case("br"))
        .unwrap_or(false);
    if !is_br {
        return Ok((disk_len, raw_disk));
    }
    let mut decoder = brotli_decompressor::Decompressor::new(raw_disk.as_slice(), 65536);
    let mut out = Vec::with_capacity(raw_disk.len().saturating_mul(3));
    decoder
        .read_to_end(&mut out)
        .map_err(|e| Error::Input(format!("Brotli 解压失败 {}: {e}", path.display())))?;
    Ok((disk_len, out))
}

pub fn bytes_contains(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    if needle.len() > haystack.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn read_uleb128(data: &[u8], pos: &mut usize) -> Option<u32> {
    let mut result: u32 = 0;
    let mut shift = 0u32;
    while *pos < data.len() {
        let byte = data[*pos];
        *pos += 1;
        result |= ((byte & 0x7f) as u32) << shift;
        if (byte & 0x80) == 0 {
            return Some(result);
        }
        shift += 7;
        if shift >= 35 {
            return None;
        }
    }
    None
}

/// Parse WASM Memory Section (id=5) or imported memory limits in Import Section (id=2).
pub fn parse_wasm_memory_section(wasm: &[u8]) -> Option<WasmMemoryInfo> {
    if wasm.len() < 8 || &wasm[0..4] != b"\0asm" {
        return None;
    }
    let mut pos = 8usize;
    while pos < wasm.len() {
        let section_id = wasm[pos];
        pos += 1;
        let sec_len = read_uleb128(wasm, &mut pos)? as usize;
        if pos + sec_len > wasm.len() {
            break;
        }
        let sec_end = pos + sec_len;
        if section_id == 5 {
            let count = read_uleb128(wasm, &mut pos)?;
            if count >= 1 && pos < sec_end {
                let flags = wasm[pos];
                pos += 1;
                let init = read_uleb128(wasm, &mut pos)?;
                let has_max = (flags & 0x01) != 0;
                let max = if has_max {
                    read_uleb128(wasm, &mut pos)
                } else {
                    None
                };
                return Some(WasmMemoryInfo {
                    initial_pages: init,
                    initial_mib: (init as f64) * 65536.0 / (1024.0 * 1024.0),
                    max_pages: max,
                    max_mib: max.map(|m| (m as f64) * 65536.0 / (1024.0 * 1024.0)),
                    growable: has_max || flags == 0,
                });
            }
        } else if section_id == 2 {
            let count = read_uleb128(wasm, &mut pos)?;
            for _ in 0..count {
                if pos >= sec_end {
                    break;
                }
                let mod_len = read_uleb128(wasm, &mut pos)? as usize;
                pos = pos.saturating_add(mod_len);
                let name_len = read_uleb128(wasm, &mut pos)? as usize;
                pos = pos.saturating_add(name_len);
                if pos >= sec_end {
                    break;
                }
                let kind = wasm[pos];
                pos += 1;
                match kind {
                    0x00 => {
                        let _ = read_uleb128(wasm, &mut pos);
                    }
                    0x01 => {
                        pos = pos.saturating_add(1);
                        let f = *wasm.get(pos)?;
                        pos += 1;
                        let _ = read_uleb128(wasm, &mut pos);
                        if (f & 0x01) != 0 {
                            let _ = read_uleb128(wasm, &mut pos);
                        }
                    }
                    0x02 => {
                        let flags = *wasm.get(pos)?;
                        pos += 1;
                        let init = read_uleb128(wasm, &mut pos)?;
                        let has_max = (flags & 0x01) != 0;
                        let max = if has_max {
                            read_uleb128(wasm, &mut pos)
                        } else {
                            None
                        };
                        return Some(WasmMemoryInfo {
                            initial_pages: init,
                            initial_mib: (init as f64) * 65536.0 / (1024.0 * 1024.0),
                            max_pages: max,
                            max_mib: max.map(|m| (m as f64) * 65536.0 / (1024.0 * 1024.0)),
                            growable: has_max || flags == 0,
                        });
                    }
                    0x03 => {
                        pos = pos.saturating_add(2);
                    }
                    _ => break,
                }
            }
        }
        pos = sec_end;
    }
    None
}

pub fn verify_wasm_file(
    path: &Path,
    game: &str,
    custom_marker: Option<&str>,
    expect_offline: bool,
    forbid_dev_tools: bool,
    expect_prod_clean: bool,
) -> Result<WasmVerifyReport> {
    let expected_markers: Vec<String> =
        if let Some(m) = custom_marker.filter(|s| !s.trim().is_empty()) {
            vec![m.trim().to_string()]
        } else if let Some(ms) = game_markers(game) {
            ms.iter().map(|s| (*s).to_string()).collect()
        } else {
            return Err(Error::Usage(format!(
                "未知游戏标识 `{game}`（内置支持：{}，或通过 --marker 指定自定义标识）",
                all_known_games().join(", ")
            )));
        };

    let (disk_len, raw) = read_maybe_brotli(path)?;
    let is_valid_wasm_magic = raw.len() >= 8 && &raw[0..4] == b"\0asm";

    let mut detected_games = BTreeMap::new();
    for g in all_known_games() {
        let hit = game_markers(g)
            .map(|ms| ms.iter().any(|m| bytes_contains(&raw, m.as_bytes())))
            .unwrap_or(false);
        detected_games.insert((*g).to_string(), hit);
    }

    let marker_matched = expected_markers
        .iter()
        .any(|m| bytes_contains(&raw, m.as_bytes()));
    let offline_only = bytes_contains(&raw, b"ARCRATE_OFFLINE_ONLY=1");
    let prod_clean = bytes_contains(&raw, b"ARCRATE_PROD_CLEAN=1");
    let dev_tool_markers: Vec<String> = DEV_TOOL_MARKERS
        .iter()
        .filter(|m| bytes_contains(&raw, m.as_bytes()))
        .map(|s| (*s).to_string())
        .collect();
    let memory = parse_wasm_memory_section(&raw);

    let mut errors = Vec::new();
    let mut warnings = Vec::new();

    if !is_valid_wasm_magic {
        errors.push("解压后头部不是合法 WebAssembly 魔数 (\\0asm)".to_string());
    }
    if !marker_matched {
        errors.push(format!(
            "WASM 不含目标游戏 `{game}` 的标识 [{}] — 请核对模板编译参数 GAME_CHOICE={game}",
            expected_markers.join("|")
        ));
    }
    if expect_offline && !offline_only {
        errors.push("要求 --expect-offline 但 WASM 未含 ARCRATE_OFFLINE_ONLY=1".to_string());
    }
    if forbid_dev_tools && !dev_tool_markers.is_empty() {
        errors.push(format!(
            "禁止 --forbid-dev-tools 但 WASM 仍含调试符号: {}",
            dev_tool_markers.join(", ")
        ));
    }
    if expect_prod_clean && !prod_clean {
        errors.push("要求 --expect-prod-clean 但 WASM 未含 ARCRATE_PROD_CLEAN=1".to_string());
    }
    if let Some(ref mem) = memory
        && let Some(max_mib) = mem.max_mib
        && max_mib >= 1024.0
    {
        warnings.push(format!(
            "WASM memory 声明上限 {max_mib:.0} MiB（初值 {:.0} MiB），高于低端安卓/iOS 微信小游戏内存 kill 线，真机验收必须跑 probe-mem 观察堆峰值",
            mem.initial_mib
        ));
    }

    Ok(WasmVerifyReport {
        file: path.display().to_string(),
        compressed_bytes: disk_len,
        raw_bytes: raw.len() as u64,
        is_valid_wasm_magic,
        expected_game: game.to_string(),
        expected_markers,
        marker_matched,
        detected_games,
        offline_only,
        prod_clean,
        dev_tool_markers,
        memory,
        errors,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wasm_memory_section_limits() {
        let bytes: Vec<u8> = vec![
            0x00, b'a', b's', b'm', 0x01, 0x00, 0x00, 0x00, 0x05, 0x07, 0x01, 0x01, 0x80, 0x04,
            0x80, 0x80, 0x02,
        ];
        let mem = parse_wasm_memory_section(&bytes).expect("memory section");
        assert_eq!(mem.initial_pages, 512);
        assert_eq!(mem.max_pages, Some(32768));
        assert!((mem.initial_mib - 32.0).abs() < 0.01);
        assert!((mem.max_mib.unwrap_or(0.0) - 2048.0).abs() < 0.01);
    }
}
