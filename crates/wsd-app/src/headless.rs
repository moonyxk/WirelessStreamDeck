use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::time::{Duration, Instant};

use time::OffsetDateTime;
use wsd_actions::integrations::OptionsJob;
use wsd_actions::{
    ActionFinished, ActionJob, ActionOrigin, ActionOutcome, ActionWorker, IntegrationConfig,
    IntegrationEvent, IntegrationJob, IntegrationProvider, IntegrationVault, IntegrationWorker,
    PermissionStatus, PluginFinished, PluginHost, PluginJob, PluginOptionsJob,
    PluginStatusFinished, PluginStatusJob, PluginWorker, change_scopes, consume_once,
    permission_status, remove_expired, sensitive_scopes,
};
use wsd_core::{
    AclEntry, AclGrant, Action, AssetReference, Config, ConfigStore, ConfigStoreError, DeviceId,
    PageId,
};
#[cfg(test)]
use wsd_core::{DeckModel, DeviceLayout};
use wsd_deck::{DeckDevice, DeckEvent, DeckHotplugEvent, DeckRegistry, KeyMedia, Renderer};
use wsd_net::DeviceIdentity;
use wsd_net::{
    ActionResultStatus, Message, OptionsTarget, PermissionDecision, SessionEvent, UserLevel,
    apply_config_changes, sign_acl_entry,
};

use crate::app::{
    authorize_durable_option_scopes, plugin_options_permission_can_be_requested,
    plugin_options_permission_error, plugin_options_scopes, remote_plugin_catalog,
};
use crate::network::{NetworkUpdate, NetworkWorker};
use crate::settings::{AppPaths, AppRole, AppSettings, ThemePreference};
use crate::theme::{Palette, Tone};
use crate::update::{UpdateEvent, UpdateWorker};
use crate::widgets::Status;

const POLL_INTERVAL: Duration = Duration::from_millis(50);
const HOTPLUG_INTERVAL: Duration = Duration::from_secs(1);
const LONG_PRESS: Duration = Duration::from_secs(3);

pub struct HeadlessOptions {
    pub pair_code: Option<String>,
}

fn integration_config(settings: &AppSettings) -> IntegrationConfig {
    IntegrationConfig {
        spotify_client_id: settings.integrations.spotify_client_id.clone(),
        twitch_client_id: settings.integrations.twitch_client_id.clone(),
        discord_client_id: settings.integrations.discord_client_id.clone(),
        ..IntegrationConfig::default()
    }
}

/// Settings key of a provider, as used by `IntegrationSettings::auto_connect`.
pub(crate) fn provider_key(provider: IntegrationProvider) -> &'static str {
    match provider {
        IntegrationProvider::Obs => "obs",
        IntegrationProvider::Spotify => "spotify",
        IntegrationProvider::Twitch => "twitch",
        IntegrationProvider::Discord => "discord",
    }
}

/// Starts the integration worker of a host (GUI and headless) and connects every
/// saved integration whose auto-connect is on.
pub(crate) fn start_integration_worker(
    paths: &AppPaths,
    settings: &mut AppSettings,
) -> Result<IntegrationWorker, String> {
    if let Err(error) = migrate_legacy_obs(paths, settings) {
        log::warn!("OBS settings could not be moved into the vault: {error}");
    }
    let worker = IntegrationWorker::new(
        paths.integration_key_file(),
        paths.integration_vault_file(),
        integration_config(settings),
    )?;
    let providers = [
        IntegrationProvider::Obs,
        IntegrationProvider::Spotify,
        IntegrationProvider::Twitch,
        IntegrationProvider::Discord,
    ]
    .into_iter()
    .filter(|provider| settings.integrations.auto_connects(provider_key(*provider)))
    .collect();
    worker.auto_connect(providers)?;
    Ok(worker)
}

/// Moves the OBS endpoint that older versions kept in `settings.json` into the
/// vault once and rewrites `settings.json` without it. Runs before the UI thread
/// owns the settings file.
fn migrate_legacy_obs(paths: &AppPaths, settings: &mut AppSettings) -> Result<(), String> {
    let host = settings.integrations.obs_host.take();
    let port = settings.integrations.obs_port.take();
    if host.is_none() && port.is_none() {
        return Ok(());
    }
    let host = host.unwrap_or_else(|| "127.0.0.1".into());
    let port = port.unwrap_or(4455);
    // Older versions always wrote these defaults; they say nothing about a real OBS.
    if (host.trim(), port) != ("127.0.0.1", 4455) {
        IntegrationVault::open(paths.integration_key_file(), paths.integration_vault_file())
            .and_then(|mut vault| vault.adopt_obs_endpoint(&host, port))
            .map_err(|error| error.to_string())?;
    }
    let bytes = AppPaths::encode_settings(settings).map_err(|error| error.to_string())?;
    fastframe_file::write(&paths.settings_file(), bytes).map_err(|error| error.to_string())
}

#[derive(Default)]
struct PairingKeypad {
    entered: String,
    page: usize,
}

impl PairingKeypad {
    fn press(&mut self, key: u8, key_count: u8) -> PairingInput {
        let digits_per_page = key_count.saturating_sub(3).max(1) as usize;
        if (key as usize) < digits_per_page {
            let digit = self.page * digits_per_page + key as usize;
            if digit <= 9 && self.entered.len() < 6 {
                self.entered.push(char::from(b'0' + digit as u8));
            }
            PairingInput::Changed
        } else if key as usize == digits_per_page {
            self.entered.pop();
            PairingInput::Changed
        } else if key as usize == digits_per_page + 1 {
            if self.entered.len() == 6 {
                PairingInput::Ready(self.entered.clone())
            } else {
                PairingInput::Changed
            }
        } else {
            self.page = (self.page + 1) % 10_usize.div_ceil(digits_per_page);
            PairingInput::Changed
        }
    }

    fn labels(&self, key_count: u8) -> Vec<String> {
        let digits_per_page = key_count.saturating_sub(3).max(1) as usize;
        let offset = self.page * digits_per_page;
        let mut labels = Vec::with_capacity(key_count as usize);
        for index in 0..digits_per_page {
            let digit = offset + index;
            labels.push(if digit <= 9 {
                digit.to_string()
            } else {
                String::new()
            });
        }
        labels.push("<".into());
        labels.push(format!("OK\n{}", self.entered));
        labels.push(">".into());
        labels.resize(key_count as usize, String::new());
        labels
    }

    fn reset(&mut self) {
        self.entered.clear();
        self.page = 0;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PairingInput {
    Changed,
    Ready(String),
}

struct HeadlessState {
    config: Config,
    active_page: PageId,
    revision: u64,
    pairing: PairingKeypad,
    status: String,
    host_code: Option<String>,
    show_menu: bool,
    render_dirty: bool,
    trusted_peers: BTreeSet<String>,
    trusted_users: BTreeSet<String>,
    trusted_admins: BTreeSet<String>,
    option_rate_limits: BTreeMap<String, VecDeque<Instant>>,
    pending_permissions: BTreeMap<String, HeadlessPendingPermission>,
    audit_log: VecDeque<String>,
    restart_requested: bool,
    toggle_states: BTreeMap<ActionOrigin, usize>,
    pending_toggles: BTreeMap<String, (ActionOrigin, usize)>,
    pending_brightness: Option<u8>,
    held_key_actions: BTreeMap<(String, String, u8), Action>,
    pending_integrations: BTreeMap<String, PendingHeadlessIntegration>,
    display_states: crate::display::DisplayStates,
    next_display_refresh: Instant,
    next_integration_refresh: Instant,
    plugin_status_next: BTreeMap<String, Instant>,
    plugin_status_pending: BTreeMap<String, HeadlessPluginStatusTarget>,
    plugin_status_last: BTreeMap<String, String>,
    plugin_status_errors: BTreeMap<String, Instant>,
}

#[derive(Clone, Debug)]
enum HeadlessDeferred {
    ConfigPatch {
        changes: Vec<wsd_net::ConfigChange>,
        revision: u64,
    },
}

#[derive(Clone, Debug)]
struct HeadlessPendingPermission {
    requester: String,
    scopes: Vec<String>,
    received_at: Instant,
    deferred: Option<HeadlessDeferred>,
}

#[derive(Clone, Debug)]
struct PendingHeadlessIntegration {
    remaining: usize,
    requester: String,
    messages: Vec<String>,
    failed: bool,
}

struct HeadlessActionRequest {
    requester: String,
    request_id: String,
    description: String,
    action: Option<Action>,
    origin: ActionOrigin,
    toggle_state: Option<usize>,
}

struct HeadlessDeckContext<'a> {
    paths: &'a AppPaths,
    network: Option<&'a NetworkWorker>,
    action_worker: &'a ActionWorker,
    local_device_id: &'a str,
    state: &'a mut HeadlessState,
    touch_width: Option<u32>,
}

impl HeadlessState {
    fn load(paths: &AppPaths, role: AppRole) -> Self {
        let config = match ConfigStore::at(paths.dirs.config.clone()).load() {
            Ok(config) => config,
            Err(ConfigStoreError::Read { source, .. })
                if source.kind() == std::io::ErrorKind::NotFound =>
            {
                match role {
                    AppRole::Host => Config::new("Headless", DeviceId::from("headless-host")),
                    AppRole::Client | AppRole::User => Config::default(),
                }
            }
            Err(error) => {
                log::warn!("could not load headless configuration: {error}");
                Config::default()
            }
        };
        let active_page = config
            .active_profile()
            .map_or(PageId::nil(), |profile| profile.home);
        Self {
            config,
            active_page,
            revision: if role == AppRole::Host {
                initial_network_revision()
            } else {
                0
            },
            pairing: PairingKeypad::default(),
            status: "Waiting for Stream Deck".into(),
            host_code: None,
            show_menu: false,
            render_dirty: true,
            trusted_peers: BTreeSet::new(),
            trusted_users: BTreeSet::new(),
            trusted_admins: BTreeSet::new(),
            option_rate_limits: BTreeMap::new(),
            pending_permissions: BTreeMap::new(),
            audit_log: fs::read_to_string(paths.audit_file())
                .ok()
                .map(|contents| contents.lines().map(str::to_owned).collect())
                .unwrap_or_default(),
            restart_requested: false,
            toggle_states: BTreeMap::new(),
            pending_toggles: BTreeMap::new(),
            pending_brightness: None,
            held_key_actions: BTreeMap::new(),
            pending_integrations: BTreeMap::new(),
            display_states: BTreeMap::new(),
            next_display_refresh: Instant::now(),
            next_integration_refresh: Instant::now(),
            plugin_status_next: BTreeMap::new(),
            plugin_status_pending: BTreeMap::new(),
            plugin_status_last: BTreeMap::new(),
            plugin_status_errors: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug)]
struct HeadlessPluginStatusTarget {
    key: String,
    plugin_id: String,
    action_id: String,
    settings: serde_json::Value,
    interval: Duration,
}

pub fn run_headless(
    paths: &AppPaths,
    mut settings: AppSettings,
    options: HeadlessOptions,
    update_receipt: Option<fastframe_update::Receipt>,
) -> Result<(), Box<dyn std::error::Error>> {
    if settings.role.is_none() {
        settings.role = Some(AppRole::Client);
    }
    let identity = DeviceIdentity::load_or_create(&paths.identity_file())?;
    let local_device_id = identity.device_id();
    let action_worker = ActionWorker::new().map_err(std::io::Error::other)?;
    let integration_worker = match settings.role {
        Some(AppRole::Host) => {
            Some(start_integration_worker(paths, &mut settings).map_err(std::io::Error::other)?)
        }
        _ => None,
    };
    let plugin_worker = match settings.role {
        Some(AppRole::Host) => {
            let worker = PluginHost::new(paths.plugins_dir()).map_err(std::io::Error::other)?;
            for rejected in worker.rejected() {
                log::warn!("plugin not loaded: {rejected}");
            }
            Some(worker)
        }
        _ => None,
    };
    let update_worker = if settings.automatic_updates {
        match UpdateWorker::new() {
            Ok(worker) => {
                worker.check().map_err(std::io::Error::other)?;
                Some(worker)
            }
            Err(error) => {
                log::warn!("could not start the update worker: {error:#}");
                None
            }
        }
    } else {
        None
    };
    println!(
        "Wireless Stream Deck {} is running in headless mode.",
        env!("CARGO_PKG_VERSION")
    );
    let renderer = Renderer::new()?;
    let mut registry = DeckRegistry::new();
    let mut network: Option<NetworkWorker> = None;
    let mut state = HeadlessState::load(paths, settings.role.unwrap_or_default());
    if let Some(receipt) = update_receipt
        && let Err(error) = receipt.acknowledge()
    {
        log::warn!("could not acknowledge the update receipt: {error:#}");
    }
    let mut next_refresh = Instant::now();
    let mut pair_code = options.pair_code;
    let mut join_started = false;
    let mut pair_code_requested = false;
    let mut pressed_at = BTreeMap::<(String, u8), Instant>::new();
    let mut known_decks = Vec::new();

    loop {
        let now = Instant::now();
        if crate::display::finish_expired(&mut state.display_states, now) {
            state.render_dirty = true;
        }
        if now >= state.next_display_refresh
            && state
                .display_states
                .values()
                .any(|display| display.is_running(now))
        {
            state.render_dirty = true;
            state.next_display_refresh = now + Duration::from_secs(1);
        }
        if now >= next_refresh {
            for event in registry.refresh()? {
                log_hotplug(&event);
            }
            known_decks = registry
                .descriptors()
                .into_iter()
                .map(|deck| deck.model)
                .collect();
            next_refresh = now + HOTPLUG_INTERVAL;
            state.render_dirty = true;
        }

        if network.is_none()
            && let Some(role) = settings.role
            && !known_decks.is_empty()
        {
            let worker = NetworkWorker::new(paths, &settings, known_decks.clone(), role)?;
            let needs_pairing = worker.room().is_none();
            if role == AppRole::Host && needs_pairing {
                worker.create_room().map_err(std::io::Error::other)?;
            } else if role != AppRole::Host
                && needs_pairing
                && let Some(code) = pair_code.take()
            {
                worker
                    .join_with_code(&code)
                    .map_err(std::io::Error::other)?;
                join_started = true;
            }
            state.status = if needs_pairing {
                "Pairing".into()
            } else {
                "Connecting".into()
            };
            network = Some(worker);
            state.render_dirty = true;
        }

        let mut updates = network
            .as_mut()
            .map(NetworkWorker::poll)
            .unwrap_or_default();
        for update in updates.drain(..) {
            if matches!(update, NetworkUpdate::Error(_)) {
                join_started = false;
            }
            handle_network_update(
                paths,
                &mut state,
                &mut network,
                update,
                settings.role.unwrap_or_default(),
                &action_worker,
                integration_worker.as_ref(),
                plugin_worker.as_deref(),
            );
            if settings.role == Some(AppRole::Host)
                && !pair_code_requested
                && network
                    .as_ref()
                    .is_some_and(|worker| worker.room().is_some())
                && state.host_code.is_none()
            {
                network
                    .as_ref()
                    .ok_or("network worker disappeared")?
                    .create_pairing_code()
                    .map_err(std::io::Error::other)?;
                pair_code_requested = true;
            }
            if settings.role != Some(AppRole::Host)
                && network
                    .as_ref()
                    .is_some_and(|worker| worker.room().is_some())
            {
                join_started = false;
            }
        }

        expire_headless_permissions(
            paths,
            &mut state,
            network.as_ref(),
            settings.role.unwrap_or_default(),
        );
        for finished in action_worker.poll() {
            handle_headless_action_finished(
                paths,
                &mut state,
                network.as_ref(),
                &local_device_id,
                integration_worker.as_ref(),
                plugin_worker.as_deref(),
                finished,
            );
        }
        let integration_events = integration_worker
            .as_ref()
            .map(IntegrationWorker::poll)
            .unwrap_or_default();
        for event in integration_events {
            handle_integration_event(paths, &mut state, network.as_ref(), &local_device_id, event);
        }
        let plugin_results = plugin_worker
            .as_deref()
            .map(PluginWorker::poll)
            .unwrap_or_default();
        for finished in plugin_results {
            handle_plugin_finished(
                paths,
                &mut state,
                network.as_ref(),
                &local_device_id,
                finished,
            );
        }
        let plugin_options = plugin_worker
            .as_deref()
            .map(PluginWorker::poll_options)
            .unwrap_or_default();
        for finished in plugin_options {
            let (choices, error) = match finished.result {
                Ok(choices) => (choices, None),
                Err(error) => (Vec::new(), Some(error)),
            };
            send_message(
                network.as_ref(),
                &finished.requester,
                Message::OptionsResponse {
                    request_id: finished.request_id,
                    choices,
                    error,
                },
            );
        }
        poll_headless_plugin_status(&mut state, plugin_worker.as_deref());
        let plugin_status = plugin_worker
            .as_deref()
            .map(PluginWorker::poll_status)
            .unwrap_or_default();
        for finished in plugin_status {
            handle_headless_plugin_status_finished(
                &mut state,
                network.as_ref(),
                plugin_worker.as_deref(),
                finished,
            );
        }
        let update_events = update_worker
            .as_ref()
            .map(UpdateWorker::poll)
            .unwrap_or_default();
        for event in update_events {
            match event {
                UpdateEvent::Checked(Ok(Some(available))) if available.installable => {
                    if let Some(worker) = update_worker.as_ref() {
                        worker
                            .download(available.release)
                            .map_err(std::io::Error::other)?;
                    }
                }
                UpdateEvent::Checked(Ok(Some(available))) => {
                    state.status = available.reason.unwrap_or_else(|| {
                        format!("version {} is available", available.release.version)
                    });
                }
                UpdateEvent::Checked(Ok(None)) => {
                    log::info!("no newer release is available");
                }
                UpdateEvent::Checked(Err(error)) => {
                    log::warn!("update check failed: {error:#}");
                }
                UpdateEvent::Progress { received, total } => {
                    state.status = if total == 0 {
                        format!("Downloading update: {received} bytes")
                    } else {
                        format!("Downloading update: {received}/{total}")
                    };
                }
                UpdateEvent::Downloaded(Ok(prepared)) => {
                    log::info!("downloaded update {}", prepared.version());
                    if let Some(worker) = update_worker.as_ref() {
                        worker
                            .install(prepared, vec!["--headless".into()])
                            .map_err(std::io::Error::other)?;
                    }
                }
                UpdateEvent::Downloaded(Err(error)) => {
                    log::warn!("update download failed: {error:#}");
                }
                UpdateEvent::InstallStarted(Ok(())) => return Ok(()),
                UpdateEvent::InstallStarted(Err(error)) => {
                    log::warn!("update handoff failed: {error:#}");
                }
            }
        }
        if settings.role == Some(AppRole::Host)
            && Instant::now() >= state.next_integration_refresh
            && let Some(worker) = integration_worker.as_ref()
        {
            state.next_integration_refresh = Instant::now() + Duration::from_secs(30);
            for provider in [
                IntegrationProvider::Obs,
                IntegrationProvider::Spotify,
                IntegrationProvider::Twitch,
                IntegrationProvider::Discord,
            ] {
                if let Err(error) = worker.status(provider) {
                    state.status = format!("{provider:?}: {error}");
                }
            }
        }
        for id in registry.ids() {
            let Some(deck) = registry.get_mut(&id) else {
                continue;
            };
            if let Some(percent) = state.pending_brightness {
                deck.set_brightness(percent)?;
            }
            let key_count = deck.layout().key_count;
            for event in deck.poll_events(POLL_INTERVAL)? {
                if let DeckEvent::KeyDown(key) = event {
                    pressed_at.insert((id.clone(), key), Instant::now());
                }
                let long_press = if let DeckEvent::KeyUp(key) = event {
                    pressed_at
                        .remove(&(id.clone(), key))
                        .is_some_and(|pressed| pressed.elapsed() >= LONG_PRESS)
                        && key == 0
                } else {
                    false
                };
                if long_press
                    && network
                        .as_ref()
                        .is_some_and(|worker| worker.room().is_some())
                {
                    state.show_menu = !state.show_menu;
                    state.render_dirty = true;
                    continue;
                }
                if state.show_menu {
                    if matches!(event, DeckEvent::KeyDown(_)) {
                        handle_menu_event(deck, event, &mut state, &settings, paths)?;
                    }
                    continue;
                }
                if network
                    .as_ref()
                    .is_some_and(|worker| worker.room().is_none())
                    && settings.role != Some(AppRole::Host)
                {
                    if let DeckEvent::KeyDown(key) = event {
                        match state.pairing.press(key, key_count) {
                            PairingInput::Changed => state.render_dirty = true,
                            PairingInput::Ready(code) => {
                                if !join_started {
                                    network
                                        .as_ref()
                                        .ok_or("network worker is unavailable")?
                                        .join_with_code(&code)
                                        .map_err(std::io::Error::other)?;
                                    state.status = "Pairing".into();
                                    state.render_dirty = true;
                                    join_started = true;
                                }
                            }
                        }
                    }
                    continue;
                }
                forward_deck_event(
                    &id,
                    event,
                    settings.role.unwrap_or_default(),
                    &mut HeadlessDeckContext {
                        paths,
                        network: network.as_ref(),
                        action_worker: &action_worker,
                        local_device_id: &local_device_id,
                        state: &mut state,
                        touch_width: deck.touchstrip_size().map(|size| size.0),
                    },
                );
            }
            deck.tick(Instant::now())?;
            if state.render_dirty {
                render_deck(deck, &renderer, paths, &state, network.as_ref())?;
            }
        }
        state.pending_brightness = None;
        if state.render_dirty {
            state.render_dirty = false;
        }
        if state.restart_requested {
            return Err(std::io::Error::other("headless restart requested").into());
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_network_update(
    paths: &AppPaths,
    state: &mut HeadlessState,
    network: &mut Option<NetworkWorker>,
    update: NetworkUpdate,
    role: AppRole,
    action_worker: &ActionWorker,
    integration_worker: Option<&IntegrationWorker>,
    plugin_worker: Option<&PluginWorker>,
) {
    match update {
        NetworkUpdate::RoomReady(room) => {
            state.status = format!("Room {}", room.room_id);
            state.render_dirty = true;
        }
        NetworkUpdate::PairingReady { code, .. } => {
            state.host_code = Some(code);
            state.render_dirty = true;
        }
        NetworkUpdate::Error(error) => {
            state.status = error.clone();
            state.render_dirty = true;
            log::warn!("headless network error: {error}");
        }
        NetworkUpdate::Session(SessionEvent::Connected) => {
            state.status = "Transport connected".into();
            state.render_dirty = true;
        }
        NetworkUpdate::Session(SessionEvent::Joined) => {
            state.status = "Paired and online".into();
            state.render_dirty = true;
        }
        NetworkUpdate::Session(SessionEvent::Reconnecting(delay)) => {
            state.status = format!("Reconnecting in {delay:?}");
            state.render_dirty = true;
        }
        NetworkUpdate::Session(SessionEvent::Message { from, message }) => {
            handle_message(
                paths,
                state,
                network.as_ref(),
                action_worker,
                from,
                message,
                role,
                integration_worker,
                plugin_worker,
            );
        }
        NetworkUpdate::Session(SessionEvent::Asset { sha256, bytes }) => {
            if let Err(error) = save_asset(paths, state, &sha256, bytes.clone()) {
                state.status = error.clone();
                log::warn!("could not save headless asset {sha256}: {error}");
            } else if role == AppRole::Host {
                send_asset(network.as_ref(), "*", sha256, bytes);
            }
            state.render_dirty = true;
        }
        NetworkUpdate::Session(SessionEvent::Closed) => {
            state.status = "Offline".into();
            state.render_dirty = true;
        }
        NetworkUpdate::Session(SessionEvent::Error(error)) => {
            state.status = error.clone();
            state.render_dirty = true;
            log::warn!("headless session error: {error}");
        }
        NetworkUpdate::Session(SessionEvent::PresenceState(_))
        | NetworkUpdate::Session(SessionEvent::PresenceDiff(_)) => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_message(
    paths: &AppPaths,
    state: &mut HeadlessState,
    network: Option<&NetworkWorker>,
    action_worker: &ActionWorker,
    from: String,
    message: Message,
    role: AppRole,
    integration_worker: Option<&IntegrationWorker>,
    plugin_worker: Option<&PluginWorker>,
) {
    if role == AppRole::Host
        && !state.trusted_peers.contains(&from)
        && !matches!(&message, Message::Hello { .. })
    {
        log::warn!("headless ignored message from unapproved device {from}");
        return;
    }
    match message {
        Message::ConfigSnapshot { config, revision } => {
            state.config = config;
            state.active_page = state
                .config
                .active_profile()
                .map_or(PageId::nil(), |profile| profile.home);
            state.revision = revision;
            state.status = format!("Config revision {revision}");
            state.render_dirty = true;
            persist_config(paths, state);
            request_missing_assets(paths, state, network);
        }
        Message::ConfigPatch { changes, revision } => {
            if role == AppRole::Host {
                let scopes = match changes.iter().try_fold(Vec::new(), |mut scopes, change| {
                    scopes.extend(change_scopes(change)?);
                    Ok::<_, wsd_actions::PermissionError>(scopes)
                }) {
                    Ok(mut scopes) => {
                        scopes.sort();
                        scopes.dedup();
                        scopes
                    }
                    Err(error) => {
                        record_headless_audit(paths, state, format!("invalid scope: {error}"));
                        return;
                    }
                };
                if let Err((scope, status)) = authorize_headless_scopes(state, &from, &scopes) {
                    if status == PermissionStatus::Expired {
                        send_message(
                            network,
                            &from,
                            Message::PermissionExpired {
                                scope: scope.clone(),
                            },
                        );
                    }
                    queue_headless_permission(
                        paths,
                        state,
                        network,
                        &from,
                        scopes,
                        Some(HeadlessDeferred::ConfigPatch { changes, revision }),
                    );
                    return;
                }
            }
            match apply_config_changes(&mut state.config, changes) {
                Ok(report) if report.changed() => {
                    if role == AppRole::Host {
                        state.revision = state.revision.max(revision).saturating_add(1);
                        if let Some(network) = network
                            && let Err(error) = network.store_config(&state.config, state.revision)
                        {
                            log::warn!("could not store headless configuration: {error}");
                        }
                        send_message(
                            network,
                            "*",
                            Message::ConfigSnapshot {
                                config: state.config.clone(),
                                revision: state.revision,
                            },
                        );
                    } else {
                        state.revision = state.revision.max(revision);
                    }
                    state.status = format!("Config revision {revision}");
                    state.render_dirty = true;
                    persist_config(paths, state);
                    request_missing_assets(paths, state, network);
                }
                Ok(_) => {}
                Err(error) => log::warn!("headless rejected invalid config patch: {error}"),
            }
        }
        Message::Welcome {
            config_revision, ..
        } => {
            state.revision = state.revision.max(config_revision);
            state.status = format!("Paired, revision {config_revision}");
            state.pairing.reset();
            state.render_dirty = true;
        }
        Message::Reject { reason } => {
            state.status = format!("Rejected: {reason}");
            state.pairing.reset();
            state.render_dirty = true;
        }
        Message::Kick => {
            state.status = "Removed from room".into();
            state.render_dirty = true;
        }
        Message::AssetRequest { sha256 } => {
            if role == AppRole::User
                && let Some(bytes) = asset_bytes_by_sha(paths, state, &sha256)
            {
                send_asset(network, &from, sha256, bytes);
            }
        }
        Message::ActionResult {
            status, message, ..
        } => {
            state.status = match status {
                ActionResultStatus::Ok => message.unwrap_or_else(|| "Action ok".into()),
                ActionResultStatus::Error => message.unwrap_or_else(|| "Action failed".into()),
                ActionResultStatus::PermissionRequired => "Permission required".into(),
            };
            log::info!("headless action result: {}", state.status);
            state.render_dirty = true;
        }
        Message::RenderHint {
            profile_id,
            page_id,
            status,
        } if role != AppRole::Host => {
            if let Some(profile_id) = profile_id
                && state
                    .config
                    .profiles
                    .iter()
                    .any(|profile| profile.id == profile_id)
            {
                state.config.active_profile = profile_id;
            }
            if let Some(page_id) = page_id
                && state
                    .config
                    .active_profile()
                    .is_some_and(|profile| profile.page(page_id).is_some())
            {
                state.active_page = page_id;
            }
            if let Some(status) = status.first() {
                state.status = status.clone();
            }
            state.render_dirty = true;
        }
        Message::KeyEvent {
            deck_id,
            key,
            pressed,
            timestamp_ms,
        } if role == AppRole::Host => {
            log::info!(
                "headless host received key {key} {} from {deck_id} at {timestamp_ms}",
                if pressed { "down" } else { "up" }
            );
            let (origin, action, toggle_state) = prepare_headless_key_action(state, key);
            let held_id = (from.clone(), deck_id.clone(), key);
            let request_id = format!("{from}:{timestamp_ms}:{key}");
            if !pressed {
                if let Some(action) = state.held_key_actions.remove(&held_id)
                    && let Err(error) = action_worker.release(ActionJob {
                        request_id,
                        requester: from,
                        action,
                        origin,
                    })
                {
                    log::warn!("could not release held action: {error}");
                }
                return;
            }
            let Some(action) = action else {
                send_message(
                    network,
                    &from,
                    Message::ActionResult {
                        request_id,
                        status: ActionResultStatus::Error,
                        message: Some("no action is configured".into()),
                    },
                );
                return;
            };
            let scopes = match sensitive_scopes(&action) {
                Ok(scopes) => scopes,
                Err(error) => {
                    let message = error.to_string();
                    record_headless_audit(paths, state, format!("invalid action scope: {message}"));
                    send_message(
                        network,
                        &from,
                        Message::ActionResult {
                            request_id,
                            status: ActionResultStatus::Error,
                            message: Some(message),
                        },
                    );
                    return;
                }
            };
            if let Err((scope, status)) = authorize_headless_scopes(state, &from, &scopes) {
                if status == PermissionStatus::Expired {
                    send_message(
                        network,
                        &from,
                        Message::PermissionExpired {
                            scope: scope.clone(),
                        },
                    );
                }
                let request_id =
                    queue_headless_permission(paths, state, network, &from, scopes, None);
                send_message(
                    network,
                    &from,
                    Message::ActionResult {
                        request_id: format!("{from}:{timestamp_ms}:{key}"),
                        status: if request_id.is_some() {
                            ActionResultStatus::PermissionRequired
                        } else {
                            ActionResultStatus::Error
                        },
                        message: Some(if request_id.is_some() {
                            "admin approval required".into()
                        } else {
                            "no administrator is online".into()
                        }),
                    },
                );
                return;
            }
            record_headless_audit(
                paths,
                state,
                format!("authorized key input from {from} on {deck_id}:{key}"),
            );
            if let Some(toggle_state) = toggle_state {
                state
                    .pending_toggles
                    .insert(request_id.clone(), (origin.clone(), toggle_state));
            }
            let held_action = match action.clone() {
                action @ Action::Hotkey { hold: true, .. } => Some(action),
                _ => None,
            };
            if let Err(error) = action_worker.execute(ActionJob {
                request_id,
                requester: from.clone(),
                action,
                origin,
            }) {
                state
                    .pending_toggles
                    .remove(&format!("{from}:{timestamp_ms}:{key}"));
                state.status = error.clone();
                record_headless_audit(paths, state, format!("action dispatch failed: {error}"));
            } else if let Some(action) = held_action {
                state.held_key_actions.insert(held_id, action);
            }
        }
        Message::DialEvent {
            deck_id,
            dial,
            rotation,
            pressed,
            timestamp_ms,
        } if role == AppRole::Host => {
            let binding = state
                .config
                .active_profile()
                .and_then(|profile| profile.page(profile.home))
                .and_then(|page| page.dials.get(&dial))
                .cloned();
            let action = if pressed == Some(true) {
                binding.and_then(|dial| dial.press)
            } else if rotation.is_some_and(|delta| delta > 0) {
                binding.and_then(|dial| dial.turn_right)
            } else if rotation.is_some_and(|delta| delta < 0) {
                binding.and_then(|dial| dial.turn_left)
            } else {
                None
            };
            dispatch_headless_host_action(
                paths,
                state,
                network,
                action_worker,
                HeadlessActionRequest {
                    requester: from.clone(),
                    request_id: format!("{from}:{timestamp_ms}:dial:{dial}"),
                    description: format!("deck {deck_id} dial {dial}"),
                    action,
                    origin: ActionOrigin::Dial {
                        profile: state.config.active_profile,
                        page: state
                            .config
                            .active_profile()
                            .map_or(PageId::nil(), |profile| profile.home),
                        index: dial,
                    },
                    toggle_state: None,
                },
                true,
            );
        }
        Message::TouchEvent {
            deck_id,
            kind,
            x,
            y,
            end_x,
            timestamp_ms,
            ..
        } if role == AppRole::Host => {
            let touchstrip = state
                .config
                .active_profile()
                .and_then(|profile| profile.page(profile.home))
                .and_then(|page| page.touchstrip.clone());
            let action = match kind.as_str() {
                "swipe" if end_x.is_some_and(|end_x| end_x > x) => {
                    touchstrip.and_then(|strip| strip.swipe_right)
                }
                "swipe" if end_x.is_some_and(|end_x| end_x < x) => {
                    touchstrip.and_then(|strip| strip.swipe_left)
                }
                _ if kind.starts_with("tap") || kind.starts_with("long") => {
                    let segment = kind
                        .split_once(':')
                        .and_then(|(_, index)| index.parse::<usize>().ok())
                        .unwrap_or(0);
                    touchstrip
                        .and_then(|strip| strip.segments.get(segment).cloned())
                        .and_then(|segment| segment.tap)
                }
                _ => None,
            };
            dispatch_headless_host_action(
                paths,
                state,
                network,
                action_worker,
                HeadlessActionRequest {
                    requester: from.clone(),
                    request_id: format!("{from}:{timestamp_ms}:touch:{kind}"),
                    description: format!("deck {deck_id} touch {kind} at {x},{y}"),
                    action,
                    origin: ActionOrigin::Touch {
                        profile: state.config.active_profile,
                        page: state
                            .config
                            .active_profile()
                            .map_or(PageId::nil(), |profile| profile.home),
                    },
                    toggle_state: None,
                },
                true,
            );
        }
        Message::Hello {
            role: peer_role,
            device_name,
            app_version,
            ..
        } if role == AppRole::Host => {
            if state
                .config
                .acl
                .blocked
                .iter()
                .any(|device| device.as_str() == from)
            {
                send_message(
                    network,
                    &from,
                    Message::Reject {
                        reason: "blocked".into(),
                    },
                );
                return;
            }
            if peer_role == wsd_net::Role::Host || app_version != env!("CARGO_PKG_VERSION") {
                let reason = if peer_role == wsd_net::Role::Host {
                    "second host"
                } else {
                    "version"
                };
                send_message(
                    network,
                    &from,
                    Message::Reject {
                        reason: reason.into(),
                    },
                );
            } else {
                state.trusted_peers.insert(from.clone());
                if peer_role == wsd_net::Role::User {
                    state.trusted_users.insert(from.clone());
                }
                let is_admin = peer_role == wsd_net::Role::User
                    && state
                        .config
                        .acl
                        .admins
                        .iter()
                        .any(|admin| admin.as_str() == from);
                if is_admin {
                    state.trusted_admins.insert(from.clone());
                }
                send_message(
                    network,
                    &from,
                    Message::Welcome {
                        role: peer_role,
                        user_level: (peer_role == wsd_net::Role::User).then_some(if is_admin {
                            UserLevel::Admin
                        } else {
                            UserLevel::User
                        }),
                        config_revision: state.revision,
                    },
                );
                if peer_role == wsd_net::Role::User {
                    send_message(
                        network,
                        &from,
                        Message::PluginCatalog {
                            revision: 1,
                            plugins: remote_plugin_catalog(plugin_worker),
                        },
                    );
                }
                log::info!("headless host paired {device_name}");
            }
        }
        Message::PermissionDecision {
            request_id,
            decision,
        } if role == AppRole::Host => {
            process_headless_decision(paths, state, network, &from, &request_id, decision);
        }
        Message::OptionsRequest {
            request_id,
            target,
            settings,
            query,
        } if role == AppRole::Host => {
            handle_headless_options_request(
                paths,
                state,
                network,
                integration_worker,
                plugin_worker,
                from,
                request_id,
                target,
                settings,
                query,
            );
        }
        Message::ConfigSnapshotRequest if role == AppRole::Host => {
            send_message(
                network,
                &from,
                Message::ConfigSnapshot {
                    config: state.config.clone(),
                    revision: state.revision,
                },
            );
        }
        _ => {}
    }
}

fn authorize_headless_scopes(
    state: &mut HeadlessState,
    device_id: &str,
    scopes: &[String],
) -> Result<(), (String, PermissionStatus)> {
    let now = OffsetDateTime::now_utc();
    let device = DeviceId::from(device_id);
    let statuses = scopes
        .iter()
        .map(|scope| {
            (
                scope.clone(),
                permission_status(&state.config.acl, &device, scope, now),
            )
        })
        .collect::<Vec<_>>();
    if let Some(blocked) = statuses
        .iter()
        .find(|(_, status)| !matches!(status, PermissionStatus::Allowed(_)))
    {
        return Err(blocked.clone());
    }
    for (scope, status) in statuses {
        if status == PermissionStatus::Allowed(AclGrant::Once) {
            let _ = consume_once(&mut state.config.acl, &device, &scope);
        }
    }
    Ok(())
}

fn prepare_headless_key_action(
    state: &HeadlessState,
    key: u8,
) -> (ActionOrigin, Option<Action>, Option<usize>) {
    let origin = ActionOrigin::Key {
        profile: state.config.active_profile,
        page: state.active_page,
        index: key,
    };
    let Some(binding) = state
        .config
        .active_profile()
        .and_then(|profile| profile.page(state.active_page))
        .and_then(|page| page.keys.get(&key))
    else {
        return (origin, None, None);
    };
    if binding.action != Action::Toggle {
        return (origin, Some(binding.action.clone()), None);
    }
    if binding.states.is_empty() {
        return (origin, None, None);
    }
    let toggle_state =
        (state.toggle_states.get(&origin).copied().unwrap_or(0) + 1) % binding.states.len();
    (
        origin,
        binding
            .states
            .get(toggle_state)
            .map(|state| state.action.clone()),
        Some(toggle_state),
    )
}

fn dispatch_headless_host_action(
    paths: &AppPaths,
    state: &mut HeadlessState,
    network: Option<&NetworkWorker>,
    action_worker: &ActionWorker,
    request: HeadlessActionRequest,
    enforce_permissions: bool,
) -> bool {
    let HeadlessActionRequest {
        requester,
        request_id,
        description,
        action,
        origin,
        toggle_state,
    } = request;
    let Some(action) = action else {
        if enforce_permissions {
            send_message(
                network,
                &requester,
                Message::ActionResult {
                    request_id,
                    status: ActionResultStatus::Error,
                    message: Some("no action is configured".into()),
                },
            );
        }
        return false;
    };
    let scopes = match sensitive_scopes(&action) {
        Ok(scopes) => scopes,
        Err(error) => {
            let message = error.to_string();
            record_headless_audit(paths, state, format!("invalid action scope: {message}"));
            if enforce_permissions {
                send_message(
                    network,
                    &requester,
                    Message::ActionResult {
                        request_id,
                        status: ActionResultStatus::Error,
                        message: Some(message),
                    },
                );
            }
            return false;
        }
    };
    if enforce_permissions
        && let Err((scope, status)) = authorize_headless_scopes(state, &requester, &scopes)
    {
        if status == PermissionStatus::Expired {
            send_message(
                network,
                &requester,
                Message::PermissionExpired {
                    scope: scope.clone(),
                },
            );
        }
        let permission_id =
            queue_headless_permission(paths, state, network, &requester, scopes, None);
        send_message(
            network,
            &requester,
            Message::ActionResult {
                request_id,
                status: if permission_id.is_some() {
                    ActionResultStatus::PermissionRequired
                } else {
                    ActionResultStatus::Error
                },
                message: Some(if permission_id.is_some() {
                    "admin approval required".into()
                } else {
                    "no administrator is online".into()
                }),
            },
        );
        return false;
    }
    if let Some(toggle_state) = toggle_state {
        state
            .pending_toggles
            .insert(request_id.clone(), (origin.clone(), toggle_state));
    }
    record_headless_audit(
        paths,
        state,
        format!("authorized action from {requester}: {description}"),
    );
    if let Err(error) = action_worker.execute(ActionJob {
        request_id: request_id.clone(),
        requester: requester.clone(),
        action,
        origin,
    }) {
        state.pending_toggles.remove(&request_id);
        record_headless_audit(paths, state, format!("action dispatch failed: {error}"));
        if enforce_permissions {
            send_message(
                network,
                &requester,
                Message::ActionResult {
                    request_id,
                    status: ActionResultStatus::Error,
                    message: Some(error),
                },
            );
        }
        return false;
    }
    true
}

fn handle_headless_action_finished(
    paths: &AppPaths,
    state: &mut HeadlessState,
    network: Option<&NetworkWorker>,
    local_device_id: &str,
    integration_worker: Option<&IntegrationWorker>,
    plugin_worker: Option<&PluginWorker>,
    finished: ActionFinished,
) {
    let mut message: String;
    let status = match finished.result {
        Ok(report) => {
            message = report.message();
            if message.is_empty() {
                message = "action completed".into();
            }
            let mut integration_requests = Vec::new();
            let mut plugin_requests = Vec::new();
            for outcome in report.outcomes {
                match outcome {
                    ActionOutcome::Completed(_) => {}
                    ActionOutcome::OpenPage(page) => {
                        if state
                            .config
                            .active_profile()
                            .is_some_and(|profile| profile.page(page).is_some())
                        {
                            state.active_page = page;
                            state.render_dirty = true;
                        } else {
                            message = "page does not exist".into();
                        }
                    }
                    ActionOutcome::SwitchProfile(profile) => {
                        if let Some(new_profile) = state
                            .config
                            .profiles
                            .iter()
                            .find(|candidate| candidate.id == profile)
                        {
                            state.config.active_profile = profile;
                            state.active_page = new_profile.home;
                            state.render_dirty = true;
                            persist_config(paths, state);
                        } else {
                            message = "profile does not exist".into();
                        }
                    }
                    ActionOutcome::Toggle => {
                        let state_count = match &finished.origin {
                            ActionOrigin::Key {
                                profile,
                                page,
                                index,
                            } => state
                                .config
                                .profiles
                                .iter()
                                .find(|candidate| candidate.id == *profile)
                                .and_then(|profile| profile.page(*page))
                                .and_then(|page| page.keys.get(index))
                                .map_or(1, |key| key.states.len().max(1)),
                            _ => 1,
                        };
                        let next = (state
                            .toggle_states
                            .get(&finished.origin)
                            .copied()
                            .unwrap_or(0)
                            + 1)
                            % state_count;
                        state.toggle_states.insert(finished.origin.clone(), next);
                        state.render_dirty = true;
                    }
                    ActionOutcome::Display { command } => {
                        let display = crate::display::apply(
                            &mut state.display_states,
                            finished.origin.clone(),
                            command,
                            Instant::now(),
                        );
                        if message == "action completed" {
                            message = display;
                        } else {
                            message.push_str("; ");
                            message.push_str(&display);
                        }
                        state.render_dirty = true;
                    }
                    ActionOutcome::SetDeckBrightness(percent) => {
                        state.pending_brightness = Some(percent);
                        state.render_dirty = true;
                    }
                    ActionOutcome::Integration {
                        provider,
                        operation,
                    } => integration_requests.push((provider, operation)),
                    ActionOutcome::Plugin {
                        plugin_id,
                        action_id,
                        settings,
                    } => plugin_requests.push((plugin_id, action_id, settings)),
                }
            }
            if let Some((origin, toggle_state)) = state.pending_toggles.remove(&finished.request_id)
            {
                state.toggle_states.insert(origin, toggle_state);
                state.render_dirty = true;
            }
            record_headless_audit(
                paths,
                state,
                format!("action completed for {}: {message}", finished.requester),
            );
            if !integration_requests.is_empty() || !plugin_requests.is_empty() {
                let has_integration_requests = !integration_requests.is_empty();
                let has_plugin_requests = !plugin_requests.is_empty();
                let mut pending = PendingHeadlessIntegration {
                    remaining: 0,
                    requester: finished.requester.clone(),
                    messages: vec![message.clone()],
                    failed: false,
                };
                if let Some(worker) = integration_worker {
                    for (provider, operation) in integration_requests {
                        match worker.execute(IntegrationJob {
                            request_id: finished.request_id.clone(),
                            requester: finished.requester.clone(),
                            provider,
                            operation,
                        }) {
                            Ok(()) => pending.remaining += 1,
                            Err(error) => {
                                pending.failed = true;
                                pending.messages.push(error);
                            }
                        }
                    }
                } else if has_integration_requests {
                    pending.failed = true;
                    pending
                        .messages
                        .push("integration worker is unavailable".into());
                }
                if let Some(worker) = plugin_worker {
                    for (plugin_id, action_id, settings) in plugin_requests {
                        match worker.execute(PluginJob {
                            request_id: finished.request_id.clone(),
                            requester: finished.requester.clone(),
                            plugin_id,
                            action_id,
                            settings,
                        }) {
                            Ok(()) => pending.remaining += 1,
                            Err(error) => {
                                pending.failed = true;
                                pending.messages.push(error);
                            }
                        }
                    }
                } else if has_plugin_requests {
                    pending.failed = true;
                    pending.messages.push("plugin worker is unavailable".into());
                }
                if pending.remaining > 0 {
                    state
                        .pending_integrations
                        .insert(finished.request_id.clone(), pending);
                    return;
                }
                message = pending.messages.join("; ");
                if pending.failed {
                    ActionResultStatus::Error
                } else {
                    ActionResultStatus::Ok
                }
            } else {
                ActionResultStatus::Ok
            }
        }
        Err(error) => {
            state.pending_toggles.remove(&finished.request_id);
            message = error.clone();
            record_headless_audit(
                paths,
                state,
                format!("action failed for {}: {error}", finished.requester),
            );
            ActionResultStatus::Error
        }
    };
    state.status = message.clone();
    state.render_dirty = true;
    if status == ActionResultStatus::Ok {
        send_message(
            network,
            "*",
            Message::RenderHint {
                profile_id: Some(state.config.active_profile),
                page_id: Some(state.active_page),
                status: vec![message.clone()],
            },
        );
    }
    if finished.requester != local_device_id {
        send_message(
            network,
            &finished.requester,
            Message::ActionResult {
                request_id: finished.request_id,
                status,
                message: Some(message),
            },
        );
    }
}

fn handle_plugin_finished(
    paths: &AppPaths,
    state: &mut HeadlessState,
    network: Option<&NetworkWorker>,
    local_device_id: &str,
    finished: PluginFinished,
) {
    let Some(mut pending) = state.pending_integrations.remove(&finished.request_id) else {
        log::warn!(
            "plugin result without pending action: {}",
            finished.request_id
        );
        return;
    };
    match finished.result {
        Ok(result) => pending.messages.push(result),
        Err(error) => {
            pending.failed = true;
            pending.messages.push(error);
        }
    }
    pending.remaining = pending.remaining.saturating_sub(1);
    if pending.remaining > 0 {
        state
            .pending_integrations
            .insert(finished.request_id, pending);
        return;
    }
    let message = pending.messages.join("; ");
    let status = if pending.failed {
        ActionResultStatus::Error
    } else {
        ActionResultStatus::Ok
    };
    record_headless_audit(paths, state, format!("plugin action: {message}"));
    state.status = message.clone();
    state.render_dirty = true;
    if status == ActionResultStatus::Ok {
        send_message(
            network,
            "*",
            Message::RenderHint {
                profile_id: Some(state.config.active_profile),
                page_id: Some(state.active_page),
                status: vec![message.clone()],
            },
        );
    }
    if pending.requester != local_device_id {
        send_message(
            network,
            &pending.requester,
            Message::ActionResult {
                request_id: finished.request_id,
                status,
                message: Some(message),
            },
        );
    }
}

fn poll_headless_plugin_status(state: &mut HeadlessState, worker: Option<&PluginWorker>) {
    let targets = visible_headless_plugin_status_targets(state, worker);
    let visible = targets
        .iter()
        .map(|target| target.key.clone())
        .collect::<BTreeSet<_>>();
    state
        .plugin_status_next
        .retain(|key, _| visible.contains(key));
    let removed_status = state
        .plugin_status_last
        .iter()
        .filter(|(key, _)| !visible.contains(*key))
        .map(|(_, status)| status.clone())
        .collect::<BTreeSet<_>>();
    state
        .plugin_status_last
        .retain(|key, _| visible.contains(key));
    if removed_status.contains(&state.status) {
        state.status = "Ready".into();
        state.render_dirty = true;
    }
    let pending = state
        .plugin_status_pending
        .values()
        .map(|target| target.key.clone())
        .collect::<BTreeSet<_>>();
    let Some(worker) = worker else {
        return;
    };
    let now = Instant::now();
    for target in targets {
        if pending.contains(&target.key)
            || state
                .plugin_status_next
                .get(&target.key)
                .is_some_and(|next| now < *next)
        {
            continue;
        }
        let request_id = uuid::Uuid::new_v4().to_string();
        match worker.status(PluginStatusJob {
            request_id: request_id.clone(),
            plugin_id: target.plugin_id.clone(),
            action_id: target.action_id.clone(),
            settings: target.settings.clone(),
        }) {
            Ok(()) => {
                state
                    .plugin_status_next
                    .insert(target.key.clone(), now + target.interval);
                state.plugin_status_pending.insert(request_id, target);
            }
            Err(error) => {
                state.plugin_status_next.insert(
                    target.key.clone(),
                    now + target.interval.max(Duration::from_secs(30)),
                );
                if state
                    .plugin_status_errors
                    .get(&target.key)
                    .is_none_or(|last| now.duration_since(*last) >= Duration::from_secs(30))
                {
                    log::warn!(
                        "plugin status {}.{}: {error}",
                        target.plugin_id,
                        target.action_id
                    );
                    state.plugin_status_errors.insert(target.key, now);
                }
            }
        }
    }
}

fn handle_headless_plugin_status_finished(
    state: &mut HeadlessState,
    network: Option<&NetworkWorker>,
    worker: Option<&PluginWorker>,
    finished: PluginStatusFinished,
) {
    let Some(target) = state.plugin_status_pending.remove(&finished.request_id) else {
        return;
    };
    if !visible_headless_plugin_status_targets(state, worker)
        .iter()
        .any(|visible| visible.key == target.key)
    {
        return;
    }
    let now = Instant::now();
    match finished.result {
        Ok(status) if !status.trim().is_empty() => {
            state.plugin_status_errors.remove(&target.key);
            state
                .plugin_status_next
                .insert(target.key.clone(), now + target.interval);
            let value = format!(
                "plugin {}.{}: {}",
                target.plugin_id,
                target.action_id,
                status.trim()
            );
            if state.plugin_status_last.get(&target.key) != Some(&value) {
                state.plugin_status_last.insert(target.key, value.clone());
                state.status = value.clone();
                state.render_dirty = true;
                send_message(
                    network,
                    "*",
                    Message::RenderHint {
                        profile_id: Some(state.config.active_profile),
                        page_id: Some(state.active_page),
                        status: vec![value],
                    },
                );
            }
        }
        Ok(_) => {
            state.plugin_status_errors.remove(&target.key);
            state
                .plugin_status_next
                .insert(target.key.clone(), now + target.interval);
            if state
                .plugin_status_last
                .remove(&target.key)
                .is_some_and(|previous| state.status == previous)
            {
                state.status = "Ready".into();
            }
            state.render_dirty = true;
        }
        Err(error) => {
            state.plugin_status_next.insert(
                target.key.clone(),
                now + target.interval.max(Duration::from_secs(30)),
            );
            if state
                .plugin_status_errors
                .get(&target.key)
                .is_none_or(|last| now.duration_since(*last) >= Duration::from_secs(30))
            {
                log::warn!(
                    "plugin status {}.{}: {error}",
                    target.plugin_id,
                    target.action_id
                );
                state.plugin_status_errors.insert(target.key, now);
            }
        }
    }
}

fn visible_headless_plugin_status_targets(
    state: &HeadlessState,
    worker: Option<&PluginWorker>,
) -> Vec<HeadlessPluginStatusTarget> {
    let Some(page) = state
        .config
        .active_profile()
        .and_then(|profile| profile.page(state.active_page))
    else {
        return Vec::new();
    };
    let Some(worker) = worker else {
        return Vec::new();
    };
    let mut actions = BTreeMap::new();
    for (index, key) in &page.keys {
        let origin = ActionOrigin::Key {
            profile: state.config.active_profile,
            page: state.active_page,
            index: *index,
        };
        let action = if key.action == Action::Toggle {
            state
                .toggle_states
                .get(&origin)
                .and_then(|state| key.states.get(*state))
                .map(|state| &state.action)
        } else {
            Some(&key.action)
        };
        crate::app::collect_plugin_actions(action, &mut actions);
    }
    for dial in page.dials.values() {
        crate::app::collect_plugin_actions(dial.turn_left.as_ref(), &mut actions);
        crate::app::collect_plugin_actions(dial.turn_right.as_ref(), &mut actions);
        crate::app::collect_plugin_actions(dial.press.as_ref(), &mut actions);
    }
    if let Some(strip) = &page.touchstrip {
        crate::app::collect_plugin_actions(strip.swipe_left.as_ref(), &mut actions);
        crate::app::collect_plugin_actions(strip.swipe_right.as_ref(), &mut actions);
        for segment in &strip.segments {
            crate::app::collect_plugin_actions(segment.tap.as_ref(), &mut actions);
        }
    }
    actions
        .into_iter()
        .filter_map(|(key, (plugin_id, action_id, settings))| {
            let descriptor = worker
                .descriptors()
                .iter()
                .find(|plugin| plugin.id == plugin_id)?;
            descriptor
                .actions
                .iter()
                .any(|action| action.id == action_id)
                .then_some(())?;
            let interval = descriptor.status_interval_ms?;
            Some(HeadlessPluginStatusTarget {
                key,
                plugin_id,
                action_id,
                settings,
                interval: Duration::from_millis(interval).min(Duration::from_secs(24 * 60 * 60)),
            })
        })
        .collect()
}

fn handle_integration_event(
    paths: &AppPaths,
    state: &mut HeadlessState,
    network: Option<&NetworkWorker>,
    local_device_id: &str,
    event: IntegrationEvent,
) {
    match event {
        IntegrationEvent::Connected(provider, message)
        | IntegrationEvent::Status(provider, message) => {
            state.status = format!("{provider:?}: {message}");
            state.render_dirty = true;
            send_message(
                network,
                "*",
                Message::RenderHint {
                    profile_id: Some(state.config.active_profile),
                    page_id: Some(state.active_page),
                    status: vec![state.status.clone()],
                },
            );
        }
        IntegrationEvent::Error(_, error) => {
            state.status = error;
            state.render_dirty = true;
        }
        IntegrationEvent::Waiting(provider, message) => {
            log::info!("{provider:?}: {message}");
        }
        IntegrationEvent::Forgotten(provider) => {
            log::info!("{provider:?}: saved credentials removed");
        }
        IntegrationEvent::Finished(finished) => {
            let Some(mut pending) = state.pending_integrations.remove(&finished.request_id) else {
                log::warn!(
                    "integration result without pending action: {}",
                    finished.request_id
                );
                return;
            };
            match finished.result {
                Ok(result) => {
                    pending.messages.push(result.message);
                    if let Some(status) = result.status.first() {
                        pending.messages.push(status.clone());
                        state.status = status.clone();
                    }
                }
                Err(error) => {
                    pending.failed = true;
                    pending.messages.push(error);
                }
            }
            pending.remaining = pending.remaining.saturating_sub(1);
            if pending.remaining > 0 {
                state
                    .pending_integrations
                    .insert(finished.request_id, pending);
                return;
            }
            let message = pending.messages.join("; ");
            let status = if pending.failed {
                ActionResultStatus::Error
            } else {
                ActionResultStatus::Ok
            };
            record_headless_audit(paths, state, format!("integration action: {message}"));
            state.status = message.clone();
            state.render_dirty = true;
            if status == ActionResultStatus::Ok {
                send_message(
                    network,
                    "*",
                    Message::RenderHint {
                        profile_id: Some(state.config.active_profile),
                        page_id: Some(state.active_page),
                        status: vec![message.clone()],
                    },
                );
            }
            if pending.requester != local_device_id {
                send_message(
                    network,
                    &pending.requester,
                    Message::ActionResult {
                        request_id: finished.request_id,
                        status,
                        message: Some(message),
                    },
                );
            }
        }
        IntegrationEvent::Options(finished) => {
            if finished.requester == local_device_id {
                log::warn!("headless host received an unexpected local option result");
                return;
            }
            let (choices, error) = match finished.result {
                Ok(choices) => (choices, None),
                Err(error) => (Vec::new(), Some(error)),
            };
            send_message(
                network,
                &finished.requester,
                Message::OptionsResponse {
                    request_id: finished.request_id,
                    choices,
                    error,
                },
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_headless_options_request(
    paths: &AppPaths,
    state: &mut HeadlessState,
    network: Option<&NetworkWorker>,
    integration_worker: Option<&IntegrationWorker>,
    plugin_worker: Option<&PluginWorker>,
    requester: String,
    request_id: String,
    target: OptionsTarget,
    settings: serde_json::Value,
    query: String,
) {
    let error = if !state.trusted_users.contains(&requester) {
        Some("only approved users can request options")
    } else if !allow_headless_option_request(state, &requester) {
        Some("too many option requests")
    } else {
        None
    };
    if let Some(error) = error {
        send_message(
            network,
            &requester,
            Message::OptionsResponse {
                request_id,
                choices: Vec::new(),
                error: Some(error.into()),
            },
        );
        return;
    }
    match target {
        OptionsTarget::Integration { source } => {
            let error = integration_worker
                .ok_or_else(|| "integration worker unavailable".to_owned())
                .and_then(|worker| {
                    worker.list_options(OptionsJob {
                        request_id: request_id.clone(),
                        requester: requester.clone(),
                        source,
                        settings,
                        query,
                    })
                })
                .err();
            if let Some(error) = error {
                send_message(
                    network,
                    &requester,
                    Message::OptionsResponse {
                        request_id,
                        choices: Vec::new(),
                        error: Some(error),
                    },
                );
            }
        }
        OptionsTarget::Plugin {
            plugin_id,
            action_id,
            field,
        } => {
            let authorization = (|| {
                let worker = plugin_worker.ok_or_else(|| "plugin worker unavailable".to_owned())?;
                plugin_options_scopes(
                    &state.config,
                    worker.descriptors(),
                    &plugin_id,
                    &action_id,
                    &field,
                    &settings,
                )
            })();
            let scopes = match authorization {
                Ok(scopes) => scopes,
                Err(error) => {
                    send_message(
                        network,
                        &requester,
                        Message::OptionsResponse {
                            request_id,
                            choices: Vec::new(),
                            error: Some(error),
                        },
                    );
                    return;
                }
            };
            if let Err((scope, status)) =
                authorize_durable_option_scopes(&state.config.acl, &requester, &scopes)
            {
                if status == PermissionStatus::Expired {
                    send_message(
                        network,
                        &requester,
                        Message::PermissionExpired {
                            scope: scope.clone(),
                        },
                    );
                }
                let error = plugin_options_permission_error(&status);
                let detail = if plugin_options_permission_can_be_requested(&status) {
                    match queue_headless_permission(paths, state, network, &requester, scopes, None)
                    {
                        Some(permission_id) => {
                            format!("{error} ({permission_id})")
                        }
                        None => format!("{error}; no administrator is online"),
                    }
                } else {
                    error.to_owned()
                };
                send_message(
                    network,
                    &requester,
                    Message::OptionsResponse {
                        request_id,
                        choices: Vec::new(),
                        error: Some(detail),
                    },
                );
                return;
            }
            let error = plugin_worker.and_then(|worker| {
                worker
                    .list_options(PluginOptionsJob {
                        request_id: request_id.clone(),
                        requester: requester.clone(),
                        plugin_id,
                        action_id,
                        field,
                        settings,
                        query,
                    })
                    .err()
            });
            if let Some(error) = error {
                send_message(
                    network,
                    &requester,
                    Message::OptionsResponse {
                        request_id,
                        choices: Vec::new(),
                        error: Some(error),
                    },
                );
            }
        }
    }
}

fn allow_headless_option_request(state: &mut HeadlessState, requester: &str) -> bool {
    let now = Instant::now();
    let recent = state
        .option_rate_limits
        .entry(requester.to_owned())
        .or_default();
    while recent
        .front()
        .is_some_and(|request| now.duration_since(*request) >= Duration::from_secs(1))
    {
        recent.pop_front();
    }
    if recent.len() >= 5 {
        return false;
    }
    recent.push_back(now);
    true
}

fn queue_headless_permission(
    paths: &AppPaths,
    state: &mut HeadlessState,
    network: Option<&NetworkWorker>,
    requester: &str,
    scopes: Vec<String>,
    deferred: Option<HeadlessDeferred>,
) -> Option<String> {
    if state.trusted_admins.is_empty() {
        let request_id = uuid::Uuid::new_v4().to_string();
        send_message(
            network,
            requester,
            Message::PermissionDenied {
                request_id,
                reason: "no administrator is online".into(),
            },
        );
        record_headless_audit(
            paths,
            state,
            format!(
                "denied permission for {requester}: no administrator online ({})",
                scopes.join(", ")
            ),
        );
        return None;
    }
    if let Some((request_id, pending)) = state
        .pending_permissions
        .iter_mut()
        .find(|(_, pending)| pending.requester == requester && pending.scopes == scopes)
    {
        pending.received_at = Instant::now();
        if deferred.is_some() {
            pending.deferred = deferred;
        }
        return Some(request_id.clone());
    }
    let request_id = uuid::Uuid::new_v4().to_string();
    state.pending_permissions.insert(
        request_id.clone(),
        HeadlessPendingPermission {
            requester: requester.to_owned(),
            scopes: scopes.clone(),
            received_at: Instant::now(),
            deferred,
        },
    );
    send_message(
        network,
        "*",
        Message::PermissionRequest {
            request_id: request_id.clone(),
            scope: scopes.join("\n"),
            description: format!("Headless host permission for {}", scopes.join(", ")),
        },
    );
    record_headless_audit(
        paths,
        state,
        format!(
            "requested admin permission for {requester}: {}",
            scopes.join(", ")
        ),
    );
    Some(request_id)
}

fn process_headless_decision(
    paths: &AppPaths,
    state: &mut HeadlessState,
    network: Option<&NetworkWorker>,
    decider: &str,
    request_id: &str,
    decision: PermissionDecision,
) {
    if !state.trusted_admins.contains(decider) {
        record_headless_audit(
            paths,
            state,
            format!("rejected permission decision from non-admin {decider}"),
        );
        return;
    }
    let Some(pending) = state.pending_permissions.get(request_id).cloned() else {
        return;
    };
    if decision == PermissionDecision::Deny {
        state.pending_permissions.remove(request_id);
        send_message(
            network,
            &pending.requester,
            Message::PermissionDenied {
                request_id: request_id.into(),
                reason: "administrator denied".into(),
            },
        );
        record_headless_audit(
            paths,
            state,
            format!(
                "admin {decider} denied permission for {}",
                pending.requester
            ),
        );
        return;
    }
    let (grant, expires_at) = match decision {
        PermissionDecision::Once => (AclGrant::Once, None),
        PermissionDecision::Timed { expires_in_seconds } => {
            if !(1..=86_400).contains(&expires_in_seconds) {
                return;
            }
            (
                AclGrant::Timed,
                Some(
                    OffsetDateTime::now_utc() + time::Duration::seconds(expires_in_seconds as i64),
                ),
            )
        }
        PermissionDecision::Permanent => (AclGrant::Permanent, None),
        PermissionDecision::Deny => unreachable!(),
    };
    let identity = match DeviceIdentity::load(&paths.identity_file()) {
        Ok(identity) => identity,
        Err(error) => {
            record_headless_audit(paths, state, format!("ACL signing failed: {error}"));
            return;
        }
    };
    let mut entries = Vec::with_capacity(pending.scopes.len());
    for scope in &pending.scopes {
        let mut entry = AclEntry {
            device: DeviceId::from(pending.requester.clone()),
            scope: scope.clone(),
            grant,
            expires_at,
            ..AclEntry::default()
        };
        if let Err(error) = sign_acl_entry(&identity, &mut entry) {
            record_headless_audit(paths, state, format!("ACL signing failed: {error}"));
            return;
        }
        entries.push(entry);
    }
    for entry in entries {
        state
            .config
            .acl
            .entries
            .retain(|existing| existing.device != entry.device || existing.scope != entry.scope);
        state.config.acl.entries.push(entry);
    }
    state.pending_permissions.remove(request_id);
    if let Some(HeadlessDeferred::ConfigPatch { changes, revision }) = pending.deferred.as_ref()
        && let Ok(()) = authorize_headless_scopes(state, &pending.requester, &pending.scopes)
    {
        match apply_config_changes(&mut state.config, changes.clone()) {
            Ok(report) if report.changed() => {
                state.revision = state.revision.max(*revision).saturating_add(1);
                persist_config(paths, state);
                if let Some(network) = network
                    && let Err(error) = network.store_config(&state.config, state.revision)
                {
                    log::warn!("could not store headless configuration: {error}");
                }
                send_message(
                    network,
                    "*",
                    Message::ConfigSnapshot {
                        config: state.config.clone(),
                        revision: state.revision,
                    },
                );
                state.render_dirty = true;
            }
            Ok(_) => {}
            Err(error) => {
                record_headless_audit(paths, state, format!("config patch failed: {error}"));
                return;
            }
        }
    }
    persist_config(paths, state);
    send_message(
        network,
        "*",
        Message::AclUpdate {
            entries: state.config.acl.entries.clone(),
        },
    );
    for scope in &pending.scopes {
        send_message(
            network,
            &pending.requester,
            Message::PermissionGranted {
                request_id: request_id.into(),
                scope: scope.clone(),
            },
        );
    }
    record_headless_audit(
        paths,
        state,
        format!(
            "admin {decider} granted {grant:?} to {}: {}",
            pending.requester,
            pending.scopes.join(", ")
        ),
    );
}

fn expire_headless_permissions(
    paths: &AppPaths,
    state: &mut HeadlessState,
    network: Option<&NetworkWorker>,
    role: AppRole,
) {
    let expired_requests = state
        .pending_permissions
        .iter()
        .filter_map(|(request_id, pending)| {
            (pending.received_at.elapsed() >= Duration::from_secs(120))
                .then_some(request_id.clone())
        })
        .collect::<Vec<_>>();
    for request_id in expired_requests {
        if let Some(pending) = state.pending_permissions.remove(&request_id) {
            send_message(
                network,
                &pending.requester,
                Message::PermissionDenied {
                    request_id,
                    reason: "permission request expired".into(),
                },
            );
            record_headless_audit(
                paths,
                state,
                format!("permission request expired for {}", pending.requester),
            );
        }
    }
    if role != AppRole::Host {
        return;
    }
    let expired = remove_expired(&mut state.config.acl, OffsetDateTime::now_utc());
    if expired.is_empty() {
        return;
    }
    for entry in &expired {
        send_message(
            network,
            entry.device.as_str(),
            Message::PermissionExpired {
                scope: entry.scope.clone(),
            },
        );
        record_headless_audit(
            paths,
            state,
            format!(
                "permission expired for {}: {}",
                entry.device.as_str(),
                entry.scope
            ),
        );
    }
    persist_config(paths, state);
    send_message(
        network,
        "*",
        Message::AclUpdate {
            entries: state.config.acl.entries.clone(),
        },
    );
}

fn record_headless_audit(paths: &AppPaths, state: &mut HeadlessState, event: impl Into<String>) {
    state.audit_log.push_back(format!(
        "{} | {}",
        OffsetDateTime::now_utc().unix_timestamp(),
        event.into()
    ));
    while state.audit_log.len() > 2_000 {
        state.audit_log.pop_front();
    }
    let mut bytes = state
        .audit_log
        .iter()
        .cloned()
        .collect::<Vec<_>>()
        .join("\n")
        .into_bytes();
    bytes.push(b'\n');
    if let Err(error) = fastframe_file::write(&paths.audit_file(), bytes) {
        log::warn!("could not write headless audit log: {error}");
    }
}

fn render_deck(
    deck: &mut impl DeckDevice,
    renderer: &Renderer,
    paths: &AppPaths,
    state: &HeadlessState,
    network: Option<&NetworkWorker>,
) -> Result<(), Box<dyn std::error::Error>> {
    let layout = deck.layout().clone();
    let Some((width, height)) = layout.image_size else {
        return Ok(());
    };
    if network.is_some_and(|worker| worker.room().is_none()) && state.host_code.is_none() {
        render_pairing_keys(deck, renderer, width, height, &state.pairing)?;
        return Ok(());
    }
    if let Some(code) = state.host_code.as_ref() {
        render_status_keys(deck, renderer, width, height, "Pair", Status::Waiting, code)?;
        return Ok(());
    }
    if state.show_menu {
        render_menu(deck, renderer, width, height)?;
        return Ok(());
    }
    let Some(profile) = state.config.active_profile() else {
        render_status_keys(
            deck,
            renderer,
            width,
            height,
            "Status",
            headless_status(&state.status),
            &state.status,
        )?;
        return Ok(());
    };
    let page = profile
        .page(state.active_page)
        .or_else(|| profile.page(profile.home))
        .or_else(|| profile.pages.first())
        .cloned();
    for key in 0..layout.key_count {
        let Some(page) = page.as_ref().and_then(|page| page.keys.get(&key)) else {
            deck.clear_key(key)?;
            continue;
        };
        let origin = ActionOrigin::Key {
            profile: state.config.active_profile,
            page: state.active_page,
            index: key,
        };
        let mut appearance = state
            .toggle_states
            .get(&origin)
            .and_then(|index| page.states.get(*index))
            .map_or(&page.appearance, |state| &state.appearance)
            .clone();
        if let Some(display) = state.display_states.get(&origin) {
            appearance.live_status = Some(display.text(Instant::now()));
        }
        if key == 0 && is_integration_status(&state.status) {
            appearance.live_status = Some(state.status.clone());
        }
        let runtime_action = if page.action == Action::Toggle {
            state
                .toggle_states
                .get(&origin)
                .and_then(|index| page.states.get(*index))
                .map(|state| &state.action)
        } else {
            Some(&page.action)
        };
        if let Some(status) =
            crate::app::plugin_status_for_action(runtime_action, &state.plugin_status_last)
        {
            appearance.live_status = Some(status);
        }
        let bytes = appearance
            .image
            .as_ref()
            .and_then(|asset| asset_bytes(paths, asset));
        let media = bytes.as_deref().map(|bytes| {
            if appearance
                .image
                .as_ref()
                .and_then(|asset| asset.media_type.as_deref())
                == Some("image/gif")
            {
                KeyMedia::Gif(bytes)
            } else {
                KeyMedia::Raster(bytes)
            }
        });
        render_key(deck, renderer, key, width, height, &appearance, media)?;
    }
    if let Some((touch_width, touch_height)) = deck.touchstrip_size() {
        match page.as_ref().and_then(|page| page.touchstrip.as_ref()) {
            Some(touchstrip) if !touchstrip.segments.is_empty() => {
                let media_bytes = touchstrip
                    .segments
                    .iter()
                    .map(|segment| {
                        segment
                            .appearance
                            .image
                            .as_ref()
                            .and_then(|asset| asset_bytes(paths, asset))
                    })
                    .collect::<Vec<_>>();
                let segments = touchstrip
                    .segments
                    .iter()
                    .zip(media_bytes.iter())
                    .map(|(segment, bytes)| {
                        let media = bytes.as_deref().map(|bytes| {
                            if segment
                                .appearance
                                .image
                                .as_ref()
                                .and_then(|asset| asset.media_type.as_deref())
                                == Some("image/gif")
                            {
                                KeyMedia::Gif(bytes)
                            } else {
                                KeyMedia::Raster(bytes)
                            }
                        });
                        (&segment.appearance, media)
                    })
                    .collect::<Vec<_>>();
                let frame = renderer.render_touchstrip(touch_width, touch_height, &segments)?;
                deck.set_touchstrip(frame)?;
            }
            _ => deck.clear_touchstrip()?,
        }
    }
    Ok(())
}

fn is_integration_status(status: &str) -> bool {
    let status = status.trim().to_ascii_lowercase();
    ["obs", "spotify", "twitch", "discord", "plugin "]
        .iter()
        .any(|provider| status.starts_with(provider))
}

/// The GUI's dark palette, so the deck and the window share one status
/// language. Status color tints only icons and headings; long text stays
/// white on the dark key for physical readability.
fn deck_color(tone: Tone) -> wsd_core::Color {
    let palette = Palette::for_preference(ThemePreference::Dark, true);
    let color = match tone {
        Tone::Neutral => palette.text,
        tone => palette.tone(tone),
    };
    wsd_core::Color {
        r: color.r(),
        g: color.g(),
        b: color.b(),
        a: 255,
    }
}

/// Deck-renderable Lucide icon for the shared status vocabulary.
fn deck_status_icon(status: Status) -> &'static str {
    match status {
        Status::Connected => "circle-check",
        Status::Waiting => "clock",
        Status::Error => "circle-alert",
        Status::Locked => "lock",
        Status::Unknown | Status::Neutral => "info",
    }
}

/// Maps free-form headless status text onto the GUI's status vocabulary.
fn headless_status(status: &str) -> Status {
    let status = status.trim().to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| status.contains(word));
    if has(&[
        "rejected",
        "removed",
        "error",
        "failed",
        "could not",
        "invalid",
        "denied",
        "not connected",
    ]) {
        Status::Error
    } else if has(&[
        "reconnecting",
        "connecting",
        "pairing",
        "restarting",
        "transport connected",
    ]) {
        Status::Waiting
    } else if has(&["paired", "online", "room ", "config revision"]) {
        Status::Connected
    } else {
        Status::Neutral
    }
}

/// A key with a tinted icon and a short caption under it.
fn icon_key(icon: &str, caption: &str, tone: Tone) -> wsd_core::KeyAppearance {
    wsd_core::KeyAppearance {
        title: caption.into(),
        title_position: wsd_core::TextPosition::Bottom,
        title_size: 14,
        text_color: deck_color(tone),
        icon: Some(icon.into()),
        ..wsd_core::KeyAppearance::default()
    }
}

fn pairing_key_appearance(label: &str, ready: bool) -> wsd_core::KeyAppearance {
    match label {
        "" => wsd_core::KeyAppearance::default(),
        "<" => icon_key("arrow-left", "Delete", Tone::Neutral),
        ">" => icon_key("chevron-right", "More", Tone::Neutral),
        label if label.starts_with("OK") => {
            let entered = label.trim_start_matches("OK").trim();
            icon_key(
                "check",
                if entered.is_empty() { "OK" } else { entered },
                if ready {
                    Tone::Connected
                } else {
                    Tone::Neutral
                },
            )
        }
        digit => wsd_core::KeyAppearance {
            title: digit.into(),
            title_size: 28,
            ..wsd_core::KeyAppearance::default()
        },
    }
}

fn render_pairing_keys(
    deck: &mut impl DeckDevice,
    renderer: &Renderer,
    width: u16,
    height: u16,
    keypad: &PairingKeypad,
) -> Result<(), Box<dyn std::error::Error>> {
    let key_count = deck.layout().key_count;
    let ready = keypad.entered.len() == 6;
    for (key, label) in (0..key_count).zip(keypad.labels(key_count)) {
        render_key(
            deck,
            renderer,
            key,
            width,
            height,
            &pairing_key_appearance(&label, ready),
            None,
        )?;
    }
    Ok(())
}

fn render_menu(
    deck: &mut impl DeckDevice,
    renderer: &Renderer,
    width: u16,
    height: u16,
) -> Result<(), Box<dyn std::error::Error>> {
    let items = [
        ("info", "Status", Tone::Neutral),
        ("moon", "Bright 25%", Tone::Neutral),
        ("sun", "Bright 75%", Tone::Neutral),
        ("arrow-left", "Back", Tone::Neutral),
        ("trash-2", "Reset", Tone::Danger),
        ("refresh-cw", "Restart", Tone::Warning),
    ];
    for key in 0..deck.layout().key_count {
        if let Some((icon, caption, tone)) = items.get(key as usize) {
            render_key(
                deck,
                renderer,
                key,
                width,
                height,
                &icon_key(icon, caption, *tone),
                None,
            )?;
        } else {
            deck.clear_key(key)?;
        }
    }
    Ok(())
}

fn render_status_keys(
    deck: &mut impl DeckDevice,
    renderer: &Renderer,
    width: u16,
    height: u16,
    heading: &str,
    status: Status,
    detail: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let key_count = deck.layout().key_count;
    let lines = wrap_for_keys(detail, usize::from(key_count.saturating_sub(1)).max(1));
    for key in 0..key_count {
        if key == 0 {
            render_key(
                deck,
                renderer,
                key,
                width,
                height,
                &icon_key(deck_status_icon(status), heading, status.tone()),
                None,
            )?;
        } else if let Some(line) = lines.get(usize::from(key - 1)) {
            render_key(
                deck,
                renderer,
                key,
                width,
                height,
                &wsd_core::KeyAppearance {
                    title: line.clone(),
                    ..wsd_core::KeyAppearance::default()
                },
                None,
            )?;
        } else {
            deck.clear_key(key)?;
        }
    }
    Ok(())
}

/// Characters per key that keep the default title size legible.
const DECK_LINE_CHARS: usize = 9;

/// Splits status text word by word over at most `keys` keys, read left to
/// right, so long messages stay at a legible size instead of shrinking.
fn wrap_for_keys(text: &str, keys: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let full = lines.len() >= keys;
        match lines.last_mut() {
            Some(line)
                if full || line.chars().count() + 1 + word.chars().count() <= DECK_LINE_CHARS =>
            {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_owned()),
        }
    }
    lines
}

fn render_key(
    deck: &mut impl DeckDevice,
    renderer: &Renderer,
    key: u8,
    width: u16,
    height: u16,
    appearance: &wsd_core::KeyAppearance,
    media: Option<KeyMedia<'_>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let animation = renderer.render(
        u32::from(width),
        u32::from(height),
        appearance,
        media,
        appearance.live_status.as_deref(),
    )?;
    deck.set_key_animation(key, animation)?;
    Ok(())
}

fn handle_menu_event(
    deck: &mut impl DeckDevice,
    event: DeckEvent,
    state: &mut HeadlessState,
    settings: &AppSettings,
    paths: &AppPaths,
) -> Result<(), Box<dyn std::error::Error>> {
    let DeckEvent::KeyDown(key) = event else {
        return Ok(());
    };
    match key {
        0 => {
            state.status = match settings.role {
                Some(AppRole::Host) => "Host".into(),
                Some(AppRole::Client) => "Client".into(),
                Some(AppRole::User) => "User".into(),
                None => "Offline".into(),
            };
            state.show_menu = false;
        }
        1 => deck.set_brightness(25)?,
        2 => deck.set_brightness(75)?,
        3 => state.show_menu = false,
        4 => {
            if paths.room_file().exists() {
                fs::remove_file(paths.room_file())?;
            }
            state.status = "Pairing reset; restarting".into();
            state.host_code = None;
            state.restart_requested = true;
        }
        5 => {
            state.status = "Restarting".into();
            state.restart_requested = true;
        }
        _ => {}
    }
    state.render_dirty = true;
    Ok(())
}

fn forward_deck_event(
    deck_id: &str,
    event: DeckEvent,
    role: AppRole,
    context: &mut HeadlessDeckContext<'_>,
) {
    let paths = context.paths;
    let network = context.network;
    let action_worker = context.action_worker;
    let local_device_id = context.local_device_id;
    let state = &mut *context.state;
    let touch_width = context.touch_width;
    let timestamp_ms = (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64;
    if role == AppRole::Host {
        match event {
            DeckEvent::KeyDown(key) | DeckEvent::KeyUp(key) => {
                let (origin, action, toggle_state) = prepare_headless_key_action(state, key);
                let request_id = format!("{local_device_id}:{timestamp_ms}:{key}");
                if matches!(event, DeckEvent::KeyDown(_)) {
                    let held_action = match action.clone() {
                        Some(action @ Action::Hotkey { hold: true, .. }) => Some(action),
                        _ => None,
                    };
                    let queued = dispatch_headless_host_action(
                        paths,
                        state,
                        network,
                        action_worker,
                        HeadlessActionRequest {
                            requester: local_device_id.into(),
                            request_id,
                            description: format!("local deck {deck_id} key {key}"),
                            action,
                            origin,
                            toggle_state,
                        },
                        false,
                    );
                    if queued && let Some(action) = held_action {
                        state
                            .held_key_actions
                            .insert((local_device_id.into(), deck_id.into(), key), action);
                    }
                } else if let Some(action) =
                    state
                        .held_key_actions
                        .remove(&(local_device_id.into(), deck_id.into(), key))
                    && let Err(error) = action_worker.release(ActionJob {
                        request_id,
                        requester: local_device_id.into(),
                        action,
                        origin,
                    })
                {
                    log::warn!("could not release held local action: {error}");
                }
            }
            DeckEvent::DialDown(dial) | DeckEvent::DialRotate { dial, .. } => {
                let binding = state
                    .config
                    .active_profile()
                    .and_then(|profile| profile.page(state.active_page))
                    .and_then(|page| page.dials.get(&dial))
                    .cloned();
                let action = match event {
                    DeckEvent::DialDown(_) => binding.and_then(|dial| dial.press),
                    DeckEvent::DialRotate { delta, .. } if delta > 0 => {
                        binding.and_then(|dial| dial.turn_right)
                    }
                    DeckEvent::DialRotate { delta, .. } if delta < 0 => {
                        binding.and_then(|dial| dial.turn_left)
                    }
                    _ => None,
                };
                dispatch_headless_host_action(
                    paths,
                    state,
                    network,
                    action_worker,
                    HeadlessActionRequest {
                        requester: local_device_id.into(),
                        request_id: format!("{local_device_id}:{timestamp_ms}:dial:{dial}"),
                        description: format!("local deck {deck_id} dial {dial}"),
                        action,
                        origin: ActionOrigin::Dial {
                            profile: state.config.active_profile,
                            page: state.active_page,
                            index: dial,
                        },
                        toggle_state: None,
                    },
                    false,
                );
            }
            DeckEvent::TouchPress(position) | DeckEvent::TouchLongPress(position) => {
                let segment = headless_touch_segment(state, position.x, touch_width.unwrap_or(1));
                let action = state
                    .config
                    .active_profile()
                    .and_then(|profile| profile.page(state.active_page))
                    .and_then(|page| page.touchstrip.as_ref())
                    .and_then(|strip| strip.segments.get(segment))
                    .and_then(|segment| segment.tap.clone());
                dispatch_headless_host_action(
                    paths,
                    state,
                    network,
                    action_worker,
                    HeadlessActionRequest {
                        requester: local_device_id.into(),
                        request_id: format!("{local_device_id}:{timestamp_ms}:touch:{segment}"),
                        description: format!("local deck {deck_id} touch {segment}"),
                        action,
                        origin: ActionOrigin::Touch {
                            profile: state.config.active_profile,
                            page: state.active_page,
                        },
                        toggle_state: None,
                    },
                    false,
                );
            }
            DeckEvent::TouchSwipe { from, to } => {
                let action = if to.x > from.x {
                    state
                        .config
                        .active_profile()
                        .and_then(|profile| profile.page(state.active_page))
                        .and_then(|page| page.touchstrip.as_ref())
                        .and_then(|strip| strip.swipe_right.clone())
                } else {
                    state
                        .config
                        .active_profile()
                        .and_then(|profile| profile.page(state.active_page))
                        .and_then(|page| page.touchstrip.as_ref())
                        .and_then(|strip| strip.swipe_left.clone())
                };
                dispatch_headless_host_action(
                    paths,
                    state,
                    network,
                    action_worker,
                    HeadlessActionRequest {
                        requester: local_device_id.into(),
                        request_id: format!("{local_device_id}:{timestamp_ms}:swipe"),
                        description: format!("local deck {deck_id} swipe"),
                        action,
                        origin: ActionOrigin::Touch {
                            profile: state.config.active_profile,
                            page: state.active_page,
                        },
                        toggle_state: None,
                    },
                    false,
                );
            }
            _ => {}
        }
        return;
    }
    let Some(network) = network else {
        return;
    };
    let Some(host) = network.host_public_key() else {
        return;
    };
    let message = match event {
        DeckEvent::KeyDown(key) | DeckEvent::KeyUp(key) => Message::KeyEvent {
            deck_id: deck_id.into(),
            key,
            pressed: matches!(event, DeckEvent::KeyDown(_)),
            timestamp_ms,
        },
        DeckEvent::DialDown(dial) | DeckEvent::DialUp(dial) => Message::DialEvent {
            deck_id: deck_id.into(),
            dial,
            rotation: None,
            pressed: Some(matches!(event, DeckEvent::DialDown(_))),
            timestamp_ms,
        },
        DeckEvent::DialRotate { dial, delta } => Message::DialEvent {
            deck_id: deck_id.into(),
            dial,
            rotation: Some(delta),
            pressed: None,
            timestamp_ms,
        },
        DeckEvent::TouchPointDown(point) | DeckEvent::TouchPointUp(point) => Message::TouchEvent {
            deck_id: deck_id.into(),
            kind: if matches!(event, DeckEvent::TouchPointDown(_)) {
                "touch_point_down"
            } else {
                "touch_point_up"
            }
            .into(),
            x: u16::from(point),
            y: 0,
            end_x: None,
            end_y: None,
            timestamp_ms,
        },
        DeckEvent::TouchPress(position) => Message::TouchEvent {
            deck_id: deck_id.into(),
            kind: format!(
                "tap:{}",
                headless_touch_segment(state, position.x, touch_width.unwrap_or(1))
            ),
            x: position.x,
            y: position.y,
            end_x: None,
            end_y: None,
            timestamp_ms,
        },
        DeckEvent::TouchLongPress(position) => Message::TouchEvent {
            deck_id: deck_id.into(),
            kind: format!(
                "long:{}",
                headless_touch_segment(state, position.x, touch_width.unwrap_or(1))
            ),
            x: position.x,
            y: position.y,
            end_x: None,
            end_y: None,
            timestamp_ms,
        },
        DeckEvent::TouchSwipe { from, to } => Message::TouchEvent {
            deck_id: deck_id.into(),
            kind: "swipe".into(),
            x: from.x,
            y: from.y,
            end_x: Some(to.x),
            end_y: Some(to.y),
            timestamp_ms,
        },
    };
    send_message(Some(network), host, message);
}

fn headless_touch_segment(state: &HeadlessState, x: u16, width: u32) -> usize {
    let segments = state
        .config
        .active_profile()
        .and_then(|profile| profile.page(state.active_page))
        .and_then(|page| page.touchstrip.as_ref())
        .map_or(1, |strip| strip.segments.len().max(1));
    ((u64::from(x) * segments as u64) / u64::from(width.max(1))).min((segments - 1) as u64) as usize
}

fn request_missing_assets(
    paths: &AppPaths,
    state: &HeadlessState,
    network: Option<&NetworkWorker>,
) {
    let Some(network) = network else {
        return;
    };
    let Some(host) = network.host_public_key() else {
        return;
    };
    for (sha256, file_name) in configured_assets(&state.config) {
        let exists = file_name
            .as_ref()
            .and_then(|file_name| crate::assets::asset_path(&paths.assets_dir(), file_name).ok())
            .is_some_and(|path| path.is_file());
        if !exists {
            send_message(
                Some(network),
                host,
                Message::AssetRequest {
                    sha256: sha256.clone(),
                },
            );
        }
    }
}

fn configured_assets(config: &Config) -> BTreeMap<String, Option<String>> {
    let mut assets = BTreeMap::new();
    for profile in &config.profiles {
        for page in &profile.pages {
            for key in page.keys.values() {
                remember_asset(&mut assets, key.appearance.image.as_ref());
                for key_state in &key.states {
                    remember_asset(&mut assets, key_state.appearance.image.as_ref());
                }
            }
            for dial in page.dials.values() {
                remember_asset(&mut assets, dial.appearance.image.as_ref());
            }
            for segment in page
                .touchstrip
                .as_ref()
                .map(|strip| strip.segments.as_slice())
                .unwrap_or_default()
            {
                remember_asset(&mut assets, segment.appearance.image.as_ref());
            }
        }
    }
    assets
}

fn remember_asset(assets: &mut BTreeMap<String, Option<String>>, asset: Option<&AssetReference>) {
    if let Some(asset) = asset {
        assets.insert(asset.sha256.clone(), asset.file_name.clone());
    }
}

fn asset_bytes_by_sha(paths: &AppPaths, state: &HeadlessState, sha256: &str) -> Option<Vec<u8>> {
    let file_name = configured_assets(&state.config)
        .get(sha256)
        .and_then(Clone::clone)?;
    fs::read(crate::assets::asset_path(&paths.assets_dir(), &file_name).ok()?).ok()
}

fn asset_bytes(paths: &AppPaths, asset: &AssetReference) -> Option<Vec<u8>> {
    let file_name = asset.file_name.as_deref()?;
    fs::read(crate::assets::asset_path(&paths.assets_dir(), file_name).ok()?).ok()
}

fn save_asset(
    paths: &AppPaths,
    state: &HeadlessState,
    sha256: &str,
    bytes: Vec<u8>,
) -> Result<(), String> {
    let file_name = configured_assets(&state.config)
        .get(sha256)
        .and_then(Clone::clone)
        .ok_or_else(|| "received an unreferenced asset".to_owned())?;
    let path = crate::assets::asset_path(&paths.assets_dir(), &file_name)?;
    fastframe_file::write(&path, bytes).map_err(|error| error.to_string())
}

fn persist_config(paths: &AppPaths, state: &mut HeadlessState) {
    if let Err(error) = ConfigStore::at(paths.dirs.config.clone()).save(&state.config) {
        state.status = error.to_string();
        log::warn!("could not persist headless configuration: {error}");
    }
}

fn initial_network_revision() -> u64 {
    (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000)
        .try_into()
        .unwrap_or(1)
}

fn send_message(network: Option<&NetworkWorker>, recipient: &str, message: Message) {
    if let Some(network) = network
        && let Err(error) = network.send(recipient, message)
    {
        log::warn!("could not send headless network message: {error}");
    }
}

fn send_asset(network: Option<&NetworkWorker>, recipient: &str, sha256: String, bytes: Vec<u8>) {
    if let Some(network) = network
        && let Err(error) = network.send_asset(recipient, sha256, bytes)
    {
        log::warn!("could not send headless network asset: {error}");
    }
}

fn log_hotplug(event: &DeckHotplugEvent) {
    match event {
        DeckHotplugEvent::Added(deck) => log::info!(
            "Stream Deck connected: {} ({:?}, physical={})",
            deck.name,
            deck.model,
            deck.physical
        ),
        DeckHotplugEvent::Removed(id) => log::info!("Stream Deck disconnected: {id}"),
        DeckHotplugEvent::Unsupported { id, kind } => {
            log::warn!("unsupported Stream Deck {id}: {kind}");
        }
        DeckHotplugEvent::Failed { id, error } => {
            log::warn!("could not open Stream Deck {id}: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use fastframe_dirs::Dirs;

    use super::*;

    #[test]
    fn legacy_obs_settings_move_into_the_vault_and_leave_settings_json() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(Dirs::inside(temp.path()));
        fs::create_dir_all(&paths.dirs.config).unwrap();
        fs::write(
            paths.settings_file(),
            r#"{"role":"host","integrations":{"obs_host":"192.168.1.5","obs_port":4460}}"#,
        )
        .unwrap();
        let mut settings = paths.load_settings().unwrap().unwrap();
        settings
            .integrations
            .auto_connect
            .insert("obs".into(), false);
        let worker = start_integration_worker(&paths, &mut settings).unwrap();

        let saved = worker.saved().obs.unwrap();
        assert_eq!((saved.host.as_str(), saved.port), ("192.168.1.5", 4460));
        let written = fs::read_to_string(paths.settings_file()).unwrap();
        assert!(!written.contains("obs_host") && !written.contains("192.168.1.5"));
    }

    #[test]
    fn legacy_default_obs_endpoint_is_not_adopted() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(Dirs::inside(temp.path()));
        let mut settings = AppSettings::default();
        settings.integrations.obs_host = Some("127.0.0.1".into());
        settings.integrations.obs_port = Some(4455);
        let worker = start_integration_worker(&paths, &mut settings).unwrap();
        assert!(worker.saved().obs.is_none());
        assert!(settings.integrations.obs_host.is_none());
    }

    #[test]
    fn six_key_pairing_keypad_reaches_every_digit_and_submits() {
        let mut keypad = PairingKeypad::default();
        for digit in "123456".chars() {
            let value = digit.to_digit(10).unwrap() as u8;
            loop {
                let labels = keypad.labels(6);
                let digit_slot = labels.iter().position(|label| label == &value.to_string());
                if let Some(slot) = digit_slot {
                    assert_eq!(keypad.press(slot as u8, 6), PairingInput::Changed);
                    break;
                }
                keypad.press(5, 6);
            }
        }
        assert_eq!(keypad.entered, "123456");
        let labels = keypad.labels(6);
        assert!(labels[4].starts_with("OK"));
        assert_eq!(keypad.press(4, 6), PairingInput::Ready("123456".into()));
    }

    #[test]
    fn fifteen_key_pairing_keypad_displays_all_digits_on_one_page() {
        let keypad = PairingKeypad::default();
        let labels = keypad.labels(15);
        for digit in 0..=9 {
            assert!(labels.contains(&digit.to_string()));
        }
    }

    #[test]
    fn headless_option_requests_are_limited_per_user() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(Dirs::inside(temp.path()));
        let mut state = HeadlessState::load(&paths, AppRole::Host);
        for _ in 0..5 {
            assert!(allow_headless_option_request(&mut state, "user"));
        }
        assert!(!allow_headless_option_request(&mut state, "user"));
        assert!(allow_headless_option_request(&mut state, "another-user"));
    }

    #[test]
    fn headless_host_authorizes_plugin_options_before_calling_the_worker() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(Dirs::inside(temp.path()));
        let sample = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join("plugins")
            .join("sample");
        let package = temp.path().join("sample-headless-options.wsd");
        wsd_plugin_format::package_directory(&sample, &package, None).unwrap();
        wsd_actions::PluginManager::install_package(&package, &paths.plugins_dir()).unwrap();
        let plugin_worker = PluginWorker::new(paths.plugins_dir()).unwrap();
        let mut state = HeadlessState::load(&paths, AppRole::Host);
        state
            .config
            .active_profile_mut()
            .unwrap()
            .pages
            .first_mut()
            .unwrap()
            .keys
            .insert(
                0,
                wsd_core::Key {
                    action: Action::Plugin {
                        plugin_id: "sample".into(),
                        action_id: "echo".into(),
                        settings: serde_json::json!({}),
                    },
                    ..wsd_core::Key::default()
                },
            );
        let settings = serde_json::json!({"choice": "alpha"});
        let target = OptionsTarget::Plugin {
            plugin_id: "sample".into(),
            action_id: "echo".into(),
            field: "choice".into(),
        };
        let scope = sensitive_scopes(&Action::Plugin {
            plugin_id: "sample".into(),
            action_id: "echo".into(),
            settings: settings.clone(),
        })
        .unwrap()
        .pop()
        .unwrap();

        handle_headless_options_request(
            &paths,
            &mut state,
            None,
            None,
            Some(&plugin_worker),
            "client".into(),
            "client".into(),
            target.clone(),
            settings.clone(),
            String::new(),
        );

        state.trusted_users.insert("user".into());
        state.config.acl.entries = vec![AclEntry {
            device: DeviceId::from("user"),
            scope: scope.clone(),
            grant: AclGrant::Denied,
            expires_at: None,
            granted_by: DeviceId::from("host"),
            signature: "unused".into(),
        }];
        handle_headless_options_request(
            &paths,
            &mut state,
            None,
            None,
            Some(&plugin_worker),
            "user".into(),
            "denied".into(),
            target.clone(),
            settings.clone(),
            String::new(),
        );
        assert!(plugin_worker.poll_options().is_empty());

        state.config.acl.entries.clear();
        for (request_id, plugin_id, action_id) in [
            ("unknown-plugin", "missing", "echo"),
            ("unknown-action", "sample", "missing"),
        ] {
            handle_headless_options_request(
                &paths,
                &mut state,
                None,
                None,
                Some(&plugin_worker),
                "user".into(),
                request_id.into(),
                OptionsTarget::Plugin {
                    plugin_id: plugin_id.into(),
                    action_id: action_id.into(),
                    field: "choice".into(),
                },
                settings.clone(),
                String::new(),
            );
        }
        assert!(plugin_worker.poll_options().is_empty());

        state.pending_permissions.clear();
        state.config.acl.entries = vec![AclEntry {
            device: DeviceId::from("user"),
            scope,
            grant: AclGrant::Permanent,
            expires_at: None,
            granted_by: DeviceId::from("host"),
            signature: "unused".into(),
        }];
        handle_headless_options_request(
            &paths,
            &mut state,
            None,
            None,
            Some(&plugin_worker),
            "user".into(),
            "allowed".into(),
            target,
            settings,
            "al".into(),
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let mut finished = plugin_worker.poll_options();
            if let Some(finished) = finished.pop() {
                assert_eq!(finished.request_id, "allowed");
                assert_eq!(
                    finished.result.unwrap(),
                    vec![wsd_net::Choice::new("alpha", "Alpha")]
                );
                break;
            }
            assert!(Instant::now() < deadline, "plugin options did not finish");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn deck_status_language_uses_renderable_icons() {
        let renderer = Renderer::new().unwrap();
        for model in [DeckModel::Mini, DeckModel::Original, DeckModel::Xl] {
            let mut deck = wsd_deck::VirtualDeck::new("test", model);
            let (width, height) = deck.layout().image_size.unwrap();
            for status in [
                Status::Connected,
                Status::Waiting,
                Status::Error,
                Status::Locked,
                Status::Unknown,
                Status::Neutral,
            ] {
                render_status_keys(
                    &mut deck, &renderer, width, height, "Status", status, "Offline",
                )
                .unwrap();
            }
            render_menu(&mut deck, &renderer, width, height).unwrap();
            let keypad = PairingKeypad {
                entered: "123456".into(),
                ..PairingKeypad::default()
            };
            render_pairing_keys(&mut deck, &renderer, width, height, &keypad).unwrap();
            assert!(deck.key_frame(0).is_some());
        }
    }

    /// Writes the headless deck screens as key grids to `WSD_CAPTURE_DIR`.
    #[test]
    #[ignore = "writes deck screenshots to WSD_CAPTURE_DIR"]
    fn deck_capture() {
        let dir = std::path::PathBuf::from(
            std::env::var("WSD_CAPTURE_DIR").expect("WSD_CAPTURE_DIR is not set"),
        );
        fs::create_dir_all(&dir).unwrap();
        let renderer = Renderer::new().unwrap();
        let save = |deck: &wsd_deck::VirtualDeck, name: &str| {
            let layout = deck.layout();
            let (width, height) = layout.image_size.unwrap();
            let (width, height, gap) = (u32::from(width), u32::from(height), 12);
            let mut grid = image::RgbaImage::from_pixel(
                u32::from(layout.columns) * (width + gap) + gap,
                u32::from(layout.rows) * (height + gap) + gap,
                image::Rgba([0, 0, 0, 255]),
            );
            for key in 0..layout.key_count {
                if let Some(frame) = deck.key_frame(key) {
                    let column = u32::from(key % layout.columns);
                    let row = u32::from(key / layout.columns);
                    image::imageops::overlay(
                        &mut grid,
                        frame,
                        i64::from(gap + column * (width + gap)),
                        i64::from(gap + row * (height + gap)),
                    );
                }
            }
            grid.save(dir.join(format!("deck-{name}.png"))).unwrap();
        };
        let mut deck = wsd_deck::VirtualDeck::new("capture", DeckModel::Original);
        let (width, height) = deck.layout().image_size.unwrap();
        let keypad = PairingKeypad {
            entered: "4829".into(),
            ..PairingKeypad::default()
        };
        render_pairing_keys(&mut deck, &renderer, width, height, &keypad).unwrap();
        save(&deck, "pairing");
        render_status_keys(
            &mut deck,
            &renderer,
            width,
            height,
            "Pair",
            Status::Waiting,
            "482913",
        )
        .unwrap();
        save(&deck, "host-code");
        render_menu(&mut deck, &renderer, width, height).unwrap();
        save(&deck, "menu");
        for (name, text) in [
            ("connected", "Paired and online"),
            ("reconnecting", "Reconnecting in 2s"),
            ("error", "Rejected: invalid pairing code"),
            ("offline", "Offline"),
        ] {
            render_status_keys(
                &mut deck,
                &renderer,
                width,
                height,
                "Status",
                headless_status(text),
                text,
            )
            .unwrap();
            save(&deck, &format!("status-{name}"));
        }
    }

    #[test]
    fn long_deck_status_wraps_across_keys_without_losing_words() {
        assert_eq!(
            wrap_for_keys("Rejected: invalid pairing code", 5),
            ["Rejected:", "invalid", "pairing", "code"]
        );
        assert_eq!(
            wrap_for_keys("Paired and online", 5),
            ["Paired", "and", "online"]
        );
        assert_eq!(wrap_for_keys("a b c", 1), ["a b c"]);
        assert_eq!(
            wrap_for_keys("Reconnecting in 2s now", 2),
            ["Reconnecting", "in 2s now"]
        );
    }

    #[test]
    fn headless_status_text_maps_to_shared_vocabulary() {
        assert_eq!(headless_status("Paired and online"), Status::Connected);
        assert_eq!(headless_status("Config revision 4"), Status::Connected);
        assert_eq!(headless_status("Reconnecting in 2s"), Status::Waiting);
        assert_eq!(headless_status("Transport connected"), Status::Waiting);
        assert_eq!(headless_status("Rejected: bad code"), Status::Error);
        assert_eq!(headless_status("Removed from room"), Status::Error);
        assert_eq!(headless_status("Offline"), Status::Neutral);
        assert_eq!(headless_status("Host"), Status::Neutral);
    }

    #[test]
    fn page_layout_supports_each_documented_model() {
        for model in [
            DeckModel::Original,
            DeckModel::Mk2,
            DeckModel::Mini,
            DeckModel::Xl,
            DeckModel::Neo,
            DeckModel::Plus,
        ] {
            let layout = DeviceLayout::for_model(model);
            assert!(layout.key_count >= 6);
            assert!(!PairingKeypad::default().labels(layout.key_count).is_empty());
        }
    }

    #[test]
    fn headless_host_requires_an_online_admin_for_sensitive_input() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(Dirs::inside(temp.path()));
        let mut state = HeadlessState::load(&paths, AppRole::Host);
        let scope = "shell:sha256:test".to_owned();

        assert!(
            queue_headless_permission(&paths, &mut state, None, "user", vec![scope.clone()], None)
                .is_none()
        );
        assert!(state.pending_permissions.is_empty());

        state.trusted_admins.insert("admin".into());
        let request_id =
            queue_headless_permission(&paths, &mut state, None, "user", vec![scope], None).unwrap();
        assert!(state.pending_permissions.contains_key(&request_id));
    }

    #[test]
    fn headless_admin_decision_signs_and_consumes_once_grant() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(Dirs::inside(temp.path()));
        DeviceIdentity::load_or_create(&paths.identity_file()).unwrap();
        let mut state = HeadlessState::load(&paths, AppRole::Host);
        state.trusted_admins.insert("admin".into());
        let scope = "shell:sha256:test".to_owned();
        let request_id =
            queue_headless_permission(&paths, &mut state, None, "user", vec![scope.clone()], None)
                .unwrap();

        process_headless_decision(
            &paths,
            &mut state,
            None,
            "admin",
            &request_id,
            PermissionDecision::Once,
        );
        assert_eq!(state.config.acl.entries.len(), 1);
        let host = DeviceIdentity::load(&paths.identity_file()).unwrap();
        assert!(
            wsd_net::verify_acl_entry(&host.device_id(), &state.config.acl.entries[0]).unwrap()
        );
        assert!(authorize_headless_scopes(&mut state, "user", &[scope]).is_ok());
        assert!(state.config.acl.entries.is_empty());
    }

    #[test]
    fn headless_action_results_apply_page_navigation() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(Dirs::inside(temp.path()));
        let mut state = HeadlessState::load(&paths, AppRole::Host);
        let page = wsd_core::Page::new("Second", DeviceId::from("host"));
        let page_id = page.id;
        state.config.active_profile_mut().unwrap().pages.push(page);
        handle_headless_action_finished(
            &paths,
            &mut state,
            None,
            "host",
            None,
            None,
            ActionFinished {
                request_id: "request".into(),
                requester: "host".into(),
                origin: ActionOrigin::None,
                result: Ok(wsd_actions::ActionReport::outcome(ActionOutcome::OpenPage(
                    page_id,
                ))),
            },
        );
        assert_eq!(state.active_page, page_id);
    }

    #[test]
    fn headless_plugin_action_waits_for_the_real_guest_result() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(Dirs::inside(temp.path()));
        let sample = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join("plugins")
            .join("sample");
        let package_dir = tempfile::tempdir().unwrap();
        let package = package_dir.path().join("sample-0.1.0.wsd");
        wsd_plugin_format::package_directory(&sample, &package, None).unwrap();
        wsd_actions::PluginManager::install_package(&package, &paths.plugins_dir()).unwrap();
        let plugin_worker = PluginWorker::new(paths.plugins_dir()).unwrap();
        let mut state = HeadlessState::load(&paths, AppRole::Host);
        let request_id = "plugin-headless".to_owned();

        handle_headless_action_finished(
            &paths,
            &mut state,
            None,
            "host",
            None,
            Some(&plugin_worker),
            ActionFinished {
                request_id: request_id.clone(),
                requester: "host".into(),
                origin: ActionOrigin::None,
                result: Ok(wsd_actions::ActionReport::outcome(ActionOutcome::Plugin {
                    plugin_id: "sample".into(),
                    action_id: "echo".into(),
                    settings: serde_json::json!({"source": "headless"}),
                })),
            },
        );
        assert!(state.pending_integrations.contains_key(&request_id));

        let mut finished = Vec::new();
        for _ in 0..500 {
            finished = plugin_worker.poll();
            if !finished.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(finished.len(), 1);
        handle_plugin_finished(&paths, &mut state, None, "host", finished.remove(0));
        assert!(!state.pending_integrations.contains_key(&request_id));
        assert!(
            state
                .status
                .contains(r#"sample-plugin: {"source":"headless"}"#)
        );
    }

    #[test]
    fn headless_display_action_updates_timer_state() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(Dirs::inside(temp.path()));
        let mut state = HeadlessState::load(&paths, AppRole::Host);
        let origin = ActionOrigin::Key {
            profile: state.config.active_profile,
            page: state.active_page,
            index: 2,
        };
        handle_headless_action_finished(
            &paths,
            &mut state,
            None,
            "host",
            None,
            None,
            ActionFinished {
                request_id: "display".into(),
                requester: "host".into(),
                origin: origin.clone(),
                result: Ok(wsd_actions::ActionReport::outcome(ActionOutcome::Display {
                    command: wsd_core::DisplayCommand::StartTimer { seconds: 90 },
                })),
            },
        );
        assert_eq!(state.display_states[&origin].text(Instant::now()), "01:30");
    }
}
