use serde::{Deserialize, Serialize};
use uuid::Uuid;
use wsd_core::{AclEntry, Config, DeckModel, DeviceId, Dial, Key, Page, Profile, Touchstrip};

pub const PROTOCOL_VERSION: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Host,
    Client,
    User,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserLevel {
    User,
    Admin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionResultStatus {
    Ok,
    Error,
    PermissionRequired,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConfigChange {
    Profile(Profile),
    Page {
        profile_id: Uuid,
        page: Page,
    },
    Key {
        profile_id: Uuid,
        page_id: Uuid,
        index: u8,
        key: Key,
    },
    Dial {
        profile_id: Uuid,
        page_id: Uuid,
        index: u8,
        dial: Dial,
    },
    Touchstrip {
        profile_id: Uuid,
        page_id: Uuid,
        touchstrip: Touchstrip,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct AssetChunk {
    pub sha256: String,
    pub index: u32,
    pub total: u32,
    pub data: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SnapshotChunk {
    pub sha256: String,
    pub revision: u64,
    pub index: u32,
    pub total: u32,
    pub data: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionDecision {
    Once,
    Timed { expires_in_seconds: u64 },
    Permanent,
    Deny,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Message {
    Hello {
        role: Role,
        device_name: String,
        deck_models: Vec<DeckModel>,
        public_key: String,
        app_version: String,
    },
    Welcome {
        role: Role,
        user_level: Option<UserLevel>,
        config_revision: u64,
    },
    Reject {
        reason: String,
    },
    Kick,
    ConfigSnapshotRequest,
    ConfigSnapshot {
        config: Config,
        revision: u64,
    },
    ConfigSnapshotChunk(SnapshotChunk),
    ConfigPatch {
        changes: Vec<ConfigChange>,
        revision: u64,
    },
    AssetRequest {
        sha256: String,
    },
    AssetChunk(AssetChunk),
    RenderHint {
        profile_id: Option<Uuid>,
        page_id: Option<Uuid>,
        status: Vec<String>,
    },
    KeyEvent {
        deck_id: String,
        key: u8,
        pressed: bool,
        timestamp_ms: i64,
    },
    DialEvent {
        deck_id: String,
        dial: u8,
        rotation: Option<i8>,
        pressed: Option<bool>,
        timestamp_ms: i64,
    },
    TouchEvent {
        deck_id: String,
        kind: String,
        x: u16,
        y: u16,
        end_x: Option<u16>,
        end_y: Option<u16>,
        timestamp_ms: i64,
    },
    ActionResult {
        request_id: String,
        status: ActionResultStatus,
        message: Option<String>,
    },
    PermissionRequest {
        request_id: String,
        scope: String,
        description: String,
    },
    PermissionDecision {
        request_id: String,
        decision: PermissionDecision,
    },
    PermissionGranted {
        request_id: String,
        scope: String,
    },
    PermissionDenied {
        request_id: String,
        reason: String,
    },
    PermissionExpired {
        scope: String,
    },
    PermissionRevoked {
        scope: String,
    },
    AclUpdate {
        entries: Vec<AclEntry>,
    },
    SetAdmin {
        device_id: DeviceId,
        admin: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    pub v: u8,
    pub from: String,
    pub to: String,
    pub seq: u64,
    pub nonce: String,
    pub ct: String,
    pub sig: String,
}

impl Envelope {
    #[must_use]
    pub fn associated_data(&self) -> String {
        format!("{}|{}|{}|{}", self.v, self.from, self.to, self.seq)
    }

    #[must_use]
    pub fn signature_message(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}|{}",
            self.v, self.from, self.to, self.seq, self.nonce, self.ct
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresenceDevice {
    pub device_id: String,
    pub role: Role,
    pub deck_models: Vec<DeckModel>,
    pub app_version: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use wsd_core::Config;

    #[test]
    fn protocol_messages_round_trip_and_keep_the_version() {
        let message = Message::ConfigSnapshot {
            config: Config::new("Offline", DeviceId::from("host")),
            revision: 4,
        };
        let encoded = serde_json::to_vec(&message).unwrap();
        assert!(encoded.starts_with(br#"{"type":"config_snapshot""#));
        assert_eq!(
            serde_json::from_slice::<Message>(&encoded).unwrap(),
            message
        );
        assert_eq!(PROTOCOL_VERSION, 1);
    }

    #[test]
    fn snapshots_and_patches_round_trip_populated_pages() {
        let mut config = Config::new("Studio", DeviceId::from("host"));
        let profile = config.active_profile_mut().unwrap();
        let page = &mut profile.pages[0];
        page.keys.insert(0, Key::default());
        page.dials.insert(255, Dial::default());
        let profile = profile.clone();
        let messages = [
            Message::ConfigSnapshot {
                config,
                revision: 1,
            },
            Message::ConfigPatch {
                changes: vec![
                    ConfigChange::Profile(profile.clone()),
                    ConfigChange::Page {
                        profile_id: profile.id,
                        page: profile.pages[0].clone(),
                    },
                ],
                revision: 2,
            },
        ];
        for message in messages {
            let encoded = serde_json::to_vec(&message).unwrap();
            assert_eq!(
                serde_json::from_slice::<Message>(&encoded).unwrap(),
                message
            );
        }
    }
}
