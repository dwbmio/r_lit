//! Godot PCK (`index.pck` / `index.bin.br`) verification:
//! GDPC magic, format-3, valid dirOff, zero `rust.gdextension` entries or active references.

use crate::error::Result;
use crate::wasm_check::{bytes_contains, read_maybe_brotli};
use serde::Serialize;
use std::path::Path;

const MIB: f64 = 1024.0 * 1024.0;

#[derive(Debug, Clone)]
pub struct PckEntry {
    pub path: String,
    pub foff: u64,
    pub fsize: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PckVerifyReport {
    pub file: String,
    pub compressed_bytes: u64,
    pub raw_bytes: u64,
    pub magic: String,
    pub pack_format: u32,
    pub dir_offset: u64,
    pub entry_count: usize,
    pub has_rust_gdextension_entry: bool,
    pub has_active_gdextension_ref: bool,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl PckVerifyReport {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

fn read_u32_le(buf: &[u8], off: usize) -> Option<u32> {
    let b: [u8; 4] = buf.get(off..off + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(b))
}

fn read_u64_le(buf: &[u8], off: usize) -> Option<u64> {
    let b: [u8; 8] = buf.get(off..off + 8)?.try_into().ok()?;
    Some(u64::from_le_bytes(b))
}

pub fn parse_pck_entries(buf: &[u8]) -> Option<(u32, u64, Vec<PckEntry>)> {
    if buf.len() < 40 {
        return None;
    }
    if read_u32_le(buf, 0)? != 0x4350_4447 {
        return None;
    }
    let pack_format = read_u32_le(buf, 4)?;
    let dir_off = if pack_format >= 3 {
        read_u64_le(buf, 32)?
    } else {
        read_u32_le(buf, 32)? as u64
    };
    if dir_off <= 64 || dir_off as usize >= buf.len().saturating_sub(12) {
        return None;
    }
    let mut off = dir_off as usize;
    let fc = read_u32_le(buf, off)? as usize;
    off += 4;
    if fc == 0 || fc > 200_000 {
        return None;
    }
    let mut entries = Vec::with_capacity(fc.min(4096));
    for _ in 0..fc {
        if off + 4 > buf.len() {
            break;
        }
        let slen = read_u32_le(buf, off)? as usize;
        off += 4;
        if slen > 4096 || off + slen > buf.len() {
            break;
        }
        let path_str = String::from_utf8_lossy(&buf[off..off + slen])
            .trim_end_matches('\0')
            .to_string();
        off += slen;
        let foff = read_u64_le(buf, off)?;
        off += 8;
        let fsize = read_u64_le(buf, off)?;
        off += 8;
        off = off.saturating_add(20);
        entries.push(PckEntry {
            path: path_str,
            foff,
            fsize,
        });
    }
    Some((pack_format, dir_off, entries))
}

fn has_active_gdextension_ref(buf: &[u8], entries: &[PckEntry]) -> bool {
    let Some(proj) = entries.iter().find(|e| e.path == "project.binary") else {
        return false;
    };
    let start = proj.foff as usize;
    let end = start.saturating_add(proj.fsize as usize);
    let Some(data) = buf.get(start..end) else {
        return false;
    };
    let first = b"\x16\x00\x00\x00res://rust.gdextension";
    let second = b"res://rust.gdextension\n";
    let Some(idx) = data.windows(first.len()).position(|w| w == first) else {
        return false;
    };
    let mut cursor = idx + first.len();
    while cursor < data.len() && data[cursor] == 0 {
        cursor += 1;
    }
    data.get(cursor..cursor + second.len())
        .map(|s| s == second)
        .unwrap_or(false)
}

pub fn check_pck_bytes(
    file_label: &str,
    compressed_bytes: u64,
    buf: &[u8],
    max_br_mib: Option<f64>,
    max_raw_mib: Option<f64>,
) -> PckVerifyReport {
    let mut errors = Vec::new();
    let warnings = Vec::new();
    let raw_bytes = buf.len() as u64;

    if buf.len() < 40 {
        errors.push(format!("文件太小 ({raw_bytes} B)，不是合法 Godot PCK"));
        return PckVerifyReport {
            file: file_label.to_string(),
            compressed_bytes,
            raw_bytes,
            magic: String::new(),
            pack_format: 0,
            dir_offset: 0,
            entry_count: 0,
            has_rust_gdextension_entry: false,
            has_active_gdextension_ref: false,
            errors,
            warnings,
        };
    }

    let magic = String::from_utf8_lossy(&buf[0..4]).to_string();
    if magic != "GDPC" {
        errors.push(format!("magic={magic:?}（期望 \"GDPC\"）"));
    }
    let pack_format = read_u32_le(buf, 4).unwrap_or(0);
    if pack_format != 3 {
        errors.push(format!(
            "packFormat={pack_format}（期望 3；format-2 说明导出 editor 版本过旧，微信壳解析器仅支持 Godot 4.6 format-3）"
        ));
    }
    let dir_offset = read_u64_le(buf, 32).unwrap_or(0);
    if dir_offset == 0 {
        errors.push("dirOff@32=0（期望 >0）".to_string());
    }

    let mut entry_count = 0usize;
    let mut has_rust_entry = false;
    let mut has_active_ref = false;

    if let Some((_, _, entries)) = parse_pck_entries(buf) {
        entry_count = entries.len();
        has_rust_entry = entries
            .iter()
            .any(|e| e.path == "rust.gdextension" || e.path.ends_with("/rust.gdextension"));
        if has_rust_entry {
            errors.push("directory 含 rust.gdextension entry — 运行时会触发 dlink 崩溃，请先 strip 剔除".to_string());
        }
        has_active_ref = has_active_gdextension_ref(buf, &entries);
        if has_active_ref {
            errors.push("project.binary 含未清理的活性 res://rust.gdextension 引用 — 禁止出货".to_string());
        }
    } else if errors.is_empty() {
        if bytes_contains(buf, b"rust.gdextension") {
            errors.push("无法解析 PCK directory，且二进制中出现 rust.gdextension 字节".to_string());
        } else {
            errors.push("无法解析 PCK directory 表".to_string());
        }
    }

    if let Some(lim) = max_br_mib {
        let mib = (compressed_bytes as f64) / MIB;
        if mib > lim {
            errors.push(format!(
                "压缩后 PCK 体积 {mib:.2} MiB 超过预算上限 {lim:.2} MiB"
            ));
        }
    }
    if let Some(lim) = max_raw_mib {
        let mib = (raw_bytes as f64) / MIB;
        if mib > lim {
            errors.push(format!(
                "解压后 PCK 体积 {mib:.2} MiB 超过 MEMFS 预算上限 {lim:.2} MiB"
            ));
        }
    }

    PckVerifyReport {
        file: file_label.to_string(),
        compressed_bytes,
        raw_bytes,
        magic,
        pack_format,
        dir_offset,
        entry_count,
        has_rust_gdextension_entry: has_rust_entry,
        has_active_gdextension_ref: has_active_ref,
        errors,
        warnings,
    }
}

pub fn verify_pck_file(
    path: &Path,
    max_br_mib: Option<f64>,
    max_raw_mib: Option<f64>,
) -> Result<PckVerifyReport> {
    let (disk_len, raw) = read_maybe_brotli(path)?;
    Ok(check_pck_bytes(
        &path.display().to_string(),
        disk_len,
        &raw,
        max_br_mib,
        max_raw_mib,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_fake_pck(entry_path: &str) -> Vec<u8> {
        let mut buf = vec![0u8; 96];
        buf[0..4].copy_from_slice(b"GDPC");
        buf[4..8].copy_from_slice(&3u32.to_le_bytes());
        let dir_off = 96u64;
        buf[32..40].copy_from_slice(&dir_off.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        let pb = entry_path.as_bytes();
        buf.extend_from_slice(&(pb.len() as u32).to_le_bytes());
        buf.extend_from_slice(pb);
        buf.extend_from_slice(&64u64.to_le_bytes());
        buf.extend_from_slice(&8u64.to_le_bytes());
        buf.extend_from_slice(&[0u8; 20]);
        buf
    }

    #[test]
    fn accepts_clean_format3_pck_and_rejects_gdextension() {
        let ok_pck = build_fake_pck("main.tscn");
        let rep = check_pck_bytes("ok.pck", ok_pck.len() as u64, &ok_pck, None, None);
        assert!(rep.ok(), "errors={:?}", rep.errors);
        assert_eq!(rep.entry_count, 1);

        let bad_pck = build_fake_pck("rust.gdextension");
        let rep_bad = check_pck_bytes("bad.pck", bad_pck.len() as u64, &bad_pck, None, None);
        assert!(!rep_bad.ok());
        assert!(rep_bad.has_rust_gdextension_entry);
    }
}
