use std::collections::VecDeque;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::{Instant, MissedTickBehavior, interval_at, sleep};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message as WebSocketMessage;
use url::Url;

use crate::protocol::{Envelope, Role};
use crate::{NetError, NetResult};

const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(25);
const MAX_PENDING_BROADCASTS: usize = 256;

#[derive(Clone, Debug)]
pub struct RealtimePresence {
    pub device_id: String,
    pub role: Role,
    pub device_name: String,
    pub deck_models: Vec<wsd_core::DeckModel>,
    pub app_version: String,
}

#[derive(Clone, Debug)]
pub struct RealtimeConfig {
    pub supabase_url: Url,
    pub anon_key: String,
    pub room_id: String,
    pub presence: RealtimePresence,
}

impl RealtimeConfig {
    pub fn new(
        supabase_url: impl AsRef<str>,
        anon_key: impl Into<String>,
        room_id: impl Into<String>,
        presence: RealtimePresence,
    ) -> NetResult<Self> {
        Ok(Self {
            supabase_url: Url::parse(supabase_url.as_ref())?,
            anon_key: anon_key.into(),
            room_id: room_id.into(),
            presence,
        })
    }

    #[must_use]
    pub fn channel_name(&self) -> String {
        format!("room:{}", self.room_id)
    }

    pub fn websocket_url(&self) -> NetResult<Url> {
        let mut url = self.supabase_url.clone();
        match url.scheme() {
            "https" => {
                url.set_scheme("wss")
                    .map_err(|_| NetError::invalid("cannot derive the Realtime WebSocket URL"))?;
            }
            "http" => {
                url.set_scheme("ws")
                    .map_err(|_| NetError::invalid("cannot derive the Realtime WebSocket URL"))?;
            }
            "wss" | "ws" => {}
            _ => return Err(NetError::invalid("Supabase URL must use http(s)")),
        }
        url.set_path("/realtime/v1/websocket");
        url.query_pairs_mut()
            .clear()
            .append_pair("apikey", &self.anon_key)
            .append_pair("vsn", "1.0.0");
        Ok(url)
    }

    #[must_use]
    fn wire_topic(&self) -> String {
        format!("realtime:{}", self.channel_name())
    }

    #[must_use]
    pub fn presence_value(&self) -> Value {
        json!({
            "device_id": self.presence.device_id,
            "role": self.presence.role,
            "device_name": self.presence.device_name,
            "deck_model": self.presence.deck_models.first(),
            "deck_models": self.presence.deck_models,
            "app_version": self.presence.app_version,
        })
    }
}

#[derive(Clone, Debug)]
pub enum RealtimeCommand {
    Broadcast(Envelope),
    TrackPresence,
    Close,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RealtimeEvent {
    Connected,
    Joined,
    Envelope(Envelope),
    PresenceState(Value),
    PresenceDiff(Value),
    Reconnecting(Duration),
    Closed,
    Error(String),
}

pub struct RealtimeHandle {
    commands: mpsc::UnboundedSender<RealtimeCommand>,
}

impl RealtimeHandle {
    pub fn broadcast(&self, envelope: Envelope) -> NetResult<()> {
        self.commands
            .send(RealtimeCommand::Broadcast(envelope))
            .map_err(|_| NetError::invalid("Realtime worker is not running"))
    }

    pub fn track_presence(&self) -> NetResult<()> {
        self.commands
            .send(RealtimeCommand::TrackPresence)
            .map_err(|_| NetError::invalid("Realtime worker is not running"))
    }

    pub fn close(&self) -> NetResult<()> {
        self.commands
            .send(RealtimeCommand::Close)
            .map_err(|_| NetError::invalid("Realtime worker is not running"))
    }
}

pub fn spawn_realtime(
    config: RealtimeConfig,
) -> (RealtimeHandle, mpsc::UnboundedReceiver<RealtimeEvent>) {
    let (command_sender, command_receiver) = mpsc::unbounded_channel();
    let (event_sender, event_receiver) = mpsc::unbounded_channel();
    tokio::spawn(run_realtime(config, command_receiver, event_sender));
    (
        RealtimeHandle {
            commands: command_sender,
        },
        event_receiver,
    )
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct PhoenixMessage {
    event: String,
    topic: String,
    payload: Value,
    #[serde(rename = "ref")]
    reference: Option<String>,
    join_ref: Option<String>,
}

impl PhoenixMessage {
    #[must_use]
    fn join(config: &RealtimeConfig, reference: String) -> Self {
        Self {
            event: "phx_join".into(),
            topic: config.wire_topic(),
            payload: json!({
                "config": {
                    "broadcast": {
                        "ack": false,
                        "self": false
                    },
                    "presence": {
                        "enabled": true,
                        "key": config.presence.device_id
                    },
                    "postgres_changes": [],
                    "private": false
                },
                "access_token": config.anon_key
            }),
            reference: Some(reference.clone()),
            join_ref: Some(reference),
        }
    }

    #[must_use]
    fn heartbeat(reference: String) -> Self {
        Self {
            event: "heartbeat".into(),
            topic: "phoenix".into(),
            payload: json!({}),
            reference: Some(reference),
            join_ref: None,
        }
    }

    #[must_use]
    fn broadcast(
        config: &RealtimeConfig,
        join_ref: &str,
        reference: String,
        envelope: &Envelope,
    ) -> Self {
        Self {
            event: "broadcast".into(),
            topic: config.wire_topic(),
            payload: json!({
                "event": "msg",
                "type": "broadcast",
                "payload": envelope
            }),
            reference: Some(reference),
            join_ref: Some(join_ref.to_owned()),
        }
    }

    #[must_use]
    fn track_presence(config: &RealtimeConfig, join_ref: &str, reference: String) -> Self {
        Self {
            event: "presence".into(),
            topic: config.wire_topic(),
            payload: json!({
                "type": "presence",
                "event": "track",
                "payload": config.presence_value()
            }),
            reference: Some(reference),
            join_ref: Some(join_ref.to_owned()),
        }
    }
}

async fn run_realtime(
    config: RealtimeConfig,
    mut commands: mpsc::UnboundedReceiver<RealtimeCommand>,
    events: mpsc::UnboundedSender<RealtimeEvent>,
) {
    let mut attempt = 0_u32;
    let mut pending = VecDeque::new();
    loop {
        match run_connection(&config, &mut commands, &events, &mut pending).await {
            Ok(false) => {
                let _ = events.send(RealtimeEvent::Closed);
                return;
            }
            Ok(true) => {}
            Err(error) => {
                let _ = events.send(RealtimeEvent::Error(error.to_string()));
            }
        }

        attempt = attempt.saturating_add(1);
        let delay = reconnect_delay(attempt);
        let _ = events.send(RealtimeEvent::Reconnecting(delay));
        let backoff = sleep(delay);
        tokio::pin!(backoff);
        loop {
            tokio::select! {
                _ = &mut backoff => break,
                command = commands.recv() => {
                    match command {
                        Some(RealtimeCommand::Close) | None => {
                            let _ = events.send(RealtimeEvent::Closed);
                            return;
                        }
                        Some(RealtimeCommand::Broadcast(envelope)) => {
                            if pending.len() >= MAX_PENDING_BROADCASTS {
                                pending.pop_front();
                            }
                            pending.push_back(envelope);
                        }
                        Some(RealtimeCommand::TrackPresence) => {}
                    }
                }
            }
        }
    }
}

async fn run_connection(
    config: &RealtimeConfig,
    commands: &mut mpsc::UnboundedReceiver<RealtimeCommand>,
    events: &mpsc::UnboundedSender<RealtimeEvent>,
    pending: &mut VecDeque<Envelope>,
) -> NetResult<bool> {
    let url = config.websocket_url()?;
    let (socket, _) = connect_async(url.as_str()).await?;
    let (mut sink, mut stream) = socket.split();
    let mut next_ref = 0_u64;
    let join_ref = next_reference(&mut next_ref);
    sink.send(WebSocketMessage::Text(
        serde_json::to_string(&PhoenixMessage::join(config, join_ref.clone()))?.into(),
    ))
    .await?;
    let _ = events.send(RealtimeEvent::Connected);

    let mut joined = false;
    let mut heartbeat = interval_at(Instant::now() + HEARTBEAT_INTERVAL, HEARTBEAT_INTERVAL);
    heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            command = commands.recv() => {
                let Some(command) = command else {
                    return Ok(false);
                };
                match command {
                    RealtimeCommand::Close => {
                        let _ = sink.send(WebSocketMessage::Close(None)).await;
                        return Ok(false);
                    }
                    RealtimeCommand::TrackPresence if joined => {
                        let message = PhoenixMessage::track_presence(
                            config,
                            &join_ref,
                            next_reference(&mut next_ref),
                        );
                        sink.send(WebSocketMessage::Text(serde_json::to_string(&message)?.into())).await?;
                    }
                    RealtimeCommand::TrackPresence => {}
                    RealtimeCommand::Broadcast(envelope) if joined => {
                        send_broadcast(config, &join_ref, &mut next_ref, &mut sink, &envelope).await?;
                    }
                    RealtimeCommand::Broadcast(envelope) => {
                        if pending.len() >= MAX_PENDING_BROADCASTS {
                            pending.pop_front();
                        }
                        pending.push_back(envelope);
                    }
                }
            }
            _ = heartbeat.tick() => {
                let message = PhoenixMessage::heartbeat(next_reference(&mut next_ref));
                sink.send(WebSocketMessage::Text(serde_json::to_string(&message)?.into())).await?;
            }
            message = stream.next() => {
                let Some(message) = message else {
                    return Ok(true);
                };
                let message = message?;
                match message {
                    WebSocketMessage::Text(text) => {
                        let parsed: PhoenixMessage = serde_json::from_str(&text)?;
                        match parsed.event.as_str() {
                            "phx_reply" if parsed.reference.as_deref() == Some(join_ref.as_str()) => {
                                if parsed.payload.get("status").and_then(Value::as_str) != Some("ok") {
                                    return Err(NetError::Realtime(format!(
                                        "channel join rejected: {}",
                                        parsed.payload
                                    )));
                                }
                                joined = true;
                                let _ = events.send(RealtimeEvent::Joined);
                                let track = PhoenixMessage::track_presence(
                                    config,
                                    &join_ref,
                                    next_reference(&mut next_ref),
                                );
                                sink.send(WebSocketMessage::Text(serde_json::to_string(&track)?.into())).await?;
                                while let Some(envelope) = pending.pop_front() {
                                    send_broadcast(
                                        config,
                                        &join_ref,
                                        &mut next_ref,
                                        &mut sink,
                                        &envelope,
                                    ).await?;
                                }
                            }
                            "broadcast" => {
                                if let Some(payload) = parsed.payload.get("payload")
                                    && let Ok(envelope) = serde_json::from_value::<Envelope>(payload.clone())
                                {
                                    let _ = events.send(RealtimeEvent::Envelope(envelope));
                                }
                            }
                            "presence_state" => {
                                let _ = events.send(RealtimeEvent::PresenceState(parsed.payload));
                            }
                            "presence_diff" => {
                                let _ = events.send(RealtimeEvent::PresenceDiff(parsed.payload));
                            }
                            "phx_error" => return Err(NetError::Realtime("channel phx_error".into())),
                            "phx_close" => return Ok(true),
                            _ => {}
                        }
                    }
                    WebSocketMessage::Ping(payload) => {
                        sink.send(WebSocketMessage::Pong(payload)).await?;
                    }
                    WebSocketMessage::Close(_) => return Ok(true),
                    _ => {}
                }
            }
        }
    }
}

async fn send_broadcast<S>(
    config: &RealtimeConfig,
    join_ref: &str,
    next_ref: &mut u64,
    sink: &mut S,
    envelope: &Envelope,
) -> NetResult<()>
where
    S: futures_util::Sink<WebSocketMessage> + Unpin,
    S::Error: Into<tokio_tungstenite::tungstenite::Error>,
{
    let message = PhoenixMessage::broadcast(config, join_ref, next_reference(next_ref), envelope);
    sink.send(WebSocketMessage::Text(
        serde_json::to_string(&message)?.into(),
    ))
    .await
    .map_err(|error| NetError::from(error.into()))?;
    Ok(())
}

fn next_reference(reference: &mut u64) -> String {
    *reference = reference.wrapping_add(1);
    reference.to_string()
}

#[must_use]
pub fn reconnect_delay(attempt: u32) -> Duration {
    match attempt {
        0 | 1 => Duration::from_secs(1),
        2 => Duration::from_secs(2),
        3 => Duration::from_secs(5),
        4 => Duration::from_secs(10),
        _ => Duration::from_secs(30),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;
    use tokio::time::timeout;
    use tokio_tungstenite::accept_async;
    use wsd_core::DeckModel;

    fn config() -> RealtimeConfig {
        RealtimeConfig::new(
            "https://project.supabase.co",
            "anon-key",
            "00000000-0000-4000-8000-000000000001",
            RealtimePresence {
                device_id: "device".into(),
                role: Role::Client,
                device_name: "Pi".into(),
                deck_models: vec![DeckModel::Mk2],
                app_version: "0.1.0".into(),
            },
        )
        .unwrap()
    }

    #[test]
    fn builds_the_supabase_websocket_url_and_join_message() {
        let config = config();
        assert_eq!(
            config.websocket_url().unwrap().as_str(),
            "wss://project.supabase.co/realtime/v1/websocket?apikey=anon-key&vsn=1.0.0"
        );
        let join = PhoenixMessage::join(&config, "1".into());
        assert_eq!(
            join.topic,
            "realtime:room:00000000-0000-4000-8000-000000000001"
        );
        assert_eq!(join.payload["config"]["presence"]["key"], "device");
        assert_eq!(join.payload["access_token"], "anon-key");
    }

    #[test]
    fn heartbeat_and_presence_follow_the_protocol_shapes() {
        let heartbeat = PhoenixMessage::heartbeat("25".into());
        assert_eq!(heartbeat.event, "heartbeat");
        assert_eq!(heartbeat.topic, "phoenix");
        assert!(heartbeat.join_ref.is_none());

        let presence = PhoenixMessage::track_presence(&config(), "1", "2".into());
        assert_eq!(presence.event, "presence");
        assert_eq!(presence.payload["event"], "track");
        assert_eq!(presence.payload["payload"]["device_id"], "device");
    }

    #[test]
    fn reconnect_backoff_caps_at_thirty_seconds() {
        assert_eq!(reconnect_delay(1), Duration::from_secs(1));
        assert_eq!(reconnect_delay(2), Duration::from_secs(2));
        assert_eq!(reconnect_delay(3), Duration::from_secs(5));
        assert_eq!(reconnect_delay(4), Duration::from_secs(10));
        assert_eq!(reconnect_delay(20), Duration::from_secs(30));
    }

    #[tokio::test]
    async fn connects_joins_tracks_presence_and_broadcasts_over_phoenix_v1() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            let join: PhoenixMessage = match socket.next().await.unwrap().unwrap() {
                WebSocketMessage::Text(text) => serde_json::from_str(&text).unwrap(),
                message => panic!("expected join text, got {message:?}"),
            };
            assert_eq!(join.event, "phx_join");
            assert_eq!(join.topic, "realtime:room:room-test");
            socket
                .send(WebSocketMessage::Text(
                    json!({
                        "event": "phx_reply",
                        "topic": join.topic,
                        "payload": {"status": "ok", "response": {}},
                        "ref": join.reference,
                        "join_ref": join.join_ref
                    })
                    .to_string()
                    .into(),
                ))
                .await
                .unwrap();

            let track: PhoenixMessage = match socket.next().await.unwrap().unwrap() {
                WebSocketMessage::Text(text) => serde_json::from_str(&text).unwrap(),
                message => panic!("expected presence text, got {message:?}"),
            };
            assert_eq!(track.event, "presence");
            assert_eq!(track.payload["event"], "track");

            let broadcast: PhoenixMessage = match socket.next().await.unwrap().unwrap() {
                WebSocketMessage::Text(text) => serde_json::from_str(&text).unwrap(),
                message => panic!("expected broadcast text, got {message:?}"),
            };
            assert_eq!(broadcast.event, "broadcast");
            assert_eq!(broadcast.payload["event"], "msg");
            assert_eq!(broadcast.payload["payload"]["v"], 1);
            assert!(matches!(
                socket.next().await.unwrap().unwrap(),
                WebSocketMessage::Close(_)
            ));
        });

        let config = RealtimeConfig::new(
            format!("http://{address}"),
            "anon",
            "room-test",
            RealtimePresence {
                device_id: "device".into(),
                role: Role::Client,
                device_name: "Pi".into(),
                deck_models: vec![DeckModel::Mini],
                app_version: "0.1.0".into(),
            },
        )
        .unwrap();
        let (handle, mut events) = spawn_realtime(config);
        assert_eq!(
            timeout(Duration::from_secs(2), events.recv())
                .await
                .unwrap(),
            Some(RealtimeEvent::Connected)
        );
        assert_eq!(
            timeout(Duration::from_secs(2), events.recv())
                .await
                .unwrap(),
            Some(RealtimeEvent::Joined)
        );
        handle
            .broadcast(Envelope {
                v: 1,
                from: "device".into(),
                to: "*".into(),
                seq: 1,
                nonce: "nonce".into(),
                ct: "ciphertext".into(),
                sig: "signature".into(),
            })
            .unwrap();
        handle.close().unwrap();
        assert_eq!(
            timeout(Duration::from_secs(2), events.recv())
                .await
                .unwrap(),
            Some(RealtimeEvent::Closed)
        );
        timeout(Duration::from_secs(2), server)
            .await
            .unwrap()
            .unwrap();
    }
}
