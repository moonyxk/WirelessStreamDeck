use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(test)]
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::{Deserialize, Serialize};
use wsd_net::crypto::{EncryptedPayload, RoomCrypto, random_bytes};

use super::IntegrationError;
use crate::IntegrationProvider;

const VAULT_AAD: &[u8] = b"wsd-integration-vault-v1";

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ObsCredentials {
    pub host: String,
    pub port: u16,
    pub password: String,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OAuthTokens {
    pub client_id: String,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at_unix: i64,
    pub account_id: String,
    pub scopes: Vec<String>,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiscordTokens {
    pub client_id: String,
    pub client_secret: String,
    pub redirect_uri: String,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at_unix: i64,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IntegrationTokens {
    pub obs: Option<ObsCredentials>,
    pub spotify: Option<OAuthTokens>,
    pub twitch: Option<OAuthTokens>,
    pub discord: Option<DiscordTokens>,
}

/// Non-secret view of the vault: which providers are saved and the OBS endpoint.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedIntegrations {
    pub obs: Option<SavedObs>,
    pub spotify: bool,
    pub twitch: bool,
    pub discord: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedObs {
    pub host: String,
    pub port: u16,
    pub has_password: bool,
}

impl SavedIntegrations {
    #[must_use]
    pub fn contains(&self, provider: IntegrationProvider) -> bool {
        match provider {
            IntegrationProvider::Obs => self.obs.is_some(),
            IntegrationProvider::Spotify => self.spotify,
            IntegrationProvider::Twitch => self.twitch,
            IntegrationProvider::Discord => self.discord,
        }
    }
}

impl IntegrationTokens {
    #[must_use]
    pub fn saved(&self) -> SavedIntegrations {
        SavedIntegrations {
            obs: self.obs.as_ref().map(|obs| SavedObs {
                host: obs.host.clone(),
                port: obs.port,
                has_password: !obs.password.is_empty(),
            }),
            spotify: self.spotify.is_some(),
            twitch: self.twitch.is_some(),
            discord: self.discord.is_some(),
        }
    }

    pub fn forget(&mut self, provider: IntegrationProvider) {
        match provider {
            IntegrationProvider::Obs => self.obs = None,
            IntegrationProvider::Spotify => self.spotify = None,
            IntegrationProvider::Twitch => self.twitch = None,
            IntegrationProvider::Discord => self.discord = None,
        }
    }
}

pub struct IntegrationVault {
    key_path: PathBuf,
    vault_path: PathBuf,
    crypto: RoomCrypto,
    tokens: IntegrationTokens,
}

impl IntegrationVault {
    pub fn open(
        key_path: impl Into<PathBuf>,
        vault_path: impl Into<PathBuf>,
    ) -> Result<Self, IntegrationError> {
        let key_path = key_path.into();
        let vault_path = vault_path.into();
        let key = match fs::read(&key_path) {
            Ok(bytes) => decode_key(&bytes, &key_path)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if vault_path.exists() {
                    return Err(IntegrationError::Invalid(
                        "integration vault exists but its encryption key is missing".into(),
                    ));
                }
                let key = random_bytes::<32>()
                    .map_err(|error| IntegrationError::Crypto(error.to_string()))?;
                fastframe_file::write_private(&key_path, key)
                    .map_err(|error| IntegrationError::Io(error.to_string()))?;
                key
            }
            Err(error) => return Err(IntegrationError::Io(error.to_string())),
        };
        let crypto = RoomCrypto::from_key(key);
        let tokens = match fs::read(&vault_path) {
            Ok(bytes) => decrypt_tokens(&crypto, &bytes)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => IntegrationTokens::default(),
            Err(error) => return Err(IntegrationError::Io(error.to_string())),
        };
        Ok(Self {
            key_path,
            vault_path,
            crypto,
            tokens,
        })
    }

    #[must_use]
    pub fn tokens(&self) -> &IntegrationTokens {
        &self.tokens
    }

    #[must_use]
    pub fn tokens_mut(&mut self) -> &mut IntegrationTokens {
        &mut self.tokens
    }

    pub fn save(&self) -> Result<(), IntegrationError> {
        let plaintext = serde_json::to_vec(&self.tokens)
            .map_err(|error| IntegrationError::Json(error.to_string()))?;
        let encrypted = self
            .crypto
            .encrypt(&plaintext, VAULT_AAD)
            .map_err(|error| IntegrationError::Crypto(error.to_string()))?;
        fastframe_file::write_private(&self.vault_path, encrypted.pack_base64())
            .map_err(|error| IntegrationError::Io(error.to_string()))
    }

    /// One-time migration of the OBS endpoint that older versions kept in
    /// `settings.json`. Returns whether the vault changed; an existing entry wins.
    pub fn adopt_obs_endpoint(&mut self, host: &str, port: u16) -> Result<bool, IntegrationError> {
        if self.tokens.obs.is_some() || host.trim().is_empty() || port == 0 {
            return Ok(false);
        }
        self.tokens.obs = Some(ObsCredentials {
            host: host.trim().to_owned(),
            port,
            password: String::new(),
        });
        self.save()?;
        Ok(true)
    }

    #[must_use]
    pub fn key_path(&self) -> &Path {
        &self.key_path
    }

    #[must_use]
    pub fn vault_path(&self) -> &Path {
        &self.vault_path
    }
}

fn decode_key(bytes: &[u8], path: &Path) -> Result<[u8; 32], IntegrationError> {
    bytes.try_into().map_err(|_| {
        IntegrationError::Invalid(format!("{} must contain exactly 32 bytes", path.display()))
    })
}

fn decrypt_tokens(
    crypto: &RoomCrypto,
    bytes: &[u8],
) -> Result<IntegrationTokens, IntegrationError> {
    let encoded =
        std::str::from_utf8(bytes).map_err(|error| IntegrationError::Invalid(error.to_string()))?;
    let encrypted = EncryptedPayload::unpack_base64(encoded.trim())
        .map_err(|error| IntegrationError::Crypto(error.to_string()))?;
    let plaintext = crypto
        .decrypt(&encrypted, VAULT_AAD)
        .map_err(|error| IntegrationError::Crypto(error.to_string()))?;
    serde_json::from_slice(&plaintext).map_err(|error| IntegrationError::Json(error.to_string()))
}

pub fn redact_token(token: &str) -> String {
    let chars = token.chars().collect::<Vec<_>>();
    if chars.len() <= 8 {
        "<redacted>".into()
    } else {
        format!(
            "{}...{}",
            chars[..4].iter().collect::<String>(),
            chars[chars.len() - 4..].iter().collect::<String>()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_round_trips_without_storing_plaintext_tokens() {
        let directory = tempfile::tempdir().unwrap();
        let key_path = directory.path().join("integrations.key");
        let vault_path = directory.path().join("integrations.vault");
        let mut vault = IntegrationVault::open(&key_path, &vault_path).unwrap();
        vault.tokens_mut().obs = Some(ObsCredentials {
            host: "127.0.0.1".into(),
            port: 4455,
            password: "super-secret".into(),
        });
        vault.tokens_mut().spotify = Some(OAuthTokens {
            client_id: "public-client".into(),
            access_token: "secret-access-token".into(),
            refresh_token: "secret-refresh-token".into(),
            expires_at_unix: 1234,
            account_id: "account".into(),
            scopes: vec!["user-read-playback-state".into()],
        });
        vault.save().unwrap();

        let encrypted = std::fs::read_to_string(&vault_path).unwrap();
        assert!(!encrypted.contains("secret-access-token"));
        assert!(BASE64.decode(encrypted.trim()).is_ok());
        let reopened = IntegrationVault::open(&key_path, &vault_path).unwrap();
        assert!(reopened.tokens() == vault.tokens());
        assert_eq!(std::fs::read(key_path).unwrap().len(), 32);
    }

    #[test]
    fn vault_refuses_an_existing_ciphertext_without_its_key() {
        let directory = tempfile::tempdir().unwrap();
        let key_path = directory.path().join("integrations.key");
        let vault_path = directory.path().join("integrations.vault");
        std::fs::write(&vault_path, b"ciphertext").unwrap();
        assert!(IntegrationVault::open(key_path, vault_path).is_err());
    }

    #[test]
    fn legacy_obs_endpoint_is_adopted_once_and_never_overrides_saved_credentials() {
        let directory = tempfile::tempdir().unwrap();
        let key_path = directory.path().join("integrations.key");
        let vault_path = directory.path().join("integrations.vault");
        let mut vault = IntegrationVault::open(&key_path, &vault_path).unwrap();
        assert!(vault.adopt_obs_endpoint(" 192.168.1.5 ", 4460).unwrap());
        let reopened = IntegrationVault::open(&key_path, &vault_path).unwrap();
        let saved = reopened.tokens().saved().obs.unwrap();
        assert_eq!((saved.host.as_str(), saved.port), ("192.168.1.5", 4460));
        assert!(!saved.has_password);

        vault.tokens_mut().obs.as_mut().unwrap().password = "secret".into();
        assert!(!vault.adopt_obs_endpoint("10.0.0.1", 4455).unwrap());
        assert_eq!(vault.tokens().obs.as_ref().unwrap().host, "192.168.1.5");
    }

    #[test]
    fn saved_view_exposes_no_secrets_and_forget_removes_the_entry() {
        let mut tokens = IntegrationTokens {
            obs: Some(ObsCredentials {
                host: "127.0.0.1".into(),
                port: 4455,
                password: "obs-password".into(),
            }),
            spotify: Some(OAuthTokens {
                access_token: "spotify-access".into(),
                refresh_token: "spotify-refresh".into(),
                ..OAuthTokens::default()
            }),
            ..IntegrationTokens::default()
        };
        let saved = tokens.saved();
        let rendered = format!("{saved:?}");
        for secret in ["obs-password", "spotify-access", "spotify-refresh"] {
            assert!(!rendered.contains(secret));
        }
        assert!(saved.obs.unwrap().has_password);
        assert!(tokens.saved().contains(IntegrationProvider::Spotify));
        assert!(!tokens.saved().contains(IntegrationProvider::Twitch));
        tokens.forget(IntegrationProvider::Spotify);
        assert!(!tokens.saved().contains(IntegrationProvider::Spotify));
    }
}
