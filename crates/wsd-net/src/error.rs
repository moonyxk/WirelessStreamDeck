use std::io;

use thiserror::Error;

pub type NetResult<T> = Result<T, NetError>;

#[derive(Debug, Error)]
pub enum NetError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("base64 is invalid: {0}")]
    Base64(#[from] base64::DecodeError),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Argon2 parameters or derivation failed: {0}")]
    Argon2(#[from] argon2::Error),
    #[error("Ed25519 key or signature is invalid: {0}")]
    Signature(#[from] ed25519_dalek::SignatureError),
    #[error("random source failed: {0}")]
    Random(#[from] getrandom::Error),
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("URL is invalid: {0}")]
    Url(#[from] url::ParseError),
    #[error("API request failed with HTTP {status}: {message}")]
    Api { status: u16, message: String },
    #[error("WebSocket error: {0}")]
    WebSocket(#[from] tokio_tungstenite::tungstenite::Error),
    #[error("Realtime channel closed unexpectedly: {0}")]
    Realtime(String),
    #[error("{0}")]
    Invalid(String),
    #[error("cryptographic authentication failed")]
    Authentication,
}

impl NetError {
    #[must_use]
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::Invalid(message.into())
    }
}
