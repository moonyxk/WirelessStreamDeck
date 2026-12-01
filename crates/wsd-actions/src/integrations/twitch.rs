use futures_util::{SinkExt, StreamExt};
use reqwest::{Client, Method};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use wsd_core::IntegrationOperation;
use wsd_net::Choice;

use super::{
    IntegrationError, IntegrationResult, OAuthTokens, bool_parameter, number_parameter,
    string_parameter,
};

/// Every operation name `TwitchClient::execute` accepts.
pub const OPERATIONS: &[&str] = &[
    "marker",
    "clip",
    "ad",
    "chat",
    "title",
    "category",
    "slow_mode",
    "emote_only",
    "subscriber_only",
    "status",
];

pub struct TwitchClient {
    client: Client,
    base: String,
}

impl TwitchClient {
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
        let broadcaster_id = if tokens.account_id.is_empty() {
            string_parameter(operation, "broadcaster_id")?
        } else {
            tokens.account_id.as_str()
        };
        match operation.name.as_str() {
            "marker" => {
                let description = operation
                    .parameters
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("Wireless Stream Deck marker");
                let response: Value = self
                    .request(
                        tokens,
                        Method::POST,
                        "/helix/streams/markers",
                        Some(json!({
                            "user_id": broadcaster_id,
                            "description": description,
                        })),
                    )
                    .await?;
                let id = response["data"][0]["id"].as_str().unwrap_or("marker");
                Ok(IntegrationResult::new(format!(
                    "Twitch marker {id} created"
                )))
            }
            "clip" => {
                let delay = bool_parameter(operation, "delay", false)?;
                let response: Value = self
                    .request(
                        tokens,
                        Method::POST,
                        &format!("/helix/clips?broadcaster_id={broadcaster_id}&has_delay={delay}"),
                        None,
                    )
                    .await?;
                let url = response["data"][0]["edit_url"]
                    .as_str()
                    .unwrap_or("clip requested");
                Ok(IntegrationResult::new(format!("Twitch clip: {url}")))
            }
            "ad" => {
                let seconds = number_parameter(operation, "seconds")? as u64;
                self.send(
                    tokens,
                    Method::POST,
                    "/helix/channels/ads",
                    Some(json!({
                        "broadcaster_id": broadcaster_id,
                        "length": seconds,
                    })),
                )
                .await?;
                Ok(IntegrationResult::new(format!(
                    "Twitch ad started ({seconds}s)"
                )))
            }
            "chat" => {
                let message = string_parameter(operation, "message")?;
                self.send(
                    tokens,
                    Method::POST,
                    "/helix/chat/messages",
                    Some(json!({
                        "broadcaster_id": broadcaster_id,
                        "sender_id": tokens.account_id,
                        "message": message,
                    })),
                )
                .await?;
                Ok(IntegrationResult::new("Twitch chat message sent"))
            }
            "title" => {
                let title = string_parameter(operation, "title")?;
                self.send(
                    tokens,
                    Method::PATCH,
                    &format!("/helix/channels?broadcaster_id={broadcaster_id}"),
                    Some(json!({"title": title})),
                )
                .await?;
                Ok(IntegrationResult::new(format!("Twitch title: {title}")))
            }
            "category" => {
                let category_id = string_parameter(operation, "game_id")?;
                self.send(
                    tokens,
                    Method::PATCH,
                    &format!("/helix/channels?broadcaster_id={broadcaster_id}"),
                    Some(json!({"game_id": category_id})),
                )
                .await?;
                Ok(IntegrationResult::new(format!(
                    "Twitch category: {category_id}"
                )))
            }
            "slow_mode" => {
                self.update_chat_setting(
                    tokens,
                    broadcaster_id,
                    bool_parameter(operation, "enabled", true)?,
                    "slow_mode",
                    "slow_mode_wait_time",
                    operation
                        .parameters
                        .get("wait_seconds")
                        .and_then(Value::as_u64),
                )
                .await?;
                Ok(IntegrationResult::new("Twitch slow mode updated"))
            }
            "emote_only" => {
                self.update_chat_setting(
                    tokens,
                    broadcaster_id,
                    bool_parameter(operation, "enabled", true)?,
                    "emote_mode",
                    "",
                    None,
                )
                .await?;
                Ok(IntegrationResult::new("Twitch emote-only updated"))
            }
            "subscriber_only" => {
                self.update_chat_setting(
                    tokens,
                    broadcaster_id,
                    bool_parameter(operation, "enabled", true)?,
                    "subscriber_mode",
                    "",
                    None,
                )
                .await?;
                Ok(IntegrationResult::new("Twitch subscriber-only updated"))
            }
            "status" => self.status(tokens, broadcaster_id).await,
            name => Err(IntegrationError::Invalid(format!(
                "unknown Twitch operation {name}"
            ))),
        }
    }

    /// Categories matching `query` (value: category ID); the top categories for an empty query.
    pub async fn search_categories(
        &self,
        tokens: &OAuthTokens,
        query: &str,
    ) -> Result<Vec<Choice>, IntegrationError> {
        let query = query.trim();
        let path = if query.is_empty() {
            "/helix/games/top?first=20".to_owned()
        } else {
            let query = url::form_urlencoded::byte_serialize(query.as_bytes());
            format!(
                "/helix/search/categories?first=20&query={}",
                query.collect::<String>()
            )
        };
        let response: Value = self.request(tokens, Method::GET, &path, None).await?;
        Ok(response["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| Some(Choice::new(item["id"].as_str()?, item["name"].as_str()?)))
            .collect())
    }

    pub async fn status(
        &self,
        tokens: &OAuthTokens,
        broadcaster_id: &str,
    ) -> Result<IntegrationResult, IntegrationError> {
        let response: Value = self
            .request(
                tokens,
                Method::GET,
                &format!("/helix/streams?user_id={broadcaster_id}"),
                None,
            )
            .await?;
        let live = response["data"]
            .as_array()
            .is_some_and(|items| !items.is_empty());
        let status = if live {
            let viewers = response["data"][0]["viewer_count"]
                .as_u64()
                .unwrap_or_default();
            format!("Twitch LIVE ({viewers} viewers)")
        } else {
            "Twitch offline".into()
        };
        Ok(IntegrationResult {
            message: status.clone(),
            status: vec![status],
        })
    }

    pub async fn subscribe_eventsub(
        &self,
        tokens: &OAuthTokens,
        session_id: &str,
        event_type: &str,
        broadcaster_id: &str,
    ) -> Result<(), IntegrationError> {
        let condition = if event_type.contains("chat") {
            json!({
                "broadcaster_user_id": broadcaster_id,
                "moderator_user_id": broadcaster_id,
            })
        } else {
            json!({"broadcaster_user_id": broadcaster_id})
        };
        self.send(
            tokens,
            Method::POST,
            "/helix/eventsub/subscriptions",
            Some(json!({
                "type": event_type,
                "version": "1",
                "condition": condition,
                "transport": {
                    "method": "websocket",
                    "session_id": session_id,
                },
            })),
        )
        .await
    }

    async fn update_chat_setting(
        &self,
        tokens: &OAuthTokens,
        broadcaster_id: &str,
        enabled: bool,
        setting: &str,
        optional_duration: &str,
        duration: Option<u64>,
    ) -> Result<(), IntegrationError> {
        let mut body = serde_json::Map::new();
        body.insert(setting.into(), Value::Bool(enabled));
        if let Some(duration) = duration
            && !optional_duration.is_empty()
        {
            body.insert(optional_duration.into(), Value::from(duration));
        }
        self.send(
            tokens,
            Method::PATCH,
            &format!(
                "/helix/chat/settings?broadcaster_id={broadcaster_id}&moderator_id={}",
                tokens.account_id
            ),
            Some(Value::Object(body)),
        )
        .await
    }

    async fn request<T: for<'a> serde::Deserialize<'a>>(
        &self,
        tokens: &OAuthTokens,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<T, IntegrationError> {
        self.raw(tokens, method, path, body)
            .await?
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
            .header("Client-Id", &tokens.client_id)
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventSubUpdate {
    Welcome { session_id: String },
    Reconnect { url: String },
    Stream { live: bool, broadcaster_id: String },
    Other(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TwitchEvent {
    Connected,
    Live(String),
    Offline(String),
    Error(String),
}

pub fn parse_eventsub(value: &Value) -> Result<EventSubUpdate, IntegrationError> {
    let message_type = value["metadata"]["message_type"]
        .as_str()
        .ok_or_else(|| IntegrationError::Invalid("EventSub message_type is missing".into()))?;
    match message_type {
        "session_welcome" => Ok(EventSubUpdate::Welcome {
            session_id: value["payload"]["session"]["id"]
                .as_str()
                .ok_or_else(|| IntegrationError::Invalid("EventSub session id is missing".into()))?
                .to_owned(),
        }),
        "session_reconnect" => Ok(EventSubUpdate::Reconnect {
            url: value["payload"]["session"]["reconnect_url"]
                .as_str()
                .ok_or_else(|| {
                    IntegrationError::Invalid("EventSub reconnect URL is missing".into())
                })?
                .to_owned(),
        }),
        "notification" => {
            let event_type = value["metadata"]["subscription_type"]
                .as_str()
                .unwrap_or_default();
            Ok(EventSubUpdate::Stream {
                live: event_type == "stream.online",
                broadcaster_id: value["payload"]["event"]["broadcaster_user_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            })
        }
        other => Ok(EventSubUpdate::Other(other.to_owned())),
    }
}

pub async fn run_eventsub(
    api: TwitchClient,
    tokens: OAuthTokens,
    broadcaster_id: String,
    events: mpsc::UnboundedSender<TwitchEvent>,
) -> Result<(), IntegrationError> {
    let mut endpoint = "wss://eventsub.wss.twitch.tv/ws?keepalive_timeout_seconds=30".to_owned();
    let mut subscribe_on_welcome = true;
    loop {
        let socket = match connect_async(&endpoint).await {
            Ok((socket, _)) => socket,
            Err(error) => {
                let _ = events.send(TwitchEvent::Error(format!(
                    "EventSub connect failed: {error}"
                )));
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                continue;
            }
        };
        let (mut sink, mut stream) = socket.split();
        while let Some(message) = stream.next().await {
            let message = message.map_err(|error| IntegrationError::Provider(error.to_string()))?;
            match message {
                Message::Text(text) => {
                    let value: Value = serde_json::from_str(&text)
                        .map_err(|error| IntegrationError::Json(error.to_string()))?;
                    match parse_eventsub(&value)? {
                        EventSubUpdate::Welcome { session_id } => {
                            if subscribe_on_welcome {
                                for event_type in ["stream.online", "stream.offline"] {
                                    api.subscribe_eventsub(
                                        &tokens,
                                        &session_id,
                                        event_type,
                                        &broadcaster_id,
                                    )
                                    .await?;
                                }
                            }
                            let _ = events.send(TwitchEvent::Connected);
                            subscribe_on_welcome = true;
                        }
                        EventSubUpdate::Reconnect { url } => {
                            endpoint = url;
                            subscribe_on_welcome = false;
                            break;
                        }
                        EventSubUpdate::Stream {
                            live,
                            broadcaster_id,
                        } => {
                            let _ = events.send(if live {
                                TwitchEvent::Live(broadcaster_id)
                            } else {
                                TwitchEvent::Offline(broadcaster_id)
                            });
                        }
                        EventSubUpdate::Other(message_type) => {
                            if message_type == "session_keepalive" {
                                let _ = events.send(TwitchEvent::Connected);
                            }
                        }
                    }
                }
                Message::Ping(payload) => {
                    sink.send(Message::Pong(payload))
                        .await
                        .map_err(|error| IntegrationError::Provider(error.to_string()))?;
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
        let _ = events.send(TwitchEvent::Error("EventSub reconnecting".into()));
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    #[tokio::test]
    async fn sends_twitch_marker_with_client_and_bearer_headers() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0_u8; 8192];
            let bytes = stream.read(&mut request).await.unwrap();
            let request = String::from_utf8_lossy(&request[..bytes]);
            assert!(request.starts_with("POST /helix/streams/markers"));
            assert!(request.to_ascii_lowercase().contains("client-id: client"));
            assert!(
                request
                    .to_ascii_lowercase()
                    .contains("authorization: bearer token")
            );
            assert!(request.contains("\"user_id\":\"broadcaster\""));
            let body = "{\"data\":[{\"id\":\"marker-id\"}]}";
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
        let client = TwitchClient::new(format!("http://{address}")).unwrap();
        let tokens = OAuthTokens {
            client_id: "client".into(),
            access_token: "token".into(),
            account_id: "broadcaster".into(),
            ..OAuthTokens::default()
        };
        let result = client
            .execute(
                &tokens,
                &IntegrationOperation {
                    name: "marker".into(),
                    parameters: Default::default(),
                },
            )
            .await
            .unwrap();
        assert!(result.message.contains("marker-id"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn searches_categories_by_name() {
        let (base, seen) = crate::integrations::test_http::serve(vec![(
            "/helix/search/categories",
            json!({"data": [{"id": "509658", "name": "Just Chatting"}]}),
        )]);
        let client = TwitchClient::new(base).unwrap();
        let tokens = OAuthTokens {
            client_id: "client".into(),
            access_token: "token".into(),
            ..OAuthTokens::default()
        };
        assert_eq!(
            client
                .search_categories(&tokens, "Just Chatting")
                .await
                .unwrap(),
            [Choice::new("509658", "Just Chatting")]
        );
        assert!(
            seen.lock()
                .unwrap()
                .iter()
                .any(|line| line.contains("query=Just+Chatting"))
        );
    }

    #[test]
    fn parses_eventsub_welcome_and_stream_notifications() {
        let welcome = json!({
            "metadata": {"message_type": "session_welcome"},
            "payload": {"session": {"id": "session"}}
        });
        assert_eq!(
            parse_eventsub(&welcome).unwrap(),
            EventSubUpdate::Welcome {
                session_id: "session".into()
            }
        );
        let notification = json!({
            "metadata": {
                "message_type": "notification",
                "subscription_type": "stream.online"
            },
            "payload": {"event": {"broadcaster_user_id": "123"}}
        });
        assert_eq!(
            parse_eventsub(&notification).unwrap(),
            EventSubUpdate::Stream {
                live: true,
                broadcaster_id: "123".into()
            }
        );
    }
}
