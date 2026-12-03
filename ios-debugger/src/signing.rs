//! iOS signing asset inspection: `.mobileprovision`, `.cer`, `.p12`, and macOS Keychain identities.
//!
//! Parses `.mobileprovision` XML plist directly from the DER CMS envelope without calling
//! `security cms -D`, avoiding headless macOS LaunchDaemon keychain write failures.

use crate::binary_check::sha256_hex;
use crate::error::{Error, Result};
use serde::Serialize;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Serialize)]
pub struct CertSummary {
    pub sha256: String,
    pub subject: String,
    pub issuer: String,
    pub serial: String,
    pub not_after: String,
    pub matches_expected: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProfileSummary {
    pub file: String,
    pub size_bytes: u64,
    pub file_sha256: String,
    pub name: String,
    pub uuid: String,
    pub app_id_name: String,
    pub team_name: String,
    pub team_ids: Vec<String>,
    pub application_identifier: String,
    pub apple_signin_enabled: bool,
    pub get_task_allow: Option<bool>,
    pub beta_reports_active: Option<bool>,
    pub profile_kind: String,
    pub provisioned_devices: Vec<String>,
    pub creation_date: String,
    pub expiration_date: String,
    pub certificates: Vec<CertSummary>,
}

#[derive(Debug, Clone, Serialize)]
pub struct KeychainSummary {
    pub valid_identities: Vec<String>,
    pub wwdr_g3_installed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SigningInspectReport {
    pub profile: Option<ProfileSummary>,
    pub cert: Option<CertSummary>,
    pub p12_certs: Vec<CertSummary>,
    pub keychain: Option<KeychainSummary>,
    pub expected_cert_sha256: Option<String>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl SigningInspectReport {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

pub fn normalize_sha256(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_hexdigit())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Extract XML plist bytes from a `.mobileprovision` CMS envelope without touching any keychain.
pub fn extract_mobileprovision_plist_bytes(raw: &[u8]) -> Result<&[u8]> {
    let start_tag = b"<?xml";
    let end_tag = b"</plist>";
    let s = raw
        .windows(start_tag.len())
        .position(|w| w == start_tag)
        .ok_or_else(|| Error::Input("描述文件不含 <?xml plist 载荷".to_string()))?;
    let e = raw[s..]
        .windows(end_tag.len())
        .position(|w| w == end_tag)
        .ok_or_else(|| Error::Input("描述文件缺少 </plist> 结束标签".to_string()))?;
    Ok(&raw[s..s + e + end_tag.len()])
}

pub fn inspect_der_cert(der: &[u8], expected_hex: Option<&str>) -> CertSummary {
    let sha = sha256_hex(der);
    let matches_expected = expected_hex.map(|exp| normalize_sha256(exp) == sha);
    let mut subject = String::new();
    let mut issuer = String::new();
    let mut serial = String::new();
    let mut not_after = String::new();

    if let Ok(mut child) = Command::new("openssl")
        .args([
            "x509",
            "-inform",
            "DER",
            "-noout",
            "-subject",
            "-issuer",
            "-serial",
            "-enddate",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(der);
        }
        if let Ok(out) = child.wait_with_output() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                if let Some(v) = line.strip_prefix("subject=") {
                    subject = v.trim().to_string();
                } else if let Some(v) = line.strip_prefix("issuer=") {
                    issuer = v.trim().to_string();
                } else if let Some(v) = line.strip_prefix("serial=") {
                    serial = v.trim().to_string();
                } else if let Some(v) = line.strip_prefix("notAfter=") {
                    not_after = v.trim().to_string();
                }
            }
        }
    }

    CertSummary {
        sha256: sha,
        subject,
        issuer,
        serial,
        not_after,
        matches_expected,
    }
}

pub fn parse_mobileprovision(
    path: &Path,
    expected_cert_sha256: Option<&str>,
) -> Result<ProfileSummary> {
    if !path.is_file() {
        return Err(Error::Input(format!("描述文件不存在: {}", path.display())));
    }
    let raw = fs::read(path)?;
    let size_bytes = raw.len() as u64;
    let file_sha256 = sha256_hex(&raw);
    let xml = extract_mobileprovision_plist_bytes(&raw)?;
    let val = plist::Value::from_reader_xml(xml)
        .map_err(|e| Error::Input(format!("解析描述文件 XML plist 失败: {e}")))?;
    let dict = val
        .as_dictionary()
        .ok_or_else(|| Error::Input("描述文件根节点不是 plist dict".to_string()))?;

    let get_str = |k: &str| -> String {
        dict.get(k)
            .and_then(|v| v.as_string())
            .unwrap_or_default()
            .to_string()
    };
    let get_date = |k: &str| -> String {
        dict.get(k)
            .and_then(|v| v.as_date())
            .map(|d| d.to_xml_format())
            .unwrap_or_default()
    };

    let team_ids: Vec<String> = dict
        .get("TeamIdentifier")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_string().map(String::from))
                .collect()
        })
        .unwrap_or_default();

    let provisioned_devices: Vec<String> = dict
        .get("ProvisionedDevices")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_string().map(String::from))
                .collect()
        })
        .unwrap_or_default();

    let ent = dict.get("Entitlements").and_then(|v| v.as_dictionary());
    let application_identifier = ent
        .and_then(|e| e.get("application-identifier"))
        .and_then(|v| v.as_string())
        .unwrap_or_default()
        .to_string();
    let get_task_allow = ent
        .and_then(|e| e.get("get-task-allow"))
        .and_then(|v| v.as_boolean());
    let beta_reports_active = ent
        .and_then(|e| e.get("beta-reports-active"))
        .and_then(|v| v.as_boolean());
    let apple_signin_enabled = ent
        .and_then(|e| e.get("com.apple.developer.applesignin"))
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().any(|x| x.as_string() == Some("Default")))
        .unwrap_or(false);

    let provisions_all = dict
        .get("ProvisionsAllDevices")
        .and_then(|v| v.as_boolean())
        .unwrap_or(false);

    let profile_kind = if provisions_all {
        "enterprise".to_string()
    } else if !provisioned_devices.is_empty() && get_task_allow == Some(true) {
        "development".to_string()
    } else if !provisioned_devices.is_empty() {
        "ad-hoc".to_string()
    } else if beta_reports_active == Some(true) || get_task_allow == Some(false) {
        "app-store".to_string()
    } else {
        "unknown".to_string()
    };

    let certificates: Vec<CertSummary> = dict
        .get("DeveloperCertificates")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_data())
                .map(|der| inspect_der_cert(der, expected_cert_sha256))
                .collect()
        })
        .unwrap_or_default();

    Ok(ProfileSummary {
        file: path.display().to_string(),
        size_bytes,
        file_sha256,
        name: get_str("Name"),
        uuid: get_str("UUID"),
        app_id_name: get_str("AppIDName"),
        team_name: get_str("TeamName"),
        team_ids,
        application_identifier,
        apple_signin_enabled,
        get_task_allow,
        beta_reports_active,
        profile_kind,
        provisioned_devices,
        creation_date: get_date("CreationDate"),
        expiration_date: get_date("ExpirationDate"),
        certificates,
    })
}

fn inspect_p12_file(
    path: &Path,
    password: &str,
    expected_cert_sha256: Option<&str>,
) -> Result<Vec<CertSummary>> {
    if !path.is_file() {
        return Err(Error::Input(format!(".p12 文件不存在: {}", path.display())));
    }
    // Try standard openssl pkcs12 (with -legacy fallback for macOS Keychain RC2/3DES p12 exports)
    let pass_arg = format!("pass:{password}");
    let run_pkcs12 = |legacy: bool| {
        let mut cmd = Command::new("openssl");
        cmd.args(["pkcs12", "-in"])
            .arg(path)
            .args(["-clcerts", "-nokeys", "-passin", &pass_arg]);
        if legacy {
            cmd.arg("-legacy");
        }
        cmd.output()
    };

    let first = run_pkcs12(false)
        .map_err(|e| Error::External(format!("调用 openssl pkcs12 失败: {e}")))?;
    let out = if first.status.success() {
        first
    } else {
        let first_err = String::from_utf8_lossy(&first.stderr);
        if first_err.contains("unsupported") || first_err.contains("RC2") {
            match run_pkcs12(true) {
                Ok(legacy_out) if legacy_out.status.success() => legacy_out,
                _ => first,
            }
        } else {
            first
        }
    };

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(Error::Input(format!(
            "解析 .p12 失败（密码错误或文件损坏）: {stderr}"
        )));
    }

    let pem = String::from_utf8_lossy(&out.stdout);
    let mut certs = Vec::new();
    for part in pem.split("-----BEGIN CERTIFICATE-----").skip(1) {
        if let Some((body_part, _)) = part.split_once("-----END CERTIFICATE-----") {
            let full_pem =
                format!("-----BEGIN CERTIFICATE-----{body_part}-----END CERTIFICATE-----\n");
            if let Ok(mut child) = Command::new("openssl")
                .args(["x509", "-outform", "DER"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(full_pem.as_bytes());
                }
                if let Ok(der_out) = child.wait_with_output()
                    && der_out.status.success() && !der_out.stdout.is_empty() {
                        certs.push(inspect_der_cert(&der_out.stdout, expected_cert_sha256));
                    }
            }
        }
    }
    Ok(certs)
}

pub fn inspect_local_keychain() -> KeychainSummary {
    let mut valid_identities = Vec::new();
    if let Ok(out) = Command::new("security")
        .args(["find-identity", "-v", "-p", "codesigning"])
        .output()
    {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let trimmed = line.trim();
            if trimmed.chars().next().is_some_and(|c| c.is_ascii_digit()) && trimmed.contains('"') {
                valid_identities.push(trimmed.to_string());
            }
        }
    }

    let mut wwdr_g3_installed = false;
    for kc in [
        "/Library/Keychains/System.keychain",
        "login.keychain-db",
    ] {
        if let Ok(out) = Command::new("security")
            .args([
                "find-certificate",
                "-a",
                "-p",
                "-c",
                "Apple Worldwide Developer Relations",
                kc,
            ])
            .output()
        {
            let pem = String::from_utf8_lossy(&out.stdout);
            for part in pem.split("-----BEGIN CERTIFICATE-----").skip(1) {
                if let Some((b, _)) = part.split_once("-----END CERTIFICATE-----") {
                    let full = format!(
                        "-----BEGIN CERTIFICATE-----{b}-----END CERTIFICATE-----\n"
                    );
                    if let Ok(mut child) = Command::new("openssl")
                        .args(["x509", "-noout", "-subject", "-enddate"])
                        .stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::null())
                        .spawn()
                    {
                        if let Some(mut stdin) = child.stdin.take() {
                            let _ = stdin.write_all(full.as_bytes());
                        }
                        if let Ok(o) = child.wait_with_output() {
                            let info = String::from_utf8_lossy(&o.stdout);
                            if info.contains("G3") || info.contains("2030") {
                                wwdr_g3_installed = true;
                            }
                        }
                    }
                }
            }
        }
    }

    KeychainSummary {
        valid_identities,
        wwdr_g3_installed,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn run_inspect_signing(
    profile_path: Option<&Path>,
    cert_path: Option<&Path>,
    p12_path: Option<&Path>,
    p12_password_env: Option<&str>,
    expected_bundle_id: Option<&str>,
    expected_team_id: Option<&str>,
    expected_kind: Option<&str>,
    expected_cert_sha256: Option<&str>,
    require_apple_signin: bool,
    check_device_udid: Option<&str>,
    include_keychain: bool,
) -> Result<SigningInspectReport> {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let norm_expected = expected_cert_sha256.map(normalize_sha256);

    let profile = if let Some(p) = profile_path {
        let prof = parse_mobileprovision(p, norm_expected.as_deref())?;
        if let Some(want_bid) = expected_bundle_id {
            let suffix = format!(".{want_bid}");
            if !prof.application_identifier.ends_with(&suffix) {
                errors.push(format!(
                    "Profile application-identifier `{}` 不匹配期望 Bundle ID `{want_bid}`",
                    prof.application_identifier
                ));
            }
        }
        if let Some(want_team) = expected_team_id
            && !prof.team_ids.iter().any(|t| t == want_team) {
                errors.push(format!(
                    "Profile TeamIdentifier `{:?}` 不匹配期望 Team `{want_team}`",
                    prof.team_ids
                ));
            }
        if let Some(want_kind) = expected_kind
            && prof.profile_kind != want_kind {
                errors.push(format!(
                    "Profile 类型为 `{}`，期望 `{want_kind}`",
                    prof.profile_kind
                ));
            }
        if require_apple_signin && !prof.apple_signin_enabled {
            errors.push("Profile Entitlements 缺少 com.apple.developer.applesignin=['Default']".to_string());
        }
        if let Some(udid) = check_device_udid {
            if prof.profile_kind == "development" || prof.profile_kind == "ad-hoc" {
                if !prof.provisioned_devices.iter().any(|d| d.eq_ignore_ascii_case(udid)) {
                    errors.push(format!(
                        "目标设备 UDID `{udid}` 未包含在该 Profile 的 ProvisionedDevices ({:?}) 中",
                        prof.provisioned_devices
                    ));
                }
            } else {
                warnings.push(format!(
                    "Profile 类型为 `{}`（无设备列表），忽略 UDID 匹配检查",
                    prof.profile_kind
                ));
            }
        }
        if let Some(ref exp) = norm_expected
            && !prof.certificates.iter().any(|c| c.sha256 == *exp) {
                errors.push(format!(
                    "Profile 内嵌证书 SHA-256 与期望 `{exp}` 不匹配"
                ));
            }
        Some(prof)
    } else {
        None
    };

    let cert = if let Some(c) = cert_path {
        if !c.is_file() {
            return Err(Error::Input(format!("证书文件不存在: {}", c.display())));
        }
        let der = fs::read(c)?;
        let summary = inspect_der_cert(&der, norm_expected.as_deref());
        if let Some(ref exp) = norm_expected
            && summary.sha256 != *exp {
                errors.push(format!(
                    "证书 {} SHA-256=`{}` 与期望 `{exp}` 不匹配",
                    c.display(),
                    summary.sha256
                ));
            }
        Some(summary)
    } else {
        None
    };

    let mut p12_certs = Vec::new();
    if let Some(p12) = p12_path {
        let env_name = p12_password_env.unwrap_or("IOS_DIST_P12_PASSWORD");
        let pass = std::env::var(env_name).unwrap_or_default();
        if pass.is_empty() {
            warnings.push(format!(
                "环境变量 `{env_name}` 为空，尝试空密码读取 .p12（若加密请通过环境变量传入密码，勿放命令行参数）"
            ));
        }
        p12_certs = inspect_p12_file(p12, &pass, norm_expected.as_deref())?;
        if p12_certs.is_empty() {
            errors.push(format!(".p12 内未解析到任何证书: {}", p12.display()));
        }
        if let Some(ref exp) = norm_expected
            && !p12_certs.iter().any(|c| c.sha256 == *exp) {
                let got: Vec<&str> = p12_certs.iter().map(|c| c.sha256.as_str()).collect();
                errors.push(format!(
                    ".p12 内证书 SHA-256 不匹配期望 `{exp}`，实际为 {got:?}（请确认未误导自签证书）"
                ));
            }
    }

    let keychain = if include_keychain || (profile.is_none() && cert.is_none() && p12_path.is_none()) {
        let kc = inspect_local_keychain();
        if !kc.wwdr_g3_installed {
            warnings.push("本机钥匙串未检出 Apple WWDR G3 中间证书（2030 年到期），无头签名可能报 CSSMERR_TP_NOT_TRUSTED".to_string());
        }
        Some(kc)
    } else {
        None
    };

    Ok(SigningInspectReport {
        profile,
        cert,
        p12_certs,
        keychain,
        expected_cert_sha256: norm_expected,
        errors,
        warnings,
    })
}
