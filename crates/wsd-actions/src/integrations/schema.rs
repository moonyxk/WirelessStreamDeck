//! Operations and parameters of every integration, as offered by the action editor (#18).
//!
//! `IntegrationOperation` stays a name plus a JSON map. This table only tells the editor
//! which fields to show. Labels are English source strings; the app translates them.

use std::collections::BTreeMap;

use serde_json::{Value, json};
pub use wsd_net::Choice;
use wsd_net::OptionSource;

use crate::IntegrationProvider;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OperationSpec {
    pub name: &'static str,
    pub label: &'static str,
    pub fields: &'static [FieldSpec],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldSpec {
    pub name: &'static str,
    pub label: &'static str,
    pub kind: FieldKind,
    /// The operation also works without this parameter.
    pub optional: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FieldKind {
    Text,
    Number {
        min: f64,
        max: f64,
        integer: bool,
        initial: f64,
    },
    /// `default: None`: without the parameter the operation toggles the current state.
    Bool {
        default: Option<bool>,
    },
    /// A fixed set of `(value, label)` pairs.
    Choice {
        choices: &'static [(&'static str, &'static str)],
    },
    /// A list the host looks up, see `IntegrationWorker::list_options`.
    Select {
        source: SelectSource,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectSource {
    ObsScenes,
    ObsInputs,
    ObsSources,
    ObsSceneItems { scene_field: &'static str },
    SpotifyPlaylists,
    SpotifyDevices,
    TwitchCategories,
    DiscordVoiceChannels,
}

impl SelectSource {
    #[must_use]
    pub fn wire(self) -> OptionSource {
        match self {
            Self::ObsScenes => OptionSource::ObsScenes,
            Self::ObsInputs => OptionSource::ObsInputs,
            Self::ObsSources => OptionSource::ObsSources,
            Self::ObsSceneItems { scene_field } => OptionSource::ObsSceneItems {
                scene_field: scene_field.into(),
            },
            Self::SpotifyPlaylists => OptionSource::SpotifyPlaylists,
            Self::SpotifyDevices => OptionSource::SpotifyDevices,
            Self::TwitchCategories => OptionSource::TwitchCategories,
            Self::DiscordVoiceChannels => OptionSource::DiscordVoiceChannels,
        }
    }
}

const fn op(
    name: &'static str,
    label: &'static str,
    fields: &'static [FieldSpec],
) -> OperationSpec {
    OperationSpec {
        name,
        label,
        fields,
    }
}

const fn field(name: &'static str, label: &'static str, kind: FieldKind) -> FieldSpec {
    FieldSpec {
        name,
        label,
        kind,
        optional: false,
    }
}

const fn optional(name: &'static str, label: &'static str, kind: FieldKind) -> FieldSpec {
    FieldSpec {
        name,
        label,
        kind,
        optional: true,
    }
}

const fn select(source: SelectSource) -> FieldKind {
    FieldKind::Select { source }
}

const fn integer(min: f64, max: f64, initial: f64) -> FieldKind {
    FieldKind::Number {
        min,
        max,
        integer: true,
        initial,
    }
}

const ENABLED: FieldSpec = optional(
    "enabled",
    "Enabled",
    FieldKind::Bool {
        default: Some(true),
    },
);
const STATUS: OperationSpec = op("status", "Show status", &[]);

static OBS: &[OperationSpec] = &[
    op(
        "set_scene",
        "Switch scene",
        &[field("scene", "Scene", select(SelectSource::ObsScenes))],
    ),
    op(
        "source_enabled",
        "Show or hide source",
        &[
            field("scene", "Scene", select(SelectSource::ObsScenes)),
            field(
                "source",
                "Source",
                select(SelectSource::ObsSceneItems {
                    scene_field: "scene",
                }),
            ),
            optional("enabled", "Visibility", FieldKind::Bool { default: None }),
        ],
    ),
    op(
        "mute",
        "Mute or unmute input",
        &[field("input", "Input", select(SelectSource::ObsInputs))],
    ),
    op(
        "volume_db",
        "Set input volume",
        &[
            field("input", "Input", select(SelectSource::ObsInputs)),
            field(
                "db",
                "Volume (dB)",
                FieldKind::Number {
                    min: -100.0,
                    max: 26.0,
                    integer: false,
                    initial: 0.0,
                },
            ),
        ],
    ),
    op("toggle_stream", "Start or stop stream", &[]),
    op("toggle_recording", "Start or stop recording", &[]),
    op("toggle_replay", "Start or stop replay buffer", &[]),
    op("save_replay", "Save replay", &[]),
    op("toggle_studio", "Toggle studio mode", &[]),
    op(
        "screenshot",
        "Save screenshot",
        &[
            field("source", "Source", select(SelectSource::ObsSources)),
            field("path", "File path", FieldKind::Text),
        ],
    ),
    STATUS,
];

static SPOTIFY: &[OperationSpec] = &[
    op("play_pause", "Play or pause", &[]),
    op("next", "Next track", &[]),
    op("previous", "Previous track", &[]),
    op("toggle_like", "Like or unlike track", &[]),
    op(
        "volume",
        "Set volume",
        &[field("percent", "Volume (%)", integer(0.0, 100.0, 50.0))],
    ),
    op(
        "playlist",
        "Start playlist",
        &[
            field("uri", "Playlist", select(SelectSource::SpotifyPlaylists)),
            optional("device_id", "Device", select(SelectSource::SpotifyDevices)),
        ],
    ),
    op("shuffle", "Shuffle", &[ENABLED]),
    op(
        "repeat",
        "Repeat",
        &[field(
            "state",
            "Repeat mode",
            FieldKind::Choice {
                choices: &[
                    ("off", "Off"),
                    ("context", "Playlist or album"),
                    ("track", "Track"),
                ],
            },
        )],
    ),
    STATUS,
];

static TWITCH: &[OperationSpec] = &[
    op(
        "marker",
        "Create stream marker",
        &[optional("description", "Description", FieldKind::Text)],
    ),
    op(
        "clip",
        "Create clip",
        &[optional(
            "delay",
            "Include stream delay",
            FieldKind::Bool {
                default: Some(false),
            },
        )],
    ),
    op(
        "ad",
        "Start ad break",
        &[field(
            "seconds",
            "Length (seconds)",
            integer(30.0, 180.0, 30.0),
        )],
    ),
    op(
        "chat",
        "Send chat message",
        &[field("message", "Message", FieldKind::Text)],
    ),
    op(
        "title",
        "Change stream title",
        &[field("title", "Title", FieldKind::Text)],
    ),
    op(
        "category",
        "Change category",
        &[field(
            "game_id",
            "Category",
            select(SelectSource::TwitchCategories),
        )],
    ),
    op(
        "slow_mode",
        "Slow mode",
        &[
            ENABLED,
            optional(
                "wait_seconds",
                "Wait time (seconds)",
                integer(3.0, 120.0, 30.0),
            ),
        ],
    ),
    op("emote_only", "Emote-only chat", &[ENABLED]),
    op("subscriber_only", "Subscriber-only chat", &[ENABLED]),
    STATUS,
];

static DISCORD: &[OperationSpec] = &[
    op(
        "toggle_mute",
        "Mute microphone",
        &[optional("mute", "Muted", FieldKind::Bool { default: None })],
    ),
    op(
        "toggle_deafen",
        "Deafen",
        &[optional(
            "deaf",
            "Deafened",
            FieldKind::Bool { default: None },
        )],
    ),
    op(
        "join_voice",
        "Join voice channel",
        &[field(
            "channel_id",
            "Voice channel",
            select(SelectSource::DiscordVoiceChannels),
        )],
    ),
    op("leave_voice", "Leave voice channel", &[]),
    op("push_to_talk", "Push-to-talk", &[ENABLED]),
    STATUS,
];

/// All operations of a provider, in the order the editor lists them.
#[must_use]
pub fn operations(provider: IntegrationProvider) -> &'static [OperationSpec] {
    match provider {
        IntegrationProvider::Obs => OBS,
        IntegrationProvider::Spotify => SPOTIFY,
        IntegrationProvider::Twitch => TWITCH,
        IntegrationProvider::Discord => DISCORD,
    }
}

#[must_use]
pub fn operation(provider: IntegrationProvider, name: &str) -> Option<&'static OperationSpec> {
    operations(provider).iter().find(|spec| spec.name == name)
}

/// The integration that answers a list.
#[must_use]
pub fn provider(source: SelectSource) -> IntegrationProvider {
    match source {
        SelectSource::ObsScenes
        | SelectSource::ObsInputs
        | SelectSource::ObsSources
        | SelectSource::ObsSceneItems { .. } => IntegrationProvider::Obs,
        SelectSource::SpotifyPlaylists | SelectSource::SpotifyDevices => {
            IntegrationProvider::Spotify
        }
        SelectSource::TwitchCategories => IntegrationProvider::Twitch,
        SelectSource::DiscordVoiceChannels => IntegrationProvider::Discord,
    }
}

/// Whether the list is searched on the host instead of being filtered in the editor.
#[must_use]
pub fn is_search(source: SelectSource) -> bool {
    matches!(source, SelectSource::TwitchCategories)
}

/// The part of the parameters a list depends on; goes into the request as `settings`.
#[must_use]
pub fn source_settings(source: SelectSource, parameters: &BTreeMap<String, Value>) -> Value {
    match source {
        SelectSource::ObsSceneItems { scene_field } => {
            let scene = parameters.get(scene_field).cloned().unwrap_or(Value::Null);
            json!({ scene_field: scene })
        }
        _ => Value::Null,
    }
}

/// JSON value of a number field; whole numbers stay integers because some
/// operations read them with `as_u64`.
#[must_use]
pub fn number_value(value: f64, integer: bool) -> Value {
    if integer || value.fract() == 0.0 {
        json!(value.round() as i64)
    } else {
        json!(value)
    }
}

fn fits(kind: &FieldKind, value: &Value) -> bool {
    match kind {
        FieldKind::Text | FieldKind::Select { .. } => value.is_string(),
        FieldKind::Number { .. } => value.is_number(),
        FieldKind::Bool { .. } => value.is_boolean(),
        FieldKind::Choice { choices } => value
            .as_str()
            .is_some_and(|value| choices.iter().any(|(choice, _)| *choice == value)),
    }
}

/// Parameters for a newly chosen operation: keeps values of fields the previous
/// operation shared and fills required numbers and fixed choices.
#[must_use]
pub fn initial_parameters(
    spec: &OperationSpec,
    previous: &BTreeMap<String, Value>,
) -> BTreeMap<String, Value> {
    let mut parameters = BTreeMap::new();
    for field in spec.fields {
        if let Some(value) = previous
            .get(field.name)
            .filter(|value| fits(&field.kind, value))
        {
            parameters.insert(field.name.to_owned(), value.clone());
            continue;
        }
        if field.optional {
            continue;
        }
        match &field.kind {
            FieldKind::Number {
                integer, initial, ..
            } => {
                parameters.insert(field.name.to_owned(), number_value(*initial, *integer));
            }
            FieldKind::Choice { choices } => {
                if let Some((value, _)) = choices.first() {
                    parameters.insert(field.name.to_owned(), json!(value));
                }
            }
            FieldKind::Text | FieldKind::Bool { .. } | FieldKind::Select { .. } => {}
        }
    }
    parameters
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeSet;

    use wsd_core::IntegrationOperation;

    use super::*;
    use crate::integrations::{discord, obs, spotify, twitch};

    const PROVIDERS: [IntegrationProvider; 4] = [
        IntegrationProvider::Obs,
        IntegrationProvider::Spotify,
        IntegrationProvider::Twitch,
        IntegrationProvider::Discord,
    ];

    /// An operation with every field of its spec filled in.
    pub(crate) fn sample(spec: &OperationSpec) -> IntegrationOperation {
        let parameters = spec
            .fields
            .iter()
            .map(|field| {
                let value = match &field.kind {
                    FieldKind::Text | FieldKind::Select { .. } => json!("sample"),
                    FieldKind::Number {
                        integer, initial, ..
                    } => number_value(*initial, *integer),
                    FieldKind::Bool { default } => json!(default.unwrap_or(true)),
                    FieldKind::Choice { choices } => json!(choices[0].0),
                };
                (field.name.to_owned(), value)
            })
            .collect();
        IntegrationOperation {
            name: spec.name.into(),
            parameters,
        }
    }

    #[test]
    fn every_worker_operation_has_a_spec() {
        for provider in PROVIDERS {
            let worker = match provider {
                IntegrationProvider::Obs => obs::OPERATIONS,
                IntegrationProvider::Spotify => spotify::OPERATIONS,
                IntegrationProvider::Twitch => twitch::OPERATIONS,
                IntegrationProvider::Discord => discord::OPERATIONS,
            };
            let specs = operations(provider)
                .iter()
                .map(|spec| spec.name)
                .collect::<Vec<_>>();
            assert_eq!(
                specs.iter().collect::<BTreeSet<_>>(),
                worker.iter().collect::<BTreeSet<_>>(),
                "{provider:?}"
            );
            assert_eq!(specs.len(), worker.len(), "{provider:?} has a duplicate");
            for spec in operations(provider) {
                let names = spec.fields.iter().map(|field| field.name);
                assert_eq!(
                    names.clone().collect::<BTreeSet<_>>().len(),
                    names.count(),
                    "{provider:?} {} repeats a field",
                    spec.name
                );
            }
        }
    }

    #[test]
    fn obs_accepts_the_parameters_of_every_spec() {
        for spec in operations(IntegrationProvider::Obs) {
            obs::ObsCommand::parse(&sample(spec))
                .unwrap_or_else(|error| panic!("{}: {error}", spec.name));
        }
    }

    #[test]
    fn a_new_operation_keeps_shared_fields_and_fills_required_numbers() {
        let previous = BTreeMap::from([
            ("input".to_owned(), json!("Mic/Aux")),
            ("scene".to_owned(), json!("Intro")),
        ]);
        let volume = operation(IntegrationProvider::Obs, "volume_db").unwrap();
        assert_eq!(
            initial_parameters(volume, &previous),
            BTreeMap::from([
                ("db".to_owned(), json!(0)),
                ("input".to_owned(), json!("Mic/Aux")),
            ])
        );
        let slow = operation(IntegrationProvider::Twitch, "slow_mode").unwrap();
        assert!(initial_parameters(slow, &previous).is_empty());
        let repeat = operation(IntegrationProvider::Spotify, "repeat").unwrap();
        assert_eq!(initial_parameters(repeat, &previous)["state"], json!("off"));
    }

    #[test]
    fn scene_items_depend_on_the_scene_parameter_only() {
        let parameters = BTreeMap::from([
            ("scene".to_owned(), json!("Intro")),
            ("source".to_owned(), json!("Camera")),
        ]);
        let source = SelectSource::ObsSceneItems {
            scene_field: "scene",
        };
        assert_eq!(
            source_settings(source, &parameters),
            json!({"scene": "Intro"})
        );
        assert_eq!(
            source_settings(SelectSource::ObsScenes, &parameters),
            Value::Null
        );
        assert_eq!(number_value(30.0, true), json!(30));
        assert_eq!(number_value(-3.5, false), json!(-3.5));
    }
}
