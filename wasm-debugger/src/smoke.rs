//! Runtime smoke-check & real-device `[memprobe]` heap/frame-time analyzer.

use crate::error::{Error, Result};
use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::path::Path;

pub const CORE_BOOT_MARKERS: &[&str] = &[
    "subpackage ready",
    "WXWebAssembly.instantiate ok",
    "preRun: writing pck",
    "pack verify",
    "extracted PCK",
];

pub fn game_final_markers(game: &str) -> Option<&'static [&'static str]> {
    match game {
        "tung" | "racing" | "down100" | "emoji" | "busy-bus" => Some(&["======Gaming start======"]),
        "classroom" => Some(&[
            "no menu scene",
            "[Classroom] guide_level",
            "[Classroom] offline solo",
        ]),
        "zuma" => Some(&["[ZumaController][ready]", "[ZumaWorld][ready]"]),
        _ => None,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct MarkerResult {
    pub marker: String,
    pub matched: bool,
    pub sample_line: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MemProbeAnalysis {
    pub samples: usize,
    pub latest_line: Option<String>,
    pub peak_heap_mib: Option<f64>,
    pub max_grows: Option<u64>,
    pub worst_p95_ms: Option<f64>,
    pub mem_warnings: u64,
    pub verdict: String,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SmokeCheckReport {
    pub source: String,
    pub game: String,
    pub total_lines: usize,
    pub last_boot_lines: usize,
    pub error_count: usize,
    pub warn_count: usize,
    pub max_errors: usize,
    pub core_markers: Vec<MarkerResult>,
    pub final_markers: Vec<MarkerResult>,
    pub mem_probe: MemProbeAnalysis,
    pub sample_errors: Vec<String>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl SmokeCheckReport {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

fn extract_f64_after(line: &str, key: &str) -> Option<f64> {
    let idx = line.find(key)?;
    let rest = &line[idx + key.len()..];
    let num_str: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    num_str.parse::<f64>().ok()
}

fn extract_u64_after(line: &str, key: &str) -> Option<u64> {
    let idx = line.find(key)?;
    let rest = &line[idx + key.len()..];
    let num_str: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    num_str.parse::<u64>().ok()
}

pub fn analyze_memprobe_lines(lines: &[String]) -> MemProbeAnalysis {
    let mem_lines: Vec<&String> = lines.iter().filter(|l| l.contains("[memprobe]")).collect();
    if mem_lines.is_empty() {
        return MemProbeAnalysis {
            samples: 0,
            latest_line: None,
            peak_heap_mib: None,
            max_grows: None,
            worst_p95_ms: None,
            mem_warnings: 0,
            verdict: "no_data".to_string(),
            notes: vec!["日志中未捕获到 [memprobe] 输出（确认 game.js 未置 __MEMPROBE_OFF__=true 且运行超过 15s）".to_string()],
        };
    }

    let mut peak_heap: Option<f64> = None;
    let mut max_grows: Option<u64> = None;
    let mut worst_p95: Option<f64> = None;
    let mut mem_warnings = 0u64;

    for ln in &mem_lines {
        for k in ["peak=", "heapPeak=", "heap="] {
            if let Some(v) = extract_f64_after(ln, k) {
                peak_heap = Some(peak_heap.map_or(v, |cur| cur.max(v)));
            }
        }
        if let Some(g) = extract_u64_after(ln, "grows=") {
            max_grows = Some(max_grows.map_or(g, |cur| cur.max(g)));
        }
        if let Some(p) = extract_f64_after(ln, "p95=") {
            worst_p95 = Some(worst_p95.map_or(p, |cur| cur.max(p)));
        }
        if let Some(w) = extract_u64_after(ln, "warn=") {
            mem_warnings = mem_warnings.max(w);
        }
    }

    let mut notes = Vec::new();
    let mut verdict = "pass".to_string();

    if mem_warnings > 0 {
        verdict = "fail".to_string();
        notes.push(format!("触发 {mem_warnings} 次 wx.onMemoryWarning — 存在真机闪退风险"));
    }
    if let Some(pk) = peak_heap {
        if pk >= 384.0 {
            verdict = "fail".to_string();
            notes.push(format!("WASM 堆峰值 {pk:.1} MiB 逼近/超过低端安卓微信 256–512 MiB kill 线"));
        } else if pk >= 220.0 {
            if verdict == "pass" {
                verdict = "warn".to_string();
            }
            notes.push(format!("WASM 堆峰值 {pk:.1} MiB 偏高，建议低端安卓真机连打 3 局压测"));
        } else {
            notes.push(format!("WASM 堆峰值 {pk:.1} MiB 处于安全区间"));
        }
    }
    if let Some(p95) = worst_p95 {
        if p95 > 40.0 {
            if verdict == "pass" {
                verdict = "warn".to_string();
            }
            notes.push(format!("帧时间 p95 = {p95:.1} ms（> 40ms），存在偶发掉帧/卡顿"));
        } else {
            notes.push(format!("帧时间 p95 = {p95:.1} ms 流畅"));
        }
    }

    MemProbeAnalysis {
        samples: mem_lines.len(),
        latest_line: mem_lines.last().map(|s| (*s).clone()),
        peak_heap_mib: peak_heap,
        max_grows,
        worst_p95_ms: worst_p95,
        mem_warnings,
        verdict,
        notes,
    }
}

pub fn evaluate_smoke_lines(
    source: &str,
    game: &str,
    entries: &[(String, String)],
    extra_markers: &[String],
    max_errors: usize,
) -> Result<SmokeCheckReport> {
    let mut finals: Vec<String> = game_final_markers(game)
        .map(|arr| arr.iter().map(|s| (*s).to_string()).collect())
        .unwrap_or_default();
    finals.extend(extra_markers.iter().filter(|s| !s.trim().is_empty()).cloned());
    if finals.is_empty() {
        return Err(Error::Usage(format!(
            "未知游戏 `{game}` 且未指定 --extra 终点 marker"
        )));
    }

    let start_idx = entries
        .iter()
        .rposition(|(_, ln)| ln.contains("[game.js] boot"))
        .unwrap_or(0);
    let slice = &entries[start_idx..];

    let mut error_count = 0usize;
    let mut warn_count = 0usize;
    let mut sample_errors = Vec::new();
    let mut raw_lines = Vec::with_capacity(slice.len());

    for (lvl, ln) in slice {
        raw_lines.push(ln.clone());
        if lvl.eq_ignore_ascii_case("error") || ln.contains("[wx error]") {
            error_count += 1;
            if sample_errors.len() < 10 {
                sample_errors.push(ln.clone());
            }
        } else if lvl.eq_ignore_ascii_case("warn") || ln.contains("[wx warn ]") {
            warn_count += 1;
        }
    }

    let check_list = |markers: &[String]| -> Vec<MarkerResult> {
        markers
            .iter()
            .map(|m| {
                let hit = raw_lines.iter().find(|ln| ln.contains(m.as_str())).cloned();
                MarkerResult {
                    marker: m.clone(),
                    matched: hit.is_some(),
                    sample_line: hit,
                }
            })
            .collect()
    };

    let core_list: Vec<String> = CORE_BOOT_MARKERS.iter().map(|s| (*s).to_string()).collect();
    let core_markers = check_list(&core_list);
    let final_markers = check_list(&finals);
    let mem_probe = analyze_memprobe_lines(&raw_lines);

    let mut errors = Vec::new();
    let mut warnings = Vec::new();

    for r in &core_markers {
        if !r.matched {
            errors.push(format!("缺失核心启动标记: `{}`", r.marker));
        }
    }
    for r in &final_markers {
        if !r.matched {
            errors.push(format!("缺失游戏终点标记: `{}`", r.marker));
        }
    }
    if error_count > max_errors {
        errors.push(format!(
            "运行期间捕获 {error_count} 条 error（允许上限 {max_errors}）"
        ));
    }
    if mem_probe.verdict == "fail" {
        warnings.push("memprobe 告警：真机内存存在超线/onMemoryWarning 风险".to_string());
    }

    Ok(SmokeCheckReport {
        source: source.to_string(),
        game: game.to_string(),
        total_lines: entries.len(),
        last_boot_lines: slice.len(),
        error_count,
        warn_count,
        max_errors,
        core_markers,
        final_markers,
        mem_probe,
        sample_errors,
        errors,
        warnings,
    })
}

pub async fn fetch_recent_entries(
    host: &str,
    port: u16,
    tail: usize,
) -> Result<(String, Vec<(String, String)>)> {
    let url = format!("http://{host}:{port}/recent?tail={tail}");
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(8))
        .build()
        .map_err(|e| Error::Runtime(format!("初始化 HTTP 客户端失败: {e}")))?;
    let resp = client.get(&url).send().await.map_err(|e| {
        Error::External(format!(
            "连不上 log-server ({url}) — 请先运行 `wasm-debugger log-server --port {port}`: {e}"
        ))
    })?;
    let body: Value = resp
        .json()
        .await
        .map_err(|e| Error::External(format!("log-server 响应非合法 JSON: {e}")))?;
    let mut out = Vec::new();
    if let Some(arr) = body.get("entries").and_then(Value::as_array) {
        for e in arr {
            let lvl = e
                .get("level")
                .and_then(Value::as_str)
                .unwrap_or("log")
                .to_string();
            let line = e
                .get("args")
                .and_then(Value::as_array)
                .map(|args| {
                    args.iter()
                        .map(|a| match a {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            out.push((lvl, line));
        }
    }
    Ok((url, out))
}

pub fn load_log_file_entries(path: &Path) -> Result<(String, Vec<(String, String)>)> {
    let raw = fs::read_to_string(path)
        .map_err(|e| Error::Input(format!("读取日志文件失败 {}: {e}", path.display())))?;
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Value>(trimmed)
            && let Some(arr) = v.get("args").and_then(Value::as_array)
        {
            let lvl = v
                .get("level")
                .and_then(Value::as_str)
                .unwrap_or("log")
                .to_string();
            let txt = arr
                .iter()
                .map(|a| match a {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .collect::<Vec<_>>()
                .join(" ");
            out.push((lvl, txt));
            continue;
        }
        let lvl = if trimmed.contains("[wx error]") || trimmed.contains("ERROR") {
            "error"
        } else if trimmed.contains("[wx warn") {
            "warn"
        } else {
            "log"
        };
        out.push((lvl.to_string(), trimmed.to_string()));
    }
    Ok((path.display().to_string(), out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slices_last_boot_and_evaluates_zuma_and_memprobe() {
        let entries = vec![
            ("error".into(), "old crash before reboot".into()),
            ("log".into(), "[game.js] boot v1.4".into()),
            ("log".into(), "subpackage ready".into()),
            ("log".into(), "WXWebAssembly.instantiate ok".into()),
            ("log".into(), "preRun: writing pck".into()),
            ("log".into(), "pack verify ok".into()),
            ("log".into(), "extracted PCK 120 files".into()),
            ("log".into(), "[ZumaController][ready] levels=62".into()),
            ("log".into(), "[ZumaWorld][ready]".into()),
            (
                "log".into(),
                "[memprobe] dt=30s heap=96.5MiB peak=112.0MiB grows=3 p50=16.7ms p95=22.4ms warn=0"
                    .into(),
            ),
        ];
        let rep = evaluate_smoke_lines("unit", "zuma", &entries, &[], 0).expect("smoke eval");
        assert!(rep.ok(), "errors={:?}", rep.errors);
        assert_eq!(rep.error_count, 0);
        assert_eq!(rep.mem_probe.verdict, "pass");
        assert_eq!(rep.mem_probe.peak_heap_mib, Some(112.0));
        assert_eq!(rep.mem_probe.max_grows, Some(3));
    }
}
