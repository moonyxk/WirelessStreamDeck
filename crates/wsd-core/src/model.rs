use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::CURRENT_SCHEMA_VERSION;

pub type ProfileId = Uuid;
pub type PageId = Uuid;
pub type BindingId = Uuid;

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DeviceId(pub String);

impl DeviceId {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for DeviceId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl From<String> for DeviceId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rev {
    pub rev: u64,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub updated_by: DeviceId,
}

impl Rev {
    #[must_use]
    pub fn new(rev: u64, updated_at: OffsetDateTime, updated_by: DeviceId) -> Self {
        Self {
            rev,
            updated_at,
            updated_by,
        }
    }

    #[must_use]
    pub fn compare_lww(&self, other: &Self) -> Ordering {
        self.updated_at
            .cmp(&other.updated_at)
            .then_with(|| self.updated_by.cmp(&other.updated_by))
            .then_with(|| self.rev.cmp(&other.rev))
    }

    #[must_use]
    pub fn is_newer_than(&self, other: &Self) -> bool {
        self.compare_lww(other).is_gt()
    }
}

impl Default for Rev {
    fn default() -> Self {
        Self {
            rev: 0,
            updated_at: OffsetDateTime::UNIX_EPOCH,
            updated_by: DeviceId::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub schema: u32,
    #[serde(default)]
    pub profiles: Vec<Profile>,
    #[serde(default)]
    pub active_profile: ProfileId,
    #[serde(default)]
    pub devices: Vec<DeviceBinding>,
    #[serde(default)]
    pub acl: Acl,
}

impl Config {
    #[must_use]
    pub fn new(name: impl Into<String>, updated_by: DeviceId) -> Self {
        let profile = Profile::new(name, updated_by);
        Self {
            schema: CURRENT_SCHEMA_VERSION,
            active_profile: profile.id,
            profiles: vec![profile],
            devices: Vec::new(),
            acl: Acl::default(),
        }
    }

    #[must_use]
    pub fn active_profile(&self) -> Option<&Profile> {
        self.profiles
            .iter()
            .find(|profile| profile.id == self.active_profile)
    }

    #[must_use]
    pub fn active_profile_mut(&mut self) -> Option<&mut Profile> {
        let active_profile = self.active_profile;
        self.profiles
            .iter_mut()
            .find(|profile| profile.id == active_profile)
    }

    pub fn validate_actions(&self) -> Result<(), ActionValidationError> {
        self.profiles.iter().try_for_each(Profile::validate_actions)
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema: CURRENT_SCHEMA_VERSION,
            profiles: Vec::new(),
            active_profile: ProfileId::nil(),
            devices: Vec::new(),
            acl: Acl::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub id: ProfileId,
    pub name: String,
    pub home: PageId,
    pub pages: Vec<Page>,
    pub rev: Rev,
}

impl Profile {
    #[must_use]
    pub fn new(name: impl Into<String>, updated_by: DeviceId) -> Self {
        let updated_at = OffsetDateTime::now_utc();
        let page = Page::new("Home", updated_by.clone());
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            home: page.id,
            pages: vec![page],
            rev: Rev::new(1, updated_at, updated_by),
        }
    }

    #[must_use]
    pub fn page(&self, page_id: PageId) -> Option<&Page> {
        self.pages.iter().find(|page| page.id == page_id)
    }

    #[must_use]
    pub fn page_mut(&mut self, page_id: PageId) -> Option<&mut Page> {
        self.pages.iter_mut().find(|page| page.id == page_id)
    }

    pub fn validate_actions(&self) -> Result<(), ActionValidationError> {
        self.pages.iter().try_for_each(Page::validate_actions)
    }
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            id: ProfileId::nil(),
            name: String::new(),
            home: PageId::nil(),
            pages: Vec::new(),
            rev: Rev::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Page {
    pub id: PageId,
    pub name: String,
    #[serde(deserialize_with = "deserialize_indexed_map")]
    pub keys: BTreeMap<u8, Key>,
    #[serde(deserialize_with = "deserialize_indexed_map")]
    pub dials: BTreeMap<u8, Dial>,
    pub touchstrip: Option<Touchstrip>,
    pub rev: Rev,
}

fn deserialize_indexed_map<'de, D, T>(deserializer: D) -> Result<BTreeMap<u8, T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    #[derive(Deserialize, PartialEq, Eq, PartialOrd, Ord)]
    #[serde(untagged)]
    enum Index {
        String(String),
        Number(u8),
    }

    BTreeMap::<Index, T>::deserialize(deserializer)?
        .into_iter()
        .map(|(index, value)| {
            let index = match index {
                Index::String(index) => index.parse::<u8>().map_err(de::Error::custom)?,
                Index::Number(index) => index,
            };
            Ok((index, value))
        })
        .collect()
}

impl Page {
    #[must_use]
    pub fn new(name: impl Into<String>, updated_by: DeviceId) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            keys: BTreeMap::new(),
            dials: BTreeMap::new(),
            touchstrip: None,
            rev: Rev::new(1, OffsetDateTime::now_utc(), updated_by),
        }
    }

    pub fn validate_actions(&self) -> Result<(), ActionValidationError> {
        for key in self.keys.values() {
            key.validate_actions()?;
        }
        for dial in self.dials.values() {
            dial.validate_actions()?;
        }
        if let Some(touchstrip) = self.touchstrip.as_ref() {
            touchstrip.validate_actions()?;
        }
        Ok(())
    }
}

impl Default for Page {
    fn default() -> Self {
        Self {
            id: PageId::nil(),
            name: String::new(),
            keys: BTreeMap::new(),
            dials: BTreeMap::new(),
            touchstrip: None,
            rev: Rev::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Key {
    pub action: Action,
    pub appearance: KeyAppearance,
    pub states: Vec<KeyState>,
    pub rev: Rev,
}

impl Default for Key {
    fn default() -> Self {
        Self {
            action: Action::None,
            appearance: KeyAppearance::default(),
            states: Vec::new(),
            rev: Rev::default(),
        }
    }
}

impl Key {
    pub fn validate_actions(&self) -> Result<(), ActionValidationError> {
        self.action.validate()?;
        self.states
            .iter()
            .try_for_each(|state| state.action.validate())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dial {
    pub turn_left: Option<Action>,
    pub turn_right: Option<Action>,
    pub press: Option<Action>,
    pub appearance: KeyAppearance,
    pub rev: Rev,
}

impl Dial {
    pub fn validate_actions(&self) -> Result<(), ActionValidationError> {
        [&self.turn_left, &self.turn_right, &self.press]
            .into_iter()
            .flatten()
            .try_for_each(Action::validate)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Touchstrip {
    pub segments: Vec<TouchstripSegment>,
    pub swipe_left: Option<Action>,
    pub swipe_right: Option<Action>,
    pub rev: Rev,
}

impl Touchstrip {
    pub fn validate_actions(&self) -> Result<(), ActionValidationError> {
        [&self.swipe_left, &self.swipe_right]
            .into_iter()
            .flatten()
            .try_for_each(Action::validate)?;
        self.segments
            .iter()
            .filter_map(|segment| segment.tap.as_ref())
            .try_for_each(Action::validate)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TouchstripSegment {
    pub appearance: KeyAppearance,
    pub tap: Option<Action>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyState {
    pub name: String,
    pub action: Action,
    pub appearance: KeyAppearance,
}

impl Default for KeyState {
    fn default() -> Self {
        Self {
            name: String::new(),
            action: Action::None,
            appearance: KeyAppearance::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyAppearance {
    pub title: String,
    pub title_position: TextPosition,
    pub title_size: u16,
    pub text_color: Color,
    pub background: Color,
    pub image: Option<AssetReference>,
    pub icon: Option<String>,
    pub outline: bool,
    pub live_status: Option<String>,
}

impl Default for KeyAppearance {
    fn default() -> Self {
        Self {
            title: String::new(),
            title_position: TextPosition::Center,
            title_size: 16,
            text_color: Color::WHITE,
            background: Color::DARK,
            image: None,
            icon: None,
            outline: true,
            live_status: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextPosition {
    Top,
    #[default]
    Center,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    #[serde(default = "opaque_alpha")]
    pub a: u8,
}

impl Color {
    pub const WHITE: Self = Self {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    };
    pub const DARK: Self = Self {
        r: 17,
        g: 24,
        b: 39,
        a: 255,
    };
}

impl Default for Color {
    fn default() -> Self {
        Self::DARK
    }
}

const fn opaque_alpha() -> u8 {
    255
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AssetReference {
    pub sha256: String,
    pub file_name: Option<String>,
    pub media_type: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    #[default]
    None,
    Hotkey {
        keys: Vec<String>,
        #[serde(default)]
        hold: bool,
    },
    Launch {
        path: String,
        #[serde(default)]
        arguments: Vec<String>,
        #[serde(default)]
        working_directory: Option<String>,
    },
    Url {
        url: String,
        #[serde(default)]
        browser: Option<String>,
    },
    TypeText {
        text: String,
        #[serde(default)]
        character_delay_ms: u16,
        #[serde(default)]
        press_enter: bool,
    },
    Media {
        command: MediaCommand,
    },
    Multi {
        #[serde(
            default,
            deserialize_with = "deserialize_multi_steps",
            serialize_with = "serialize_multi_steps"
        )]
        steps: Vec<ActionStep>,
    },
    OpenPage {
        page: PageId,
    },
    SwitchProfile {
        profile: ProfileId,
    },
    Shell {
        command: String,
        #[serde(default)]
        shell: Shell,
    },
    Http {
        url: String,
        #[serde(default)]
        method: HttpMethod,
        #[serde(default)]
        headers: BTreeMap<String, String>,
        #[serde(default)]
        body: String,
    },
    Toggle,
    Display {
        command: DisplayCommand,
    },
    System {
        command: SystemCommand,
    },
    Obs {
        operation: IntegrationOperation,
    },
    Spotify {
        operation: IntegrationOperation,
    },
    Twitch {
        operation: IntegrationOperation,
    },
    Discord {
        operation: IntegrationOperation,
    },
    Plugin {
        plugin_id: String,
        action_id: String,
        #[serde(default)]
        settings: serde_json::Value,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionValidationError;

impl std::fmt::Display for ActionValidationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(
            "multi-action cannot contain deferred plugin or integration actions; \
             configure each as a separate top-level action",
        )
    }
}

impl std::error::Error for ActionValidationError {}

impl Action {
    pub fn validate(&self) -> Result<(), ActionValidationError> {
        match self {
            Self::Multi { steps } => validate_multi_steps(steps),
            _ => Ok(()),
        }
    }
}

fn validate_multi_steps(steps: &[ActionStep]) -> Result<(), ActionValidationError> {
    for step in steps {
        if matches!(
            step.action,
            Action::Obs { .. }
                | Action::Spotify { .. }
                | Action::Twitch { .. }
                | Action::Discord { .. }
                | Action::Plugin { .. }
        ) {
            return Err(ActionValidationError);
        }
        step.action.validate()?;
    }
    Ok(())
}

fn deserialize_multi_steps<'de, D>(deserializer: D) -> Result<Vec<ActionStep>, D::Error>
where
    D: Deserializer<'de>,
{
    let steps = Vec::<ActionStep>::deserialize(deserializer)?;
    validate_multi_steps(&steps).map_err(de::Error::custom)?;
    Ok(steps)
}

fn serialize_multi_steps<S>(steps: &[ActionStep], serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    validate_multi_steps(steps).map_err(serde::ser::Error::custom)?;
    steps.serialize(serializer)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionStep {
    pub action: Action,
    #[serde(default)]
    pub delay_after_ms: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaCommand {
    #[default]
    PlayPause,
    Next,
    Previous,
    Stop,
    VolumeUp,
    VolumeDown,
    Mute,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DisplayCommand {
    ToggleStopwatch,
    ResetStopwatch,
    StartTimer { seconds: u32 },
    ToggleTimer,
    ResetTimer,
    AdjustCounter { delta: i32 },
    ResetCounter,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shell {
    #[cfg_attr(windows, default)]
    Cmd,
    PowerShell,
    #[cfg_attr(not(windows), default)]
    Sh,
    Bash,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    #[default]
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrationOperation {
    pub name: String,
    #[serde(default)]
    pub parameters: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SystemCommand {
    Lock,
    SignOut,
    Sleep,
    Restart,
    Shutdown,
    SetAudioDevice {
        device: String,
    },
    SetApplicationVolume {
        application: String,
        volume_percent: u8,
    },
    MuteMicrophone,
    FocusWindow {
        title: String,
    },
    MinimizeWindow {
        title: String,
    },
    SetDeckBrightness {
        brightness_percent: u8,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeckModel {
    #[default]
    Original,
    Mk2,
    Mini,
    Xl,
    Neo,
    Plus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceLayout {
    pub model: DeckModel,
    pub columns: u8,
    pub rows: u8,
    pub key_count: u8,
    pub dial_count: u8,
    pub touch_button_count: u8,
    pub has_touchstrip: bool,
    #[serde(default)]
    pub image_size: Option<(u16, u16)>,
}

impl DeviceLayout {
    #[must_use]
    pub fn for_model(model: DeckModel) -> Self {
        let (columns, rows, dial_count, touch_button_count, has_touchstrip) = match model {
            DeckModel::Original | DeckModel::Mk2 => (5, 3, 0, 0, false),
            DeckModel::Mini => (3, 2, 0, 0, false),
            DeckModel::Xl => (8, 4, 0, 0, false),
            DeckModel::Neo => (4, 2, 0, 2, false),
            DeckModel::Plus => (4, 2, 4, 0, true),
        };
        Self {
            image_size: None,
            key_count: columns * rows,
            model,
            columns,
            rows,
            dial_count,
            touch_button_count,
            has_touchstrip,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceBinding {
    pub id: BindingId,
    pub device_id: DeviceId,
    pub name: String,
    pub model: DeckModel,
}

impl Default for DeviceBinding {
    fn default() -> Self {
        Self {
            id: BindingId::nil(),
            device_id: DeviceId::default(),
            name: String::new(),
            model: DeckModel::Original,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Acl {
    #[serde(default)]
    pub entries: Vec<AclEntry>,
    #[serde(default)]
    pub admins: Vec<DeviceId>,
    #[serde(default)]
    pub blocked: Vec<DeviceId>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AclEntry {
    pub device: DeviceId,
    pub scope: String,
    #[serde(default)]
    pub grant: AclGrant,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    pub granted_by: DeviceId,
    #[serde(default)]
    pub signature: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AclGrant {
    #[default]
    Denied,
    Once,
    Timed,
    Permanent,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_match_supported_stream_deck_models() {
        assert_eq!(DeviceLayout::for_model(DeckModel::Original).key_count, 15);
        assert_eq!(DeviceLayout::for_model(DeckModel::Mk2).key_count, 15);
        assert_eq!(DeviceLayout::for_model(DeckModel::Mini).key_count, 6);
        assert_eq!(DeviceLayout::for_model(DeckModel::Xl).key_count, 32);
        assert_eq!(
            DeviceLayout::for_model(DeckModel::Neo).touch_button_count,
            2
        );

        let plus = DeviceLayout::for_model(DeckModel::Plus);
        assert_eq!(plus.key_count, 8);
        assert_eq!(plus.dial_count, 4);
        assert!(plus.has_touchstrip);
        assert_eq!(plus.image_size, None);
    }

    #[test]
    fn multi_validation_rejects_deferred_plugin_and_integration_steps() {
        for action in [
            Action::Plugin {
                plugin_id: "sample".into(),
                action_id: "run".into(),
                settings: serde_json::json!({}),
            },
            Action::Obs {
                operation: IntegrationOperation {
                    name: "scene".into(),
                    parameters: BTreeMap::new(),
                },
            },
        ] {
            let multi = Action::Multi {
                steps: vec![ActionStep {
                    action,
                    delay_after_ms: 0,
                }],
            };
            assert!(multi.validate().is_err());
            assert!(serde_json::to_vec(&multi).is_err());
        }

        assert!(
            Action::Plugin {
                plugin_id: "sample".into(),
                action_id: "run".into(),
                settings: serde_json::json!({}),
            }
            .validate()
            .is_ok()
        );
        assert!(
            Action::Discord {
                operation: IntegrationOperation {
                    name: "toggle_mute".into(),
                    parameters: BTreeMap::new(),
                },
            }
            .validate()
            .is_ok()
        );
    }
}
