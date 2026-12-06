use rlit_cli::ErrorKind;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("输入参数错误: {0}")]
    Input(String),
    #[error("文件读写失败: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON 解析失败: {0}")]
    Json(#[from] serde_json::Error),
    #[error("外部 CLI 或网络调用失败: {0}")]
    External(String),
}

impl Error {
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Input(_) | Self::Json(_) => ErrorKind::Input,
            Self::Io(e) => rlit_cli::io_error_kind(e),
            Self::External(_) => ErrorKind::External,
        }
    }
}
