use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

use super::{IntegrationError, OAuthTokens};
use wsd_net::crypto::random_bytes;

#[derive(Clone, Debug)]
pub struct OAuthConfig {
    pub authorize_url: String,
    pub token_url: String,
    pub client_id: String,
    pub redirect_uri: String,
    pub scopes: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct PkceAuthorization {
    pub url: Url,
    pub state: String,
    pub verifier: String,
}

impl OAuthConfig {
    pub fn authorization(&self) -> Result<PkceAuthorization, IntegrationError> {
        let verifier = URL_SAFE_NO_PAD.encode(
            random_bytes::<48>().map_err(|error| IntegrationError::Crypto(error.to_string()))?,
        );
        let state = URL_SAFE_NO_PAD.encode(
            random_bytes::<24>().map_err(|error| IntegrationError::Crypto(error.to_string()))?,
        );
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let mut url = Url::parse(&self.authorize_url)
            .map_err(|error| IntegrationError::Invalid(error.to_string()))?;
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &self.client_id)
            .append_pair("redirect_uri", &self.redirect_uri)
            .append_pair("scope", &self.scopes.join(" "))
            .append_pair("state", &state)
            .append_pair("code_challenge_method", "S256")
            .append_pair("code_challenge", &challenge);
        Ok(PkceAuthorization {
            url,
            state,
            verifier,
        })
    }
}

pub async fn authorize_with_browser(config: &OAuthConfig) -> Result<OAuthTokens, IntegrationError> {
    let authorization = config.authorization()?;
    let redirect = Url::parse(&config.redirect_uri)
        .map_err(|error| IntegrationError::Invalid(error.to_string()))?;
    if redirect.scheme() != "http" || redirect.host_str() != Some("127.0.0.1") {
        return Err(IntegrationError::Invalid(
            "OAuth redirect must use http://127.0.0.1".into(),
        ));
    }
    let port = redirect
        .port()
        .ok_or_else(|| IntegrationError::Invalid("OAuth redirect must include a port".into()))?;
    let listener = TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|error| IntegrationError::Io(error.to_string()))?;
    open::that(authorization.url.as_str())
        .map_err(|error| IntegrationError::Provider(error.to_string()))?;
    let code = tokio::time::timeout(Duration::from_secs(180), async {
        let (mut stream, _) = listener
            .accept()
            .await
            .map_err(|error| IntegrationError::Io(error.to_string()))?;
        let mut request = vec![0_u8; 8 * 1024];
        let bytes = stream
            .read(&mut request)
            .await
            .map_err(|error| IntegrationError::Io(error.to_string()))?;
        let request = String::from_utf8_lossy(&request[..bytes]);
        let target = request
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .ok_or_else(|| IntegrationError::Invalid("invalid OAuth callback request".into()))?;
        let callback = Url::parse(&format!("http://127.0.0.1:{port}{target}"))
            .map_err(|error| IntegrationError::Invalid(error.to_string()))?;
        let state = query_value(&callback, "state");
        if state.as_deref() != Some(authorization.state.as_str()) {
            return Err(IntegrationError::Invalid(
                "OAuth callback state did not match".into(),
            ));
        }
        if let Some(error) = query_value(&callback, "error") {
            return Err(IntegrationError::Provider(format!(
                "OAuth authorization failed: {error}"
            )));
        }
        let code = query_value(&callback, "code")
            .ok_or_else(|| IntegrationError::Invalid("OAuth callback has no code".into()))?;
        let body = "Wireless Stream Deck connected. You can close this window.";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream
            .write_all(response.as_bytes())
            .await
            .map_err(|error| IntegrationError::Io(error.to_string()))?;
        Ok::<_, IntegrationError>(code)
    })
    .await
    .map_err(|_| IntegrationError::Provider("OAuth callback timed out".into()))??;
    exchange_authorization_code(config, &authorization.verifier, &code).await
}

pub async fn refresh_token(
    token_url: &str,
    tokens: &OAuthTokens,
) -> Result<OAuthTokens, IntegrationError> {
    let response: TokenResponse = oauth_client()?
        .post(token_url)
        .form(&[
            ("grant_type", "refresh_token"),
            ("client_id", tokens.client_id.as_str()),
            ("refresh_token", tokens.refresh_token.as_str()),
        ])
        .send()
        .await
        .map_err(|error| IntegrationError::Provider(error.to_string()))?
        .error_for_status()
        .map_err(|error| IntegrationError::Provider(error.to_string()))?
        .json()
        .await
        .map_err(|error| IntegrationError::Provider(error.to_string()))?;
    response.into_tokens(tokens.clone())
}

async fn exchange_authorization_code(
    config: &OAuthConfig,
    verifier: &str,
    code: &str,
) -> Result<OAuthTokens, IntegrationError> {
    let response: TokenResponse = oauth_client()?
        .post(&config.token_url)
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", config.client_id.as_str()),
            ("redirect_uri", config.redirect_uri.as_str()),
            ("code", code),
            ("code_verifier", verifier),
        ])
        .send()
        .await
        .map_err(|error| IntegrationError::Provider(error.to_string()))?
        .error_for_status()
        .map_err(|error| IntegrationError::Provider(error.to_string()))?
        .json()
        .await
        .map_err(|error| IntegrationError::Provider(error.to_string()))?;
    response.into_tokens(OAuthTokens {
        client_id: config.client_id.clone(),
        scopes: config.scopes.clone(),
        ..OAuthTokens::default()
    })
}

fn query_value(url: &Url, key: &str) -> Option<String> {
    url.query_pairs()
        .find(|(candidate, _)| candidate == key)
        .map(|(_, value)| value.into_owned())
}

fn oauth_client() -> Result<Client, IntegrationError> {
    Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|error| IntegrationError::Provider(error.to_string()))
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: i64,
    #[serde(default)]
    scope: serde_json::Value,
}

impl TokenResponse {
    fn into_tokens(self, mut existing: OAuthTokens) -> Result<OAuthTokens, IntegrationError> {
        existing.access_token = self.access_token;
        if let Some(refresh_token) = self.refresh_token {
            existing.refresh_token = refresh_token;
        }
        if self.expires_in > 0 {
            existing.expires_at_unix = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|error| IntegrationError::Provider(error.to_string()))?
                .as_secs() as i64
                + self.expires_in;
        }
        match self.scope {
            serde_json::Value::String(scope) if !scope.is_empty() => {
                existing.scopes = scope.split_whitespace().map(str::to_owned).collect();
            }
            serde_json::Value::Array(scopes) => {
                existing.scopes = scopes
                    .into_iter()
                    .filter_map(|scope| scope.as_str().map(str::to_owned))
                    .collect();
            }
            _ => {}
        }
        Ok(existing)
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    #[test]
    fn pkce_verifier_and_challenge_follow_sha256_base64url() {
        let verifier = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-._~";
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        assert!(!challenge.contains('='));
        assert!(
            challenge
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        );
    }

    #[test]
    fn authorization_url_contains_state_and_pkce_parameters() {
        let config = OAuthConfig {
            authorize_url: "https://accounts.example.test/authorize".into(),
            token_url: "https://accounts.example.test/token".into(),
            client_id: "client".into(),
            redirect_uri: "http://127.0.0.1:17932/callback".into(),
            scopes: vec!["read".into(), "write".into()],
        };
        let authorization = config.authorization().unwrap();
        assert_eq!(
            query_value(&authorization.url, "state"),
            Some(authorization.state)
        );
        assert_eq!(
            query_value(&authorization.url, "code_challenge_method").as_deref(),
            Some("S256")
        );
        assert_eq!(
            query_value(&authorization.url, "scope").as_deref(),
            Some("read write")
        );
    }

    #[tokio::test]
    async fn refreshes_oauth_tokens_without_replacing_the_account() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0_u8; 4096];
            let bytes = stream.read(&mut request).await.unwrap();
            let request = String::from_utf8_lossy(&request[..bytes]);
            assert!(request.contains("grant_type=refresh_token"));
            assert!(request.contains("refresh_token=refresh-old"));
            let body = r#"{"access_token":"access-new","refresh_token":"refresh-new","expires_in":3600,"scope":"read write"}"#;
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        });
        let old = OAuthTokens {
            client_id: "client".into(),
            access_token: "access-old".into(),
            refresh_token: "refresh-old".into(),
            account_id: "account".into(),
            scopes: vec!["read".into()],
            ..OAuthTokens::default()
        };
        let refreshed = refresh_token(&format!("http://{address}"), &old)
            .await
            .unwrap();
        assert_eq!(refreshed.access_token, "access-new");
        assert_eq!(refreshed.refresh_token, "refresh-new");
        assert_eq!(refreshed.account_id, "account");
        assert_eq!(refreshed.scopes, ["read", "write"]);
        server.await.unwrap();
    }
}
