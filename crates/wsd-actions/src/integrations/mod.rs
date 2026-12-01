pub mod discord;
pub mod oauth;
pub mod obs;
pub mod runtime;
pub mod schema;
pub mod spotify;
pub mod twitch;
pub mod vault;

use serde_json::Value;
use thiserror::Error;
use wsd_core::IntegrationOperation;

pub use runtime::{
    IntegrationConfig, IntegrationEvent, IntegrationFinished, IntegrationJob, IntegrationWorker,
    OPTIONS_CACHE, OptionsFinished, OptionsJob, SIGN_IN_AGAIN,
};
pub use schema::{FieldKind, FieldSpec, OperationSpec, SelectSource};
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

#[cfg(test)]
pub(crate) mod test_http {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    use serde_json::Value;

    /// Local HTTP server for tests. Answers with the JSON of the first matching route.
    pub(crate) fn serve(routes: Vec<(&'static str, Value)>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut request = Vec::new();
                let mut buffer = [0_u8; 4096];
                let mut expected = None;
                while expected.is_none_or(|expected| request.len() < expected) {
                    let Ok(read @ 1..) = stream.read(&mut buffer) else {
                        break;
                    };
                    request.extend_from_slice(&buffer[..read]);
                    if expected.is_none()
                        && let Some(end) = request.windows(4).position(|part| part == b"\r\n\r\n")
                    {
                        let head = String::from_utf8_lossy(&request[..end]).to_lowercase();
                        let body = head
                            .lines()
                            .find_map(|line| line.strip_prefix("content-length:"))
                            .and_then(|length| length.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        expected = Some(end + 4 + body);
                    }
                }
                let request = String::from_utf8_lossy(&request);
                let line = request.lines().next().unwrap_or_default().to_owned();
                let body = routes
                    .iter()
                    .find(|(path, _)| line.contains(path))
                    .map_or_else(|| "{}".to_owned(), |(_, value)| value.to_string());
                log.lock().unwrap().push(line);
                let _ = stream.write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                );
            }
        });
        (base, seen)
    }
}
