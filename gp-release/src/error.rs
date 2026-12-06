use rlit_cli::ErrorKind;

#[derive(Debug, thiserror::Error)]
pub enum ReleaseError {
    #[error("{0}")]
    InvalidArgs(String),

    #[error("凭证或权限错误: {0}")]
    Auth(String),

    #[error("AAB / 素材校验失败: {0}")]
    Verify(String),

    #[error("Google Play Publisher API 错误 (HTTP {status}): {message}")]
    Api { status: u16, message: String },

    #[error("外部命令执行失败: {0}")]
    External(String),

    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON 解析错误: {0}")]
    Json(#[from] serde_json::Error),

    #[error("HTTP 请求错误: {0}")]
    Http(#[from] reqwest::Error),
}

impl ReleaseError {
    pub fn kind(&self) -> ErrorKind {
        match self {
            ReleaseError::InvalidArgs(_) | ReleaseError::Json(_) => ErrorKind::Usage,
            ReleaseError::Auth(_) => ErrorKind::Usage,
            ReleaseError::Verify(_) => ErrorKind::Input,
            ReleaseError::Api { .. } | ReleaseError::Http(_) | ReleaseError::External(_) => {
                ErrorKind::External
            }
            ReleaseError::Io(e) => rlit_cli::io_error_kind(e),
        }
    }
}

pub type Result<T> = std::result::Result<T, ReleaseError>;
