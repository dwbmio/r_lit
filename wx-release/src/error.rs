use rlit_cli::ErrorKind;

#[derive(Debug, thiserror::Error)]
pub enum WxReleaseError {
    #[error("{0}")]
    InvalidArgs(String),

    #[error("凭证或配置缺失: {0}")]
    Auth(String),

    #[error("微信官方接口错误 (errcode={errcode}): {errmsg}")]
    Api { errcode: i64, errmsg: String },

    #[error("外部 CLI 执行失败: {0}")]
    External(String),

    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON 解析错误: {0}")]
    Json(#[from] serde_json::Error),

    #[error("HTTP 请求错误: {0}")]
    Http(#[from] reqwest::Error),
}

impl WxReleaseError {
    pub fn kind(&self) -> ErrorKind {
        match self {
            WxReleaseError::InvalidArgs(_)
            | WxReleaseError::Auth(_)
            | WxReleaseError::Json(_) => ErrorKind::Usage,
            WxReleaseError::Api { .. }
            | WxReleaseError::External(_)
            | WxReleaseError::Http(_) => ErrorKind::External,
            WxReleaseError::Io(e) => rlit_cli::io_error_kind(e),
        }
    }
}

pub type Result<T> = std::result::Result<T, WxReleaseError>;
pub type ReleaseErrorAlias = WxReleaseError;
