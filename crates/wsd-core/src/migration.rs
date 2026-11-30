use std::error::Error;
use std::fmt;

use serde_json::{Map, Value};

use crate::Config;

pub const CURRENT_SCHEMA_VERSION: u32 = 1;

#[derive(Debug)]
pub enum ConfigFormatError {
    InvalidSchema(Value),
    UnsupportedSchema(u32),
    Json(serde_json::Error),
}

impl fmt::Display for ConfigFormatError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSchema(value) => write!(
                formatter,
                "config schema must be a non-negative integer, got {value}"
            ),
            Self::UnsupportedSchema(version) => write!(
                formatter,
                "config schema {version} is not the supported schema {CURRENT_SCHEMA_VERSION}"
            ),
            Self::Json(error) => write!(formatter, "invalid config JSON: {error}"),
        }
    }
}

impl Error for ConfigFormatError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        if let Self::Json(error) = self {
            Some(error)
        } else {
            None
        }
    }
}

impl From<serde_json::Error> for ConfigFormatError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

impl Config {
    pub fn from_json(bytes: &[u8]) -> Result<Self, ConfigFormatError> {
        let mut value: Value = serde_json::from_slice(bytes)?;
        let schema = schema_version(&value)?;
        migrate_to_current(&mut value, schema)?;
        let config: Self = serde_json::from_value(value)?;
        debug_assert_eq!(config.schema, CURRENT_SCHEMA_VERSION);
        Ok(config)
    }

    pub fn to_json(&self) -> Result<Vec<u8>, ConfigFormatError> {
        if self.schema != CURRENT_SCHEMA_VERSION {
            return Err(ConfigFormatError::UnsupportedSchema(self.schema));
        }
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        Ok(bytes)
    }
}

fn schema_version(value: &Value) -> Result<u32, ConfigFormatError> {
    let Some(version) = value.get("schema") else {
        return Ok(0);
    };
    version
        .as_u64()
        .and_then(|version| u32::try_from(version).ok())
        .ok_or_else(|| ConfigFormatError::InvalidSchema(version.clone()))
}

fn migrate_to_current(value: &mut Value, from: u32) -> Result<(), ConfigFormatError> {
    if from > CURRENT_SCHEMA_VERSION {
        return Err(ConfigFormatError::UnsupportedSchema(from));
    }

    match from {
        0 => migrate_v0_to_v1(value),
        1 => Ok(()),
        _ => unreachable!("schema versions are checked before migration"),
    }
}

fn migrate_v0_to_v1(config: &mut Value) -> Result<(), ConfigFormatError> {
    let root = config.as_object_mut().ok_or_else(|| {
        ConfigFormatError::InvalidSchema(Value::String("config is not an object".into()))
    })?;

    if let Some(Value::Array(profiles)) = root.get_mut("profiles") {
        for profile in profiles {
            if let Some(Value::Array(pages)) = profile.get_mut("pages") {
                for page in pages {
                    if let Some(Value::Object(keys)) = page.get_mut("keys") {
                        migrate_legacy_keys(keys);
                    }
                }
            }
        }
    }

    root.insert("schema".into(), Value::from(CURRENT_SCHEMA_VERSION));
    Ok(())
}

fn migrate_legacy_keys(keys: &mut Map<String, Value>) {
    for key in keys.values_mut().filter_map(Value::as_object_mut) {
        let title = key.remove("title");
        let appearance = key
            .entry("appearance")
            .or_insert_with(|| Value::Object(Map::new()));
        if let (Some(title), Some(appearance)) = (title, appearance.as_object_mut()) {
            appearance.entry("title").or_insert(title);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use time::{Duration, OffsetDateTime};
    use uuid::Uuid;

    use super::*;
    use crate::{Action, AssetReference, DeviceBinding, DeviceId, Key, KeyAppearance, PageId, Rev};

    #[test]
    fn round_trips_the_complete_config_graph() {
        let creator = DeviceId::from("device-a");
        let mut config = crate::Config::new("Streaming", creator.clone());
        let profile = config.active_profile_mut().unwrap();
        let page = profile.pages.first_mut().unwrap();
        page.keys.insert(
            0,
            Key {
                action: Action::OpenPage {
                    page: PageId::nil(),
                },
                appearance: KeyAppearance {
                    title: "Go live".into(),
                    image: Some(AssetReference {
                        sha256: "abc123".into(),
                        file_name: Some("live.png".into()),
                        media_type: Some("image/png".into()),
                    }),
                    icon: Some("radio".into()),
                    ..KeyAppearance::default()
                },
                states: Vec::new(),
                rev: Rev::new(1, OffsetDateTime::UNIX_EPOCH + Duration::hours(1), creator),
            },
        );
        page.keys.insert(
            1,
            Key {
                action: Action::Display {
                    command: crate::DisplayCommand::StartTimer { seconds: 90 },
                },
                ..Key::default()
            },
        );
        config.devices.push(DeviceBinding {
            id: Uuid::new_v4(),
            device_id: DeviceId::from("deck-device"),
            name: "Studio Deck".into(),
            model: crate::DeckModel::Mk2,
        });

        let encoded = config.to_json().unwrap();
        let decoded = Config::from_json(&encoded).unwrap();

        assert_eq!(decoded, config);
        assert!(String::from_utf8(encoded).unwrap().ends_with('\n'));
    }

    #[test]
    fn migrates_schema_zero_titles_and_defaults_revisions() {
        let profile_id = Uuid::new_v4();
        let page_id = Uuid::new_v4();
        let legacy = json!({
            "profiles": [{
                "id": profile_id,
                "name": "Old",
                "home": page_id,
                "pages": [{
                    "id": page_id,
                    "name": "Home",
                    "keys": {
                        "0": {
                            "action": {"type": "url", "url": "https://example.com"},
                            "title": "Example"
                        }
                    }
                }]
            }],
            "active_profile": profile_id
        });

        let migrated = Config::from_json(&serde_json::to_vec(&legacy).unwrap()).unwrap();

        assert_eq!(migrated.schema, CURRENT_SCHEMA_VERSION);
        assert_eq!(
            migrated.profiles[0].pages[0].keys[&0].appearance.title,
            "Example"
        );
        assert_eq!(
            migrated.profiles[0].pages[0].keys[&0].rev.updated_at,
            time::OffsetDateTime::UNIX_EPOCH
        );
    }

    #[test]
    fn rejects_future_schemas() {
        let future = br#"{"schema":2,"profiles":[],"active_profile":"00000000-0000-0000-0000-000000000000"}"#;
        assert!(matches!(
            Config::from_json(future),
            Err(ConfigFormatError::UnsupportedSchema(2))
        ));
    }

    #[test]
    fn rejects_invalid_page_indices() {
        for field in ["keys", "dials"] {
            for index in ["256", "-1", "invalid"] {
                let mut page = json!({});
                page[field] = json!({ index: {} });
                assert!(serde_json::from_value::<crate::Page>(page).is_err());
            }
        }
    }
}
