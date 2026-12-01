use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use reqwest::Client;
use serde_json::Value;
use tokio::runtime::Runtime;
use wsd_core::IntegrationOperation;
use wsd_net::{Choice, OptionSource, limit_choices};

use crate::IntegrationProvider;

use super::discord::DiscordRpc;
use super::oauth::{OAuthConfig, authorize_with_browser, refresh_token};
use super::twitch::{TwitchEvent, run_eventsub};
use super::{
    IntegrationError, IntegrationResult, IntegrationVault, OAuthTokens, ObsCredentials,
    SavedIntegrations,
};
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

/// Asks for one list of the action editor, see `IntegrationWorker::list_options`.
#[derive(Clone, Debug)]
pub struct OptionsJob {
    pub request_id: String,
    pub requester: String,
    pub source: OptionSource,
    /// The parameters the list depends on, e.g. the scene for its sources.
    pub settings: Value,
    pub query: String,
}

#[derive(Clone, Debug)]
pub struct OptionsFinished {
    pub request_id: String,
    pub requester: String,
    pub result: Result<Vec<Choice>, String>,
}

/// How long a looked-up list is reused before the provider is asked again.
pub const OPTIONS_CACHE: Duration = Duration::from_secs(30);

type OptionsCacheKey = (OptionSource, String, String);

#[derive(Clone, Debug)]
pub enum IntegrationEvent {
    Finished(IntegrationFinished),
    /// Answer to `IntegrationWorker::list_options`; only names and IDs.
    Options(OptionsFinished),
    Connected(IntegrationProvider, String),
    Status(IntegrationProvider, String),
    Error(IntegrationProvider, String),
    /// Saved but not reachable yet (OBS often starts later); the worker retries on its own.
    Waiting(IntegrationProvider, String),
    /// The saved credentials were removed from the vault.
    Forgotten(IntegrationProvider),
}

/// Error prefix for providers whose saved sign-in no longer works.
pub const SIGN_IN_AGAIN: &str = "sign in again";

/// Delay before the next attempt to reach a saved OBS: 10 s, doubling up to 60 s.
#[must_use]
pub fn obs_retry_delay(attempt: u32) -> Duration {
    Duration::from_secs((10_u64 << attempt.min(3)).min(60))
}

pub struct IntegrationWorker {
    commands: Option<mpsc::Sender<IntegrationCommand>>,
    events: mpsc::Receiver<IntegrationEvent>,
    saved: Arc<Mutex<SavedIntegrations>>,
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
        let saved = Arc::new(Mutex::new(SavedIntegrations::default()));
        let shared_saved = Arc::clone(&saved);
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
                let mut host = IntegrationHost::new(vault, config, event_sender);
                host.publish_saved(&shared_saved);
                let _ = startup_sender.send(Ok(()));
                loop {
                    let command = match host.obs_retry {
                        Some(retry) => match command_receiver
                            .recv_timeout(retry.due.saturating_duration_since(Instant::now()))
                        {
                            Ok(command) => Some(command),
                            Err(mpsc::RecvTimeoutError::Timeout) => None,
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        },
                        None => match command_receiver.recv() {
                            Ok(command) => Some(command),
                            Err(_) => break,
                        },
                    };
                    match command {
                        Some(command) => host.handle(&runtime, command),
                        None => {
                            let attempt = host.obs_retry.map_or(0, |retry| retry.attempt);
                            host.try_saved_obs(&runtime, attempt);
                        }
                    }
                    host.publish_saved(&shared_saved);
                }
            })
            .map_err(|error| error.to_string())?;
        startup_receiver
            .recv()
            .map_err(|error| error.to_string())??;
        Ok(Self {
            commands: Some(command_sender),
            events,
            saved,
            thread: Some(thread),
        })
    }

    pub fn execute(&self, job: IntegrationJob) -> Result<(), String> {
        self.command(IntegrationCommand::Execute(job))
    }

    pub fn connect(&self, provider: IntegrationProvider) -> Result<(), String> {
        self.command(IntegrationCommand::Connect(provider))
    }

    /// Tests the connection and saves the credentials. An empty password keeps the saved one.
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

    /// Connects every listed provider that has saved credentials, without user input.
    pub fn auto_connect(&self, providers: Vec<IntegrationProvider>) -> Result<(), String> {
        self.command(IntegrationCommand::AutoConnect(providers))
    }

    pub fn clear_obs_password(&self) -> Result<(), String> {
        self.command(IntegrationCommand::ClearObsPassword)
    }

    /// Disconnects the provider and deletes its saved credentials.
    pub fn forget(&self, provider: IntegrationProvider) -> Result<(), String> {
        self.command(IntegrationCommand::Forget(provider))
    }

    pub fn status(&self, provider: IntegrationProvider) -> Result<(), String> {
        self.command(IntegrationCommand::Status(provider))
    }

    /// Looks up a list for the action editor. The answer arrives as
    /// `IntegrationEvent::Options` and is reused for `OPTIONS_CACHE`.
    pub fn list_options(&self, job: OptionsJob) -> Result<(), String> {
        self.command(IntegrationCommand::ListOptions(job))
    }

    /// Which providers are saved, plus the OBS endpoint; never passwords or tokens.
    #[must_use]
    pub fn saved(&self) -> SavedIntegrations {
        self.saved
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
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
    AutoConnect(Vec<IntegrationProvider>),
    ClearObsPassword,
    Forget(IntegrationProvider),
    Status(IntegrationProvider),
    ListOptions(OptionsJob),
}

#[derive(Clone, Copy)]
struct ObsRetry {
    attempt: u32,
    due: Instant,
}

struct IntegrationHost {
    vault: IntegrationVault,
    config: IntegrationConfig,
    events: mpsc::Sender<IntegrationEvent>,
    eventsub_tasks: Vec<tokio::task::JoinHandle<()>>,
    obs_retry: Option<ObsRetry>,
    options_cache: HashMap<OptionsCacheKey, (Instant, Vec<Choice>)>,
}

impl IntegrationHost {
    fn new(
        vault: IntegrationVault,
        config: IntegrationConfig,
        events: mpsc::Sender<IntegrationEvent>,
    ) -> Self {
        Self {
            vault,
            config,
            events,
            eventsub_tasks: Vec::new(),
            obs_retry: None,
            options_cache: HashMap::new(),
        }
    }

    fn publish_saved(&self, saved: &Mutex<SavedIntegrations>) {
        *saved.lock().unwrap_or_else(PoisonError::into_inner) = self.vault.tokens().saved();
    }

    fn send(&self, event: IntegrationEvent) {
        let _ = self.events.send(event);
    }

    fn handle(&mut self, runtime: &Runtime, command: IntegrationCommand) {
        // Another account or OBS instance has other lists.
        if !matches!(
            command,
            IntegrationCommand::Execute(_)
                | IntegrationCommand::Status(_)
                | IntegrationCommand::ListOptions(_)
        ) {
            self.options_cache.clear();
        }
        match command {
            IntegrationCommand::ListOptions(job) => {
                let result = runtime
                    .block_on(self.list_options(&job.source, &job.settings, &job.query))
                    .map_err(|error| error.to_string());
                self.send(IntegrationEvent::Options(OptionsFinished {
                    request_id: job.request_id,
                    requester: job.requester,
                    result,
                }));
            }
            IntegrationCommand::Execute(job) => {
                let result = runtime
                    .block_on(self.execute(job.provider, &job.operation))
                    .map_err(|error| error.to_string());
                self.send(IntegrationEvent::Finished(IntegrationFinished {
                    request_id: job.request_id,
                    requester: job.requester,
                    provider: job.provider,
                    result,
                }));
            }
            IntegrationCommand::Connect(provider) => {
                let event = match runtime.block_on(self.connect(provider)) {
                    Ok(message) => {
                        if provider == IntegrationProvider::Twitch {
                            self.start_twitch_eventsub(runtime);
                        }
                        IntegrationEvent::Connected(provider, message)
                    }
                    Err(error) => IntegrationEvent::Error(provider, error.to_string()),
                };
                self.send(event);
            }
            IntegrationCommand::ConnectObs(credentials) => {
                self.obs_retry = None;
                let event = match runtime.block_on(self.connect_obs(credentials)) {
                    Ok(message) => IntegrationEvent::Connected(IntegrationProvider::Obs, message),
                    Err(error) => {
                        IntegrationEvent::Error(IntegrationProvider::Obs, error.to_string())
                    }
                };
                self.send(event);
            }
            IntegrationCommand::ConnectDiscord {
                client_id,
                client_secret,
                redirect_uri,
            } => {
                self.config.discord_client_id = client_id;
                self.config.discord_client_secret = client_secret;
                self.config.redirect_uri = redirect_uri;
                let event = match runtime.block_on(self.connect(IntegrationProvider::Discord)) {
                    Ok(message) => {
                        IntegrationEvent::Connected(IntegrationProvider::Discord, message)
                    }
                    Err(error) => {
                        IntegrationEvent::Error(IntegrationProvider::Discord, error.to_string())
                    }
                };
                self.send(event);
            }
            IntegrationCommand::AutoConnect(providers) => {
                for provider in providers {
                    self.auto_connect(runtime, provider);
                }
            }
            IntegrationCommand::ClearObsPassword => {
                if let Some(obs) = self.vault.tokens_mut().obs.as_mut() {
                    obs.password.clear();
                    if let Err(error) = self.vault.save() {
                        self.send(IntegrationEvent::Error(
                            IntegrationProvider::Obs,
                            error.to_string(),
                        ));
                    }
                }
            }
            IntegrationCommand::Forget(provider) => {
                if provider == IntegrationProvider::Obs {
                    self.obs_retry = None;
                }
                if provider == IntegrationProvider::Twitch {
                    for task in self.eventsub_tasks.drain(..) {
                        task.abort();
                    }
                }
                self.vault.tokens_mut().forget(provider);
                let event = match self.vault.save() {
                    Ok(()) => IntegrationEvent::Forgotten(provider),
                    Err(error) => IntegrationEvent::Error(provider, error.to_string()),
                };
                self.send(event);
            }
            IntegrationCommand::Status(provider) => {
                let event = match runtime.block_on(self.status(provider)) {
                    Ok(result) => IntegrationEvent::Status(
                        provider,
                        result.status.first().cloned().unwrap_or(result.message),
                    ),
                    Err(error) => IntegrationEvent::Error(provider, error.to_string()),
                };
                self.send(event);
            }
        }
    }

    fn auto_connect(&mut self, runtime: &Runtime, provider: IntegrationProvider) {
        if !self.vault.tokens().saved().contains(provider) {
            return;
        }
        let refreshed = match provider {
            IntegrationProvider::Obs => {
                self.try_saved_obs(runtime, 0);
                return;
            }
            IntegrationProvider::Spotify => runtime.block_on(self.refresh_spotify_if_needed()),
            IntegrationProvider::Twitch => runtime.block_on(self.refresh_twitch_if_needed()),
            IntegrationProvider::Discord => runtime.block_on(self.refresh_discord_if_needed()),
        };
        let event = match refreshed {
            Ok(()) => {
                if provider == IntegrationProvider::Twitch {
                    self.start_twitch_eventsub(runtime);
                }
                IntegrationEvent::Connected(provider, format!("{provider:?} connected"))
            }
            Err(error) => IntegrationEvent::Error(provider, format!("{SIGN_IN_AGAIN}: {error}")),
        };
        self.send(event);
    }

    /// Connects the saved OBS and schedules a quiet retry while OBS is not running.
    fn try_saved_obs(&mut self, runtime: &Runtime, attempt: u32) {
        self.obs_retry = None;
        let Some(credentials) = self.vault.tokens().obs.clone() else {
            return;
        };
        let event = match runtime.block_on(obs::test_connection(&credentials)) {
            Ok(message) => IntegrationEvent::Connected(IntegrationProvider::Obs, message),
            Err(IntegrationError::Unreachable(_)) => {
                self.obs_retry = Some(ObsRetry {
                    attempt: attempt.saturating_add(1),
                    due: Instant::now() + obs_retry_delay(attempt),
                });
                IntegrationEvent::Waiting(IntegrationProvider::Obs, "Waiting for OBS".into())
            }
            Err(error) => IntegrationEvent::Error(IntegrationProvider::Obs, error.to_string()),
        };
        self.send(event);
    }

    fn start_twitch_eventsub(&mut self, runtime: &Runtime) {
        self.eventsub_tasks.retain(|task| !task.is_finished());
        if !self.eventsub_tasks.is_empty() {
            return;
        }
        let event_sender = self.events.clone();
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
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let error_sender = event_sender.clone();
        self.eventsub_tasks.push(runtime.spawn(async move {
            if let Err(error) = run_eventsub(api, tokens, broadcaster_id, sender).await {
                // The outer loop only exits on an unrecoverable configuration error.
                let _ = error_sender.send(IntegrationEvent::Error(
                    IntegrationProvider::Twitch,
                    error.to_string(),
                ));
            }
        }));
        self.eventsub_tasks.push(runtime.spawn(async move {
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
        }));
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

    async fn list_options(
        &mut self,
        source: &OptionSource,
        settings: &Value,
        query: &str,
    ) -> Result<Vec<Choice>, IntegrationError> {
        let query = if matches!(source, OptionSource::TwitchCategories) {
            query.trim().to_lowercase()
        } else {
            String::new()
        };
        let key = (source.clone(), settings.to_string(), query);
        if let Some((loaded, choices)) = self.options_cache.get(&key)
            && loaded.elapsed() < OPTIONS_CACHE
        {
            return Ok(choices.clone());
        }
        let choices = match source {
            OptionSource::ObsScenes
            | OptionSource::ObsInputs
            | OptionSource::ObsSources
            | OptionSource::ObsSceneItems { .. } => {
                let credentials = self
                    .vault
                    .tokens()
                    .obs
                    .clone()
                    .ok_or_else(|| IntegrationError::NotConnected("OBS".into()))?;
                obs::list_options(&credentials, source, settings).await?
            }
            OptionSource::SpotifyPlaylists | OptionSource::SpotifyDevices => {
                self.refresh_spotify_if_needed().await?;
                let tokens = self
                    .vault
                    .tokens()
                    .spotify
                    .clone()
                    .ok_or_else(|| IntegrationError::NotConnected("Spotify".into()))?;
                SpotifyClient::new(&self.config.spotify_api_url)?
                    .list_options(&tokens, source)
                    .await?
            }
            OptionSource::TwitchCategories => {
                self.refresh_twitch_if_needed().await?;
                let tokens = self
                    .vault
                    .tokens()
                    .twitch
                    .clone()
                    .ok_or_else(|| IntegrationError::NotConnected("Twitch".into()))?;
                TwitchClient::new(&self.config.twitch_api_url)?
                    .search_categories(&tokens, &key.2)
                    .await?
            }
            OptionSource::DiscordVoiceChannels => {
                self.refresh_discord_if_needed().await?;
                let tokens = self
                    .vault
                    .tokens()
                    .discord
                    .clone()
                    .ok_or_else(|| IntegrationError::NotConnected("Discord".into()))?;
                DiscordRpc::list_voice_channels(&tokens).await?
            }
        };
        let choices = limit_choices(choices);
        self.options_cache
            .retain(|_, (loaded, _)| loaded.elapsed() < OPTIONS_CACHE);
        self.options_cache
            .insert(key, (Instant::now(), choices.clone()));
        Ok(choices)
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
                        "playlist-read-private",
                        "playlist-read-collaborative",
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
        mut credentials: ObsCredentials,
    ) -> Result<String, IntegrationError> {
        if credentials.password.is_empty()
            && let Some(saved) = self.vault.tokens().obs.as_ref()
        {
            credentials.password = saved.password.clone();
        }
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

    #[test]
    fn obs_retry_backs_off_from_ten_to_sixty_seconds() {
        let delays = (0..6).map(obs_retry_delay).collect::<Vec<_>>();
        assert_eq!(
            delays,
            [10, 20, 40, 60, 60, 60].map(Duration::from_secs).to_vec()
        );
    }

    fn next_event(worker: &IntegrationWorker) -> IntegrationEvent {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(event) = worker.poll().into_iter().next() {
                return event;
            }
            assert!(
                Instant::now() < deadline,
                "integration worker sent no event"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn auto_connect_waits_for_unreachable_obs_and_forget_removes_it() {
        let directory = tempfile::tempdir().unwrap();
        let key_path = directory.path().join("integrations.key");
        let vault_path = directory.path().join("integrations.vault");
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut vault = IntegrationVault::open(&key_path, &vault_path).unwrap();
        vault.tokens_mut().obs = Some(ObsCredentials {
            host: "127.0.0.1".into(),
            port,
            password: "obs-secret".into(),
        });
        vault.save().unwrap();
        let worker =
            IntegrationWorker::new(key_path, vault_path, IntegrationConfig::default()).unwrap();
        let saved = worker.saved();
        assert_eq!(saved.obs.as_ref().map(|obs| obs.port), Some(port));
        assert!(!saved.spotify);

        worker
            .auto_connect(vec![IntegrationProvider::Obs, IntegrationProvider::Spotify])
            .unwrap();
        match next_event(&worker) {
            IntegrationEvent::Waiting(IntegrationProvider::Obs, message) => {
                assert!(!message.contains("obs-secret"));
            }
            other => panic!("expected OBS to wait, got {other:?}"),
        }

        worker.forget(IntegrationProvider::Obs).unwrap();
        assert!(matches!(
            next_event(&worker),
            IntegrationEvent::Forgotten(IntegrationProvider::Obs)
        ));
        assert!(worker.saved().obs.is_none());
    }
}
