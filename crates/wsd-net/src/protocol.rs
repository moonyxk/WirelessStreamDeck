use std::borrow::Cow;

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

/// A list the host can look up for a select field in the action editor.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OptionSource {
    ObsScenes,
    ObsInputs,
    /// Scenes and inputs together, for fields that accept any source.
    ObsSources,
    /// Sources of the scene named by the `scene_field` entry of the request settings.
    ObsSceneItems {
        scene_field: Cow<'static, str>,
    },
    SpotifyPlaylists,
    SpotifyDevices,
    /// Searched with the request query; an empty query lists the top categories.
    TwitchCategories,
    DiscordVoiceChannels,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OptionsTarget {
    Integration {
        source: OptionSource,
    },
    Plugin {
        plugin_id: String,
        action_id: String,
        field: String,
    },
}

/// Host-provided plugin metadata that is safe to expose in the action editor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemotePluginDescriptor {
    pub id: String,
    pub name: String,
    pub version: String,
    pub capabilities: Vec<String>,
    pub actions: Vec<RemotePluginActionDescriptor>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemotePluginActionDescriptor {
    pub id: String,
    pub name: String,
    pub description: String,
    pub settings_schema: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct PluginCatalogChunk {
    pub sha256: String,
    pub revision: u64,
    pub index: u32,
    pub total: u32,
    pub data: String,
}

/// One entry of an option list: the stored value and the name shown for it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

impl Choice {
    #[must_use]
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
        }
    }
}

pub const MAX_OPTION_CHOICES: usize = 200;
/// Keeps an `OptionsResponse` well below the envelope limit.
pub const MAX_OPTION_BYTES: usize = 24 * 1024;

/// Cuts an option list to what fits into one `OptionsResponse`.
#[must_use]
pub fn limit_choices(choices: Vec<Choice>) -> Vec<Choice> {
    let mut bytes = 0_usize;
    choices
        .into_iter()
        .take(MAX_OPTION_CHOICES)
        .take_while(|choice| {
            bytes += choice.value.len() + choice.label.len() + 32;
            bytes <= MAX_OPTION_BYTES
        })
        .collect()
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
    OptionsRequest {
        request_id: String,
        target: OptionsTarget,
        settings: serde_json::Value,
        query: String,
    },
    OptionsResponse {
        request_id: String,
        choices: Vec<Choice>,
        error: Option<String>,
    },
    PluginCatalog {
        revision: u64,
        plugins: Vec<RemotePluginDescriptor>,
    },
    PluginCatalogChunk(PluginCatalogChunk),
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
    fn option_messages_round_trip_for_integration_and_plugin_targets() {
        let messages = [
            Message::OptionsRequest {
                request_id: "request".into(),
                target: OptionsTarget::Integration {
                    source: OptionSource::ObsSceneItems {
                        scene_field: "scene".into(),
                    },
                },
                settings: serde_json::json!({"scene": "Intro"}),
                query: String::new(),
            },
            Message::OptionsRequest {
                request_id: "request".into(),
                target: OptionsTarget::Plugin {
                    plugin_id: "com.example.demo".into(),
                    action_id: "run".into(),
                    field: "mode".into(),
                },
                settings: serde_json::json!({}),
                query: "fa".into(),
            },
            Message::OptionsResponse {
                request_id: "request".into(),
                choices: vec![Choice::new("Intro", "Intro")],
                error: None,
            },
            Message::OptionsResponse {
                request_id: "request".into(),
                choices: Vec::new(),
                error: Some("OBS is not connected".into()),
            },
        ];
        for message in messages {
            let encoded = serde_json::to_string(&message).unwrap();
            assert_eq!(serde_json::from_str::<Message>(&encoded).unwrap(), message);
        }
        let encoded = serde_json::to_string(&OptionsTarget::Integration {
            source: OptionSource::ObsScenes,
        })
        .unwrap();
        assert_eq!(
            encoded,
            r#"{"type":"integration","source":{"type":"obs_scenes"}}"#
        );
    }

    #[test]
    fn plugin_catalog_round_trips_serializable_editor_metadata() {
        let descriptor = RemotePluginDescriptor {
            id: "com.example.demo".into(),
            name: "Demo".into(),
            version: "1.2.3".into(),
            capabilities: vec!["storage".into()],
            actions: vec![RemotePluginActionDescriptor {
                id: "run".into(),
                name: "Run".into(),
                description: "Runs the action".into(),
                settings_schema: serde_json::json!({
                    "type": "object",
                    "properties": {
                        "mode": {
                            "type": "string",
                            "x-wsd-options": "dynamic"
                        }
                    }
                }),
            }],
        };
        let messages = [
            Message::PluginCatalog {
                revision: 3,
                plugins: vec![descriptor],
            },
            Message::PluginCatalogChunk(PluginCatalogChunk {
                sha256: "a".repeat(64),
                revision: 3,
                index: 0,
                total: 1,
                data: "ZGF0YQ==".into(),
            }),
        ];
        for message in messages {
            let encoded = serde_json::to_string(&message).unwrap();
            assert_eq!(serde_json::from_str::<Message>(&encoded).unwrap(), message);
        }
    }

    #[test]
    fn option_lists_are_cut_to_the_response_budget() {
        let many = (0..500)
            .map(|index| Choice::new(index.to_string(), "name"))
            .collect();
        assert_eq!(limit_choices(many).len(), MAX_OPTION_CHOICES);

        let long = (0..50)
            .map(|index| Choice::new(index.to_string(), "x".repeat(1024)))
            .collect();
        let limited = limit_choices(long);
        let bytes = serde_json::to_vec(&limited).unwrap().len();
        assert!(!limited.is_empty() && bytes <= MAX_OPTION_BYTES, "{bytes}");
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
