use std::path::Path;

use obws::Client;
use obws::requests::canvases::SceneId;
use obws::requests::inputs::{InputId, Volume};
use obws::requests::scene_items::{Id, SetEnabled};
use obws::requests::sources::{SaveScreenshot, SourceId};
use serde_json::Value;
use wsd_core::IntegrationOperation;
use wsd_net::{Choice, OptionSource};

use super::{
    IntegrationError, IntegrationResult, ObsCredentials, number_parameter, string_parameter,
};

/// Every operation name `ObsCommand::parse` accepts.
pub const OPERATIONS: &[&str] = &[
    "set_scene",
    "source_enabled",
    "mute",
    "volume_db",
    "toggle_stream",
    "toggle_recording",
    "toggle_replay",
    "save_replay",
    "toggle_studio",
    "screenshot",
    "status",
];

#[derive(Clone, Debug, PartialEq)]
pub enum ObsCommand {
    SetScene(String),
    SetSourceEnabled {
        scene: String,
        source: String,
        enabled: Option<bool>,
    },
    ToggleMute(String),
    SetVolume {
        input: String,
        db: f32,
    },
    ToggleStream,
    ToggleRecording,
    ToggleReplay,
    SaveReplay,
    ToggleStudio,
    Screenshot {
        source: String,
        path: String,
    },
    Status,
}

impl ObsCommand {
    pub fn parse(operation: &IntegrationOperation) -> Result<Self, IntegrationError> {
        match operation.name.as_str() {
            "set_scene" => Ok(Self::SetScene(
                string_parameter(operation, "scene")?.to_owned(),
            )),
            "source_enabled" => Ok(Self::SetSourceEnabled {
                scene: string_parameter(operation, "scene")?.to_owned(),
                source: string_parameter(operation, "source")?.to_owned(),
                enabled: operation
                    .parameters
                    .get("enabled")
                    .map(|value| {
                        value.as_bool().ok_or_else(|| {
                            IntegrationError::Invalid("parameter enabled must be a boolean".into())
                        })
                    })
                    .transpose()?,
            }),
            "mute" => Ok(Self::ToggleMute(
                string_parameter(operation, "input")?.to_owned(),
            )),
            "volume_db" => Ok(Self::SetVolume {
                input: string_parameter(operation, "input")?.to_owned(),
                db: number_parameter(operation, "db")? as f32,
            }),
            "toggle_stream" => Ok(Self::ToggleStream),
            "toggle_recording" => Ok(Self::ToggleRecording),
            "toggle_replay" => Ok(Self::ToggleReplay),
            "save_replay" => Ok(Self::SaveReplay),
            "toggle_studio" => Ok(Self::ToggleStudio),
            "screenshot" => Ok(Self::Screenshot {
                source: string_parameter(operation, "source")?.to_owned(),
                path: string_parameter(operation, "path")?.to_owned(),
            }),
            "status" => Ok(Self::Status),
            name => Err(IntegrationError::Invalid(format!(
                "unknown OBS operation {name}"
            ))),
        }
    }
}

pub async fn connect(credentials: &ObsCredentials) -> Result<Client, IntegrationError> {
    Client::connect(
        &credentials.host,
        credentials.port,
        Some(&credentials.password),
    )
    .await
    .map_err(|error| match error {
        obws::error::Error::Connect(_) | obws::error::Error::Timeout => {
            IntegrationError::Unreachable(format!("OBS connect failed: {error}"))
        }
        error => IntegrationError::Provider(format!("OBS connect failed: {error}")),
    })
}

pub async fn test_connection(credentials: &ObsCredentials) -> Result<String, IntegrationError> {
    let client = connect(credentials).await?;
    let scene = client
        .scenes()
        .current_program_scene()
        .await
        .map_err(|error| IntegrationError::Provider(error.to_string()))?;
    Ok(format!("OBS connected ({})", scene.id.name))
}

pub async fn execute(
    credentials: &ObsCredentials,
    operation: &IntegrationOperation,
) -> Result<IntegrationResult, IntegrationError> {
    let command = ObsCommand::parse(operation)?;
    let client = connect(credentials).await?;
    execute_command(&client, command).await
}

/// Scenes, inputs or the sources of one scene, by name. The top entry comes first.
pub async fn list_options(
    credentials: &ObsCredentials,
    source: &OptionSource,
    settings: &Value,
) -> Result<Vec<Choice>, IntegrationError> {
    let map = |error: obws::error::Error| IntegrationError::Provider(error.to_string());
    let client = connect(credentials).await?;
    let scenes = async || {
        let mut scenes = client.scenes().list().await.map_err(map)?.scenes;
        scenes.sort_by_key(|scene| std::cmp::Reverse(scene.index));
        Ok::<_, IntegrationError>(scenes.into_iter().map(|scene| scene.id.name))
    };
    let inputs = async || {
        let inputs = client.inputs().list(None).await.map_err(map)?;
        Ok::<_, IntegrationError>(inputs.into_iter().map(|input| input.id.name))
    };
    let mut names = Vec::new();
    match source {
        OptionSource::ObsScenes => names.extend(scenes().await?),
        OptionSource::ObsInputs => names.extend(inputs().await?),
        OptionSource::ObsSources => {
            names.extend(scenes().await?);
            names.extend(inputs().await?);
        }
        OptionSource::ObsSceneItems { scene_field } => {
            let scene = settings
                .get(scene_field.as_ref())
                .and_then(Value::as_str)
                .filter(|scene| !scene.is_empty())
                .ok_or_else(|| IntegrationError::Invalid("choose a scene first".into()))?;
            let mut items = client
                .scene_items()
                .list(SceneId::Name(scene))
                .await
                .map_err(map)?;
            items.sort_by_key(|item| std::cmp::Reverse(item.index));
            names.extend(items.into_iter().map(|item| item.source_name));
        }
        other => {
            return Err(IntegrationError::Invalid(format!(
                "{other:?} is not an OBS list"
            )));
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    names.retain(|name| seen.insert(name.clone()));
    Ok(names
        .into_iter()
        .map(|name| Choice::new(name.clone(), name))
        .collect())
}

async fn execute_command(
    client: &Client,
    command: ObsCommand,
) -> Result<IntegrationResult, IntegrationError> {
    let map = |error: obws::error::Error| IntegrationError::Provider(error.to_string());
    match command {
        ObsCommand::SetScene(scene) => {
            client
                .scenes()
                .set_current_program_scene(SceneId::Name(&scene))
                .await
                .map_err(map)?;
            Ok(IntegrationResult {
                message: format!("OBS scene: {scene}"),
                status: vec![scene],
            })
        }
        ObsCommand::SetSourceEnabled {
            scene,
            source,
            enabled,
        } => {
            let scene_id = SceneId::Name(&scene);
            let item_id = client
                .scene_items()
                .id(Id {
                    scene: scene_id,
                    source: &source,
                    search_offset: None,
                })
                .await
                .map_err(map)?;
            let enabled = match enabled {
                Some(enabled) => enabled,
                None => !client
                    .scene_items()
                    .enabled(scene_id, item_id)
                    .await
                    .map_err(map)?,
            };
            client
                .scene_items()
                .set_enabled(SetEnabled {
                    scene: scene_id,
                    item_id,
                    enabled,
                })
                .await
                .map_err(map)?;
            Ok(IntegrationResult::new(format!(
                "OBS source {source} {}",
                if enabled { "shown" } else { "hidden" }
            )))
        }
        ObsCommand::ToggleMute(input) => {
            let muted = client
                .inputs()
                .toggle_mute(InputId::Name(&input))
                .await
                .map_err(map)?;
            Ok(IntegrationResult::new(format!(
                "OBS {input} {}",
                if muted { "muted" } else { "unmuted" }
            )))
        }
        ObsCommand::SetVolume { input, db } => {
            client
                .inputs()
                .set_volume(InputId::Name(&input), Volume::Db(db))
                .await
                .map_err(map)?;
            Ok(IntegrationResult::new(format!(
                "OBS {input} volume {db:.1} dB"
            )))
        }
        ObsCommand::ToggleStream => {
            let active = client.streaming().toggle().await.map_err(map)?;
            Ok(IntegrationResult {
                message: format!("OBS stream {}", if active { "started" } else { "stopped" }),
                status: vec![if active { "LIVE".into() } else { "OFF".into() }],
            })
        }
        ObsCommand::ToggleRecording => {
            let active = client.recording().toggle().await.map_err(map)?;
            Ok(IntegrationResult {
                message: format!(
                    "OBS recording {}",
                    if active { "started" } else { "stopped" }
                ),
                status: vec![if active { "REC".into() } else { "STOP".into() }],
            })
        }
        ObsCommand::ToggleReplay => {
            let active = client.replay_buffer().toggle().await.map_err(map)?;
            Ok(IntegrationResult::new(format!(
                "OBS replay buffer {}",
                if active { "started" } else { "stopped" }
            )))
        }
        ObsCommand::SaveReplay => {
            client.replay_buffer().save().await.map_err(map)?;
            Ok(IntegrationResult::new("OBS replay saved"))
        }
        ObsCommand::ToggleStudio => {
            let enabled = !client.ui().studio_mode_enabled().await.map_err(map)?;
            client
                .ui()
                .set_studio_mode_enabled(enabled)
                .await
                .map_err(map)?;
            Ok(IntegrationResult::new(format!(
                "OBS studio mode {}",
                if enabled { "on" } else { "off" }
            )))
        }
        ObsCommand::Screenshot { source, path } => {
            client
                .sources()
                .save_screenshot(SaveScreenshot {
                    source: SourceId::Name(&source),
                    format: "png",
                    width: None,
                    height: None,
                    compression_quality: Some(-1),
                    file_path: Path::new(&path),
                })
                .await
                .map_err(map)?;
            Ok(IntegrationResult::new(format!(
                "OBS screenshot saved to {path}"
            )))
        }
        ObsCommand::Status => {
            let scene = client.scenes().current_program_scene().await.map_err(map)?;
            let stream = client.streaming().status().await.map_err(map)?;
            let recording = client.recording().status().await.map_err(map)?;
            let summary = format!(
                "{} | {} | {}",
                scene.id.name,
                if stream.active { "LIVE" } else { "OFFLINE" },
                if recording.active { "REC" } else { "IDLE" }
            );
            Ok(IntegrationResult {
                message: summary.clone(),
                status: vec![summary],
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::*;

    #[test]
    fn validates_obs_operations_before_connecting() {
        let operation = IntegrationOperation {
            name: "volume_db".into(),
            parameters: BTreeMap::from([
                ("input".into(), json!("Mic/Aux")),
                ("db".into(), json!(-3.5)),
            ]),
        };
        assert_eq!(
            ObsCommand::parse(&operation).unwrap(),
            ObsCommand::SetVolume {
                input: "Mic/Aux".into(),
                db: -3.5
            }
        );
        assert!(
            ObsCommand::parse(&IntegrationOperation {
                name: "unknown".into(),
                parameters: BTreeMap::new(),
            })
            .is_err()
        );
    }
}
