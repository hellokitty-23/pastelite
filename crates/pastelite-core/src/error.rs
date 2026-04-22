use std::path::PathBuf;

use thiserror::Error;

pub type Result<T> = std::result::Result<T, PasteLiteCoreError>;

#[derive(Debug, Error)]
pub enum PasteLiteCoreError {
    #[error("failed to resolve home directory")]
    HomeDirectoryUnavailable,

    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("clipboard error: {0}")]
    Clipboard(String),

    #[error("image error: {0}")]
    Image(String),

    #[error("paste action error: {0}")]
    PasteAction(String),

    #[error("invalid hotkey: {0}")]
    InvalidHotkey(String),

    #[error("auto start error: {0}")]
    AutoStart(String),

    #[error("image path does not exist: {0}")]
    MissingImage(PathBuf),
}

impl From<arboard::Error> for PasteLiteCoreError {
    fn from(value: arboard::Error) -> Self {
        Self::Clipboard(value.to_string())
    }
}

impl From<image::ImageError> for PasteLiteCoreError {
    fn from(value: image::ImageError) -> Self {
        Self::Image(value.to_string())
    }
}
