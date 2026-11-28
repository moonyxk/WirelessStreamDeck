use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use fastframe_dirs::{App, Mode};

use crate::{Config, ConfigFormatError};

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigDirectoryMode {
    Explicit,
    Installed,
    Portable {
        folder: PathBuf,
        copied_existing_data: bool,
    },
    Fallback {
        folder: PathBuf,
        error: String,
    },
}

#[derive(Clone, Debug)]
pub struct ConfigStore {
    path: PathBuf,
    directory_mode: ConfigDirectoryMode,
}

impl ConfigStore {
    pub fn discover() -> Result<Self, ConfigStoreError> {
        let discovery = APP_DIRS.discover(|_, _| Ok(()));
        let dirs = discovery
            .dirs
            .ok_or(ConfigStoreError::NoPlatformDirectory)?;
        let directory_mode = match discovery.mode {
            Mode::Installed => ConfigDirectoryMode::Installed,
            Mode::Portable {
                folder,
                copied_from,
            } => ConfigDirectoryMode::Portable {
                folder,
                copied_existing_data: copied_from.is_some(),
            },
            Mode::Fallback { folder, error } => ConfigDirectoryMode::Fallback {
                folder,
                error: error.to_string(),
            },
        };
        Ok(Self {
            path: dirs.config.join("config.json"),
            directory_mode,
        })
    }

    #[must_use]
    pub fn at(directory: impl Into<PathBuf>) -> Self {
        Self {
            path: directory.into().join("config.json"),
            directory_mode: ConfigDirectoryMode::Explicit,
        }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn directory_mode(&self) -> &ConfigDirectoryMode {
        &self.directory_mode
    }

    pub fn load(&self) -> Result<Config, ConfigStoreError> {
        let bytes = fs::read(&self.path).map_err(|source| ConfigStoreError::Read {
            path: self.path.clone(),
            source,
        })?;
        Config::from_json(&bytes).map_err(|source| ConfigStoreError::Format {
            path: self.path.clone(),
            source,
        })
    }

    pub fn save(&self, config: &Config) -> Result<(), ConfigStoreError> {
        let bytes = config
            .to_json()
            .map_err(|source| ConfigStoreError::Format {
                path: self.path.clone(),
                source,
            })?;
        fastframe_file::write(&self.path, bytes).map_err(|source| ConfigStoreError::Write {
            path: self.path.clone(),
            source,
        })
    }
}

#[derive(Debug)]
pub enum ConfigStoreError {
    NoPlatformDirectory,
    Read {
        path: PathBuf,
        source: io::Error,
    },
    Write {
        path: PathBuf,
        source: io::Error,
    },
    Format {
        path: PathBuf,
        source: ConfigFormatError,
    },
}

impl fmt::Display for ConfigStoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoPlatformDirectory => {
                formatter.write_str("no usable platform configuration directory is available")
            }
            Self::Read { path, source } => {
                write!(
                    formatter,
                    "failed to read config {}: {source}",
                    path.display()
                )
            }
            Self::Write { path, source } => {
                write!(
                    formatter,
                    "failed to atomically write config {}: {source}",
                    path.display()
                )
            }
            Self::Format { path, source } => {
                write!(formatter, "invalid config {}: {source}", path.display())
            }
        }
    }
}

impl Error for ConfigStoreError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::NoPlatformDirectory => None,
            Self::Read { source, .. } | Self::Write { source, .. } => Some(source),
            Self::Format { source, .. } => Some(source),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DeviceId;

    #[test]
    fn saves_and_loads_config_atomically() {
        let directory = tempfile::tempdir().unwrap();
        let store = ConfigStore::at(directory.path());
        let config = Config::new("Studio", DeviceId::from("host-a"));

        store.save(&config).unwrap();
        let loaded = store.load().unwrap();

        assert_eq!(loaded, config);
        assert_eq!(
            std::fs::read_to_string(store.path()).unwrap(),
            String::from_utf8(config.to_json().unwrap()).unwrap()
        );
        assert!(std::fs::read_dir(directory.path()).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp")
        }));
    }

    #[test]
    fn replacing_a_config_removes_no_partial_tails() {
        let directory = tempfile::tempdir().unwrap();
        let store = ConfigStore::at(directory.path());
        let mut config = Config::new("A very long original profile name", DeviceId::from("host"));

        store.save(&config).unwrap();
        config.active_profile_mut().unwrap().name = "Short".into();
        store.save(&config).unwrap();

        assert_eq!(store.load().unwrap(), config);
        assert!(
            !String::from_utf8(std::fs::read(store.path()).unwrap())
                .unwrap()
                .contains("A very long")
        );
    }

    #[test]
    fn surfaces_missing_config_instead_of_loading_defaults() {
        let directory = tempfile::tempdir().unwrap();
        let error = ConfigStore::at(directory.path()).load().unwrap_err();
        assert!(matches!(error, ConfigStoreError::Read { .. }));
    }
}
