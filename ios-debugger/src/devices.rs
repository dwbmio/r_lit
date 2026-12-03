//! iOS toolchain / connected device inspector (`devices`) and real-device build/install/launch driver (`device-debug`).

use crate::error::{Error, Result};
use crate::signing::parse_mobileprovision;
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use tokio::process::Command;

#[derive(Debug, Clone, Serialize)]
pub struct XcodeInfo {
    pub developer_dir: String,
    pub xcode_version: String,
    pub build_version: String,
    pub ios_sdks: Vec<String>,
    pub ios_runtimes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct IosDeviceSummary {
    pub name: String,
    pub udid: String,
    pub core_device_id: String,
    pub model: String,
    pub os_version: String,
    pub connection_state: String,
    pub developer_mode: String,
    pub authorized_in_profile: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DevicesReport {
    pub xcode: XcodeInfo,
    pub devices: Vec<IosDeviceSummary>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl DevicesReport {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceDebugReport {
    pub action: String,
    pub developer_dir: String,
    pub project: Option<String>,
    pub app_path: Option<String>,
    pub device_udid: Option<String>,
    pub core_device_id: Option<String>,
    pub bundle_id: Option<String>,
    pub launched_pid: Option<u32>,
    pub launch_env: Vec<String>,
    pub exit_code: Option<i32>,
    pub stdout_tail: String,
    pub stderr_tail: String,
    pub remediation: Vec<String>,
    pub checklist: Vec<String>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl DeviceDebugReport {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

pub fn resolve_developer_dir(explicit: Option<&str>) -> String {
    if let Some(d) = explicit.filter(|s| !s.trim().is_empty()) {
        return d.trim().to_string();
    }
    if let Ok(env_d) = std::env::var("DEVELOPER_DIR")
        && !env_d.trim().is_empty() && Path::new(env_d.trim()).is_dir() {
            return env_d.trim().to_string();
        }
    for cand in [
        "/Applications/Xcode-26.6.0.app/Contents/Developer",
        "/Applications/Xcode.app/Contents/Developer",
    ] {
        if Path::new(cand).is_dir() {
            return cand.to_string();
        }
    }
    "/Applications/Xcode.app/Contents/Developer".to_string()
}

pub(crate) fn tail_lines(text: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join("\n")
}

pub(crate) async fn run_cmd_with_dev_dir(
    dev_dir: &str,
    program: &str,
    args: &[String],
) -> Result<(i32, String, String)> {
    let out = Command::new(program)
        .env("DEVELOPER_DIR", dev_dir)
        .args(args)
        .output()
        .await
        .map_err(|e| Error::External(format!("执行 {program} 失败: {e}")))?;
    Ok((
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    ))
}

pub async fn inspect_xcode(dev_dir: &str) -> XcodeInfo {
    let mut xcode_version = String::new();
    let mut build_version = String::new();
    if let Ok((_, stdout, _)) =
        run_cmd_with_dev_dir(dev_dir, "xcodebuild", &["-version".to_string()]).await
    {
        for line in stdout.lines() {
            if let Some(v) = line.strip_prefix("Xcode ") {
                xcode_version = v.trim().to_string();
            } else if let Some(v) = line.strip_prefix("Build version ") {
                build_version = v.trim().to_string();
            }
        }
    }

    let mut ios_sdks = Vec::new();
    if let Ok((_, stdout, _)) =
        run_cmd_with_dev_dir(dev_dir, "xcodebuild", &["-showsdks".to_string()]).await
    {
        for line in stdout.lines() {
            let s = line.trim();
            if s.contains("-sdk iphone") {
                ios_sdks.push(s.to_string());
            }
        }
    }

    let mut ios_runtimes = Vec::new();
    if let Ok((0, stdout, _)) = run_cmd_with_dev_dir(
        dev_dir,
        "xcrun",
        &[
            "simctl".to_string(),
            "runtime".to_string(),
            "list".to_string(),
            "-j".to_string(),
        ],
    )
    .await
        && let Ok(v) = serde_json::from_str::<Value>(&stdout)
            && let Some(map) = v.as_object() {
                for entry in map.values() {
                    let plat = entry
                        .get("platformIdentifier")
                        .and_then(|x| x.as_str())
                        .unwrap_or_default();
                    if plat.contains("iphone") {
                        let ver = entry.get("version").and_then(|x| x.as_str()).unwrap_or("?");
                        let bld = entry.get("build").and_then(|x| x.as_str()).unwrap_or("?");
                        let state = entry.get("state").and_then(|x| x.as_str()).unwrap_or("?");
                        ios_runtimes.push(format!("iOS {ver} ({bld}) [{state}]"));
                    }
                }
            }

    XcodeInfo {
        developer_dir: dev_dir.to_string(),
        xcode_version,
        build_version,
        ios_sdks,
        ios_runtimes,
    }
}

pub async fn list_devices(
    explicit_dev_dir: Option<&str>,
    profile_path: Option<&Path>,
) -> Result<DevicesReport> {
    let dev_dir = resolve_developer_dir(explicit_dev_dir);
    let xcode = inspect_xcode(&dev_dir).await;
    let mut errors = Vec::new();
    let mut warnings = Vec::new();

    let allowed_udids: Option<Vec<String>> = if let Some(p) = profile_path {
        let prof = parse_mobileprovision(p, None)?;
        Some(prof.provisioned_devices)
    } else {
        None
    };

    let tmp = std::env::temp_dir().join(format!(
        "ios_debugger_devices_{}.json",
        std::process::id()
    ));
    let tmp_str = tmp.to_string_lossy().to_string();
    let (code, _stdout, stderr) = run_cmd_with_dev_dir(
        &dev_dir,
        "xcrun",
        &[
            "devicectl".to_string(),
            "list".to_string(),
            "devices".to_string(),
            "--json-output".to_string(),
            tmp_str,
        ],
    )
    .await?;

    let mut devices = Vec::new();
    if code != 0 {
        errors.push(format!("xcrun devicectl list devices 失败 (exit={code}): {}", stderr.trim()));
    } else if let Ok(raw) = std::fs::read_to_string(&tmp) {
        let _ = std::fs::remove_file(&tmp);
        if let Ok(doc) = serde_json::from_str::<Value>(&raw)
            && let Some(arr) = doc
                .pointer("/result/devices")
                .and_then(|v| v.as_array())
            {
                for d in arr {
                    let name = d
                        .pointer("/deviceProperties/name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("unknown")
                        .to_string();
                    let udid = d
                        .pointer("/hardwareProperties/udid")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let core_device_id = d
                        .get("identifier")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let model = d
                        .pointer("/hardwareProperties/marketingName")
                        .and_then(|v| v.as_str())
                        .or_else(|| d.pointer("/hardwareProperties/productType").and_then(|v| v.as_str()))
                        .unwrap_or_default()
                        .to_string();
                    let os_version = d
                        .pointer("/deviceProperties/osVersionNumber")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let connection_state = d
                        .pointer("/connectionProperties/tunnelState")
                        .and_then(|v| v.as_str())
                        .or_else(|| d.pointer("/connectionProperties/pairingState").and_then(|v| v.as_str()))
                        .unwrap_or("unknown")
                        .to_string();
                    let developer_mode = d
                        .pointer("/deviceProperties/developerModeStatus")
                        .and_then(|v| v.as_str())
                        .unwrap_or("unknown")
                        .to_string();
                    let authorized_in_profile = allowed_udids.as_ref().map(|list| {
                        list.iter().any(|x| x.eq_ignore_ascii_case(&udid))
                    });
                    if developer_mode == "disabled" {
                        warnings.push(format!(
                            "设备 `{name}` ({udid}) 未开启开发者模式（设置 → 隐私与安全性 → 开发者模式）"
                        ));
                    }
                    if authorized_in_profile == Some(false) {
                        warnings.push(format!(
                            "设备 `{name}` ({udid}) 未登记在所给 Profile 的 ProvisionedDevices 中"
                        ));
                    }
                    devices.push(IosDeviceSummary {
                        name,
                        udid,
                        core_device_id,
                        model,
                        os_version,
                        connection_state,
                        developer_mode,
                        authorized_in_profile,
                    });
                }
            }
    }

    Ok(DevicesReport {
        xcode,
        devices,
        errors,
        warnings,
    })
}

fn ios_qa_checklist() -> Vec<String> {
    vec![
        "① 冷启动无蓝机器人闪屏、中英文显示名（Anubis Chain / 阿努比斯之链）与 1024 图标正常".to_string(),
        "② Sign in with Apple 登录成功换票（POST https://gamesci-lite.online/c/player/plat_login）且支持应用内删号（DELETE /c/player/me）".to_string(),
        "③ 联机 WSS（wss://ws-a|ws-b.gamesci-lite.online/ws）与 IPv6/ATS 网络通畅，匹配/对局/重连正常".to_string(),
        "④ 灵动岛/刘海 SafeArea、横竖屏布局、触控精准度与 60/120Hz 帧率稳定无卡顿".to_string(),
        "⑤ 音频前后台切换恢复正常，隐私政策页可打开且 console ERROR=0".to_string(),
    ]
}

pub(crate) fn diagnose_ios_error(output: &str) -> Vec<String> {
    let mut tips = Vec::new();
    if output.contains("Developer Mode disabled") {
        tips.push("请在 iPhone 上打开：设置 → 隐私与安全性 → 开发者模式 → 开启并重启确认".to_string());
    }
    if output.contains("kAMDMobileImageMounterDeviceLocked")
        || output.contains("The device is locked")
        || output.contains("developer disk image could not be mounted")
    {
        tips.push("iPhone 无法挂载 Developer Disk Image（通常因为处于锁屏状态或未点「信任此电脑」），请解锁保持亮屏后重试".to_string());
    }
    if output.contains("valid provisioning profile") || output.contains("doesn't include the currently selected device") {
        tips.push("当前设备 UDID 未写入描述文件：请使用 Automatic 签名（-allowProvisioningUpdates）或在 Apple Developer → Devices 登记该 UDID".to_string());
    }
    if output.contains("is not installed. Please download and install the platform") {
        tips.push("Xcode 缺少对应 iOS Platform Runtime：请用 `xcrun simctl runtime list` 核查并补装".to_string());
    }
    if output.contains("Application failed preflight checks")
        || output.contains("FBSOpenApplicationErrorDomain error 3")
    {
        tips.push("App 已安装但首次启动被 iOS 安全预检拦截：请在 iPhone 打开「设置 → 通用 → VPN 与设备管理」信任开发者证书，或确保手机未锁屏后直接点击桌面图标/重跑 launch".to_string());
    }
    tips
}

#[derive(Debug, Clone)]
pub struct LaunchOutcome {
    pub exit_code: i32,
    pub pid: Option<u32>,
    pub stdout: String,
    pub stderr: String,
    pub remediation: Vec<String>,
}

pub fn parse_env_pairs(raw: &[String]) -> Result<Vec<(String, String)>> {
    let mut out = Vec::with_capacity(raw.len());
    for entry in raw {
        let (k, v) = entry.split_once('=').ok_or_else(|| {
            Error::Usage(format!("--env 参数必须为 KEY=VAL 格式，收到 `{entry}`"))
        })?;
        let key = k.trim();
        if key.is_empty() {
            return Err(Error::Usage(format!("--env 键名不能为空: `{entry}`")));
        }
        out.push((key.to_string(), v.to_string()));
    }
    Ok(out)
}

pub async fn launch_app_with_env(
    dev_dir: &str,
    device_target: &str,
    bundle_id: &str,
    launch_env: &[(String, String)],
    terminate_existing: bool,
) -> Result<LaunchOutcome> {
    let tmp = std::env::temp_dir().join(format!(
        "ios_debugger_launch_{}_{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    ));
    let mut args = vec![
        "devicectl".to_string(),
        "device".to_string(),
        "process".to_string(),
        "launch".to_string(),
        "--device".to_string(),
        device_target.to_string(),
        "--json-output".to_string(),
        tmp.display().to_string(),
    ];
    if terminate_existing {
        args.push("--terminate-existing".to_string());
    }
    if !launch_env.is_empty() {
        let mut obj = serde_json::Map::new();
        for (k, v) in launch_env {
            obj.insert(k.clone(), Value::String(v.clone()));
        }
        args.push("-e".to_string());
        args.push(Value::Object(obj).to_string());
    }
    args.push(bundle_id.to_string());

    let (code, stdout, stderr) = run_cmd_with_dev_dir(dev_dir, "xcrun", &args).await?;
    let mut pid: Option<u32> = None;
    if let Ok(raw) = std::fs::read_to_string(&tmp) {
        let _ = std::fs::remove_file(&tmp);
        if let Ok(doc) = serde_json::from_str::<Value>(&raw) {
            pid = doc
                .pointer("/result/process/processIdentifier")
                .and_then(|v| v.as_u64())
                .and_then(|n| u32::try_from(n).ok());
        }
    }
    if pid.is_none() {
        // Fallback: parse "Launched application ... with PID 12345"
        for line in stdout.lines().chain(stderr.lines()) {
            if let Some(pos) = line.find("PID ") {
                let digits: String = line[pos + 4..]
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if let Ok(p) = digits.parse::<u32>() {
                    pid = Some(p);
                    break;
                }
            }
        }
    }
    let combined = format!("{stdout}\n{stderr}");
    let remediation = if code != 0 {
        diagnose_ios_error(&combined)
    } else {
        Vec::new()
    };
    Ok(LaunchOutcome {
        exit_code: code,
        pid,
        stdout,
        stderr,
        remediation,
    })
}

#[allow(clippy::too_many_arguments)]
pub async fn run_device_debug(
    action: &str,
    explicit_dev_dir: Option<&str>,
    project: Option<&Path>,
    scheme: &str,
    configuration: &str,
    team_id: &str,
    bundle_id: &str,
    device_id: Option<&str>,
    app_path: Option<&Path>,
    signing_style: &str,
    profile_specifier: Option<&str>,
    generic_build: bool,
    launch_env: &[(String, String)],
) -> Result<DeviceDebugReport> {
    let dev_dir = resolve_developer_dir(explicit_dev_dir);
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut remediation = Vec::new();

    // Auto-resolve connected device when needed
    let mut resolved_udid = device_id.map(String::from);
    let mut resolved_core_id = device_id.map(String::from);
    if matches!(action, "install" | "launch" | "run" | "build")
        && let Ok(rep) = list_devices(Some(&dev_dir), None).await {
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
                if dev.developer_mode == "disabled" {
                    warnings.push(format!(
                        "目标设备 `{}` 未开启开发者模式",
                        dev.name
                    ));
                }
                resolved_udid = Some(dev.udid);
                resolved_core_id = Some(dev.core_device_id);
            }
        }

    let mut built_app: Option<PathBuf> = app_path.map(PathBuf::from);
    let mut launched_pid: Option<u32> = None;
    let mut last_code = Some(0);
    let mut stdout_acc = String::new();
    let mut stderr_acc = String::new();

    // Step 1: Build (.xcodeproj -> .app)
    if matches!(action, "build" | "run") {
        let proj = project.ok_or_else(|| {
            Error::Usage(format!("action `{action}` 必须提供 --project <path/to/zuma.xcodeproj>"))
        })?;
        if !proj.exists() {
            return Err(Error::Input(format!("Xcode 工程不存在: {}", proj.display())));
        }
        let derived = proj
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("DerivedData-ios-debugger");
        let dest = if generic_build {
            "generic/platform=iOS".to_string()
        } else if let Some(ref udid) = resolved_udid {
            format!("id={udid}")
        } else {
            "generic/platform=iOS".to_string()
        };

        let mut args = vec![
            "-project".to_string(),
            proj.display().to_string(),
            "-scheme".to_string(),
            scheme.to_string(),
            "-configuration".to_string(),
            configuration.to_string(),
            "-destination".to_string(),
            dest,
            "-derivedDataPath".to_string(),
            derived.display().to_string(),
            format!("DEVELOPMENT_TEAM={team_id}"),
        ];
        if signing_style.eq_ignore_ascii_case("manual") {
            args.push("CODE_SIGN_STYLE=Manual".to_string());
            if let Some(ps) = profile_specifier {
                args.push(format!("PROVISIONING_PROFILE_SPECIFIER={ps}"));
            }
        } else {
            args.push("CODE_SIGN_STYLE=Automatic".to_string());
            args.push("CODE_SIGN_IDENTITY=Apple Development".to_string());
            args.push("-allowProvisioningUpdates".to_string());
            args.push("-allowProvisioningDeviceRegistration".to_string());
        }
        args.push("build".to_string());

        let (code, stdout, stderr) = run_cmd_with_dev_dir(&dev_dir, "xcodebuild", &args).await?;
        last_code = Some(code);
        stdout_acc = stdout;
        stderr_acc = stderr;
        if code != 0 {
            let combined = format!("{stdout_acc}\n{stderr_acc}");
            remediation.extend(diagnose_ios_error(&combined));
            errors.push(format!("xcodebuild build 失败 (exit={code})"));
        } else {
            let cfg_dir = format!("{configuration}-iphoneos");
            let candidate = derived.join("Build/Products").join(cfg_dir).join(format!("{scheme}.app"));
            if candidate.is_dir() {
                built_app = Some(candidate);
            } else {
                errors.push(format!("构建成功但未找到产物: {}", candidate.display()));
            }
        }
    }

    // Step 2: Install (.app -> device)
    if errors.is_empty() && matches!(action, "install" | "run") {
        let app = built_app.as_ref().ok_or_else(|| {
            Error::Usage("install 需要 --app <path/to/zuma.app> 或先经 run/build 产出".to_string())
        })?;
        let dev = resolved_core_id
            .as_deref()
            .or(resolved_udid.as_deref())
            .ok_or_else(|| Error::External("未发现已连接的 iOS 真机设备".to_string()))?;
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
        last_code = Some(code);
        stdout_acc = stdout;
        stderr_acc = stderr;
        if code != 0 {
            let combined = format!("{stdout_acc}\n{stderr_acc}");
            remediation.extend(diagnose_ios_error(&combined));
            errors.push(format!("devicectl device install app 失败 (exit={code})"));
        }
    }

    // Step 3: Launch (bundle_id -> device)
    if errors.is_empty() && matches!(action, "launch" | "run") {
        let dev = resolved_core_id
            .as_deref()
            .or(resolved_udid.as_deref())
            .ok_or_else(|| Error::External("未发现已连接的 iOS 真机设备".to_string()))?;
        let out = launch_app_with_env(
            &dev_dir,
            dev,
            bundle_id,
            launch_env,
            !launch_env.is_empty(),
        )
        .await?;
        last_code = Some(out.exit_code);
        launched_pid = out.pid;
        stdout_acc = out.stdout;
        stderr_acc = out.stderr;
        if out.exit_code != 0 {
            remediation.extend(out.remediation);
            errors.push(format!(
                "devicectl device process launch 失败 (exit={})",
                out.exit_code
            ));
        }
    }

    if !matches!(action, "build" | "install" | "launch" | "run") {
        return Err(Error::Usage(format!(
            "不支持的 action `{action}`，可选: build | install | launch | run"
        )));
    }

    Ok(DeviceDebugReport {
        action: action.to_string(),
        developer_dir: dev_dir,
        project: project.map(|p| p.display().to_string()),
        app_path: built_app.map(|p| p.display().to_string()),
        device_udid: resolved_udid,
        core_device_id: resolved_core_id,
        bundle_id: Some(bundle_id.to_string()),
        launched_pid,
        launch_env: launch_env
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect(),
        exit_code: last_code,
        stdout_tail: tail_lines(&stdout_acc, 40),
        stderr_tail: tail_lines(&stderr_acc, 40),
        remediation,
        checklist: ios_qa_checklist(),
        errors,
        warnings,
    })
}
