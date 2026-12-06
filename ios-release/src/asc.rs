//! Pure-Rust Apple App Store Connect REST API v1 client (ES256 JWT via .p8 PKCS#8 key).

use crate::error::{ReleaseError, Result};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::pkcs8::DecodePrivateKey;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const ASC_API_BASE: &str = "https://api.appstoreconnect.apple.com";

#[derive(Debug, Clone)]
pub struct AscCredentials {
    pub key_id: String,
    pub issuer_id: String,
    pub p8_path: PathBuf,
    pub p8_pem: String,
}

impl AscCredentials {
    pub fn load(
        key_id: Option<String>,
        issuer_id: Option<String>,
        p8_file: Option<PathBuf>,
    ) -> Result<Self> {
        let key_id = key_id
            .or_else(|| std::env::var("ASC_API_KEY_ID").ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ReleaseError::Auth(
                    "缺少 ASC_API_KEY_ID（请传 --key-id 或设置环境变量 ASC_API_KEY_ID；前往 https://appstoreconnect.apple.com/access/integrations/api 生成）"
                        .into(),
                )
            })?;
        let issuer_id = issuer_id
            .or_else(|| std::env::var("ASC_API_ISSUER_ID").ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ReleaseError::Auth(
                    "缺少 ASC_API_ISSUER_ID（请传 --issuer-id 或设置环境变量 ASC_API_ISSUER_ID）"
                        .into(),
                )
            })?;
        let p8_path = p8_file
            .or_else(|| {
                std::env::var("ASC_API_KEY_PATH")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .map(PathBuf::from)
            })
            .ok_or_else(|| {
                ReleaseError::Auth(
                    "缺少 .p8 私钥路径（请传 --p8-file 或设置环境变量 ASC_API_KEY_PATH）".into(),
                )
            })?;
        let p8_pem = std::fs::read_to_string(&p8_path).map_err(|e| {
            ReleaseError::Auth(format!(
                "无法读取 .p8 私钥文件 {}: {e}",
                p8_path.display()
            ))
        })?;
        // 立刻校验 PKCS#8 EC P-256 私钥合法性
        let _ = SigningKey::from_pkcs8_pem(&p8_pem).map_err(|e| {
            ReleaseError::Auth(format!(
                ".p8 私钥解析失败（需标准 Apple ES256 PKCS#8 PEM）: {e}"
            ))
        })?;
        Ok(Self {
            key_id,
            issuer_id,
            p8_path,
            p8_pem,
        })
    }

    /// 签发符合 App Store Connect API 要求的 ES256 JWT（默认 15 分钟有效）。
    pub fn sign_jwt(&self, ttl_secs: u64) -> Result<String> {
        sign_es256_jwt(&self.key_id, &self.issuer_id, &self.p8_pem, ttl_secs)
    }
}

pub fn sign_es256_jwt(
    key_id: &str,
    issuer_id: &str,
    p8_pem: &str,
    ttl_secs: u64,
) -> Result<String> {
    let signing_key = SigningKey::from_pkcs8_pem(p8_pem)
        .map_err(|e| ReleaseError::Auth(format!("无效的 ES256 .p8 私钥: {e}")))?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| ReleaseError::Auth(format!("系统时钟异常: {e}")))?
        .as_secs();
    let exp = now + ttl_secs.clamp(60, 1200);

    let header = json!({
        "alg": "ES256",
        "kid": key_id,
        "typ": "JWT",
    });
    let payload = json!({
        "iss": issuer_id,
        "iat": now,
        "exp": exp,
        "aud": "appstoreconnect-v1",
    });

    let h_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&header)?);
    let p_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload)?);
    let signing_input = format!("{h_b64}.{p_b64}");

    let sig: Signature = signing_key.sign(signing_input.as_bytes());
    let sig_b64 = URL_SAFE_NO_PAD.encode(sig.to_bytes());
    Ok(format!("{signing_input}.{sig_b64}"))
}

pub struct AscClient {
    creds: AscCredentials,
    http: reqwest::Client,
    base_url: String,
}

impl AscClient {
    pub fn new(creds: AscCredentials) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(45))
            .user_agent(format!("ios-release/{}", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            creds,
            http,
            base_url: ASC_API_BASE.to_string(),
        })
    }

    fn auth_header(&self) -> Result<HeaderValue> {
        let token = self.creds.sign_jwt(900)?;
        HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|e| ReleaseError::Auth(format!("JWT Header 构造失败: {e}")))
    }

    fn full_url(&self, path: &str) -> String {
        if path.starts_with("http://") || path.starts_with("https://") {
            path.to_string()
        } else {
            format!("{}{}", self.base_url, path)
        }
    }

    async fn decode_response(resp: reqwest::Response) -> Result<Value> {
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        if (200..300).contains(&status) {
            if text.trim().is_empty() {
                return Ok(json!({ "ok": true, "status": status }));
            }
            return Ok(serde_json::from_str(&text).unwrap_or_else(|_| json!({ "raw": text })));
        }
        let msg = extract_apple_error(&text).unwrap_or_else(|| {
            if text.trim().is_empty() {
                format!("HTTP {status}")
            } else {
                text.chars().take(600).collect()
            }
        });
        Err(ReleaseError::Api {
            status,
            message: msg,
        })
    }

    pub async fn get(&self, path: &str) -> Result<Value> {
        let resp = self
            .http
            .get(self.full_url(path))
            .header(AUTHORIZATION, self.auth_header()?)
            .send()
            .await?;
        Self::decode_response(resp).await
    }

    pub async fn post(&self, path: &str, body: &Value) -> Result<Value> {
        let resp = self
            .http
            .post(self.full_url(path))
            .header(AUTHORIZATION, self.auth_header()?)
            .header(CONTENT_TYPE, "application/json")
            .json(body)
            .send()
            .await?;
        Self::decode_response(resp).await
    }

    pub async fn patch(&self, path: &str, body: &Value) -> Result<Value> {
        let resp = self
            .http
            .patch(self.full_url(path))
            .header(AUTHORIZATION, self.auth_header()?)
            .header(CONTENT_TYPE, "application/json")
            .json(body)
            .send()
            .await?;
        Self::decode_response(resp).await
    }

    pub async fn delete(&self, path: &str) -> Result<Value> {
        let resp = self
            .http
            .delete(self.full_url(path))
            .header(AUTHORIZATION, self.auth_header()?)
            .send()
            .await?;
        Self::decode_response(resp).await
    }

    /// 上传截图二进制分片至 Apple 返回的预签名 `uploadOperations` URL。
    pub async fn upload_chunk(
        &self,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        bytes: Vec<u8>,
    ) -> Result<()> {
        let mut hmap = HeaderMap::new();
        for (k, v) in headers {
            if let (Ok(hn), Ok(hv)) = (
                HeaderName::from_bytes(k.as_bytes()),
                HeaderValue::from_str(v),
            ) {
                hmap.insert(hn, hv);
            }
        }
        let req_builder = match method.to_ascii_uppercase().as_str() {
            "POST" => self.http.post(url),
            _ => self.http.put(url),
        };
        let resp = req_builder.headers(hmap).body(bytes).send().await?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            let txt = resp.text().await.unwrap_or_default();
            return Err(ReleaseError::Api {
                status,
                message: format!("截图分片上传失败: {}", txt.chars().take(300).collect::<String>()),
            });
        }
        Ok(())
    }
}

pub fn extract_apple_error(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    let errs = v.get("errors")?.as_array()?;
    let parts: Vec<String> = errs
        .iter()
        .map(|e| {
            let code = e["code"].as_str().unwrap_or("");
            let title = e["title"].as_str().unwrap_or("");
            let detail = e["detail"].as_str().unwrap_or("");
            let ptr = e["source"]["pointer"].as_str().unwrap_or("");
            let mut s = format!("[{code}] {title}");
            if !detail.is_empty() {
                s.push_str(": ");
                s.push_str(detail);
            }
            if !ptr.is_empty() {
                s.push_str(&format!(" ({ptr})"));
            }
            s
        })
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" | "))
    }
}

pub fn md5_hex_file(path: &Path) -> Result<(String, u64)> {
    use md5::Digest;
    let bytes = std::fs::read(path)?;
    let len = bytes.len() as u64;
    let mut hasher = md5::Md5::new();
    hasher.update(&bytes);
    let digest = hex::encode(hasher.finalize());
    Ok((digest, len))
}
