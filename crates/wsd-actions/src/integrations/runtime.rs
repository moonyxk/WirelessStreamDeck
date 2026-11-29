use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

use reqwest::Client;
use wsd_core::IntegrationOperation;

use crate::IntegrationProvider;

use super::discord::DiscordRpc;
use super::oauth::{OAuthConfig, authorize_with_browser, refresh_token};
use super::twitch::{TwitchEvent, run_eventsub};
use super::{IntegrationError, IntegrationResult, IntegrationVault, OAuthTokens, ObsCredentials};
use super::{obs, spotify::SpotifyClient, twitch::TwitchClient};

#[derive(Clone)]
pub struct IntegrationConfig {
    pub spotify_client_id: String,
    pub twitch_client_id: String,
    pub discord_client_id: String,
    pub discord_client_secret: String,
    pub redirect_uri: String,
    pub spotify_authorize_url: String,
    pub spotify_token_url: String,
    pub spotify_api_url: String,
    pub twitch_authorize_url: String,
    pub twitch_token_url: String,
    pub twitch_api_url: String,
}

impl Default for IntegrationConfig {
    fn default() -> Self {
        Self {
            spotify_client_id: option_env!("WSD_SPOTIFY_CLIENT_ID")
                .unwrap_or_default()
                .into(),
            twitch_client_id: option_env!("WSD_TWITCH_CLIENT_ID")
                .unwrap_or_default()
                .into(),
            discord_client_id: option_env!("WSD_DISCORD_CLIENT_ID")
                .unwrap_or_default()
                .into(),
            discord_client_secret: String::new(),
            redirect_uri: "http://127.0.0.1:17932/callback".into(),
            spotify_authorize_url: "https://accounts.spotify.com/authorize".into(),
            spotify_token_url: "https://accounts.spotify.com/api/token".into(),
            spotify_api_url: "https://api.spotify.com/v1".into(),
            twitch_authorize_url: "https://id.twitch.tv/oauth2/authorize".into(),
            twitch_token_url: "https://id.twitch.tv/oauth2/token".into(),
            twitch_api_url: "https://api.twitch.tv".into(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct IntegrationJob {
    pub request_id: String,
    pub requester: String,
    pub provider: IntegrationProvider,
    pub operation: IntegrationOperation,
}

#[derive(Clone, Debug)]
pub struct IntegrationFinished {
    pub request_id: String,
    pub requester: String,
    pub provider: IntegrationProvider,
    pub result: Result<IntegrationResult, String>,
}

#[derive(Clone, Debug)]
pub enum IntegrationEvent {
    Finished(IntegrationFinished),
    Connected(IntegrationProvider, String),
    Status(IntegrationProvider, String),
    Error(IntegrationProvider, String),
}

pub struct IntegrationWorker {
    commands: Option<mpsc::Sender<IntegrationCommand>>,
    events: mpsc::Receiver<IntegrationEvent>,
    thread: Option<JoinHandle<()>>,
}

impl IntegrationWorker {
    pub fn new(
        key_path: PathBuf,
        vault_path: PathBuf,
        config: IntegrationConfig,
    ) -> Result<Self, String> {
        let (command_sender, command_receiver) = mpsc::channel();
        let (event_sender, events) = mpsc::channel();
        let (startup_sender, startup_receiver) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("wsd-integration-worker".into())
            .spawn(move || {
                let vault = match IntegrationVault::open(key_path, vault_path) {
                    Ok(vault) => vault,
                    Err(error) => {
                        let _ = startup_sender.send(Err(error.to_string()));
                        return;
                    }
                };
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build();
                let Ok(runtime) = runtime else {
                    let _ = startup_sender.send(Err("could not create integration runtime".into()));
                    return;
                };
                let mut host = IntegrationHost::new(vault, config);
                let _ = startup_sender.send(Ok(()));
                host.start_twitch_eventsub(&runtime, event_sender.clone());
                for command in command_receiver {
                    match command {
                        IntegrationCommand::Execute(job) => {
                            let result = runtime
                                .block_on(host.execute(job.provider, &job.operation))
                                .map_err(|error| error.to_string());
                            let _ = event_sender.send(IntegrationEvent::Finished(
                                IntegrationFinished {
                                    request_id: job.request_id,
                                    requester: job.requester,
                                    provider: job.provider,
                                    result,
                                },
                            ));
                        }
                        IntegrationCommand::Connect(provider) => {
                            let event = match runtime.block_on(host.connect(provider)) {
                                Ok(message) => {
                                    if provider == IntegrationProvider::Twitch {
                                        host.start_twitch_eventsub(&runtime, event_sender.clone());
                                    }
                                    IntegrationEvent::Connected(provider, message)
                                }
                                Err(error) => IntegrationEvent::Error(provider, error.to_string()),
                            };
                            let _ = event_sender.send(event);
                        }
                        IntegrationCommand::ConnectObs(credentials) => {
                            let event = match runtime.block_on(host.connect_obs(credentials)) {
                                Ok(message) => {
                                    IntegrationEvent::Connected(IntegrationProvider::Obs, message)
                                }
                                Err(error) => IntegrationEvent::Error(
                                    IntegrationProvider::Obs,
                                    error.to_string(),
                                ),
                            };
                            let _ = event_sender.send(event);
                        }
                        IntegrationCommand::ConnectDiscord {
                            client_id,
                            client_secret,
                            redirect_uri,
                        } => {
                            host.config.discord_client_id = client_id;
                            host.config.discord_client_secret = client_secret;
                            host.config.redirect_uri = redirect_uri;
                            let event = match runtime
                                .block_on(host.connect(IntegrationProvider::Discord))
                            {
                                Ok(message) => IntegrationEvent::Connected(
                                    IntegrationProvider::Discord,
                                    message,
                                ),
                                Err(error) => IntegrationEvent::Error(
                                    IntegrationProvider::Discord,
                                    error.to_string(),
                                ),
                            };
                            let _ = event_sender.send(event);
                        }
                        IntegrationCommand::Status(provider) => {
                            let event = match runtime.block_on(host.status(provider)) {
                                Ok(result) => IntegrationEvent::Status(
                                    provider,
                                    result.status.first().cloned().unwrap_or(result.message),
                                ),
                                Err(error) => IntegrationEvent::Error(provider, error.to_string()),
                            };
                            let _ = event_sender.send(event);
                        }
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        startup_receiver
            .recv()
            .map_err(|error| error.to_string())??;
        Ok(Self {
            commands: Some(command_sender),
            events,
            thread: Some(thread),
        })
    }

    pub fn execute(&self, job: IntegrationJob) -> Result<(), String> {
        self.command(IntegrationCommand::Execute(job))
    }

    pub fn connect(&self, provider: IntegrationProvider) -> Result<(), String> {
        self.command(IntegrationCommand::Connect(provider))
    }

    pub fn connect_obs(&self, credentials: ObsCredentials) -> Result<(), String> {
        self.command(IntegrationCommand::ConnectObs(credentials))
    }

    pub fn connect_discord(
        &self,
        client_id: String,
        client_secret: String,
        redirect_uri: String,
    ) -> Result<(), String> {
        self.command(IntegrationCommand::ConnectDiscord {
            client_id,
            client_secret,
            redirect_uri,
        })
    }

    pub fn status(&self, provider: IntegrationProvider) -> Result<(), String> {
        self.command(IntegrationCommand::Status(provider))
    }

    #[must_use]
    pub fn poll(&self) -> Vec<IntegrationEvent> {
        self.events.try_iter().collect()
    }

    fn command(&self, command: IntegrationCommand) -> Result<(), String> {
        self.commands
            .as_ref()
            .ok_or_else(|| "integration worker stopped".to_owned())?
            .send(command)
            .map_err(|_| "integration worker stopped".to_owned())
    }
}

impl Drop for IntegrationWorker {
    fn drop(&mut self) {
        drop(self.commands.take());
        let _ = self.thread.take();
    }
}

enum IntegrationCommand {
    Execute(IntegrationJob),
    Connect(IntegrationProvider),
    ConnectObs(ObsCredentials),
    ConnectDiscord {
        client_id: String,
        client_secret: String,
        redirect_uri: String,
    },
    Status(IntegrationProvider),
}

struct IntegrationHost {
    vault: IntegrationVault,
    config: IntegrationConfig,
    eventsub_started: bool,
}

impl IntegrationHost {
    fn new(vault: IntegrationVault, config: IntegrationConfig) -> Self {
        Self {
            vault,
            config,
            eventsub_started: false,
        }
    }

    fn start_twitch_eventsub(
        &mut self,
        runtime: &tokio::runtime::Runtime,
        event_sender: mpsc::Sender<IntegrationEvent>,
    ) {
        if self.eventsub_started {
            return;
        }
        let Some(tokens) = self.vault.tokens().twitch.clone() else {
            return;
        };
        let broadcaster_id = tokens.account_id.clone();
        if broadcaster_id.is_empty() {
            return;
        }
        let Ok(api) = TwitchClient::new(self.config.twitch_api_url.clone()) else {
            return;
        };
        self.eventsub_started = true;
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let error_sender = event_sender.clone();
        runtime.spawn(async move {
            if let Err(error) = run_eventsub(api, tokens, broadcaster_id, sender).await {
                // The outer loop only exits on an unrecoverable configuration error.
                let _ = error_sender.send(IntegrationEvent::Error(
                    IntegrationProvider::Twitch,
                    error.to_string(),
                ));
            }
        });
        runtime.spawn(async move {
            while let Some(event) = receiver.recv().await {
                let integration_event = match event {
                    TwitchEvent::Connected => IntegrationEvent::Connected(
                        IntegrationProvider::Twitch,
                        "Twitch EventSub connected".into(),
                    ),
                    TwitchEvent::Live(_) => {
                        IntegrationEvent::Status(IntegrationProvider::Twitch, "Twitch LIVE".into())
                    }
                    TwitchEvent::Offline(_) => IntegrationEvent::Status(
                        IntegrationProvider::Twitch,
                        "Twitch offline".into(),
                    ),
                    TwitchEvent::Error(error) => {
                        IntegrationEvent::Error(IntegrationProvider::Twitch, error)
                    }
                };
                let _ = event_sender.send(integration_event);
            }
        });
    }

    async fn execute(
        &mut self,
        provider: IntegrationProvider,
        operation: &IntegrationOperation,
    ) -> Result<IntegrationResult, IntegrationError> {
        match provider {
            IntegrationProvider::Obs => {
                let credentials = self
                    .vault
                    .tokens()
                    .obs
                    .clone()
                    .ok_or_else(|| IntegrationError::NotConnected("OBS".into()))?;
                obs::execute(&credentials, operation).await
            }
            IntegrationProvider::Spotify => {
                self.refresh_spotify_if_needed().await?;
                let tokens = self
                    .vault
                    .tokens()
                    .spotify
                    .clone()
                    .ok_or_else(|| IntegrationError::NotConnected("Spotify".into()))?;
                SpotifyClient::new(&self.config.spotify_api_url)?
                    .execute(&tokens, operation)
                    .await
            }
            IntegrationProvider::Twitch => {
                self.refresh_twitch_if_needed().await?;
                let tokens = self
                    .vault
                    .tokens()
                    .twitch
                    .clone()
                    .ok_or_else(|| IntegrationError::NotConnected("Twitch".into()))?;
                TwitchClient::new(&self.config.twitch_api_url)?
                    .execute(&tokens, operation)
                    .await
            }
            IntegrationProvider::Discord => {
                self.refresh_discord_if_needed().await?;
                let tokens = self
                    .vault
                    .tokens()
                    .discord
                    .clone()
                    .ok_or_else(|| IntegrationError::NotConnected("Discord".into()))?;
                DiscordRpc::execute(&tokens, operation).await
            }
        }
    }

    async fn connect(&mut self, provider: IntegrationProvider) -> Result<String, IntegrationError> {
        match provider {
            IntegrationProvider::Spotify => {
                let client_id = self.config.spotify_client_id.trim();
                if client_id.is_empty() {
                    return Err(IntegrationError::Invalid(
                        "Spotify client ID is not configured".into(),
                    ));
                }
                let tokens = authorize_with_browser(&OAuthConfig {
                    authorize_url: self.config.spotify_authorize_url.clone(),
                    token_url: self.config.spotify_token_url.clone(),
                    client_id: client_id.to_owned(),
                    redirect_uri: self.config.redirect_uri.clone(),
                    scopes: [
                        "user-read-playback-state",
                        "user-modify-playback-state",
                        "user-library-modify",
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                })
                .await?;
                self.vault.tokens_mut().spotify = Some(tokens);
                self.vault.save()?;
                Ok("Spotify connected".into())
            }
            IntegrationProvider::Twitch => {
                let client_id = self.config.twitch_client_id.trim();
                if client_id.is_empty() {
                    return Err(IntegrationError::Invalid(
                        "Twitch client ID is not configured".into(),
                    ));
                }
                let mut tokens = authorize_with_browser(&OAuthConfig {
                    authorize_url: self.config.twitch_authorize_url.clone(),
                    token_url: self.config.twitch_token_url.clone(),
                    client_id: client_id.to_owned(),
                    redirect_uri: self.config.redirect_uri.clone(),
                    scopes: [
                        "channel:manage:broadcast",
                        "channel:read:ads",
                        "channel:manage:ads",
                        "moderator:manage:chat_settings",
                        "user:write:chat",
                        "user:read:chat",
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                })
                .await?;
                tokens.account_id = self.resolve_twitch_user(&tokens).await?;
                self.vault.tokens_mut().twitch = Some(tokens);
                self.vault.save()?;
                Ok("Twitch connected".into())
            }
            IntegrationProvider::Discord => {
                if self.config.discord_client_id.trim().is_empty()
                    || self.config.discord_client_secret.trim().is_empty()
                {
                    return Err(IntegrationError::Invalid(
                        "Discord client ID and secret are not configured".into(),
                    ));
                }
                let tokens = DiscordRpc::authorize(
                    &self.config.discord_client_id,
                    &self.config.discord_client_secret,
                    &self.config.redirect_uri,
                )
                .await?;
                self.vault.tokens_mut().discord = Some(tokens);
                self.vault.save()?;
                Ok("Discord connected".into())
            }
            IntegrationProvider::Obs => Err(IntegrationError::Invalid(
                "OBS requires host, port, and password".into(),
            )),
        }
    }

    async fn connect_obs(
        &mut self,
        credentials: ObsCredentials,
    ) -> Result<String, IntegrationError> {
        let message = obs::test_connection(&credentials).await?;
        self.vault.tokens_mut().obs = Some(credentials);
        self.vault.save()?;
        Ok(message)
    }

    async fn status(
        &mut self,
        provider: IntegrationProvider,
    ) -> Result<IntegrationResult, IntegrationError> {
        self.execute(
            provider,
            &IntegrationOperation {
                name: "status".into(),
                parameters: BTreeMap::new(),
            },
        )
        .await
    }

    async fn refresh_spotify_if_needed(&mut self) -> Result<(), IntegrationError> {
        self.refresh_oauth_if_needed(
            IntegrationProvider::Spotify,
            self.config.spotify_token_url.clone(),
        )
        .await
    }

    async fn refresh_discord_if_needed(&mut self) -> Result<(), IntegrationError> {
        let tokens = self
            .vault
            .tokens()
            .discord
            .clone()
            .ok_or_else(|| IntegrationError::NotConnected("Discord".into()))?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| IntegrationError::Provider(error.to_string()))?
            .as_secs() as i64;
        if tokens.expires_at_unix > now + 60 {
            return Ok(());
        }
        let refreshed = DiscordRpc::refresh_tokens(&tokens).await?;
        self.vault.tokens_mut().discord = Some(refreshed);
        self.vault.save()
    }

    async fn refresh_twitch_if_needed(&mut self) -> Result<(), IntegrationError> {
        self.refresh_oauth_if_needed(
            IntegrationProvider::Twitch,
            self.config.twitch_token_url.clone(),
        )
        .await
    }

    async fn refresh_oauth_if_needed(
        &mut self,
        provider: IntegrationProvider,
        token_url: String,
    ) -> Result<(), IntegrationError> {
        let tokens = match provider {
            IntegrationProvider::Spotify => self.vault.tokens().spotify.clone(),
            IntegrationProvider::Twitch => self.vault.tokens().twitch.clone(),
            _ => None,
        }
        .ok_or_else(|| IntegrationError::NotConnected(format!("{provider:?}")))?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| IntegrationError::Provider(error.to_string()))?
            .as_secs() as i64;
        if tokens.expires_at_unix > now + 60 {
            return Ok(());
        }
        if tokens.refresh_token.is_empty() {
            return Err(IntegrationError::Provider(format!(
                "{provider:?} token expired and cannot refresh"
            )));
        }
        let refreshed = refresh_token(&token_url, &tokens).await?;
        match provider {
            IntegrationProvider::Spotify => self.vault.tokens_mut().spotify = Some(refreshed),
            IntegrationProvider::Twitch => self.vault.tokens_mut().twitch = Some(refreshed),
            _ => return Ok(()),
        }
        self.vault.save()
    }

    async fn resolve_twitch_user(&self, tokens: &OAuthTokens) -> Result<String, IntegrationError> {
        let client = Client::builder()
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .map_err(|error| IntegrationError::Provider(error.to_string()))?;
        let value: serde_json::Value = client
            .get(format!("{}/helix/users", self.config.twitch_api_url))
            .header("Client-Id", &tokens.client_id)
            .bearer_auth(&tokens.access_token)
            .send()
            .await
            .map_err(|error| IntegrationError::Provider(error.to_string()))?
            .error_for_status()
            .map_err(|error| IntegrationError::Provider(error.to_string()))?
            .json()
            .await
            .map_err(|error| IntegrationError::Provider(error.to_string()))?;
        value["data"][0]["id"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| IntegrationError::Provider("Twitch user ID is missing".into()))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn worker_reports_unconnected_provider_without_leaking_tokens() {
        let directory = tempfile::tempdir().unwrap();
        let worker = IntegrationWorker::new(
            directory.path().join("integrations.key"),
            directory.path().join("integrations.vault"),
            IntegrationConfig::default(),
        )
        .unwrap();
        worker
            .execute(IntegrationJob {
                request_id: "request".into(),
                requester: "device".into(),
                provider: IntegrationProvider::Spotify,
                operation: IntegrationOperation {
                    name: "status".into(),
                    parameters: BTreeMap::new(),
                },
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(IntegrationEvent::Finished(finished)) = worker.poll().into_iter().next() {
                let error = finished.result.unwrap_err();
                assert!(error.contains("Spotify"));
                assert!(!error.contains("access_token"));
                break;
            }
            assert!(
                Instant::now() < deadline,
                "integration worker did not finish"
            );
            std::thread::yield_now();
        }
    }
}
