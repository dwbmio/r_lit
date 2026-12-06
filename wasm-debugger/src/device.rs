//! WeChat DevTools real-device preview / debug CLI driver and `[memprobe]` analyzer.

use crate::error::{Error, Result};
use crate::smoke::{
    analyze_memprobe_lines, fetch_recent_entries, load_log_file_entries, MemProbeAnalysis,
};
use serde::Serialize;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;

const DEFAULT_MAC_CLI: &str = "/Applications/wechatwebdevtools.app/Contents/MacOS/cli";

#[derive(Debug, Clone, Serialize)]
pub struct DeviceDebugReport {
    pub action: String,
    pub cli_bin: Option<String>,
    pub project_dir: Option<String>,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub qr_output: Option<String>,
    pub mem_probe: Option<MemProbeAnalysis>,
    pub checklist: Vec<String>,
    pub errors: Vec<String>,
}

impl DeviceDebugReport {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

pub fn resolve_devtools_cli(explicit: Option<&str>) -> Result<PathBuf> {
    if let Some(p) = explicit.filter(|s| !s.trim().is_empty()) {
        let pb = PathBuf::from(p);
        if pb.exists() {
            return Ok(pb);
        }
        return Err(Error::Input(format!("指定的微信开发者工具 CLI 不存在: {p}")));
    }
    if let Ok(env_p) = env::var("WECHAT_DEVTOOLS_CLI") {
        let pb = PathBuf::from(env_p.trim());
        if pb.exists() {
            return Ok(pb);
        }
    }
    let mac = PathBuf::from(DEFAULT_MAC_CLI);
    if mac.exists() {
        return Ok(mac);
    }
    Err(Error::External(
        "未找到微信开发者工具 CLI（请通过 --cli-bin 或环境变量 WECHAT_DEVTOOLS_CLI 指定路径）"
            .to_string(),
    ))
}

async fn run_cli(cli: &Path, args: &[String]) -> Result<(i32, String, String)> {
    let out = Command::new(cli).args(args).output().await.map_err(|e| {
        Error::External(format!("启动微信开发者工具 CLI 失败 ({}): {e}", cli.display()))
    })?;
    let code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    Ok((code, stdout, stderr))
}

fn real_device_checklist() -> Vec<String> {
    vec![
        "① 真机扫码进入体验版并打开 vConsole / 远端真机调试，确认 console ERROR=0".to_string(),
        "② 触摸桥接验证：单指点按、拖曳瞄准、换球、暂停、弹窗按钮响应准确且无双发".to_string(),
        "③ WASM 内存与帧率：连玩 1-3 局检查 [memprobe] heapPeak / grows / p95 及 onMemoryWarning=0".to_string(),
        "④ 字体与音频：中文字体无方块，InnerAudioContext 正常出声且切后台恢复不断音".to_string(),
        "⑤ 网络与存档：正式 AppID 下合法域名白名单通畅、章节资源包下载与 KV 存档重启保留".to_string(),
    ]
}

#[allow(clippy::too_many_arguments)]
pub async fn run_device_debug(
    action: &str,
    project_dir: Option<&Path>,
    cli_bin: Option<&str>,
    qr_output: Option<&Path>,
    auto_port: u16,
    version: Option<&str>,
    desc: Option<&str>,
    log_port: u16,
    log_file: Option<&Path>,
) -> Result<DeviceDebugReport> {
    if action == "probe-mem" {
        let (_src, entries) = if let Some(lf) = log_file {
            load_log_file_entries(lf)?
        } else {
            fetch_recent_entries("127.0.0.1", log_port, 3000).await?
        };
        let lines: Vec<String> = entries.into_iter().map(|(_, l)| l).collect();
        let mem = analyze_memprobe_lines(&lines);
        let mut errors = Vec::new();
        if mem.verdict == "fail" {
            errors.push("真机内存探针诊断不通过，请排查堆峰值或 onMemoryWarning".to_string());
        }
        return Ok(DeviceDebugReport {
            action: action.to_string(),
            cli_bin: None,
            project_dir: project_dir.map(|p| p.display().to_string()),
            exit_code: Some(0),
            stdout: mem.latest_line.clone().unwrap_or_default(),
            stderr: String::new(),
            qr_output: None,
            mem_probe: Some(mem),
            checklist: real_device_checklist(),
            errors,
        });
    }

    let proj = project_dir
        .ok_or_else(|| Error::Usage(format!("action `{action}` 必须提供 --project-dir")))?;
    if !proj.is_dir() {
        return Err(Error::Input(format!(
            "微信小游戏项目目录不存在: {}",
            proj.display()
        )));
    }
    let proj_str = proj.display().to_string();
    let cli = resolve_devtools_cli(cli_bin)?;
    let cli_str = cli.display().to_string();
    let mut errors = Vec::new();

    let (code, stdout, stderr) = match action {
        "open" => run_cli(&cli, &["open".into(), "--project".into(), proj_str.clone()]).await?,
        "reload" => {
            let _ = run_cli(&cli, &["close".into(), "--project".into(), proj_str.clone()]).await;
            tokio::time::sleep(Duration::from_millis(1200)).await;
            run_cli(&cli, &["open".into(), "--project".into(), proj_str.clone()]).await?
        }
        "auto" => {
            run_cli(
                &cli,
                &[
                    "auto".into(),
                    "--project".into(),
                    proj_str.clone(),
                    "--auto-port".into(),
                    auto_port.to_string(),
                ],
            )
            .await?
        }
        "preview" => {
            let mut args = vec!["preview".into(), "--project".into(), proj_str.clone()];
            if let Some(qr) = qr_output {
                if let Some(parent) = qr.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                args.push("--qr-format".into());
                args.push("image".into());
                args.push("--qr-output".into());
                args.push(qr.display().to_string());
            } else {
                args.push("--qr-format".into());
                args.push("terminal".into());
            }
            if let Some(d) = desc.filter(|s| !s.trim().is_empty()) {
                args.push("--info-output".into());
                args.push(d.to_string());
            }
            run_cli(&cli, &args).await?
        }
        "auto-preview" => {
            run_cli(
                &cli,
                &["auto-preview".into(), "--project".into(), proj_str.clone()],
            )
            .await?
        }
        "upload" => {
            let ver = version
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| Error::Usage("action `upload` 必须提供 --version（如 1.4.0）".into()))?;
            let d = desc.unwrap_or("wasm-debugger upload");
            run_cli(
                &cli,
                &[
                    "upload".into(),
                    "--project".into(),
                    proj_str.clone(),
                    "--version".into(),
                    ver.to_string(),
                    "--desc".into(),
                    d.to_string(),
                ],
            )
            .await?
        }
        other => return Err(Error::Usage(format!("不支持的 device-debug action: {other}"))),
    };

    if code != 0 {
        errors.push(format!(
            "微信开发者工具 CLI `{action}` 退出码 {code}: {}",
            stderr.trim()
        ));
    }

    Ok(DeviceDebugReport {
        action: action.to_string(),
        cli_bin: Some(cli_str),
        project_dir: Some(proj_str),
        exit_code: Some(code),
        stdout,
        stderr,
        qr_output: qr_output.map(|p| p.display().to_string()),
        mem_probe: None,
        checklist: real_device_checklist(),
        errors,
    })
}
