//! Pure-Rust Google Play Android Publisher API v3 client with 3 auth modes:
//! 1) Direct OAuth2 Bearer access token (`--access-token` / `GP_ACCESS_TOKEN`)
//! 2) Service Account JSON key (`--service-account` / `GP_SERVICE_ACCOUNT_PATH` / `GOOGLE_APPLICATION_CREDENTIALS`)
//!    using pure-Rust RS256 PKCS#8 JWT exchange (zero Python / gcloud required)
//! 3) `gcloud` Service Account Impersonation (`--impersonate-sa` / `GP_IMPERSONATE_SERVICE_ACCOUNT`)

use crate::error::{ReleaseError, Result};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE};
use rsa::RsaPrivateKey;
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::DecodePrivateKey;
use rsa::signature::{SignatureEncoding, Signer};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::Sha256;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::process::Command;

pub const API_BASE: &str = "https://androidpublisher.googleapis.com/androidpublisher/v3/applications";
pub const UPLOAD_BASE: &str =
    "https://androidpublisher.googleapis.com/upload/androidpublisher/v3/applications";
pub const OAUTH_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
pub const PLAY_SCOPE: &str = "https://www.googleapis.com/auth/androidpublisher";
pub const CLOUD_PLATFORM_SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";

#[derive(Debug, Deserialize)]
struct ServiceAccountJson {
    client_email: String,
    private_key: String,
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    token_uri: Option<String>,
}

#[derive(Debug, Clone)]
pub enum GpAuth {
    AccessToken {
        token: String,
        source: String,
    },
    ServiceAccount {
        path: PathBuf,
        client_email: String,
        project_id: Option<String>,
        token_uri: String,
        private_key_pem: String,
    },
    GcloudImpersonate {
        service_account: String,
        gcloud_bin: PathBuf,
    },
    GcloudUser {
        gcloud_bin: PathBuf,
    },
}

impl GpAuth {
    pub fn load(
        service_account: Option<PathBuf>,
        impersonate_sa: Option<String>,
        access_token: Option<String>,
    ) -> Result<Self> {
        let tok = access_token
            .or_else(|| std::env::var("GP_ACCESS_TOKEN").ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(token) = tok {
            return Ok(GpAuth::AccessToken {
                token,
                source: "access_token".into(),
            });
        }

        let sa_path = service_account
            .or_else(|| {
                std::env::var("GP_SERVICE_ACCOUNT_PATH")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .map(PathBuf::from)
            })
            .or_else(|| {
                std::env::var("GOOGLE_APPLICATION_CREDENTIALS")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .map(PathBuf::from)
            });
        if let Some(path) = sa_path {
            return Self::load_service_account_json(&path);
        }

        let imp = impersonate_sa
            .or_else(|| std::env::var("GP_IMPERSONATE_SERVICE_ACCOUNT").ok())
            .or_else(|| std::env::var("GOOGLE_IMPERSONATE_SERVICE_ACCOUNT").ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(service_account) = imp {
            let gcloud_bin = find_gcloud_binary().ok_or_else(|| {
                ReleaseError::Auth(
                    "已配置 --impersonate-sa / GP_IMPERSONATE_SERVICE_ACCOUNT，但未找到 gcloud 可执行文件（已检查 PATH / /opt/homebrew/bin/gcloud / /usr/local/bin/gcloud / ~/google-cloud-sdk/bin/gcloud）"
                        .into(),
                )
            })?;
            return Ok(GpAuth::GcloudImpersonate {
                service_account,
                gcloud_bin,
            });
        }

        Err(ReleaseError::Auth(
            "缺少 Google Play API 凭据：请提供以下任一方式：\n\
             1) --service-account <sa.json> 或环境变量 GP_SERVICE_ACCOUNT_PATH（推荐，纯 Rust RS256 零依赖）；\n\
             2) --impersonate-sa <sa@project.iam.gserviceaccount.com> 或 GP_IMPERSONATE_SERVICE_ACCOUNT（走本机 gcloud ADC 模拟）；\n\
             3) --access-token <token> 或 GP_ACCESS_TOKEN。"
                .into(),
        ))
    }

    /// Loads explicit credentials or falls back to local `gcloud auth print-access-token` user login
    /// (for Firebase Management API / Cloud Platform commands).
    pub fn load_with_gcloud_fallback(
        service_account: Option<PathBuf>,
        impersonate_sa: Option<String>,
        access_token: Option<String>,
    ) -> Result<Self> {
        let tok = access_token
            .or_else(|| std::env::var("FIREBASE_ACCESS_TOKEN").ok())
            .filter(|s| !s.trim().is_empty());
        match Self::load(service_account, impersonate_sa, tok) {
            Ok(auth) => Ok(auth),
            Err(orig_err) => {
                if let Some(gcloud_bin) = find_gcloud_binary() {
                    Ok(GpAuth::GcloudUser { gcloud_bin })
                } else {
                    Err(orig_err)
                }
            }
        }
    }

    pub fn load_service_account_json(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path).map_err(|e| {
            ReleaseError::Auth(format!(
                "无法读取 Google Service Account JSON {}: {e}",
                path.display()
            ))
        })?;
        let parsed: ServiceAccountJson = serde_json::from_str(&raw).map_err(|e| {
            ReleaseError::Auth(format!(
                "Service Account JSON 格式无效（需含 client_email / private_key）{}: {e}",
                path.display()
            ))
        })?;
        if parsed.client_email.trim().is_empty() || !parsed.client_email.contains('@') {
            return Err(ReleaseError::Auth(
                "Service Account JSON 中 client_email 无效".into(),
            ));
        }
        // Validate PKCS#8 RSA key upfront so `--dry-run` catches malformed keys immediately.
        let _ = RsaPrivateKey::from_pkcs8_pem(&parsed.private_key).map_err(|e| {
            ReleaseError::Auth(format!(
                "Service Account private_key PKCS#8 RSA 解析失败: {e}"
            ))
        })?;
        Ok(GpAuth::ServiceAccount {
            path: path.to_path_buf(),
            client_email: parsed.client_email.trim().to_string(),
            project_id: parsed.project_id,
            token_uri: parsed
                .token_uri
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| OAUTH_TOKEN_URL.to_string()),
            private_key_pem: parsed.private_key,
        })
    }

    pub fn summary_json(&self) -> Value {
        match self {
            GpAuth::AccessToken { source, .. } => json!({
                "mode": "access_token",
                "source": source,
            }),
            GpAuth::ServiceAccount {
                path,
                client_email,
                project_id,
                token_uri,
                ..
            } => json!({
                "mode": "service_account_json",
                "client_email": client_email,
                "project_id": project_id,
                "token_uri": token_uri,
                "key_path": path.display().to_string(),
            }),
            GpAuth::GcloudImpersonate {
                service_account,
                gcloud_bin,
            } => json!({
                "mode": "gcloud_impersonate",
                "service_account": service_account,
                "gcloud_bin": gcloud_bin.display().to_string(),
            }),
            GpAuth::GcloudUser { gcloud_bin } => json!({
                "mode": "gcloud_user",
                "gcloud_bin": gcloud_bin.display().to_string(),
            }),
        }
    }

    pub fn validate_local(&self) -> Result<Value> {
        match self {
            GpAuth::AccessToken { token, .. } => {
                if token.len() < 16 {
                    return Err(ReleaseError::Auth("access_token 长度过短".into()));
                }
                Ok(json!({ "local_valid": true, "mode": "access_token" }))
            }
            GpAuth::ServiceAccount {
                client_email,
                token_uri,
                private_key_pem,
                ..
            } => {
                let jwt = sign_rs256_jwt(client_email, PLAY_SCOPE, token_uri, private_key_pem, 300)?;
                Ok(json!({
                    "local_valid": true,
                    "mode": "service_account_json",
                    "client_email": client_email,
                    "jwt_segments": jwt.split('.').count(),
                }))
            }
            GpAuth::GcloudImpersonate {
                service_account,
                gcloud_bin,
            } => {
                if !service_account.contains('@') {
                    return Err(ReleaseError::Auth(format!(
                        "无效的 Service Account 邮箱: {service_account}"
                    )));
                }
                Ok(json!({
                    "local_valid": true,
                    "mode": "gcloud_impersonate",
                    "service_account": service_account,
                    "gcloud_bin": gcloud_bin.display().to_string(),
                }))
            }
            GpAuth::GcloudUser { gcloud_bin } => Ok(json!({
                "local_valid": true,
                "mode": "gcloud_user",
                "gcloud_bin": gcloud_bin.display().to_string(),
            })),
        }
    }

    pub async fn fetch_access_token_for_scope(
        &self,
        http: &reqwest::Client,
        scope: &str,
    ) -> Result<String> {
        match self {
            GpAuth::AccessToken { token, .. } => Ok(token.clone()),
            GpAuth::ServiceAccount {
                client_email,
                token_uri,
                private_key_pem,
                ..
            } => {
                let assertion =
                    sign_rs256_jwt(client_email, scope, token_uri, private_key_pem, 300)?;
                let resp = http
                    .post(token_uri)
                    .form(&[
                        ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
                        ("assertion", assertion.as_str()),
                    ])
                    .send()
                    .await?;
                let status = resp.status().as_u16();
                let text = resp.text().await.unwrap_or_default();
                if !(200..300).contains(&status) {
                    return Err(ReleaseError::Api {
                        status,
                        message: format!(
                            "Google OAuth2 换取 access_token 失败: {}",
                            extract_google_error(&text).unwrap_or_else(|| text.chars().take(500).collect())
                        ),
                    });
                }
                let v: Value = serde_json::from_str(&text)?;
                let token = v["access_token"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        ReleaseError::Auth("OAuth2 响应中缺少 access_token 字段".into())
                    })?;
                Ok(token.to_string())
            }
            GpAuth::GcloudImpersonate {
                service_account,
                gcloud_bin,
            } => {
                let out = Command::new(gcloud_bin)
                    .args([
                        "auth",
                        "print-access-token",
                        "--quiet",
                        &format!("--impersonate-service-account={service_account}"),
                        &format!("--scopes={scope}"),
                    ])
                    .stdin(Stdio::null())
                    .output()
                    .await
                    .map_err(|e| ReleaseError::External(format!("调用 gcloud 失败: {e}")))?;
                if !out.status.success() {
                    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    let hint = if stderr.contains("Reauthentication")
                        || stderr.contains("reauth")
                        || stderr.contains("expired")
                        || stderr.contains("not logged in")
                    {
                        "（请先在本机终端运行 `gcloud auth login` 刷新登录态，或改用 --service-account <sa.json>）"
                    } else {
                        "（请确认当前 gcloud 账号拥有该 SA 的 roles/iam.serviceAccountTokenCreator 权限）"
                    };
                    return Err(ReleaseError::Auth(format!(
                        "gcloud 获取模拟访问令牌失败: {stderr} {hint}"
                    )));
                }
                let token = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if token.is_empty() {
                    return Err(ReleaseError::Auth(
                        "gcloud print-access-token 返回空字符串".into(),
                    ));
                }
                Ok(token)
            }
            GpAuth::GcloudUser { gcloud_bin } => {
                let out = Command::new(gcloud_bin)
                    .args(["auth", "print-access-token", "--quiet"])
                    .stdin(Stdio::null())
                    .output()
                    .await
                    .map_err(|e| ReleaseError::External(format!("调用 gcloud 失败: {e}")))?;
                if !out.status.success() {
                    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    return Err(ReleaseError::Auth(format!(
                        "gcloud 获取用户访问令牌失败: {stderr}（请先运行 `gcloud auth login` 或提供 --service-account / --access-token）"
                    )));
                }
                let token = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if token.is_empty() {
                    return Err(ReleaseError::Auth(
                        "gcloud print-access-token 返回空字符串".into(),
                    ));
                }
                Ok(token)
            }
        }
    }
}

pub fn find_gcloud_binary() -> Option<PathBuf> {
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("gcloud");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let mut extra = vec![
        PathBuf::from("/opt/homebrew/bin/gcloud"),
        PathBuf::from("/opt/homebrew/share/google-cloud-sdk/bin/gcloud"),
        PathBuf::from("/usr/local/bin/gcloud"),
        PathBuf::from("/usr/bin/gcloud"),
    ];
    if let Ok(home) = std::env::var("HOME") {
        extra.push(PathBuf::from(&home).join("google-cloud-sdk/bin/gcloud"));
    }
    extra.into_iter().find(|p| p.is_file())
}

pub fn sign_rs256_jwt(
    client_email: &str,
    scope: &str,
    aud: &str,
    private_key_pem: &str,
    ttl_secs: u64,
) -> Result<String> {
    let private_key = RsaPrivateKey::from_pkcs8_pem(private_key_pem)
        .map_err(|e| ReleaseError::Auth(format!("无效的 RSA PKCS#8 私钥: {e}")))?;
    let signing_key = SigningKey::<Sha256>::new(private_key);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| ReleaseError::Auth(format!("系统时钟异常: {e}")))?
        .as_secs();
    let exp = now + ttl_secs.clamp(60, 3600);

    let header = json!({
        "alg": "RS256",
        "typ": "JWT",
    });
    let claims = json!({
        "iss": client_email,
        "scope": scope,
        "aud": aud,
        "iat": now.saturating_sub(30),
        "exp": exp,
    });

    let h_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&header)?);
    let c_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims)?);
    let signing_input = format!("{h_b64}.{c_b64}");
    let sig = signing_key.sign(signing_input.as_bytes());
    let sig_b64 = URL_SAFE_NO_PAD.encode(sig.to_bytes());
    Ok(format!("{signing_input}.{sig_b64}"))
}

pub struct GpClient {
    http: reqwest::Client,
    upload_http: reqwest::Client,
    token: String,
    api_base: String,
    upload_base: String,
}

impl GpClient {
    pub async fn connect(auth: &GpAuth) -> Result<Self> {
        Self::connect_with_scope(auth, PLAY_SCOPE).await
    }

    pub async fn connect_with_scope(auth: &GpAuth, scope: &str) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .user_agent(format!("gp-release/{}", env!("CARGO_PKG_VERSION")))
            .build()?;
        let upload_http = reqwest::Client::builder()
            .timeout(Duration::from_secs(600))
            .user_agent(format!("gp-release/{}", env!("CARGO_PKG_VERSION")))
            .build()?;
        let token = auth.fetch_access_token_for_scope(&http, scope).await?;
        Ok(Self {
            http,
            upload_http,
            token,
            api_base: API_BASE.to_string(),
            upload_base: UPLOAD_BASE.to_string(),
        })
    }

    fn bearer(&self) -> String {
        format!("Bearer {}", self.token)
    }

    pub fn edit_base(&self, package_name: &str, edit_id: &str) -> String {
        format!(
            "{}/{}/edits/{}",
            self.api_base,
            url_encode_segment(package_name),
            url_encode_segment(edit_id)
        )
    }

    pub fn upload_edit_base(&self, package_name: &str, edit_id: &str) -> String {
        format!(
            "{}/{}/edits/{}",
            self.upload_base,
            url_encode_segment(package_name),
            url_encode_segment(edit_id)
        )
    }

    async fn decode(resp: reqwest::Response) -> Result<Value> {
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        if (200..300).contains(&status) {
            if text.trim().is_empty() {
                return Ok(json!({ "ok": true, "status": status }));
            }
            return Ok(serde_json::from_str(&text).unwrap_or_else(|_| json!({ "raw": text })));
        }
        let msg = extract_google_error(&text).unwrap_or_else(|| {
            if text.trim().is_empty() {
                format!("HTTP {status}")
            } else {
                text.chars().take(800).collect()
            }
        });
        Err(ReleaseError::Api {
            status,
            message: msg,
        })
    }

    pub async fn get_url(&self, url: &str) -> Result<Value> {
        let resp = self
            .http
            .get(url)
            .header(AUTHORIZATION, self.bearer())
            .header(ACCEPT, "application/json")
            .send()
            .await?;
        Self::decode(resp).await
    }

    pub async fn post_json(&self, url: &str, body: &Value) -> Result<Value> {
        let resp = self
            .http
            .post(url)
            .header(AUTHORIZATION, self.bearer())
            .header(ACCEPT, "application/json")
            .header(CONTENT_TYPE, "application/json")
            .json(body)
            .send()
            .await?;
        Self::decode(resp).await
    }

    pub async fn put_json(&self, url: &str, body: &Value) -> Result<Value> {
        let resp = self
            .http
            .put(url)
            .header(AUTHORIZATION, self.bearer())
            .header(ACCEPT, "application/json")
            .header(CONTENT_TYPE, "application/json")
            .json(body)
            .send()
            .await?;
        Self::decode(resp).await
    }

    pub async fn delete_url(&self, url: &str) -> Result<Value> {
        let resp = self
            .http
            .delete(url)
            .header(AUTHORIZATION, self.bearer())
            .header(ACCEPT, "application/json")
            .send()
            .await?;
        Self::decode(resp).await
    }

    pub async fn upload_media(
        &self,
        url: &str,
        content_type: &str,
        bytes: Vec<u8>,
    ) -> Result<Value> {
        let resp = self
            .upload_http
            .post(url)
            .header(AUTHORIZATION, self.bearer())
            .header(ACCEPT, "application/json")
            .header(CONTENT_TYPE, content_type)
            .body(bytes)
            .send()
            .await?;
        Self::decode(resp).await
    }

    pub async fn insert_edit(&self, package_name: &str) -> Result<String> {
        let url = format!("{}/{}/edits", self.api_base, url_encode_segment(package_name));
        let v = self.post_json(&url, &json!({})).await?;
        v["id"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .ok_or_else(|| ReleaseError::Api {
                status: 500,
                message: format!("edits.insert 未返回 edit id: {v}"),
            })
    }

    pub async fn validate_edit(&self, package_name: &str, edit_id: &str) -> Result<Value> {
        let url = format!("{}:validate", self.edit_base(package_name, edit_id));
        self.post_json(&url, &json!({})).await
    }

    pub async fn commit_edit(
        &self,
        package_name: &str,
        edit_id: &str,
        changes_not_sent_for_review: bool,
    ) -> Result<Value> {
        let mut url = format!("{}:commit", self.edit_base(package_name, edit_id));
        if changes_not_sent_for_review {
            url.push_str("?changesNotSentForReview=true");
        }
        self.post_json(&url, &json!({})).await
    }

    pub async fn delete_edit_best_effort(&self, package_name: &str, edit_id: &str) {
        let url = self.edit_base(package_name, edit_id);
        let _ = self.delete_url(&url).await;
    }
}

pub fn url_encode_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn extract_google_error(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    let err = v.get("error")?;
    if let Some(s) = err.as_str() {
        let desc = v["error_description"].as_str().unwrap_or("");
        return Some(if desc.is_empty() {
            s.to_string()
        } else {
            format!("{s}: {desc}")
        });
    }
    let code = err["code"].as_i64().unwrap_or(0);
    let status = err["status"].as_str().unwrap_or("");
    let msg = err["message"].as_str().unwrap_or("");
    let mut out = String::new();
    if code != 0 {
        out.push_str(&format!("[{code}"));
        if !status.is_empty() {
            out.push(' ');
            out.push_str(status);
        }
        out.push_str("] ");
    }
    out.push_str(msg);
    if out.trim().is_empty() {
        None
    } else {
        Some(out)
    }
}
