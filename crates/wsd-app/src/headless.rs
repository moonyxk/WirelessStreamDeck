use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::time::{Duration, Instant};

use time::OffsetDateTime;
use wsd_actions::{
    PermissionStatus, change_scopes, consume_once, permission_status, remove_expired,
    sensitive_scopes,
};
use wsd_core::{
    AclEntry, AclGrant, AssetReference, Config, ConfigStore, ConfigStoreError, DeviceId,
};
#[cfg(test)]
use wsd_core::{DeckModel, DeviceLayout};
use wsd_deck::{DeckDevice, DeckEvent, DeckHotplugEvent, DeckRegistry, KeyMedia, Renderer};
use wsd_net::DeviceIdentity;
use wsd_net::{
    ActionResultStatus, Message, PermissionDecision, SessionEvent, UserLevel, apply_config_changes,
    sign_acl_entry,
};

use crate::network::{NetworkUpdate, NetworkWorker};
use crate::settings::{AppPaths, AppRole, AppSettings};

const POLL_INTERVAL: Duration = Duration::from_millis(50);
const HOTPLUG_INTERVAL: Duration = Duration::from_secs(1);
const LONG_PRESS: Duration = Duration::from_secs(3);

pub struct HeadlessOptions {
    pub pair_code: Option<String>,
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
    revision: u64,
    pairing: PairingKeypad,
    status: String,
    host_code: Option<String>,
    show_menu: bool,
    render_dirty: bool,
    trusted_peers: BTreeSet<String>,
    trusted_admins: BTreeSet<String>,
    pending_permissions: BTreeMap<String, HeadlessPendingPermission>,
    audit_log: VecDeque<String>,
    restart_requested: bool,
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
        Self {
            config,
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
            trusted_admins: BTreeSet::new(),
            pending_permissions: BTreeMap::new(),
            audit_log: fs::read_to_string(paths.audit_file())
                .ok()
                .map(|contents| contents.lines().map(str::to_owned).collect())
                .unwrap_or_default(),
            restart_requested: false,
        }
    }
}

pub fn run_headless(
    paths: &AppPaths,
    mut settings: AppSettings,
    options: HeadlessOptions,
) -> Result<(), Box<dyn std::error::Error>> {
    if settings.role.is_none() {
        settings.role = Some(AppRole::Client);
    }
    DeviceIdentity::load_or_create(&paths.identity_file())?;
    println!(
        "Wireless Stream Deck {} is running in headless mode.",
        env!("CARGO_PKG_VERSION")
    );
    let renderer = Renderer::new()?;
    let mut registry = DeckRegistry::new();
    let mut network: Option<NetworkWorker> = None;
    let mut state = HeadlessState::load(paths, settings.role.unwrap_or_default());
    let mut next_refresh = Instant::now();
    let mut pair_code = options.pair_code;
    let mut join_started = false;
    let mut pair_code_requested = false;
    let mut pressed_at = BTreeMap::<(String, u8), Instant>::new();
    let mut known_decks = Vec::new();

    loop {
        let now = Instant::now();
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
        for id in registry.ids() {
            let Some(deck) = registry.get_mut(&id) else {
                continue;
            };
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
                    network.as_ref(),
                    &id,
                    event,
                    settings.role.unwrap_or_default(),
                );
            }
            deck.tick(Instant::now())?;
            if state.render_dirty {
                render_deck(deck, &renderer, paths, &state, network.as_ref())?;
            }
        }
        if state.render_dirty {
            state.render_dirty = false;
        }
        if state.restart_requested {
            return Err(std::io::Error::other("headless restart requested").into());
        }
    }
}

fn handle_network_update(
    paths: &AppPaths,
    state: &mut HeadlessState,
    network: &mut Option<NetworkWorker>,
    update: NetworkUpdate,
    role: AppRole,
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
            handle_message(paths, state, network.as_ref(), from, message, role);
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

fn handle_message(
    paths: &AppPaths,
    state: &mut HeadlessState,
    network: Option<&NetworkWorker>,
    from: String,
    message: Message,
    role: AppRole,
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
            let action = pressed
                .then(|| {
                    state
                        .config
                        .active_profile()
                        .and_then(|profile| profile.page(profile.home))
                        .and_then(|page| page.keys.get(&key))
                        .map(|binding| binding.action.clone())
                })
                .flatten();
            let scopes = match action.as_ref().map(sensitive_scopes).transpose() {
                Ok(Some(scopes)) => scopes,
                Ok(None) => Vec::new(),
                Err(error) => {
                    record_headless_audit(paths, state, format!("invalid action scope: {error}"));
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
            send_message(
                network,
                &from,
                Message::ActionResult {
                    request_id: format!("{from}:{timestamp_ms}:{key}"),
                    status: ActionResultStatus::Ok,
                    message: Some("input authorized".into()),
                },
            );
        }
        Message::DialEvent {
            deck_id,
            dial,
            rotation,
            pressed,
            timestamp_ms,
        } if role == AppRole::Host => {
            log::info!(
                "headless host received dial {dial} from {deck_id}: rotation {rotation:?}, pressed {pressed:?} at {timestamp_ms}"
            );
            send_message(
                network,
                &from,
                Message::ActionResult {
                    request_id: format!("{from}:{timestamp_ms}:{dial}"),
                    status: ActionResultStatus::Ok,
                    message: Some("input received".into()),
                },
            );
        }
        Message::TouchEvent {
            deck_id,
            kind,
            x,
            y,
            timestamp_ms,
            ..
        } if role == AppRole::Host => {
            log::info!(
                "headless host received touch {kind} at {x},{y} from {deck_id} at {timestamp_ms}"
            );
            send_message(
                network,
                &from,
                Message::ActionResult {
                    request_id: format!("{from}:{timestamp_ms}:{kind}"),
                    status: ActionResultStatus::Ok,
                    message: Some("input received".into()),
                },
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
                log::info!("headless host paired {device_name}");
            }
        }
        Message::PermissionDecision {
            request_id,
            decision,
        } if role == AppRole::Host => {
            process_headless_decision(paths, state, network, &from, &request_id, decision);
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
        let labels = state.pairing.labels(layout.key_count);
        for key in 0..layout.key_count {
            render_key(
                deck,
                renderer,
                key,
                width,
                height,
                &wsd_core::KeyAppearance {
                    title: labels[key as usize].clone(),
                    icon: Some(
                        if labels[key as usize].starts_with("OK") {
                            "check"
                        } else {
                            "hash"
                        }
                        .into(),
                    ),
                    ..wsd_core::KeyAppearance::default()
                },
                None,
            )?;
        }
        return Ok(());
    }
    if let Some(code) = state.host_code.as_ref() {
        render_status_keys(deck, renderer, width, height, "Pair", code)?;
        return Ok(());
    }
    if state.show_menu {
        render_menu(deck, renderer, width, height)?;
        return Ok(());
    }
    let Some(profile) = state.config.active_profile() else {
        render_status_keys(deck, renderer, width, height, "Status", &state.status)?;
        return Ok(());
    };
    let page = profile
        .page(profile.home)
        .or_else(|| profile.pages.first())
        .cloned();
    for key in 0..layout.key_count {
        let Some(page) = page.as_ref().and_then(|page| page.keys.get(&key)) else {
            deck.clear_key(key)?;
            continue;
        };
        let bytes = page
            .appearance
            .image
            .as_ref()
            .and_then(|asset| asset_bytes(paths, asset));
        let media = bytes.as_deref().map(|bytes| {
            if page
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
        render_key(deck, renderer, key, width, height, &page.appearance, media)?;
    }
    Ok(())
}

fn render_menu(
    deck: &mut impl DeckDevice,
    renderer: &Renderer,
    width: u16,
    height: u16,
) -> Result<(), Box<dyn std::error::Error>> {
    let labels = [
        "Status",
        "Bright 25%",
        "Bright 75%",
        "Back",
        "Reset",
        "Restart",
    ];
    for key in 0..deck.layout().key_count {
        if let Some(label) = labels.get(key as usize) {
            render_key(
                deck,
                renderer,
                key,
                width,
                height,
                &wsd_core::KeyAppearance {
                    title: (*label).into(),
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

fn render_status_keys(
    deck: &mut impl DeckDevice,
    renderer: &Renderer,
    width: u16,
    height: u16,
    heading: &str,
    status: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    for key in 0..deck.layout().key_count {
        if key == 0 {
            render_key(
                deck,
                renderer,
                key,
                width,
                height,
                &wsd_core::KeyAppearance {
                    title: heading.into(),
                    icon: Some("radio".into()),
                    ..wsd_core::KeyAppearance::default()
                },
                None,
            )?;
        } else if key == 1 {
            render_key(
                deck,
                renderer,
                key,
                width,
                height,
                &wsd_core::KeyAppearance {
                    title: status.into(),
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
    network: Option<&NetworkWorker>,
    deck_id: &str,
    event: DeckEvent,
    role: AppRole,
) {
    let Some(network) = network else {
        return;
    };
    if role == AppRole::Host {
        log::info!("local host deck input: {event:?}");
        return;
    }
    let Some(host) = network.host_public_key() else {
        return;
    };
    let timestamp_ms = (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64;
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
            kind: "tap".into(),
            x: position.x,
            y: position.y,
            end_x: None,
            end_y: None,
            timestamp_ms,
        },
        DeckEvent::TouchLongPress(position) => Message::TouchEvent {
            deck_id: deck_id.into(),
            kind: "long".into(),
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
            .is_some_and(|file_name| paths.assets_dir().join(file_name).is_file());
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
    fs::read(paths.assets_dir().join(file_name)).ok()
}

fn asset_bytes(paths: &AppPaths, asset: &AssetReference) -> Option<Vec<u8>> {
    let file_name = asset.file_name.as_deref()?;
    fs::read(paths.assets_dir().join(file_name)).ok()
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
    fastframe_file::write(&paths.assets_dir().join(file_name), bytes)
        .map_err(|error| error.to_string())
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
}
