use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use wsd_core::IntegrationOperation;
use wsd_net::{Choice, OptionSource};

use super::{
    IntegrationError, IntegrationResult, OAuthTokens, bool_parameter, number_parameter,
    string_parameter,
};

/// Every operation name `SpotifyClient::execute` accepts.
pub const OPERATIONS: &[&str] = &[
    "play_pause",
    "next",
    "previous",
    "toggle_like",
    "volume",
    "playlist",
    "shuffle",
    "repeat",
    "status",
];

pub struct SpotifyClient {
    client: Client,
    base: String,
}

impl SpotifyClient {
    pub fn new(base: impl Into<String>) -> Result<Self, IntegrationError> {
        Ok(Self {
            client: Client::builder()
                .timeout(std::time::Duration::from_secs(20))
                .build()
                .map_err(|error| IntegrationError::Provider(error.to_string()))?,
            base: base.into().trim_end_matches('/').to_owned(),
        })
    }

    pub async fn execute(
        &self,
        tokens: &OAuthTokens,
        operation: &IntegrationOperation,
    ) -> Result<IntegrationResult, IntegrationError> {
        match operation.name.as_str() {
            "play_pause" => self.play_pause(tokens).await,
            "next" => {
                self.send(tokens, Method::POST, "/me/player/next", None)
                    .await?;
                Ok(IntegrationResult::new("Spotify: next track"))
            }
            "previous" => {
                self.send(tokens, Method::POST, "/me/player/previous", None)
                    .await?;
                Ok(IntegrationResult::new("Spotify: previous track"))
            }
            "toggle_like" => self.toggle_like(tokens).await,
            "volume" => {
                let percent = number_parameter(operation, "percent")?.clamp(0.0, 100.0) as u8;
                self.send(
                    tokens,
                    Method::PUT,
                    &format!("/me/player/volume?volume_percent={percent}"),
                    None,
                )
                .await?;
                Ok(IntegrationResult {
                    message: format!("Spotify volume {percent}%"),
                    status: vec![format!("{percent}%")],
                })
            }
            "playlist" => {
                let uri = string_parameter(operation, "uri")?;
                let device = operation
                    .parameters
                    .get("device_id")
                    .and_then(Value::as_str)
                    .filter(|device| !device.is_empty());
                let path = device.map_or_else(
                    || "/me/player/play".to_owned(),
                    |device| {
                        let device = url::form_urlencoded::byte_serialize(device.as_bytes());
                        format!("/me/player/play?device_id={}", device.collect::<String>())
                    },
                );
                self.send(
                    tokens,
                    Method::PUT,
                    &path,
                    Some(json!({"context_uri": uri})),
                )
                .await?;
                Ok(IntegrationResult::new(format!("Spotify playlist {uri}")))
            }
            "shuffle" => {
                let enabled = bool_parameter(operation, "enabled", true)?;
                self.send(
                    tokens,
                    Method::PUT,
                    &format!("/me/player/shuffle?state={enabled}"),
                    None,
                )
                .await?;
                Ok(IntegrationResult::new(format!(
                    "Spotify shuffle {}",
                    if enabled { "on" } else { "off" }
                )))
            }
            "repeat" => {
                let state = string_parameter(operation, "state")?;
                self.send(
                    tokens,
                    Method::PUT,
                    &format!("/me/player/repeat?state={state}"),
                    None,
                )
                .await?;
                Ok(IntegrationResult::new(format!("Spotify repeat {state}")))
            }
            "status" => self.status(tokens).await,
            name => Err(IntegrationError::Invalid(format!(
                "unknown Spotify operation {name}"
            ))),
        }
    }

    /// The user's playlists (value: Spotify URI) or playback devices (value: device ID).
    pub async fn list_options(
        &self,
        tokens: &OAuthTokens,
        source: &OptionSource,
    ) -> Result<Vec<Choice>, IntegrationError> {
        let (path, list, value) = match source {
            OptionSource::SpotifyPlaylists => ("/me/playlists?limit=50", "items", "uri"),
            OptionSource::SpotifyDevices => ("/me/player/devices", "devices", "id"),
            other => {
                return Err(IntegrationError::Invalid(format!(
                    "{other:?} is not a Spotify list"
                )));
            }
        };
        let response: Value = self.request(tokens, Method::GET, path, None).await?;
        Ok(response[list]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| {
                let name = item["name"].as_str()?;
                let label = match item["type"].as_str() {
                    Some(kind) if list == "devices" => format!("{name} ({kind})"),
                    _ => name.to_owned(),
                };
                Some(Choice::new(item[value].as_str()?, label))
            })
            .collect())
    }

    pub async fn status(
        &self,
        tokens: &OAuthTokens,
    ) -> Result<IntegrationResult, IntegrationError> {
        let response = self
            .raw(
                tokens,
                Method::GET,
                "/me/player?additional_types=track",
                None,
            )
            .await?;
        if response.status() == StatusCode::NO_CONTENT {
            return Ok(IntegrationResult {
                message: "Spotify idle".into(),
                status: vec!["Spotify idle".into()],
            });
        }
        let value: Value = response
            .error_for_status()
            .map_err(|error| IntegrationError::Provider(error.to_string()))?
            .json()
            .await
            .map_err(|error| IntegrationError::Provider(error.to_string()))?;
        let title = value["item"]["name"].as_str().unwrap_or("Unknown track");
        let artist = value["item"]["artists"][0]["name"]
            .as_str()
            .unwrap_or("Unknown artist");
        let playing = value["is_playing"].as_bool().unwrap_or(false);
        let label = format!(
            "{} {artist} - {title}",
            if playing { "Playing" } else { "Paused" }
        );
        Ok(IntegrationResult {
            message: label.clone(),
            status: vec![label],
        })
    }

    async fn play_pause(
        &self,
        tokens: &OAuthTokens,
    ) -> Result<IntegrationResult, IntegrationError> {
        let response = self
            .raw(
                tokens,
                Method::GET,
                "/me/player?additional_types=track",
                None,
            )
            .await?;
        let playing = if response.status() == StatusCode::NO_CONTENT {
            false
        } else {
            let value: Value = response
                .error_for_status()
                .map_err(|error| IntegrationError::Provider(error.to_string()))?
                .json()
                .await
                .map_err(|error| IntegrationError::Provider(error.to_string()))?;
            value["is_playing"].as_bool().unwrap_or(false)
        };
        let path = if playing {
            "/me/player/pause"
        } else {
            "/me/player/play"
        };
        self.send(tokens, Method::PUT, path, None).await?;
        Ok(IntegrationResult::new(if playing {
            "Spotify paused"
        } else {
            "Spotify playing"
        }))
    }

    async fn toggle_like(
        &self,
        tokens: &OAuthTokens,
    ) -> Result<IntegrationResult, IntegrationError> {
        let player: Value = self
            .request(
                tokens,
                Method::GET,
                "/me/player/currently-playing?additional_types=track",
                None,
            )
            .await?;
        let id = player["item"]["id"]
            .as_str()
            .ok_or_else(|| IntegrationError::Provider("Spotify has no current track".into()))?;
        let exists: Vec<bool> = self
            .request(
                tokens,
                Method::GET,
                &format!("/me/tracks/contains?ids={id}"),
                None,
            )
            .await?;
        let saved = exists.first().copied().unwrap_or(false);
        self.raw(
            tokens,
            if saved { Method::DELETE } else { Method::PUT },
            &format!("/me/tracks?ids={id}"),
            None,
        )
        .await?
        .error_for_status()
        .map_err(|error| IntegrationError::Provider(error.to_string()))?;
        Ok(IntegrationResult::new(if saved {
            "Spotify track removed"
        } else {
            "Spotify track liked"
        }))
    }

    async fn request<T: for<'a> serde::Deserialize<'a>>(
        &self,
        tokens: &OAuthTokens,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<T, IntegrationError> {
        let response = self.raw(tokens, method, path, body).await?;
        response
            .error_for_status()
            .map_err(|error| IntegrationError::Provider(error.to_string()))?
            .json()
            .await
            .map_err(|error| IntegrationError::Provider(error.to_string()))
    }

    async fn send(
        &self,
        tokens: &OAuthTokens,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<(), IntegrationError> {
        self.raw(tokens, method, path, body)
            .await?
            .error_for_status()
            .map_err(|error| IntegrationError::Provider(error.to_string()))?;
        Ok(())
    }

    async fn raw(
        &self,
        tokens: &OAuthTokens,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<reqwest::Response, IntegrationError> {
        let mut request = self
            .client
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(&tokens.access_token);
        if let Some(body) = body {
            request = request.json(&body);
        }
        request
            .send()
            .await
            .map_err(|error| IntegrationError::Provider(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    fn tokens() -> OAuthTokens {
        OAuthTokens {
            client_id: "client".into(),
            access_token: "token".into(),
            ..OAuthTokens::default()
        }
    }

    #[tokio::test]
    async fn sends_pause_when_spotify_reports_playing() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for expected in [
                "GET /me/player?additional_types=track",
                "PUT /me/player/pause",
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = [0_u8; 4096];
                let bytes = stream.read(&mut request).await.unwrap();
                let request = String::from_utf8_lossy(&request[..bytes]);
                assert!(request.starts_with(expected), "{request}");
                let response = if expected.starts_with("GET") {
                    b"{\"is_playing\":true,\"item\":{\"id\":\"track\"}}".as_slice()
                } else {
                    b"".as_slice()
                };
                let headers = if response.is_empty() {
                    "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_owned()
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        response.len()
                    )
                };
                stream.write_all(headers.as_bytes()).await.unwrap();
                stream.write_all(response).await.unwrap();
            }
        });
        let client = SpotifyClient::new(format!("http://{address}")).unwrap();
        let result = client
            .execute(
                &tokens(),
                &IntegrationOperation {
                    name: "play_pause".into(),
                    parameters: Default::default(),
                },
            )
            .await
            .unwrap();
        assert_eq!(result.message, "Spotify paused");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn lists_playlists_and_playback_devices() {
        let (base, seen) = crate::integrations::test_http::serve(vec![
            (
                "/me/playlists",
                json!({"items": [{"name": "Focus", "uri": "spotify:playlist:1"}]}),
            ),
            (
                "/me/player/devices",
                json!({"devices": [{"name": "PC", "id": "device-1", "type": "Computer"}]}),
            ),
        ]);
        let client = SpotifyClient::new(base).unwrap();
        assert_eq!(
            client
                .list_options(&tokens(), &OptionSource::SpotifyPlaylists)
                .await
                .unwrap(),
            [Choice::new("spotify:playlist:1", "Focus")]
        );
        assert_eq!(
            client
                .list_options(&tokens(), &OptionSource::SpotifyDevices)
                .await
                .unwrap(),
            [Choice::new("device-1", "PC (Computer)")]
        );
        let seen = seen.lock().unwrap();
        assert!(
            seen.iter()
                .any(|line| line.contains("/me/playlists?limit=50"))
        );
        assert!(seen.iter().any(|line| line.contains("/me/player/devices")));
    }
}
