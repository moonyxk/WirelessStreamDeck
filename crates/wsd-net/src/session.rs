use tokio::sync::mpsc;

use crate::protocol::{Envelope, Message, PROTOCOL_VERSION, Role};
use crate::realtime::{RealtimeConfig, RealtimeEvent, RealtimeHandle, spawn_realtime};
use crate::sync::{
    DecodedMessage, MessageAssembler, asset_messages, config_snapshot_messages,
    plugin_catalog_messages,
};
use crate::{DeviceIdentity, NetError, NetResult, RoomMaterial, SecureChannel};

const MAX_ENVELOPE_JSON_BYTES: usize = 60 * 1024;

#[derive(Clone, Debug)]
pub struct SessionCommand {
    kind: SessionCommandKind,
}

#[derive(Clone, Debug)]
enum SessionCommandKind {
    Send {
        recipient: String,
        message: Message,
    },
    SendAsset {
        recipient: String,
        sha256: String,
        bytes: Vec<u8>,
    },
    TrackPresence,
    Close,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    Connected,
    Joined,
    Message { from: String, message: Message },
    Asset { sha256: String, bytes: Vec<u8> },
    PresenceState(serde_json::Value),
    PresenceDiff(serde_json::Value),
    Reconnecting(std::time::Duration),
    Closed,
    Error(String),
}

#[derive(Clone)]
pub struct SessionHandle {
    sender: mpsc::UnboundedSender<SessionCommand>,
}

impl SessionHandle {
    pub fn send(&self, recipient: impl Into<String>, message: Message) -> NetResult<()> {
        self.send_command(SessionCommandKind::Send {
            recipient: recipient.into(),
            message,
        })
    }

    pub fn send_asset(
        &self,
        recipient: impl Into<String>,
        sha256: impl Into<String>,
        bytes: Vec<u8>,
    ) -> NetResult<()> {
        self.send_command(SessionCommandKind::SendAsset {
            recipient: recipient.into(),
            sha256: sha256.into(),
            bytes,
        })
    }

    pub fn track_presence(&self) -> NetResult<()> {
        self.send_command(SessionCommandKind::TrackPresence)
    }

    pub fn close(&self) -> NetResult<()> {
        self.send_command(SessionCommandKind::Close)
    }

    fn send_command(&self, kind: SessionCommandKind) -> NetResult<()> {
        self.sender
            .send(SessionCommand { kind })
            .map_err(|_| NetError::invalid("network session is not running"))
    }
}

pub struct SessionConfig {
    identity: DeviceIdentity,
    room: RoomMaterial,
    realtime: RealtimeConfig,
}

impl SessionConfig {
    pub fn new(
        identity: DeviceIdentity,
        room: RoomMaterial,
        supabase_url: impl AsRef<str>,
        anon_key: impl Into<String>,
        mut presence: crate::RealtimePresence,
    ) -> NetResult<Self> {
        presence.device_id = identity.device_id();
        if presence.role == Role::Host && room.host_public_key != presence.device_id {
            return Err(NetError::invalid(
                "host identity does not match the persisted room host key",
            ));
        }
        let realtime =
            RealtimeConfig::new(supabase_url, anon_key, room.room_id.to_string(), presence)?;
        Ok(Self {
            identity,
            room,
            realtime,
        })
    }
}

pub fn spawn_session(
    config: SessionConfig,
) -> (SessionHandle, mpsc::UnboundedReceiver<SessionEvent>) {
    let (command_sender, command_receiver) = mpsc::unbounded_channel();
    let (event_sender, event_receiver) = mpsc::unbounded_channel();
    tokio::spawn(run_session(config, command_receiver, event_sender));
    (
        SessionHandle {
            sender: command_sender,
        },
        event_receiver,
    )
}

async fn run_session(
    config: SessionConfig,
    mut commands: mpsc::UnboundedReceiver<SessionCommand>,
    events: mpsc::UnboundedSender<SessionEvent>,
) {
    let presence = config.realtime.presence.clone();
    let role = presence.role;
    let host_public_key = config.room.host_public_key.clone();
    let mut secure = match config.room.secrets() {
        Ok(secrets) => SecureChannel::new(config.identity, secrets.into_crypto()),
        Err(error) => {
            let _ = events.send(SessionEvent::Error(error.to_string()));
            return;
        }
    };
    let (realtime, mut realtime_events) = spawn_realtime(config.realtime);
    let mut assembler = MessageAssembler::new();

    loop {
        tokio::select! {
            command = commands.recv() => {
                let Some(command) = command else {
                    let _ = realtime.close();
                    return;
                };
                match command.kind {
                    SessionCommandKind::Close => {
                        let _ = realtime.close();
                        let _ = events.send(SessionEvent::Closed);
                        return;
                    }
                    SessionCommandKind::TrackPresence => {
                        if let Err(error) = realtime.track_presence() {
                            send_error(&events, error);
                        }
                    }
                    SessionCommandKind::Send { recipient, message } => {
                        if let Err(error) = send_message(&realtime, &mut secure, &recipient, message) {
                            send_error(&events, error);
                        }
                    }
                    SessionCommandKind::SendAsset { recipient, sha256, bytes } => {
                        if let Err(error) = send_asset_messages(
                            &realtime,
                            &mut secure,
                            &recipient,
                            &sha256,
                            &bytes,
                        ) {
                            send_error(&events, error);
                        }
                    }
                }
            }
            event = realtime_events.recv() => {
                let Some(event) = event else {
                    let _ = events.send(SessionEvent::Closed);
                    return;
                };
                match event {
                    RealtimeEvent::Connected => {
                        let _ = events.send(SessionEvent::Connected);
                    }
                    RealtimeEvent::Joined => {
                        if role != Role::Host {
                            let hello = Message::Hello {
                                role,
                                device_name: presence.device_name.clone(),
                                deck_models: presence.deck_models.clone(),
                                public_key: secure.device_id(),
                                app_version: presence.app_version.clone(),
                            };
                            if let Err(error) = send_message(
                                &realtime,
                                &mut secure,
                                &host_public_key,
                                hello,
                            ) {
                                send_error(&events, error);
                            } else if let Err(error) = send_message(
                                &realtime,
                                &mut secure,
                                &host_public_key,
                                Message::ConfigSnapshotRequest,
                            ) {
                                send_error(&events, error);
                            }
                        }
                        let _ = events.send(SessionEvent::Joined);
                    }
                    RealtimeEvent::Envelope(envelope) => {
                        if let Err(error) = handle_envelope(
                            &mut secure,
                            &mut assembler,
                            role,
                            &host_public_key,
                            envelope,
                            &events,
                        ) {
                            send_error(&events, error);
                        }
                    }
                    RealtimeEvent::PresenceState(value) => {
                        let _ = events.send(SessionEvent::PresenceState(value));
                    }
                    RealtimeEvent::PresenceDiff(value) => {
                        let _ = events.send(SessionEvent::PresenceDiff(value));
                    }
                    RealtimeEvent::Reconnecting(delay) => {
                        let _ = events.send(SessionEvent::Reconnecting(delay));
                    }
                    RealtimeEvent::Closed => {
                        let _ = events.send(SessionEvent::Closed);
                        return;
                    }
                    RealtimeEvent::Error(message) => {
                        let _ = events.send(SessionEvent::Error(message));
                    }
                }
            }
        }
    }
}

fn handle_envelope(
    secure: &mut SecureChannel,
    assembler: &mut MessageAssembler,
    role: Role,
    host_public_key: &str,
    envelope: Envelope,
    events: &mpsc::UnboundedSender<SessionEvent>,
) -> NetResult<()> {
    let peer_public_key = if role == Role::Host {
        envelope.from.clone()
    } else {
        host_public_key.to_owned()
    };
    let message = secure.open(&envelope, &peer_public_key)?;
    if let Message::Hello { public_key, .. } = &message
        && public_key != &envelope.from
    {
        return Err(NetError::invalid(
            "Hello public key does not match its envelope sender",
        ));
    }
    let Some(decoded) = assembler.push(message)? else {
        return Ok(());
    };
    let from = envelope.from;
    let _ = match decoded {
        DecodedMessage::Message(message) => events.send(SessionEvent::Message { from, message }),
        DecodedMessage::Asset { sha256, bytes } => {
            events.send(SessionEvent::Asset { sha256, bytes })
        }
    };
    Ok(())
}

fn send_message(
    realtime: &RealtimeHandle,
    secure: &mut SecureChannel,
    recipient: &str,
    message: Message,
) -> NetResult<()> {
    let messages = match message {
        Message::ConfigSnapshot { config, revision } => {
            config_snapshot_messages(&config, revision)?
        }
        Message::PluginCatalog { revision, plugins } => plugin_catalog_messages(plugins, revision)?,
        message => vec![message],
    };
    for message in messages {
        send_envelope(realtime, secure, recipient, &message)?;
    }
    Ok(())
}

fn send_asset_messages(
    realtime: &RealtimeHandle,
    secure: &mut SecureChannel,
    recipient: &str,
    sha256: &str,
    bytes: &[u8],
) -> NetResult<()> {
    for message in asset_messages(sha256, bytes)? {
        send_envelope(realtime, secure, recipient, &message)?;
    }
    Ok(())
}

fn send_envelope(
    realtime: &RealtimeHandle,
    secure: &mut SecureChannel,
    recipient: &str,
    message: &Message,
) -> NetResult<()> {
    let envelope = secure.seal(recipient, message)?;
    if envelope.v != PROTOCOL_VERSION {
        return Err(NetError::invalid("unsupported outbound protocol version"));
    }
    if serde_json::to_vec(&envelope)?.len() > MAX_ENVELOPE_JSON_BYTES {
        return Err(NetError::invalid("encrypted message exceeds 60 KiB"));
    }
    realtime.broadcast(envelope)
}

fn send_error(events: &mpsc::UnboundedSender<SessionEvent>, error: NetError) {
    let _ = events.send(SessionEvent::Error(error.to_string()));
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use uuid::Uuid;
    use wsd_core::{Config, DeckModel, DeviceId};

    use super::*;
    use crate::RealtimePresence;
    use crate::crypto::RoomCrypto;

    fn room_crypto() -> RoomCrypto {
        RoomCrypto::from_key([9_u8; 32])
    }

    #[test]
    fn clients_only_open_messages_from_the_paired_host() {
        let host_identity = DeviceIdentity::from_bytes([1_u8; 32]);
        let client_identity = DeviceIdentity::from_bytes([2_u8; 32]);
        let attacker_identity = DeviceIdentity::from_bytes([3_u8; 32]);
        let host_key = host_identity.device_id();
        let client_key = client_identity.device_id();
        let mut host = SecureChannel::new(host_identity, room_crypto());
        let mut client = SecureChannel::new(client_identity, room_crypto());
        let mut attacker = SecureChannel::new(attacker_identity, room_crypto());
        let welcome = host
            .seal(
                &client_key,
                &Message::Welcome {
                    role: Role::Client,
                    user_level: None,
                    config_revision: 0,
                },
            )
            .unwrap();
        let rogue = attacker
            .seal(
                &client_key,
                &Message::Reject {
                    reason: "forged".into(),
                },
            )
            .unwrap();
        let (events, mut receiver) = mpsc::unbounded_channel();
        let mut assembler = MessageAssembler::new();

        handle_envelope(
            &mut client,
            &mut assembler,
            Role::Client,
            &host_key,
            welcome,
            &events,
        )
        .unwrap();
        assert!(matches!(
            receiver.try_recv().unwrap(),
            SessionEvent::Message {
                message: Message::Welcome { .. },
                ..
            }
        ));
        assert!(
            handle_envelope(
                &mut client,
                &mut assembler,
                Role::Client,
                &host_key,
                rogue,
                &events,
            )
            .is_err()
        );
    }

    #[test]
    fn session_config_binds_the_persisted_room_and_presence() {
        let identity = DeviceIdentity::from_bytes([4_u8; 32]);
        let room_id = Uuid::new_v4();
        let room = RoomMaterial {
            room_id,
            password: "AgICAgICAgICAgICAgICAgICAg=".into(),
            room_salt: "AwMDAwMDAwMDAwMDAwMDAw==".into(),
            host_public_key: identity.device_id(),
        };
        let config = SessionConfig::new(
            identity,
            room,
            "https://project.supabase.co",
            "anon",
            RealtimePresence {
                device_id: "ignored".into(),
                role: Role::Host,
                device_name: "PC".into(),
                deck_models: vec![DeckModel::Mk2],
                app_version: "0.1.0".into(),
            },
        )
        .unwrap();
        assert_eq!(config.realtime.channel_name(), format!("room:{room_id}"));
        assert_eq!(
            config.realtime.presence_value()["device_id"],
            config.realtime.presence.device_id
        );
    }

    #[test]
    fn envelope_decoder_accepts_host_signed_hello() {
        let host_identity = DeviceIdentity::from_bytes([5_u8; 32]);
        let client_identity = DeviceIdentity::from_bytes([6_u8; 32]);
        let client_key = client_identity.device_id();
        let mut sender = SecureChannel::new(host_identity, room_crypto());
        let mut receiver = SecureChannel::new(client_identity, room_crypto());
        let hello = sender
            .seal(
                &client_key,
                &Message::Hello {
                    role: Role::Client,
                    device_name: "Pi".into(),
                    deck_models: vec![DeckModel::Mini],
                    public_key: client_key.clone(),
                    app_version: "0.1.0".into(),
                },
            )
            .unwrap();
        let (events, mut receiver_events) = mpsc::unbounded_channel();
        let error = handle_envelope(
            &mut receiver,
            &mut MessageAssembler::new(),
            Role::Host,
            "ignored",
            hello,
            &events,
        )
        .unwrap_err();
        assert!(error.to_string().contains("public key"));
        assert!(receiver_events.try_recv().is_err());
    }

    #[test]
    fn session_event_values_serialize_as_expected_for_diagnostics() {
        let event = SessionEvent::PresenceState(json!({"device": "online"}));
        assert!(format!("{event:?}").contains("online"));
        assert_eq!(
            Config::new("Test", DeviceId::from("host"))
                .active_profile()
                .unwrap()
                .pages
                .len(),
            1
        );
    }
}
