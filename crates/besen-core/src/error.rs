use std::{io, path::PathBuf};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The path is part of the value but not of the message: messages end up in logs.
    #[error("file access failed: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("Windows API call failed: {0}")]
    Windows(#[from] windows::core::Error),
    #[error("settings could not be serialized: {0}")]
    SerializeSettings(#[from] toml::ser::Error),
    #[error("history could not be serialized: {0}")]
    SerializeHistory(#[from] serde_json::Error),
}

impl Error {
    pub(crate) fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}
