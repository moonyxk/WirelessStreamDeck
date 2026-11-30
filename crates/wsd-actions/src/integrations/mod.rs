pub mod discord;
pub mod oauth;
pub mod obs;
pub mod runtime;
pub mod spotify;
pub mod twitch;
pub mod vault;

use serde_json::Value;
use thiserror::Error;
use wsd_core::IntegrationOperation;

pub use runtime::{
    IntegrationConfig, IntegrationEvent, IntegrationFinished, IntegrationJob, IntegrationWorker,
    SIGN_IN_AGAIN,
};
pub use vault::{
    DiscordTokens, IntegrationTokens, IntegrationVault, OAuthTokens, ObsCredentials,
    SavedIntegrations, SavedObs, redact_token,
};

#[derive(Debug, Error)]
pub enum IntegrationError {
    #[error("integration I/O failed: {0}")]
    Io(String),
    #[error("integration JSON failed: {0}")]
    Json(String),
    #[error("integration encryption failed: {0}")]
    Crypto(String),
    #[error("invalid integration configuration: {0}")]
    Invalid(String),
    #[error("integration request failed: {0}")]
    Provider(String),
    #[error("integration is not connected: {0}")]
    NotConnected(String),
    #[error("integration is not reachable: {0}")]
    Unreachable(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntegrationResult {
    pub message: String,
    pub status: Vec<String>,
}

impl IntegrationResult {
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            status: Vec::new(),
        }
    }
}

pub(crate) fn string_parameter<'a>(
    operation: &'a IntegrationOperation,
    name: &str,
) -> Result<&'a str, IntegrationError> {
    operation
        .parameters
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| IntegrationError::Invalid(format!("parameter {name} must be a string")))
}

pub(crate) fn bool_parameter(
    operation: &IntegrationOperation,
    name: &str,
    default: bool,
) -> Result<bool, IntegrationError> {
    operation.parameters.get(name).map_or(Ok(default), |value| {
        value
            .as_bool()
            .ok_or_else(|| IntegrationError::Invalid(format!("parameter {name} must be a boolean")))
    })
}

pub(crate) fn number_parameter(
    operation: &IntegrationOperation,
    name: &str,
) -> Result<f64, IntegrationError> {
    operation
        .parameters
        .get(name)
        .and_then(Value::as_f64)
        .ok_or_else(|| IntegrationError::Invalid(format!("parameter {name} must be a number")))
}
