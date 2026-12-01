use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
#[cfg(feature = "gui")]
use std::path::Path;
use std::path::PathBuf;

use fastframe_dirs::{App, Dirs, Mode};
use serde::{Deserialize, Serialize};
use wsd_core::DeckModel;

use crate::i18n::Locale;

const APP_DIRS: App = App {
    not_copied: &[
        "instance",
        "wireless-stream-deck.log",
        "panic.log",
        "audit.log",
    ],
    ..App::new(
        "wireless-stream-deck",
        "io.github",
        "moonyxk",
        "WirelessStreamDeck",
    )
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppRole {
    #[default]
    Host,
    Client,
    User,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkSettings {
    pub api_base_url: String,
    pub supabase_url: String,
    pub anon_key: String,
    pub device_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IntegrationSettings {
    /// Read only to migrate older settings; the OBS endpoint lives in the vault.
    #[serde(skip_serializing)]
    pub obs_host: Option<String>,
    #[serde(skip_serializing)]
    pub obs_port: Option<u16>,
    pub spotify_client_id: String,
    pub twitch_client_id: String,
    pub discord_client_id: String,
    /// Connect saved integrations at start, keyed `obs`, `spotify`, `twitch`, `discord`.
    /// A missing entry means on.
    pub auto_connect: BTreeMap<String, bool>,
}

impl IntegrationSettings {
    #[cfg(feature = "gui")]
    #[must_use]
    pub fn auto_connects(&self, provider: &str) -> bool {
        self.auto_connect.get(provider).copied().unwrap_or(true)
    }
}

impl Default for IntegrationSettings {
    fn default() -> Self {
        Self {
            obs_host: None,
            obs_port: None,
            spotify_client_id: option_env!("WSD_SPOTIFY_CLIENT_ID")
                .unwrap_or_default()
                .into(),
            twitch_client_id: option_env!("WSD_TWITCH_CLIENT_ID")
                .unwrap_or_default()
                .into(),
            discord_client_id: option_env!("WSD_DISCORD_CLIENT_ID")
                .unwrap_or_default()
                .into(),
            auto_connect: BTreeMap::new(),
        }
    }
}

/// The project's website; `WSD_API_BASE` overrides it at build time.
pub const DEFAULT_API_BASE: &str = match option_env!("WSD_API_BASE") {
    Some(url) if !url.is_empty() => url,
    _ => "https://wsd.service-runner.org",
};

impl Default for NetworkSettings {
    fn default() -> Self {
        Self {
            api_base_url: DEFAULT_API_BASE.to_owned(),
            supabase_url: option_env!("WSD_SUPABASE_URL")
                .unwrap_or_default()
                .to_owned(),
            anon_key: option_env!("WSD_SUPABASE_ANON_KEY")
                .unwrap_or_default()
                .to_owned(),
            device_name: std::env::var("COMPUTERNAME")
                .or_else(|_| std::env::var("HOSTNAME"))
                .unwrap_or_else(|_| "Wireless Stream Deck".into()),
        }
    }
}

impl NetworkSettings {
    /// Settings saved by a build without endpoints keep empty strings; use the
    /// current build's values for those instead.
    fn fill_empty_from_build(&mut self) {
        let defaults = Self::default();
        for (value, default) in [
            (&mut self.api_base_url, defaults.api_base_url),
            (&mut self.supabase_url, defaults.supabase_url),
            (&mut self.anon_key, defaults.anon_key),
        ] {
            if value.trim().is_empty() {
                *value = default;
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub role: Option<AppRole>,
    pub locale: Locale,
    pub theme: ThemePreference,
    pub virtual_model: DeckModel,
    pub automatic_updates: bool,
    pub close_to_tray: bool,
    pub permission_notifications: bool,
    pub tray_hint_shown: bool,
    pub autostart_asked: bool,
    pub network: NetworkSettings,
    pub integrations: IntegrationSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            role: None,
            locale: Locale::detect(),
            theme: ThemePreference::System,
            virtual_model: DeckModel::Mk2,
            automatic_updates: true,
            close_to_tray: true,
            permission_notifications: true,
            tray_hint_shown: false,
            autostart_asked: false,
            network: NetworkSettings::default(),
            integrations: IntegrationSettings::default(),
        }
    }
}

pub struct AppPaths {
    pub dirs: Dirs,
    pub mode: String,
}

impl AppPaths {
    #[cfg(test)]
    #[must_use]
    pub fn for_test(dirs: Dirs) -> Self {
        Self {
            dirs,
            mode: "test".to_owned(),
        }
    }

    pub fn discover() -> Result<Self, SettingsError> {
        let discovery = APP_DIRS.discover(|_, _| Ok(()));
        let dirs = discovery.dirs.ok_or(SettingsError::NoPlatformDirectory)?;
        let mode = match discovery.mode {
            Mode::Installed => "installed".to_owned(),
            Mode::Portable { folder, .. } => {
                format!("portable ({})", folder.display())
            }
            Mode::Fallback { folder, error } => {
                format!("fallback at {}: {error}", folder.display())
            }
        };
        Ok(Self { dirs, mode })
    }

    #[must_use]
    pub fn settings_file(&self) -> PathBuf {
        self.dirs.config.join("settings.json")
    }

    #[must_use]
    pub fn assets_dir(&self) -> PathBuf {
        self.dirs.config.join("assets")
    }

    #[must_use]
    pub fn identity_file(&self) -> PathBuf {
        self.dirs.config.join("identity.key")
    }

    #[must_use]
    pub fn room_file(&self) -> PathBuf {
        self.dirs.config.join("room.json")
    }

    #[cfg(feature = "gui")]
    #[must_use]
    pub fn audit_file(&self) -> PathBuf {
        self.dirs.state.join("audit.log")
    }

    #[cfg(feature = "gui")]
    #[must_use]
    pub fn integration_key_file(&self) -> PathBuf {
        self.dirs.config.join("integrations.key")
    }

    #[cfg(feature = "gui")]
    #[must_use]
    pub fn integration_vault_file(&self) -> PathBuf {
        self.dirs.config.join("integrations.vault")
    }

    #[cfg(feature = "gui")]
    #[must_use]
    pub fn plugins_dir(&self) -> PathBuf {
        self.dirs.config.join("plugins")
    }

    #[cfg(feature = "gui")]
    #[must_use]
    pub fn plugin_downloads_dir(&self) -> PathBuf {
        self.dirs.state.join("plugin-downloads")
    }

    #[must_use]
    pub fn log_file(&self) -> PathBuf {
        self.dirs.state.join("wireless-stream-deck.log")
    }

    #[must_use]
    pub fn panic_file(&self) -> PathBuf {
        self.dirs.state.join("panic.log")
    }

    pub fn load_settings(&self) -> Result<Option<AppSettings>, SettingsError> {
        match fs::read_to_string(self.settings_file()) {
            Ok(contents) => serde_json::from_str::<AppSettings>(&contents)
                .map(|mut settings| {
                    settings.network.fill_empty_from_build();
                    Some(settings)
                })
                .map_err(SettingsError::Decode),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(SettingsError::Read(error)),
        }
    }

    #[cfg(feature = "gui")]
    pub fn encode_settings(settings: &AppSettings) -> Result<Vec<u8>, SettingsError> {
        let mut bytes = serde_json::to_vec_pretty(settings).map_err(SettingsError::Encode)?;
        bytes.push(b'\n');
        Ok(bytes)
    }
}

#[derive(Debug)]
pub enum SettingsError {
    NoPlatformDirectory,
    Read(io::Error),
    Decode(serde_json::Error),
    #[cfg(feature = "gui")]
    Encode(serde_json::Error),
}

impl fmt::Display for SettingsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoPlatformDirectory => {
                formatter.write_str("no usable platform configuration directory is available")
            }
            Self::Read(error) => write!(formatter, "failed to read settings: {error}"),
            Self::Decode(error) => write!(formatter, "settings JSON is invalid: {error}"),
            #[cfg(feature = "gui")]
            Self::Encode(error) => {
                write!(formatter, "settings could not be serialized: {error}")
            }
        }
    }
}

impl Error for SettingsError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Read(error) => Some(error),
            Self::Decode(error) => Some(error),
            #[cfg(feature = "gui")]
            Self::Encode(error) => Some(error),
            Self::NoPlatformDirectory => None,
        }
    }
}

#[cfg(feature = "gui")]
pub fn media_extension(path: &Path) -> Option<(&'static str, &'static str)> {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("png") => Some(("png", "image/png")),
        Some("jpg" | "jpeg") => Some(("jpg", "image/jpeg")),
        Some("gif") => Some(("gif", "image/gif")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "gui")]
    #[test]
    fn settings_round_trip_all_ui_preferences() {
        let settings = AppSettings {
            role: Some(AppRole::User),
            locale: Locale::German,
            theme: ThemePreference::Dark,
            virtual_model: DeckModel::Plus,
            automatic_updates: false,
            close_to_tray: false,
            permission_notifications: false,
            tray_hint_shown: true,
            autostart_asked: true,
            network: NetworkSettings::default(),
            integrations: IntegrationSettings::default(),
        };
        let bytes = AppPaths::encode_settings(&settings).unwrap();
        assert_eq!(
            serde_json::from_slice::<AppSettings>(&bytes).unwrap(),
            settings
        );
    }

    #[test]
    fn empty_saved_endpoints_fall_back_to_the_build_defaults() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(Dirs::inside(temp.path()));
        fs::create_dir_all(&paths.dirs.config).unwrap();
        fs::write(
            paths.settings_file(),
            r#"{"network":{"api_base_url":"","device_name":"Desk"}}"#,
        )
        .unwrap();
        let settings = paths.load_settings().unwrap().unwrap();
        assert_eq!(settings.network.api_base_url, DEFAULT_API_BASE);
        assert!(!DEFAULT_API_BASE.is_empty());
        assert_eq!(settings.network.device_name, "Desk");
    }

    #[cfg(feature = "gui")]
    #[test]
    fn only_supported_image_types_are_accepted() {
        assert_eq!(
            media_extension(Path::new("cover.GIF")),
            Some(("gif", "image/gif"))
        );
        assert_eq!(media_extension(Path::new("cover.webp")), None);
    }

    #[cfg(feature = "gui")]
    #[test]
    fn bundled_macos_launch_agent_matches_fastframe_contract() {
        let packaged = include_str!(
            "../../../packaging/macos/io.github.moonyxk.WirelessStreamDeck.autostart.plist"
        );
        assert_eq!(
            packaged.replace("\r\n", "\n"),
            fastframe_autostart::macos_agent_plist(
                "io.github.moonyxk.WirelessStreamDeck",
                "--start-hidden"
            )
        );
    }
}
