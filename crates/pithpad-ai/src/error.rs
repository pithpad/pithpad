use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("couldn't download {file}: {message}")]
    Download { file: String, message: String },
    #[error("model files are missing or damaged: {0}")]
    BadModel(String),
    #[error("model error: {0}")]
    Candle(#[from] candle_core::Error),
    #[error("tokenizer error: {0}")]
    Tokenizer(String),
    #[error("download cancelled")]
    Cancelled,
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
