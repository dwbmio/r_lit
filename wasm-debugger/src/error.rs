//! Error types mapped to `rlit_cli::ErrorKind` exit codes (0–5).

use rlit_cli::ErrorKind;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("{0}")]
    Input(String),
    #[error("{0}")]
    Usage(String),
    #[error("{0}")]
    External(String),
    #[error("{0}")]
    Runtime(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl Error {
    pub fn kind(&self) -> ErrorKind {
        match self {
            Error::Input(_) => ErrorKind::Input,
            Error::Usage(_) => ErrorKind::Usage,
            Error::External(_) => ErrorKind::External,
            Error::Runtime(_) => ErrorKind::Runtime,
            Error::Io(e) => rlit_cli::io_error_kind(e),
        }
    }
}
