//! iOS 真机自动化性能 Profile 与模拟点击压测编排（`profile`）。
//!
//! 门禁边界（显式声明）：
//! - **Godot Only**：`--touch-script`、`--skip-splash`、`--skip-menu`、`--autoplay-level`
//!   均依赖 Godot 引擎内建的 `dev-tools` 驱动（`DevTouchDriver` / `MJ_DEV_TOUCH_SCRIPT` 等），
//!   仅适用于启用 `dev-tools` 的 Godot iOS 构建；正式发布包（`ARCRATE_PROD_CLEAN=1`）已物理剥离，
//!   本工具在拉起前会自动拦截并拒绝。
//! - **非 Godot / 其他平台**：按各自平台与引擎的调试器独立暴露，不在 `ios-debugger` 内越界模拟。

use crate::binary_check::check_godot_dev_touch_capable;
use crate::devices::{
    diagnose_ios_error, launch_app_with_env, list_devices, resolve_developer_dir,
    run_cmd_with_dev_dir,
};
use crate::error::{Error, Result};
use quick_xml::{Reader, XmlVersion};
use quick_xml::events::Event;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct HotSymbol {
    pub name: String,
    pub ms: f64,
    pub pct: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TimeProfilerSummary {
    pub trace_path: String,
    pub sample_rows: usize,
    pub total_sample_ms: f64,
    pub main_iteration_ms: f64,
    pub main_iteration_pct: f64,
    pub top_inclusive: Vec<HotSymbol>,
    pub top_self: Vec<HotSymbol>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActivityMonitorSummary {
    pub trace_path: String,
    pub samples: usize,
    pub cpu_avg_pct: f64,
    pub cpu_max_pct: f64,
    pub footprint_avg_mib: f64,
    pub footprint_max_mib: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProfileReport {
    pub engine_scope: String,
    pub developer_dir: String,
    pub device_name: Option<String>,
    pub device_udid: Option<String>,
    pub core_device_id: Option<String>,
    pub bundle_id: String,
    pub pid: Option<u32>,
    pub injected_env: Vec<String>,
    pub touch_script: Option<String>,
    pub warmup_secs: u64,
    pub duration_secs: u64,
    pub output_dir: String,
    pub time_profiler: Option<TimeProfilerSummary>,
    pub activity_monitor: Option<ActivityMonitorSummary>,
    pub remediation: Vec<String>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl ProfileReport {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

/// 校验 Godot `DevTouchDriver` DSL 语法（与 `gd-main-extension/src/gui/dev_touch_driver.rs` 一致），
/// 在接触真机前 1ms 内暴露脚本拼写错误。
pub fn validate_godot_touch_script(input: &str) -> Result<usize> {
    let mut step_count = 0usize;
    for raw_item in input.split(';') {
        let item = raw_item.trim();
        if item.is_empty() {
            continue;
        }
        let (op, arg) = item.split_once(':').ok_or_else(|| {
            Error::Usage(format!(
                "[Godot Only] --touch-script 语法错误：缺少 `:` -> `{item}`"
            ))
        })?;
        let op = op.trim().to_ascii_lowercase();
        let arg = arg.trim();
        match op.as_str() {
            "wait" => {
                parse_non_neg(arg, "wait secs")?;
                step_count += 1;
            }
            "tap" => {
                let parts: Vec<&str> = arg.split(',').collect();
                if parts.len() != 2 && parts.len() != 3 {
                    return Err(Error::Usage(format!(
                        "[Godot Only] tap 需要 `nx,ny[,hold_secs]`，收到 `{arg}`"
                    )));
                }
                parse_norm(parts[0], "tap nx")?;
                parse_norm(parts[1], "tap ny")?;
                if parts.len() == 3 {
                    parse_non_neg(parts[2], "tap hold_secs")?;
                }
                step_count += 1;
            }
            "tap_node" => {
                let parts: Vec<&str> = arg.split(',').collect();
                if parts.is_empty() || parts.len() > 2 || parts[0].trim().is_empty() {
                    return Err(Error::Usage(format!(
                        "[Godot Only] tap_node 需要 `query[,timeout_secs]`，收到 `{arg}`"
                    )));
                }
                if parts.len() == 2 {
                    parse_non_neg(parts[1], "tap_node timeout_secs")?;
                }
                step_count += 1;
            }
            "drag" => {
                let parts: Vec<&str> = arg.split(',').collect();
                if parts.len() != 5 {
                    return Err(Error::Usage(format!(
                        "[Godot Only] drag 需要 `x1,y1,x2,y2,secs`，收到 `{arg}`"
                    )));
                }
                parse_norm(parts[0], "drag x1")?;
                parse_norm(parts[1], "drag y1")?;
                parse_norm(parts[2], "drag x2")?;
                parse_norm(parts[3], "drag y2")?;
                parse_non_neg(parts[4], "drag secs")?;
                step_count += 1;
            }
            "log" => {
                if arg.is_empty() {
                    return Err(Error::Usage(
                        "[Godot Only] log 需要非空标签（如 log:in_game）".to_string(),
                    ));
                }
                step_count += 1;
            }
            "loop" => {
                arg.parse::<u32>().map_err(|_| {
                    Error::Usage(format!("[Godot Only] loop 次数必须为非负整数，收到 `{arg}`"))
                })?;
            }
            other => {
                return Err(Error::Usage(format!(
                    "[Godot Only] 未知 --touch-script 指令 `{other}`（支持 wait/tap/tap_node/drag/log/loop）"
                )));
            }
        }
    }
    if step_count == 0 {
        return Err(Error::Usage(
            "[Godot Only] --touch-script 至少需要一条可执行指令".to_string(),
        ));
    }
    Ok(step_count)
}

fn parse_non_neg(raw: &str, label: &str) -> Result<f64> {
    let v: f64 = raw
        .trim()
        .parse()
        .map_err(|_| Error::Usage(format!("[Godot Only] 非法数值 {label}: `{raw}`")))?;
    if !v.is_finite() || v < 0.0 {
        return Err(Error::Usage(format!(
            "[Godot Only] {label} 必须 >= 0，收到 `{raw}`"
        )));
    }
    Ok(v)
}

fn parse_norm(raw: &str, label: &str) -> Result<f32> {
    let v: f32 = raw
        .trim()
        .parse()
        .map_err(|_| Error::Usage(format!("[Godot Only] 非法归一化坐标 {label}: `{raw}`")))?;
    if !v.is_finite() || !(0.0..=1.0).contains(&v) {
        return Err(Error::Usage(format!(
            "[Godot Only] {label} 必须在 [0.0, 1.0] 范围内，收到 `{raw}`"
        )));
    }
    Ok(v)
}

fn attr_value(e: &quick_xml::events::BytesStart<'_>, key: &str) -> Option<String> {
    for a in e.attributes().flatten() {
        if a.key.as_ref() == key {
            return a.normalized_value(XmlVersion::default()).ok().map(|v| v.into_owned());
        }
    }
    None
}

/// 解析 `xctrace export --xpath '/trace-toc/run[@number="1"]/data/table[@schema="time-profile"]'` 输出 XML。
pub fn parse_time_profile_xml(xml: &str, trace_path: &str) -> Result<TimeProfilerSummary> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut frames_by_id: HashMap<String, String> = HashMap::new();
    let mut backtraces_by_id: HashMap<String, Vec<String>> = HashMap::new();
    let mut weights_by_id: HashMap<String, f64> = HashMap::new();

    let mut in_row = false;
    let mut in_weight = false;
    let mut cur_weight_id: Option<String> = None;
    let mut cur_weight_text = String::new();
    let mut row_weight_ms: f64 = 0.0;

    let mut in_backtrace = false;
    let mut cur_bt_id: Option<String> = None;
    let mut cur_bt_frames: Vec<String> = Vec::new();
    let mut row_frames: Option<Vec<String>> = None;

    let mut sample_rows = 0usize;
    let mut total_sample_ms = 0.0f64;
    let mut main_iteration_ms = 0.0f64;
    let mut inclusive_ms: HashMap<String, f64> = HashMap::new();
    let mut self_ms: HashMap<String, f64> = HashMap::new();

    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => match e.name().as_ref() {
                "row" => {
                    in_row = true;
                    row_weight_ms = 0.0;
                    row_frames = None;
                }
                "weight" if in_row => {
                    if let Some(r) = attr_value(e, "ref") {
                        row_weight_ms = weights_by_id.get(&r).copied().unwrap_or(0.0);
                    } else {
                        in_weight = true;
                        cur_weight_id = attr_value(e, "id");
                        cur_weight_text.clear();
                    }
                }
                "backtrace" if in_row => {
                    if let Some(r) = attr_value(e, "ref") {
                        row_frames = backtraces_by_id.get(&r).cloned();
                    } else {
                        in_backtrace = true;
                        cur_bt_id = attr_value(e, "id");
                        cur_bt_frames.clear();
                    }
                }
                "frame" if in_backtrace => {
                    if let Some(r) = attr_value(e, "ref") {
                        if let Some(name) = frames_by_id.get(&r) {
                            cur_bt_frames.push(name.clone());
                        }
                    } else {
                        let name = attr_value(e, "name").unwrap_or_else(|| "<unknown>".to_string());
                        if let Some(id) = attr_value(e, "id") {
                            frames_by_id.insert(id, name.clone());
                        }
                        cur_bt_frames.push(name);
                    }
                }
                _ => {}
            },
            Ok(Event::Empty(ref e)) => match e.name().as_ref() {
                "weight" if in_row => {
                    if let Some(r) = attr_value(e, "ref") {
                        row_weight_ms = weights_by_id.get(&r).copied().unwrap_or(0.0);
                    }
                }
                "backtrace" if in_row => {
                    if let Some(r) = attr_value(e, "ref") {
                        row_frames = backtraces_by_id.get(&r).cloned();
                    }
                }
                "frame" if in_backtrace => {
                    if let Some(r) = attr_value(e, "ref") {
                        if let Some(name) = frames_by_id.get(&r) {
                            cur_bt_frames.push(name.clone());
                        }
                    } else {
                        let name = attr_value(e, "name").unwrap_or_else(|| "<unknown>".to_string());
                        if let Some(id) = attr_value(e, "id") {
                            frames_by_id.insert(id, name.clone());
                        }
                        cur_bt_frames.push(name);
                    }
                }
                _ => {}
            },
            Ok(Event::Text(ref e)) => {
                if in_weight {
                    cur_weight_text.push_str(&e.xml_content(XmlVersion::default()));
                }
            }
            Ok(Event::End(ref e)) => match e.name().as_ref() {
                "weight" if in_weight => {
                    let ns: f64 = cur_weight_text.trim().parse().unwrap_or(0.0);
                    let ms = ns / 1_000_000.0;
                    if let Some(id) = cur_weight_id.take() {
                        weights_by_id.insert(id, ms);
                    }
                    row_weight_ms = ms;
                    in_weight = false;
                }
                "backtrace" if in_backtrace => {
                    if let Some(id) = cur_bt_id.take() {
                        backtraces_by_id.insert(id, cur_bt_frames.clone());
                    }
                    row_frames = Some(std::mem::take(&mut cur_bt_frames));
                    in_backtrace = false;
                }
                "row" if in_row => {
                    in_row = false;
                    if row_weight_ms > 0.0
                        && let Some(frames) = row_frames.take()
                        && !frames.is_empty()
                    {
                        sample_rows += 1;
                        total_sample_ms += row_weight_ms;
                        if frames.iter().any(|f| f.contains("Main::iteration")) {
                            main_iteration_ms += row_weight_ms;
                        }
                        *self_ms.entry(frames[0].clone()).or_insert(0.0) += row_weight_ms;
                        let mut seen: HashSet<&str> = HashSet::new();
                        for f in &frames {
                            if seen.insert(f.as_str()) {
                                *inclusive_ms.entry(f.clone()).or_insert(0.0) += row_weight_ms;
                            }
                        }
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(Error::External(format!(
                    "解析 Time Profiler XML 失败: {err}"
                )));
            }
            _ => {}
        }
        buf.clear();
    }

    let rank = |map: HashMap<String, f64>, limit: usize| -> Vec<HotSymbol> {
        let mut items: Vec<(String, f64)> = map.into_iter().collect();
        items.sort_by(|a, b| b.1.total_cmp(&a.1));
        items
            .into_iter()
            .take(limit)
            .map(|(name, ms)| HotSymbol {
                name,
                ms: (ms * 10.0).round() / 10.0,
                pct: if total_sample_ms > 0.0 {
                    ((ms / total_sample_ms) * 1000.0).round() / 10.0
                } else {
                    0.0
                },
            })
            .collect()
    };

    let main_iteration_pct = if total_sample_ms > 0.0 {
        ((main_iteration_ms / total_sample_ms) * 1000.0).round() / 10.0
    } else {
        0.0
    };

    Ok(TimeProfilerSummary {
        trace_path: trace_path.to_string(),
        sample_rows,
        total_sample_ms: (total_sample_ms * 10.0).round() / 10.0,
        main_iteration_ms: (main_iteration_ms * 10.0).round() / 10.0,
        main_iteration_pct,
        top_inclusive: rank(inclusive_ms, 15),
        top_self: rank(self_ms, 10),
    })
}

/// 解析 `xctrace export --xpath '/trace-toc/run[@number="1"]/data/table[@schema="activity-monitor-process-live"]'` 输出 XML。
pub fn parse_activity_monitor_xml(
    xml: &str,
    trace_path: &str,
    target_pid: Option<u32>,
    target_name_hint: &str,
) -> Result<ActivityMonitorSummary> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut in_schema = false;
    let mut in_mnemonic = false;
    let mut col_mnemonics: Vec<String> = Vec::new();
    let mut cur_mnemonic = String::new();

    let mut proc_by_id: HashMap<String, String> = HashMap::new();
    let mut val_by_id: HashMap<String, String> = HashMap::new();

    let mut in_row = false;
    let mut row_depth = 0usize;
    let mut cur_col_idx = 0usize;
    let mut cur_elem_id: Option<String> = None;
    let mut cur_elem_fmt: Option<String> = None;
    let mut cur_elem_tag: String = String::new();
    let mut cur_elem_text = String::new();

    let mut row_proc = String::new();
    let mut row_cpu: Option<f64> = None;
    let mut row_footprint_bytes: Option<f64> = None;

    let mut cpu_samples: Vec<f64> = Vec::new();
    let mut fp_mib_samples: Vec<f64> = Vec::new();

    let pid_pat = target_pid.map(|p| format!("({p})"));
    let hint_lower = target_name_hint.to_ascii_lowercase();

    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let tag = e.name().as_ref().to_string();
                if tag == "schema" {
                    in_schema = true;
                } else if in_schema && tag == "mnemonic" {
                    in_mnemonic = true;
                    cur_mnemonic.clear();
                } else if tag == "row" {
                    in_row = true;
                    row_depth = 0;
                    cur_col_idx = 0;
                    row_proc.clear();
                    row_cpu = None;
                    row_footprint_bytes = None;
                } else if in_row {
                    row_depth += 1;
                    if row_depth == 1 {
                        cur_elem_tag = tag;
                        cur_elem_id = attr_value(e, "id");
                        cur_elem_fmt = attr_value(e, "fmt");
                        cur_elem_text.clear();
                        if let Some(r) = attr_value(e, "ref") {
                            let resolved = if cur_elem_tag == "process" {
                                proc_by_id.get(&r).cloned().unwrap_or_default()
                            } else {
                                val_by_id.get(&r).cloned().unwrap_or_default()
                            };
                            apply_am_col(
                                &col_mnemonics,
                                cur_col_idx,
                                &cur_elem_tag,
                                &resolved,
                                &mut row_proc,
                                &mut row_cpu,
                                &mut row_footprint_bytes,
                            );
                        }
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                if in_row && row_depth == 0 {
                    let tag = e.name().as_ref().to_string();
                    let resolved = if let Some(r) = attr_value(e, "ref") {
                        if tag == "process" {
                            proc_by_id.get(&r).cloned().unwrap_or_default()
                        } else {
                            val_by_id.get(&r).cloned().unwrap_or_default()
                        }
                    } else {
                        attr_value(e, "fmt").unwrap_or_default()
                    };
                    apply_am_col(
                        &col_mnemonics,
                        cur_col_idx,
                        &tag,
                        &resolved,
                        &mut row_proc,
                        &mut row_cpu,
                        &mut row_footprint_bytes,
                    );
                    cur_col_idx += 1;
                }
            }
            Ok(Event::Text(ref e)) => {
                if in_mnemonic {
                    cur_mnemonic.push_str(&e.xml_content(XmlVersion::default()));
                } else if in_row && row_depth == 1 {
                    cur_elem_text.push_str(&e.xml_content(XmlVersion::default()));
                }
            }
            Ok(Event::End(ref e)) => {
                let tag = e.name().as_ref().to_string();
                if tag == "schema" {
                    in_schema = false;
                } else if in_mnemonic && tag == "mnemonic" {
                    col_mnemonics.push(cur_mnemonic.trim().to_string());
                    in_mnemonic = false;
                } else if tag == "row" && in_row {
                    in_row = false;
                    let matches_target = if let Some(ref pat) = pid_pat {
                        row_proc.contains(pat)
                    } else {
                        !hint_lower.is_empty() && row_proc.to_ascii_lowercase().contains(&hint_lower)
                    };
                    if matches_target {
                        if let Some(c) = row_cpu {
                            cpu_samples.push(c);
                        }
                        if let Some(bytes) = row_footprint_bytes {
                            fp_mib_samples.push(bytes / (1024.0 * 1024.0));
                        }
                    }
                } else if in_row && row_depth > 0 {
                    if row_depth == 1 {
                        let raw_val = if cur_elem_tag == "process" {
                            cur_elem_fmt
                                .clone()
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| cur_elem_text.trim().to_string())
                        } else if !cur_elem_text.trim().is_empty() {
                            cur_elem_text.trim().to_string()
                        } else {
                            cur_elem_fmt.clone().unwrap_or_default()
                        };
                        if let Some(id) = cur_elem_id.take() {
                            if cur_elem_tag == "process" {
                                proc_by_id.insert(id, raw_val.clone());
                            } else {
                                val_by_id.insert(id, raw_val.clone());
                            }
                        }
                        if !raw_val.is_empty() {
                            apply_am_col(
                                &col_mnemonics,
                                cur_col_idx,
                                &cur_elem_tag,
                                &raw_val,
                                &mut row_proc,
                                &mut row_cpu,
                                &mut row_footprint_bytes,
                            );
                        }
                        cur_col_idx += 1;
                    }
                    row_depth -= 1;
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(Error::External(format!(
                    "解析 Activity Monitor XML 失败: {err}"
                )));
            }
            _ => {}
        }
        buf.clear();
    }

    let avg = |v: &[f64]| -> f64 {
        if v.is_empty() {
            0.0
        } else {
            ((v.iter().sum::<f64>() / v.len() as f64) * 10.0).round() / 10.0
        }
    };
    let max_v = |v: &[f64]| -> f64 {
        v.iter()
            .copied()
            .fold(0.0f64, f64::max)
            .mul_add(10.0, 0.0)
            .round()
            / 10.0
    };

    Ok(ActivityMonitorSummary {
        trace_path: trace_path.to_string(),
        samples: cpu_samples.len().max(fp_mib_samples.len()),
        cpu_avg_pct: avg(&cpu_samples),
        cpu_max_pct: max_v(&cpu_samples),
        footprint_avg_mib: avg(&fp_mib_samples),
        footprint_max_mib: max_v(&fp_mib_samples),
    })
}

fn apply_am_col(
    mnemonics: &[String],
    col_idx: usize,
    tag: &str,
    val: &str,
    row_proc: &mut String,
    row_cpu: &mut Option<f64>,
    row_footprint_bytes: &mut Option<f64>,
) {
    let mn = mnemonics.get(col_idx).map(|s| s.as_str()).unwrap_or("");
    if tag == "process" || mn == "process" {
        if row_proc.is_empty() {
            *row_proc = val.to_string();
        }
        return;
    }
    if mn == "cpu-percent" || mn == "percent-cpu" || (mn.is_empty() && tag == "percentage") {
        let cleaned = val.trim().trim_end_matches('%').trim();
        if let Ok(n) = cleaned.parse::<f64>() {
            *row_cpu = Some(n);
        }
        return;
    }
    if (mn == "memory-physical-footprint" || mn == "physical-footprint")
        && let Ok(n) = val.trim().parse::<f64>()
    {
        *row_footprint_bytes = Some(n);
    }
}

async fn find_running_pid(
    dev_dir: &str,
    device_target: &str,
    bundle_id: &str,
) -> Option<u32> {
    let tmp = std::env::temp_dir().join(format!(
        "ios_debugger_procs_{}.json",
        std::process::id()
    ));
    let args = vec![
        "devicectl".to_string(),
        "device".to_string(),
        "info".to_string(),
        "processes".to_string(),
        "--device".to_string(),
        device_target.to_string(),
        "--json-output".to_string(),
        tmp.display().to_string(),
    ];
    let (code, _, _) = run_cmd_with_dev_dir(dev_dir, "xcrun", &args).await.ok()?;
    if code != 0 {
        return None;
    }
    let raw = std::fs::read_to_string(&tmp).ok()?;
    let _ = std::fs::remove_file(&tmp);
    let doc: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let arr = doc.pointer("/result/runningProcesses")?.as_array()?;
    let hint = bundle_id.rsplit('.').next().unwrap_or(bundle_id).to_ascii_lowercase();
    for p in arr {
        let exe = p
            .get("executable")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if (exe.contains(&bundle_id.to_ascii_lowercase()) || exe.contains(&format!("/{hint}.app/")))
            && let Some(pid) = p
                .get("processIdentifier")
                .and_then(|v| v.as_u64())
                .and_then(|n| u32::try_from(n).ok())
        {
            return Some(pid);
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
pub async fn run_profile(
    explicit_dev_dir: Option<&str>,
    bundle_id: &str,
    device_id: Option<&str>,
    app_path: Option<&Path>,
    install_app: bool,
    touch_script: Option<&str>,
    extra_env: &[(String, String)],
    skip_splash: bool,
    skip_menu: bool,
    autoplay_level: Option<u32>,
    warmup_secs: u64,
    duration_secs: u64,
    templates_csv: &str,
    output_dir: Option<&Path>,
    attach_only: bool,
) -> Result<ProfileReport> {
    let dev_dir = resolve_developer_dir(explicit_dev_dir);
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut remediation = Vec::new();

    let uses_godot_driver =
        touch_script.is_some() || skip_splash || skip_menu || autoplay_level.is_some();
    let engine_scope = if uses_godot_driver {
        "Godot Only (dev-tools)".to_string()
    } else {
        "iOS Generic (xctrace)".to_string()
    };

    // 1. Validate touch script DSL locally before touching device
    if let Some(script) = touch_script {
        validate_godot_touch_script(script)?;
    }

    // 2. Godot Only binary gate when --app is supplied and --touch-script is requested
    if touch_script.is_some() {
        if let Some(app) = app_path {
            let (ok, gate_errs) = check_godot_dev_touch_capable(app)?;
            if !ok {
                errors.extend(gate_errs);
                remediation.push(
                    "请使用 `--features mobile,zuma,dev-tools` 重新编译开发包（不含 ARCRATE_PROD_CLEAN=1），再重新执行 profile".to_string(),
                );
            }
        } else {
            warnings.push(
                "[Godot Only] 未传入 --app 进行本地门禁预检：若手机上装的是 prod 包（ARCRATE_PROD_CLEAN=1），DevTouchDriver 已被物理剥离，--touch-script 不会生效".to_string(),
            );
        }
    }

    // Build launch env list
    let mut env_pairs: Vec<(String, String)> = extra_env.to_vec();
    if skip_splash {
        env_pairs.push(("MJ_DEV_SKIP_SPLASH".to_string(), "1".to_string()));
    }
    if skip_menu {
        env_pairs.push(("MJ_DEV_SKIP_MENU".to_string(), "1".to_string()));
    }
    if let Some(lv) = autoplay_level {
        env_pairs.push(("MJ_ZUMA_AUTOPLAY".to_string(), "1".to_string()));
        env_pairs.push(("MJ_ZUMA_LEVEL".to_string(), lv.to_string()));
    }
    if let Some(script) = touch_script {
        env_pairs.push(("MJ_DEV_TOUCH_SCRIPT".to_string(), script.to_string()));
    }

    // Resolve output directory
    let out_dir: PathBuf = if let Some(d) = output_dir {
        d.to_path_buf()
    } else {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("ios-debugger-profile-{ts}"))
    };
    if errors.is_empty() {
        std::fs::create_dir_all(&out_dir)?;
    }

    // 3. Resolve connected device
    let mut device_name = None;
    let mut device_udid = None;
    let mut core_device_id = None;
    if errors.is_empty() {
        let rep = list_devices(Some(&dev_dir), None).await?;
        let picked = if let Some(want) = device_id {
            rep.devices.into_iter().find(|d| {
                d.udid.eq_ignore_ascii_case(want)
                    || d.core_device_id.eq_ignore_ascii_case(want)
                    || d.name.eq_ignore_ascii_case(want)
            })
        } else {
            rep.devices.into_iter().next()
        };
        if let Some(dev) = picked {
            device_name = Some(dev.name);
            device_udid = Some(dev.udid);
            core_device_id = Some(dev.core_device_id);
        } else {
            errors.push("未发现已连接的 iOS 真机设备".to_string());
            remediation.push("请通过 USB 连接 iPhone、解锁屏幕并信任此电脑后重试".to_string());
        }
    }

    // 4. Optional install
    if errors.is_empty() && install_app {
        if let Some(app) = app_path {
            let dev = core_device_id
                .as_deref()
                .or(device_udid.as_deref())
                .unwrap_or_default();
            let args = vec![
                "devicectl".to_string(),
                "device".to_string(),
                "install".to_string(),
                "app".to_string(),
                "--device".to_string(),
                dev.to_string(),
                app.display().to_string(),
            ];
            let (code, stdout, stderr) = run_cmd_with_dev_dir(&dev_dir, "xcrun", &args).await?;
            if code != 0 {
                remediation.extend(diagnose_ios_error(&format!("{stdout}\n{stderr}")));
                errors.push(format!("devicectl install 失败 (exit={code})"));
            }
        } else {
            errors.push("--install 必须同时指定 --app <path/to/app.app>".to_string());
        }
    }

    // 5. Launch or attach
    let mut target_pid: Option<u32> = None;
    if errors.is_empty() {
        let dev = core_device_id
            .as_deref()
            .or(device_udid.as_deref())
            .unwrap_or_default();
        if attach_only {
            target_pid = find_running_pid(&dev_dir, dev, bundle_id).await;
            if target_pid.is_none() {
                errors.push(format!(
                    "--attach-only 未找到运行中的进程 `{bundle_id}`（请先在手机前台打开应用）"
                ));
            }
        } else {
            let out = launch_app_with_env(&dev_dir, dev, bundle_id, &env_pairs, true).await?;
            if out.exit_code != 0 {
                remediation.extend(out.remediation);
                if out.stderr.contains("FBSOpenApplicationErrorDomain")
                    || out.stdout.contains("FBSOpenApplicationErrorDomain")
                {
                    remediation.push(
                        "iPhone 处于锁屏状态无法远程拉起前景应用：请解锁屏幕保持亮屏后重试".to_string(),
                    );
                }
                errors.push(format!(
                    "devicectl launch 失败 (exit={}): {}",
                    out.exit_code,
                    out.stderr.trim()
                ));
            } else {
                target_pid = out.pid;
                if target_pid.is_none() {
                    target_pid = find_running_pid(&dev_dir, dev, bundle_id).await;
                }
            }
        }
    }

    // 6. Warmup wait so touch script / autoplay enters target phase
    if errors.is_empty() && warmup_secs > 0 {
        tokio::time::sleep(std::time::Duration::from_secs(warmup_secs)).await;
    }

    // 7. Record requested xctrace templates
    let templates: Vec<String> = templates_csv
        .split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    let mut time_profiler: Option<TimeProfilerSummary> = None;
    let mut activity_monitor: Option<ActivityMonitorSummary> = None;

    if errors.is_empty() {
        let udid = device_udid
            .as_deref()
            .or(core_device_id.as_deref())
            .unwrap_or_default();
        let pid = target_pid.ok_or_else(|| {
            Error::External("未能获取目标进程 PID，无法附加 xctrace".to_string())
        })?;
        let proc_hint = app_path
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .unwrap_or_else(|| bundle_id.rsplit('.').next().unwrap_or(bundle_id));

        if templates.iter().any(|t| t == "time-profiler") {
            let trace_path = out_dir.join("time_profiler.trace");
            let _ = std::fs::remove_dir_all(&trace_path);
            let args = vec![
                "xctrace".to_string(),
                "record".to_string(),
                "--device".to_string(),
                udid.to_string(),
                "--template".to_string(),
                "Time Profiler".to_string(),
                "--attach".to_string(),
                pid.to_string(),
                "--time-limit".to_string(),
                format!("{duration_secs}s"),
                "--output".to_string(),
                trace_path.display().to_string(),
            ];
            let (code, stdout, stderr) = run_cmd_with_dev_dir(&dev_dir, "xcrun", &args).await?;
            if code != 0 {
                remediation.extend(diagnose_ios_error(&format!("{stdout}\n{stderr}")));
                errors.push(format!(
                    "xctrace Time Profiler 录制失败 (exit={code}): {}",
                    stderr.trim()
                ));
            } else {
                let exp_args = vec![
                    "xctrace".to_string(),
                    "export".to_string(),
                    "--input".to_string(),
                    trace_path.display().to_string(),
                    "--xpath".to_string(),
                    "/trace-toc/run[@number=\"1\"]/data/table[@schema=\"time-profile\"]"
                        .to_string(),
                ];
                let (ecode, xml, estderr) =
                    run_cmd_with_dev_dir(&dev_dir, "xcrun", &exp_args).await?;
                if ecode != 0 {
                    errors.push(format!(
                        "xctrace export time-profile 失败 (exit={ecode}): {}",
                        estderr.trim()
                    ));
                } else {
                    time_profiler =
                        Some(parse_time_profile_xml(&xml, &trace_path.display().to_string())?);
                }
            }
        }

        if errors.is_empty() && templates.iter().any(|t| t == "activity-monitor") {
            let am_secs = duration_secs.clamp(4, 8);
            let trace_path = out_dir.join("activity_monitor.trace");
            let _ = std::fs::remove_dir_all(&trace_path);
            let args = vec![
                "xctrace".to_string(),
                "record".to_string(),
                "--device".to_string(),
                udid.to_string(),
                "--template".to_string(),
                "Activity Monitor".to_string(),
                "--attach".to_string(),
                pid.to_string(),
                "--time-limit".to_string(),
                format!("{am_secs}s"),
                "--output".to_string(),
                trace_path.display().to_string(),
            ];
            let (code, stdout, stderr) = run_cmd_with_dev_dir(&dev_dir, "xcrun", &args).await?;
            if code != 0 {
                remediation.extend(diagnose_ios_error(&format!("{stdout}\n{stderr}")));
                errors.push(format!(
                    "xctrace Activity Monitor 录制失败 (exit={code}): {}",
                    stderr.trim()
                ));
            } else {
                let exp_args = vec![
                    "xctrace".to_string(),
                    "export".to_string(),
                    "--input".to_string(),
                    trace_path.display().to_string(),
                    "--xpath".to_string(),
                    "/trace-toc/run[@number=\"1\"]/data/table[@schema=\"activity-monitor-process-live\"]"
                        .to_string(),
                ];
                let (ecode, xml, estderr) =
                    run_cmd_with_dev_dir(&dev_dir, "xcrun", &exp_args).await?;
                if ecode != 0 {
                    errors.push(format!(
                        "xctrace export activity-monitor 失败 (exit={ecode}): {}",
                        estderr.trim()
                    ));
                } else {
                    activity_monitor = Some(parse_activity_monitor_xml(
                        &xml,
                        &trace_path.display().to_string(),
                        Some(pid),
                        proc_hint,
                    )?);
                }
            }
        }
    }

    Ok(ProfileReport {
        engine_scope,
        developer_dir: dev_dir,
        device_name,
        device_udid,
        core_device_id,
        bundle_id: bundle_id.to_string(),
        pid: target_pid,
        injected_env: env_pairs
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect(),
        touch_script: touch_script.map(String::from),
        warmup_secs,
        duration_secs,
        output_dir: out_dir.display().to_string(),
        time_profiler,
        activity_monitor,
        remediation,
        errors,
        warnings,
    })
}
