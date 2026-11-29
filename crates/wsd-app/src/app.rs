use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use fastframe_file::{Access, Writer};
use fastframe_tray::Event as TrayEvent;
use fastframe_tray::Tray;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use wsd_actions::{
    PermissionStatus, change_scopes, consume_once, permission_status, remove_expired,
    sensitive_scopes,
};
use wsd_core::{
    AclEntry, AclGrant, Action, ActionStep, AssetReference, Config, ConfigStore, ConfigStoreError,
    DeckModel, DeviceId, HttpMethod, Key, MediaCommand, Page, PageId, Profile, Rev, Shell,
    TextPosition,
};
use wsd_deck::{DeckDevice, DeckEvent, KeyMedia, Renderer, VirtualDeck};
use wsd_net::{
    ActionResultStatus, DeviceIdentity, Message, PermissionDecision, Role, SessionEvent, UserLevel,
    apply_config_changes, config_changes, sign_acl_entry, verify_acl_entry,
};

use crate::i18n::{Locale, text};
use crate::network::{NetworkUpdate, NetworkWorker};
use crate::settings::{AppPaths, AppRole, AppSettings, ThemePreference, media_extension};

const SAVE_DELAY: Duration = Duration::from_millis(800);
const MAX_EVENTS: usize = 80;
const DRAG_KEY: &str = "wireless-stream-deck-drag-key";

#[derive(Clone, Debug)]
pub enum AppSignal {
    Wake,
    Show,
}

pub struct AppStartup {
    pub paths: AppPaths,
    pub settings: AppSettings,
    pub startup_warning: Option<String>,
    pub tray: Option<Tray>,
    pub signals: Receiver<AppSignal>,
    pub repaint: Arc<Mutex<Option<egui::Context>>>,
    pub system_dark: bool,
}

fn initial_network_revision() -> u64 {
    (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000)
        .try_into()
        .unwrap_or(1)
}

pub struct WirelessStreamDeckApp {
    paths: AppPaths,
    settings: AppSettings,
    config_store: ConfigStore,
    config: Config,
    active_page: PageId,
    selected_key: Option<u8>,
    screen: Screen,
    renderer: Renderer,
    virtual_deck: VirtualDeck,
    textures: BTreeMap<u8, egui::TextureHandle>,
    render_dirty: bool,
    file_writer: Writer,
    save_failures: Receiver<String>,
    save_failure_sender: Sender<String>,
    config_dirty_at: Option<Instant>,
    settings_dirty_at: Option<Instant>,
    save_status: String,
    event_log: VecDeque<String>,
    pending_assets: BTreeMap<String, Vec<u8>>,
    tray: Option<Tray>,
    signals: Receiver<AppSignal>,
    startup_warning: Option<String>,
    system_dark: bool,
    network: Option<NetworkWorker>,
    network_status: String,
    network_revision: u64,
    last_synced_config: Config,
    network_peers: BTreeMap<String, Role>,
    pending_peers: BTreeMap<String, PendingPeer>,
    pairing_code: Option<String>,
    pairing_expires_at: Option<String>,
    pairing_code_input: String,
    local_device_id: String,
    is_admin: bool,
    pending_permissions: BTreeMap<String, PendingPermission>,
    permission_minutes: u64,
    audit_log: VecDeque<String>,
}

impl WirelessStreamDeckApp {
    pub fn new(mut startup: AppStartup) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let identity = DeviceIdentity::load_or_create(&startup.paths.identity_file())
            .map_err(|error| error.to_string())?;
        let local_device_id = identity.device_id();
        let config_store = ConfigStore::at(startup.paths.dirs.config.clone());
        let (config, mut startup_warning) = match config_store.load() {
            Ok(config) => (config, startup.startup_warning),
            Err(ConfigStoreError::Read { source, .. })
                if source.kind() == io::ErrorKind::NotFound =>
            {
                (
                    Config::new("Default", DeviceId::from("local-editor")),
                    startup.startup_warning,
                )
            }
            Err(error) => (
                Config::new("Default", DeviceId::from("local-editor")),
                Some(match startup.startup_warning {
                    Some(warning) => format!("{warning}; {error}"),
                    None => error.to_string(),
                }),
            ),
        };
        let active_page = config
            .active_profile()
            .map(|profile| profile.home)
            .unwrap_or(PageId::nil());
        let screen = if startup.settings.role == Some(AppRole::Client) {
            Screen::VirtualDeck
        } else {
            Screen::Editor
        };
        let renderer = Renderer::new().map_err(|error| error.to_string())?;
        let virtual_deck =
            VirtualDeck::new("local-virtual-deck", startup.settings.virtual_model.clone());
        let network = match startup.settings.role {
            Some(role) => NetworkWorker::new(
                &startup.paths,
                &startup.settings,
                vec![startup.settings.virtual_model.clone()],
                role,
            )
            .map(Some)
            .unwrap_or_else(|error| {
                append_warning(&mut startup_warning, error);
                None
            }),
            None => None,
        };
        let (save_failure_sender, save_failures) = std::sync::mpsc::channel();
        if let Some(tray) = startup.tray.as_mut() {
            tray.attach();
        }
        let (repaint, system_dark) = (startup.repaint, startup.system_dark);
        let _ = repaint;
        let last_synced_config = config.clone();
        let network_revision = if startup.settings.role == Some(AppRole::Host) {
            initial_network_revision()
        } else {
            0
        };
        let is_admin = config
            .acl
            .admins
            .iter()
            .any(|device| device.as_str() == local_device_id);
        let audit_log = match fs::read_to_string(startup.paths.audit_file()) {
            Ok(contents) => contents.lines().map(str::to_owned).collect::<VecDeque<_>>(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => VecDeque::new(),
            Err(error) => {
                append_warning(&mut startup_warning, error.to_string());
                VecDeque::new()
            }
        };
        fastframe_file::mark_ui_thread();

        Ok(Self {
            paths: startup.paths,
            settings: startup.settings,
            config_store,
            config,
            active_page,
            selected_key: None,
            screen,
            renderer,
            virtual_deck,
            textures: BTreeMap::new(),
            render_dirty: true,
            file_writer: Writer::new(),
            save_failures,
            save_failure_sender,
            config_dirty_at: None,
            settings_dirty_at: None,
            save_status: String::new(),
            event_log: VecDeque::new(),
            pending_assets: BTreeMap::new(),
            tray: startup.tray,
            signals: startup.signals,
            startup_warning,
            system_dark,
            network,
            network_status: "Offline".into(),
            network_revision,
            last_synced_config,
            network_peers: BTreeMap::new(),
            pending_peers: BTreeMap::new(),
            pairing_code: None,
            pairing_expires_at: None,
            pairing_code_input: String::new(),
            local_device_id,
            is_admin,
            pending_permissions: BTreeMap::new(),
            permission_minutes: 30,
            audit_log,
        })
    }

    fn t(&self, source: &'static str) -> String {
        text(self.settings.locale, source)
    }

    fn mark_config_dirty(&mut self) {
        self.config_dirty_at = Some(Instant::now());
        self.render_dirty = true;
        self.save_status = self.t("Save queued");
    }

    fn restart_network(&mut self) {
        self.network = None;
        self.network_peers.clear();
        self.pending_peers.clear();
        self.pending_permissions.clear();
        let Some(role) = self.settings.role else {
            self.network_status = self.t("Offline workspace");
            return;
        };
        if role == AppRole::Host && self.network_revision == 0 {
            self.network_revision = initial_network_revision();
        }
        match NetworkWorker::new(
            &self.paths,
            &self.settings,
            vec![self.settings.virtual_model.clone()],
            role,
        ) {
            Ok(worker) => {
                self.network = Some(worker);
                self.network_status = self.t("Connecting");
            }
            Err(error) => {
                self.network_status = error.clone();
                self.startup_warning = Some(error);
            }
        }
    }

    fn sync_network_config(&mut self) {
        let Some(network) = self.network.as_ref() else {
            return;
        };
        let next_revision = self.network_revision.saturating_add(1);
        let result = match self.settings.role {
            Some(AppRole::Host) => network.send(
                "*",
                Message::ConfigSnapshot {
                    config: self.config.clone(),
                    revision: next_revision,
                },
            ),
            Some(AppRole::User) => {
                let changes = config_changes(&self.last_synced_config, &self.config);
                let Some(host) = network.host_public_key() else {
                    return;
                };
                if changes.is_empty() {
                    return;
                }
                network.send(
                    host,
                    Message::ConfigPatch {
                        changes,
                        revision: next_revision,
                    },
                )
            }
            Some(AppRole::Client) | None => return,
        };
        match result {
            Ok(()) => {
                self.network_revision = next_revision;
                self.last_synced_config = self.config.clone();
                if self.settings.role == Some(AppRole::Host)
                    && let Err(error) = network.store_config(&self.config, next_revision)
                {
                    self.network_status = error.clone();
                    log::warn!("could not queue encrypted configuration storage: {error}");
                }
            }
            Err(error) => {
                self.network_status = error.clone();
                log::warn!("could not synchronize configuration: {error}");
            }
        }
    }

    fn handle_network_update(&mut self, update: NetworkUpdate) {
        match update {
            NetworkUpdate::RoomReady(room) => {
                self.network_status = format!("Room {}", room.room_id);
            }
            NetworkUpdate::PairingReady {
                code,
                code_hash,
                expires_at,
            } => {
                log::info!("created pairing code hash {code_hash}");
                self.pairing_code = Some(code);
                self.pairing_expires_at = Some(expires_at);
                self.network_status = self.t("Pairing code ready");
            }
            NetworkUpdate::Error(error) => {
                self.network_status = error.clone();
                log::warn!("network error: {error}");
            }
            NetworkUpdate::Session(event) => self.handle_session_event(event),
        }
    }

    fn handle_session_event(&mut self, event: SessionEvent) {
        match event {
            SessionEvent::Connected => self.network_status = self.t("Transport connected"),
            SessionEvent::Joined => {
                self.network_status = self.t("Connected");
                if self.settings.role != Some(AppRole::Client) {
                    self.sync_network_config();
                }
            }
            SessionEvent::Message { from, message } => {
                self.handle_network_message(from, message);
            }
            SessionEvent::Asset { sha256, bytes } => {
                if let Err(error) = self.save_received_asset(&sha256, bytes.clone()) {
                    self.startup_warning = Some(error.clone());
                    log::warn!("could not store synchronized asset {sha256}: {error}");
                } else if self.settings.role == Some(AppRole::Host) {
                    self.send_network_asset("*", sha256, bytes);
                }
            }
            SessionEvent::PresenceState(_) => {
                self.network_status = self.t("Presence updated");
            }
            SessionEvent::PresenceDiff(_) => {}
            SessionEvent::Reconnecting(delay) => {
                self.network_status = format!("{} {delay:?}", self.t("Reconnecting"));
            }
            SessionEvent::Closed => self.network_status = self.t("Offline"),
            SessionEvent::Error(error) => {
                self.network_status = error.clone();
                log::warn!("secure session error: {error}");
            }
        }
    }

    fn record_audit(&mut self, event: impl Into<String>) {
        let line = format!(
            "{} | {}",
            OffsetDateTime::now_utc().unix_timestamp(),
            event.into()
        );
        self.audit_log.push_back(line);
        while self.audit_log.len() > 2_000 {
            self.audit_log.pop_front();
        }
        let mut bytes = self
            .audit_log
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
            .into_bytes();
        bytes.push(b'\n');
        self.queue_write("audit", self.paths.audit_file(), bytes, Access::Default);
    }

    fn authorize_scopes(
        &mut self,
        device: &str,
        scopes: &[String],
    ) -> Result<(), (String, PermissionStatus)> {
        let now = OffsetDateTime::now_utc();
        let device = DeviceId::from(device);
        let statuses = scopes
            .iter()
            .map(|scope| {
                (
                    scope.clone(),
                    permission_status(&self.config.acl, &device, scope, now),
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
                let _ = consume_once(&mut self.config.acl, &device, &scope);
                self.mark_config_dirty();
            }
        }
        Ok(())
    }

    fn queue_permission_request(
        &mut self,
        requester: &str,
        scopes: Vec<String>,
        description: impl Into<String>,
        deferred: Option<DeferredPermission>,
    ) -> String {
        let deferred_present = deferred.is_some();
        if let Some((request_id, pending)) =
            self.pending_permissions.iter_mut().find(|(_, pending)| {
                pending.requester == requester
                    && pending.scopes == scopes
                    && pending.deferred.is_some() == deferred_present
            })
        {
            pending.received_at = Instant::now();
            if deferred.is_some() {
                pending.deferred = deferred;
            }
            return request_id.clone();
        }
        let request_id = uuid::Uuid::new_v4().to_string();
        let description = description.into();
        self.pending_permissions.insert(
            request_id.clone(),
            PendingPermission {
                requester: requester.to_owned(),
                scopes: scopes.clone(),
                description: description.clone(),
                received_at: Instant::now(),
                deferred,
            },
        );
        self.record_audit(format!(
            "permission requested by {requester}: {}",
            scopes.join(", ")
        ));
        self.send_network_message(
            "*",
            Message::PermissionRequest {
                request_id: request_id.clone(),
                scope: scopes.join("\n"),
                description,
            },
        );
        self.network_status = self.t("Permission approval required");
        request_id
    }

    fn apply_host_config_patch(
        &mut self,
        from: &str,
        changes: Vec<wsd_net::ConfigChange>,
        revision: u64,
    ) {
        let scopes = changes.iter().try_fold(Vec::new(), |mut scopes, change| {
            scopes.extend(change_scopes(change)?);
            Ok::<_, wsd_actions::PermissionError>(scopes)
        });
        let scopes = match scopes {
            Ok(mut scopes) => {
                scopes.sort();
                scopes.dedup();
                scopes
            }
            Err(error) => {
                self.network_status = error.to_string();
                self.record_audit(format!(
                    "invalid config permission scope from {from}: {error}"
                ));
                return;
            }
        };
        if !scopes.is_empty()
            && let Err((scope, status)) = self.authorize_scopes(from, &scopes)
        {
            if status == PermissionStatus::Expired {
                self.send_network_message(
                    from,
                    Message::PermissionExpired {
                        scope: scope.clone(),
                    },
                );
            }
            let description = format!("config edit requires {}", scopes.join(", "));
            self.queue_permission_request(
                from,
                scopes,
                description,
                Some(DeferredPermission::ConfigPatch { changes, revision }),
            );
            return;
        }

        match apply_config_changes(&mut self.config, changes) {
            Ok(report) if report.changed() => {
                self.network_revision = self.network_revision.max(revision);
                self.last_synced_config = self.config.clone();
                self.request_missing_assets_from(Some(from));
                self.render_dirty = true;
                self.queue_config_save();
                self.record_audit(format!(
                    "applied configuration patch from {from}: {} changes",
                    report.added + report.replaced
                ));
            }
            Ok(_) => self.network_revision = self.network_revision.max(revision),
            Err(error) => {
                self.network_status = error.to_string();
                self.record_audit(format!(
                    "rejected invalid config patch from {from}: {error}"
                ));
            }
        }
    }

    fn handle_host_input(
        &mut self,
        from: &str,
        request_id: String,
        description: String,
        action: Option<Action>,
    ) {
        let scopes = match action.as_ref().map(sensitive_scopes).transpose() {
            Ok(Some(scopes)) => scopes,
            Ok(None) => Vec::new(),
            Err(error) => {
                self.network_status = error.to_string();
                self.record_audit(format!("invalid action scope from {from}: {error}"));
                return;
            }
        };
        if let Err((scope, status)) = self.authorize_scopes(from, &scopes) {
            if status == PermissionStatus::Expired {
                self.send_network_message(
                    from,
                    Message::PermissionExpired {
                        scope: scope.clone(),
                    },
                );
            }
            let permission_id = self.queue_permission_request(from, scopes, description, None);
            self.send_network_message(
                from,
                Message::ActionResult {
                    request_id,
                    status: ActionResultStatus::PermissionRequired,
                    message: Some(format!("approval required ({permission_id})")),
                },
            );
            return;
        }
        self.push_event_log(format!("{from}: {description} authorized"));
        self.record_audit(format!("authorized input from {from}: {description}"));
        self.send_network_message(
            from,
            Message::ActionResult {
                request_id,
                status: ActionResultStatus::Ok,
                message: Some("input authorized".into()),
            },
        );
    }

    fn receive_permission_request(
        &mut self,
        from: String,
        request_id: String,
        scope: String,
        description: String,
    ) {
        if self.settings.role != Some(AppRole::Host) && !self.is_admin {
            return;
        }
        if self.pending_permissions.contains_key(&request_id) {
            return;
        }
        let scopes = scope
            .lines()
            .map(str::trim)
            .filter(|scope| !scope.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if scopes.is_empty() {
            self.record_audit(format!("rejected empty permission scope from {from}"));
            return;
        }
        self.pending_permissions.insert(
            request_id.clone(),
            PendingPermission {
                requester: from.clone(),
                scopes: scopes.clone(),
                description: description.clone(),
                received_at: Instant::now(),
                deferred: None,
            },
        );
        if self.settings.role == Some(AppRole::Host) {
            self.send_network_message(
                "*",
                Message::PermissionRequest {
                    request_id,
                    scope: scopes.join("\n"),
                    description,
                },
            );
        } else {
            self.network_status = self.t("Permission approval required");
        }
    }

    fn submit_permission_decision(&mut self, request_id: &str, decision: PermissionDecision) {
        if self.settings.role == Some(AppRole::Host) {
            self.process_host_permission_decision(
                request_id,
                decision,
                self.local_device_id.clone(),
            );
            return;
        }
        if !self.is_admin {
            self.network_status = self.t("Admin permission required");
            return;
        }
        let Some(host) = self
            .network
            .as_ref()
            .and_then(NetworkWorker::host_public_key)
            .map(str::to_owned)
        else {
            self.network_status = self.t("Offline");
            return;
        };
        self.send_network_message(
            &host,
            Message::PermissionDecision {
                request_id: request_id.to_owned(),
                decision,
            },
        );
        self.pending_permissions.remove(request_id);
        self.network_status = self.t("Decision sent");
    }

    fn process_host_permission_decision(
        &mut self,
        request_id: &str,
        decision: PermissionDecision,
        decider: String,
    ) {
        if self.settings.role != Some(AppRole::Host) {
            return;
        }
        if decider != self.local_device_id
            && !self
                .config
                .acl
                .admins
                .iter()
                .any(|admin| admin.as_str() == decider)
        {
            self.record_audit(format!(
                "rejected permission decision from non-admin {decider}"
            ));
            return;
        }
        let Some(pending) = self.pending_permissions.get(request_id).cloned() else {
            self.record_audit(format!(
                "rejected decision for unknown permission request {request_id}"
            ));
            return;
        };
        if decision == PermissionDecision::Deny {
            self.pending_permissions.remove(request_id);
            self.send_network_message(
                &pending.requester,
                Message::PermissionDenied {
                    request_id: request_id.to_owned(),
                    reason: "host or admin denied".into(),
                },
            );
            self.record_audit(format!(
                "permission denied by {decider} for {}: {}",
                pending.requester,
                pending.scopes.join(", ")
            ));
            return;
        }
        let (grant, expires_at) = match decision {
            PermissionDecision::Once => (AclGrant::Once, None),
            PermissionDecision::Timed { expires_in_seconds } => {
                if !(1..=86_400).contains(&expires_in_seconds) {
                    self.network_status = self.t("Invalid permission duration");
                    return;
                }
                (
                    AclGrant::Timed,
                    Some(
                        OffsetDateTime::now_utc()
                            + time::Duration::seconds(expires_in_seconds as i64),
                    ),
                )
            }
            PermissionDecision::Permanent => (AclGrant::Permanent, None),
            PermissionDecision::Deny => unreachable!(),
        };
        let identity = match DeviceIdentity::load(&self.paths.identity_file()) {
            Ok(identity) => identity,
            Err(error) => {
                self.network_status = error.to_string();
                self.record_audit(format!("could not sign permission grant: {error}"));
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
                self.network_status = error.to_string();
                self.record_audit(format!("could not sign permission grant: {error}"));
                return;
            }
            entries.push(entry);
        }

        for entry in entries {
            self.config.acl.entries.retain(|existing| {
                existing.device != entry.device || existing.scope != entry.scope
            });
            self.config.acl.entries.push(entry);
        }
        self.pending_permissions.remove(request_id);
        if let Some(DeferredPermission::ConfigPatch { changes, revision }) =
            pending.deferred.as_ref()
        {
            self.apply_host_config_patch(&pending.requester, changes.clone(), *revision);
        }
        self.mark_config_dirty();
        self.send_network_message(
            "*",
            Message::AclUpdate {
                entries: self.config.acl.entries.clone(),
            },
        );
        for scope in &pending.scopes {
            self.send_network_message(
                &pending.requester,
                Message::PermissionGranted {
                    request_id: request_id.to_owned(),
                    scope: scope.clone(),
                },
            );
        }
        self.record_audit(format!(
            "permission {grant:?} granted by {decider} for {}: {}",
            pending.requester,
            pending.scopes.join(", ")
        ));
    }

    fn expire_permissions(&mut self) {
        let expired_requests = self
            .pending_permissions
            .iter()
            .filter_map(|(request_id, pending)| {
                (pending.received_at.elapsed() >= Duration::from_secs(120))
                    .then_some(request_id.clone())
            })
            .collect::<Vec<_>>();
        for request_id in expired_requests {
            if let Some(pending) = self.pending_permissions.remove(&request_id) {
                if self.settings.role == Some(AppRole::Host) {
                    self.send_network_message(
                        &pending.requester,
                        Message::PermissionDenied {
                            request_id,
                            reason: "permission request expired".into(),
                        },
                    );
                }
                self.record_audit(format!(
                    "permission request expired for {}: {}",
                    pending.requester,
                    pending.scopes.join(", ")
                ));
            }
        }
        if self.settings.role != Some(AppRole::Host) {
            return;
        }
        let expired_entries = remove_expired(&mut self.config.acl, OffsetDateTime::now_utc());
        if expired_entries.is_empty() {
            return;
        }
        for entry in &expired_entries {
            self.send_network_message(
                entry.device.as_str(),
                Message::PermissionExpired {
                    scope: entry.scope.clone(),
                },
            );
            self.record_audit(format!(
                "permission expired for {}: {}",
                entry.device.as_str(),
                entry.scope
            ));
        }
        self.mark_config_dirty();
        self.send_network_message(
            "*",
            Message::AclUpdate {
                entries: self.config.acl.entries.clone(),
            },
        );
    }

    fn verify_host_acl(&mut self, config: &mut Config) {
        let Some(host) = self
            .network
            .as_ref()
            .and_then(NetworkWorker::host_public_key)
            .map(str::to_owned)
        else {
            self.network_status = self.t("Host key unavailable");
            config.acl.entries.clear();
            return;
        };
        let mut verified = Vec::with_capacity(config.acl.entries.len());
        for entry in config.acl.entries.drain(..) {
            match verify_acl_entry(&host, &entry) {
                Ok(true) => verified.push(entry),
                Ok(false) => log::warn!("discarded ACL entry with invalid host signature"),
                Err(error) => {
                    log::warn!("discarded malformed ACL entry: {error}");
                }
            }
        }
        config.acl.entries = verified;
        self.is_admin = config
            .acl
            .admins
            .iter()
            .any(|device| device.as_str() == self.local_device_id);
    }

    fn handle_network_message(&mut self, from: String, message: Message) {
        let Some(role) = self.settings.role else {
            return;
        };
        if role == AppRole::Host
            && !self.network_peers.contains_key(&from)
            && !matches!(&message, Message::Hello { .. })
        {
            log::warn!("ignored network message from unapproved device {from}");
            return;
        }
        match (role, message) {
                (
                    AppRole::Host,
                    Message::Hello {
                        role: peer_role,
                        device_name,
                        deck_models,
                        public_key,
                        app_version,
                    },
                ) => {
                    let second_host = peer_role == Role::Host;
                    let incompatible = app_version != env!("CARGO_PKG_VERSION");
                    if self
                        .config
                        .acl
                        .blocked
                        .iter()
                        .any(|device| device.as_str() == from)
                    {
                        self.send_network_message(
                            &from,
                            Message::Reject {
                                reason: "blocked".into(),
                            },
                        );
                        self.record_audit(format!("blocked device attempted to join: {from}"));
                        return;
                    }
                    if public_key != from {
                        self.startup_warning = Some("Hello sender identity did not match".into());
                        return;
                    }
                    if second_host || incompatible {
                        let reason = if second_host {
                            "second host"
                        } else {
                            "version"
                        };
                        self.send_network_message(&from, Message::Reject { reason: reason.into() });
                        return;
                    }
                    if self.network_peers.contains_key(&from) {
                        self.welcome_network_peer(&from, peer_role);
                    } else {
                        self.pending_peers.insert(
                            from.clone(),
                            PendingPeer {
                                role: peer_role,
                                device_name,
                                deck_models,
                                app_version,
                            },
                        );
                        self.network_status = self.t("Device approval required");
                        self.push_event_log(format!(
                            "approval required for {} ({peer_role:?})",
                            self.pending_peers[&from].device_name
                        ));
                    }
                }
                (AppRole::Host, Message::ConfigSnapshotRequest) => {
                    self.send_network_message(
                        &from,
                        Message::ConfigSnapshot {
                            config: self.config.clone(),
                            revision: self.network_revision,
                        },
                    );
                }
                (AppRole::Host, Message::ConfigPatch { changes, revision }) => {
                    self.apply_host_config_patch(&from, changes, revision);
                }
                (AppRole::Host, Message::AssetRequest { sha256 }) => {
                    if let Some(bytes) = self.asset_bytes_by_sha(&sha256) {
                        self.send_network_asset(&from, sha256, bytes);
                    } else {
                        log::warn!("asset {sha256} requested by {from} is not available");
                    }
                }
                (
                    AppRole::Host,
                    Message::PermissionRequest {
                        request_id,
                        scope,
                        description,
                    },
                ) => self.receive_permission_request(from, request_id, scope, description),
                (
                    AppRole::Host,
                    Message::PermissionDecision {
                        request_id,
                        decision,
                    },
                ) => self.process_host_permission_decision(
                    &request_id,
                    decision,
                    from,
                ),
                (AppRole::Host, Message::KeyEvent {
                    deck_id,
                    key,
                    pressed,
                    timestamp_ms,
                }) => {
                    let action = pressed
                        .then(|| {
                            self.current_page()
                                .and_then(|page| page.keys.get(&key))
                                .map(|binding| binding.action.clone())
                        })
                        .flatten();
                    self.handle_host_input(
                        &from,
                        format!("{from}:{timestamp_ms}:{key}"),
                        format!(
                            "deck {deck_id} key {key} {} at {timestamp_ms}",
                            if pressed { "down" } else { "up" }
                        ),
                        action,
                    );
                }
                (AppRole::Host, Message::DialEvent {
                    deck_id,
                    dial,
                    rotation,
                    pressed,
                    timestamp_ms,
                }) => self.push_event_log(format!(
                    "{from}: deck {deck_id} dial {dial}, rotate {rotation:?}, pressed {pressed:?}, at {timestamp_ms}"
                )),
                (AppRole::Host, Message::TouchEvent {
                    deck_id,
                    kind,
                    x,
                    y,
                    end_x,
                    end_y,
                    timestamp_ms,
                }) => self.push_event_log(format!(
                    "{from}: deck {deck_id} touch {kind} {x},{y} -> {end_x:?},{end_y:?} at {timestamp_ms}"
                )),
                (
                    AppRole::Client | AppRole::User,
                    Message::ConfigSnapshot { config, revision },
                ) => {
                    self.network_revision = revision;
                    let mut authoritative = config;
                    self.verify_host_acl(&mut authoritative);
                    let mut merged = authoritative.clone();
                    let _ = merged.merge_from(&self.config);
                    self.config = merged;
                    self.last_synced_config = authoritative;
                    self.ensure_selection();
                    self.render_dirty = true;
                    self.queue_config_save();
                    self.request_missing_assets_from(None);
                }
                (
                    AppRole::Client | AppRole::User,
                    Message::ConfigPatch { changes, revision },
                ) => {
                    let mut authoritative = self.last_synced_config.clone();
                    let mut merged = self.config.clone();
                    match (
                        apply_config_changes(&mut authoritative, changes.clone()),
                        apply_config_changes(&mut merged, changes),
                    ) {
                        (Ok(_), Ok(report)) => {
                            self.last_synced_config = authoritative;
                            self.config = merged;
                            self.network_revision = self.network_revision.max(revision);
                            if report.changed() {
                                self.render_dirty = true;
                                self.queue_config_save();
                                self.request_missing_assets_from(None);
                            }
                        }
                        (_, Err(error)) | (Err(error), _) => {
                            self.network_status = error.to_string();
                            log::warn!("rejected host config patch: {error}");
                        }
                    }
                },
                (
                    AppRole::Client | AppRole::User,
                    Message::Welcome {
                        config_revision,
                        user_level,
                        ..
                    },
                ) => {
                    self.network_revision = self.network_revision.max(config_revision);
                    self.is_admin = user_level == Some(UserLevel::Admin);
                    self.network_status = self.t("Paired");
                }
                (AppRole::Client | AppRole::User, Message::Reject { reason }) => {
                    self.network_status = format!("{}: {reason}", self.t("Connection rejected"));
                    self.startup_warning = Some(self.network_status.clone());
                }
                (AppRole::Client | AppRole::User, Message::Kick) => {
                    self.network_status = self.t("Removed from room");
                    self.startup_warning = Some(self.network_status.clone());
                    if let Some(network) = self.network.as_mut() {
                        network.close_session();
                    }
                }
                (AppRole::Client | AppRole::User, Message::ActionResult {
                    status,
                    message,
                    ..
                }) => self.push_event_log(format!("{status:?}: {}", message.unwrap_or_default())),
                (AppRole::Client | AppRole::User, Message::AssetRequest { sha256 }) => {
                    if let Some(bytes) = self.asset_bytes_by_sha(&sha256) {
                        self.send_network_asset(&from, sha256, bytes);
                    }
                }
                (
                    AppRole::Client | AppRole::User,
                    Message::PermissionRequest {
                        request_id,
                        scope,
                        description,
                    },
                ) => self.receive_permission_request(from, request_id, scope, description),
                (
                    AppRole::Client | AppRole::User,
                    Message::PermissionGranted { scope, .. },
                ) => {
                    self.network_status = format!("{}: {scope}", self.t("Permission granted"));
                }
                (
                    AppRole::Client | AppRole::User,
                    Message::PermissionDenied { reason, .. },
                ) => {
                    self.network_status = format!("{}: {reason}", self.t("Permission denied"));
                }
                (
                    AppRole::Client | AppRole::User,
                    Message::PermissionExpired { scope },
                ) => {
                    self.network_status = format!("{}: {scope}", self.t("Permission expired"));
                }
                (
                    AppRole::Client | AppRole::User,
                    Message::PermissionRevoked { scope },
                ) => {
                    self.network_status = format!("{}: {scope}", self.t("Permission revoked"));
                }
                (
                    AppRole::Client | AppRole::User,
                    Message::AclUpdate { entries },
                ) => {
                    let Some(host) = self
                        .network
                        .as_ref()
                        .and_then(NetworkWorker::host_public_key)
                        .map(str::to_owned)
                    else {
                        self.network_status = self.t("Host key unavailable");
                        return;
                    };
                    let valid = entries
                        .into_iter()
                        .filter(|entry| verify_acl_entry(&host, entry).unwrap_or(false))
                        .collect::<Vec<_>>();
                    self.config.acl.entries = valid;
                    self.queue_config_save();
                }
                (
                    AppRole::Client | AppRole::User,
                    Message::SetAdmin { device_id, admin },
                ) if device_id.as_str() == self.local_device_id => {
                    self.is_admin = admin;
                    self.network_status = if admin {
                        self.t("Admin access granted")
                    } else {
                        self.t("Admin access revoked")
                    };
                }
                (_, message) => {
                    log::debug!("unhandled network message from {from}: {message:?}");
                }
            }
    }

    fn send_network_message(&self, recipient: &str, message: Message) {
        let Some(network) = self.network.as_ref() else {
            return;
        };
        if let Err(error) = network.send(recipient, message) {
            log::warn!("could not send network message to {recipient}: {error}");
        }
    }

    fn welcome_network_peer(&mut self, device_id: &str, role: Role) {
        self.network_peers.insert(device_id.to_owned(), role);
        let user_level = match role {
            Role::User
                if self
                    .config
                    .acl
                    .admins
                    .iter()
                    .any(|admin| admin.as_str() == device_id) =>
            {
                Some(UserLevel::Admin)
            }
            Role::User => Some(UserLevel::User),
            Role::Host | Role::Client => None,
        };
        self.send_network_message(
            device_id,
            Message::Welcome {
                role,
                user_level,
                config_revision: self.network_revision,
            },
        );
        self.send_network_message(
            device_id,
            Message::ConfigSnapshot {
                config: self.config.clone(),
                revision: self.network_revision,
            },
        );
        self.request_missing_assets_from(Some(device_id));
        self.record_audit(format!("accepted {role:?} device {device_id}"));
    }

    fn approve_pending_peer(&mut self, device_id: &str) {
        if let Some(peer) = self.pending_peers.remove(device_id) {
            self.push_event_log(format!("approved {}", peer.device_name));
            self.welcome_network_peer(device_id, peer.role);
        }
    }

    fn reject_pending_peer(&mut self, device_id: &str) {
        if let Some(peer) = self.pending_peers.remove(device_id) {
            self.push_event_log(format!("rejected {}", peer.device_name));
            self.send_network_message(
                device_id,
                Message::Reject {
                    reason: "host rejected device".into(),
                },
            );
        }
    }

    fn set_peer_admin(&mut self, device_id: &str, admin: bool) {
        let device = DeviceId::from(device_id);
        self.config
            .acl
            .admins
            .retain(|existing| existing != &device);
        if admin {
            self.config.acl.admins.push(device.clone());
        }
        self.mark_config_dirty();
        self.send_network_message(
            device_id,
            Message::SetAdmin {
                device_id: device,
                admin,
            },
        );
        self.record_audit(format!(
            "{} admin access for {device_id}",
            if admin { "granted" } else { "revoked" }
        ));
    }

    fn kick_peer(&mut self, device_id: &str, block: bool) {
        if block {
            let device = DeviceId::from(device_id);
            if !self.config.acl.blocked.contains(&device) {
                self.config.acl.blocked.push(device);
            }
            self.mark_config_dirty();
        }
        self.send_network_message(device_id, Message::Kick);
        self.network_peers.remove(device_id);
        self.record_audit(format!(
            "{} {device_id}",
            if block { "blocked" } else { "kicked" }
        ));
    }

    fn revoke_permission(&mut self, device_id: &str, scope: &str) {
        let device = DeviceId::from(device_id);
        let before = self.config.acl.entries.len();
        self.config
            .acl
            .entries
            .retain(|entry| entry.device != device || entry.scope != scope);
        if before == self.config.acl.entries.len() {
            return;
        }
        self.mark_config_dirty();
        self.send_network_message(
            device_id,
            Message::PermissionRevoked {
                scope: scope.to_owned(),
            },
        );
        self.send_network_message(
            "*",
            Message::AclUpdate {
                entries: self.config.acl.entries.clone(),
            },
        );
        self.record_audit(format!("revoked {scope} from {device_id}"));
    }

    fn send_network_asset(&self, recipient: &str, sha256: String, bytes: Vec<u8>) {
        let Some(network) = self.network.as_ref() else {
            return;
        };
        if let Err(error) = network.send_asset(recipient, sha256, bytes) {
            log::warn!("could not send network asset: {error}");
        }
    }

    fn push_event_log(&mut self, event: String) {
        self.event_log.push_back(event);
        while self.event_log.len() > MAX_EVENTS {
            self.event_log.pop_front();
        }
    }

    fn configured_assets(&self) -> BTreeMap<String, Option<String>> {
        let mut assets = BTreeMap::new();
        for profile in &self.config.profiles {
            for page in &profile.pages {
                for key in page.keys.values() {
                    remember_asset(&mut assets, key.appearance.image.as_ref());
                    for state in &key.states {
                        remember_asset(&mut assets, state.appearance.image.as_ref());
                    }
                }
                for dial in page.dials.values() {
                    remember_asset(&mut assets, dial.appearance.image.as_ref());
                }
                if let Some(strip) = page.touchstrip.as_ref() {
                    for segment in &strip.segments {
                        remember_asset(&mut assets, segment.appearance.image.as_ref());
                    }
                }
            }
        }
        assets
    }

    fn request_missing_assets_from(&self, requested_from: Option<&str>) {
        let recipient = requested_from.or_else(|| {
            self.network
                .as_ref()
                .and_then(NetworkWorker::host_public_key)
        });
        let Some(recipient) = recipient else {
            return;
        };
        for (sha256, file_name) in self.configured_assets() {
            let exists = file_name
                .as_ref()
                .is_some_and(|name| self.pending_assets.contains_key(name))
                || file_name
                    .as_ref()
                    .is_some_and(|name| self.paths.assets_dir().join(name).is_file());
            if !exists {
                self.send_network_message(
                    recipient,
                    Message::AssetRequest {
                        sha256: sha256.clone(),
                    },
                );
            }
        }
    }

    fn asset_bytes_by_sha(&self, sha256: &str) -> Option<Vec<u8>> {
        let file_name = self
            .configured_assets()
            .get(sha256)
            .and_then(Clone::clone)?;
        let bytes = self
            .pending_assets
            .get(&file_name)
            .cloned()
            .or_else(|| fs::read(self.paths.assets_dir().join(file_name)).ok())?;
        let actual = Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        (actual == sha256).then_some(bytes)
    }

    fn save_received_asset(&mut self, sha256: &str, bytes: Vec<u8>) -> Result<(), String> {
        let file_name = self
            .configured_assets()
            .get(sha256)
            .and_then(Clone::clone)
            .ok_or_else(|| {
                "asset was not referenced by the synchronized configuration".to_owned()
            })?;
        self.pending_assets.insert(file_name.clone(), bytes.clone());
        self.queue_write(
            "asset",
            self.paths.assets_dir().join(file_name),
            bytes,
            Access::Default,
        );
        self.render_dirty = true;
        Ok(())
    }

    fn mark_settings_dirty(&mut self) {
        self.settings_dirty_at = Some(Instant::now());
        self.save_status = self.t("Save queued");
    }

    fn queue_config_save(&mut self) {
        self.sync_network_config();
        match self.config.to_json() {
            Ok(bytes) => self.queue_write(
                "configuration",
                self.config_store.path().to_owned(),
                bytes,
                Access::Default,
            ),
            Err(error) => {
                self.save_status = error.to_string();
                log::error!("configuration save rejected: {error}");
            }
        }
        self.config_dirty_at = None;
    }

    fn queue_settings_save(&mut self) {
        match AppPaths::encode_settings(&self.settings) {
            Ok(bytes) => {
                let path = self.paths.settings_file();
                self.queue_write("settings", path, bytes, Access::Default);
            }
            Err(error) => {
                self.save_status = error.to_string();
                log::error!("settings save rejected: {error}");
            }
        }
        self.settings_dirty_at = None;
    }

    fn queue_write(&mut self, label: &'static str, path: PathBuf, bytes: Vec<u8>, access: Access) {
        let failures = self.save_failure_sender.clone();
        self.file_writer.write_or(&path, bytes, access, move || {
            let _ = failures.send(label.to_owned());
        });
    }

    fn flush(&mut self) {
        if self.config_dirty_at.is_some() {
            self.queue_config_save();
        }
        if self.settings_dirty_at.is_some() {
            self.queue_settings_save();
        }
        if !self.file_writer.flush(fastframe_file::FLUSH_TIMEOUT) {
            log::warn!("not all pending editor writes completed before shutdown");
        }
    }

    fn save_all(&mut self) {
        self.queue_config_save();
        self.queue_settings_save();
    }

    fn process_background(&mut self, ctx: &egui::Context) {
        self.expire_permissions();
        let network_updates = self
            .network
            .as_mut()
            .map(NetworkWorker::poll)
            .unwrap_or_default();
        for update in network_updates {
            self.handle_network_update(update);
        }
        for failure in self.save_failures.try_iter() {
            self.save_status = self.t("Saving failed; try again");
            log::warn!("could not save {failure}");
        }
        for signal in self.signals.try_iter() {
            match signal {
                AppSignal::Show => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                AppSignal::Wake => {}
            }
        }
        let tray_events = self.tray.as_ref().map(Tray::events).unwrap_or_default();
        for event in tray_events {
            match event {
                TrayEvent::Show | TrayEvent::Toggle | TrayEvent::Menu("show") => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                TrayEvent::Menu("save") => self.save_all(),
                TrayEvent::Menu("quit") => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                TrayEvent::Menu(_) => {}
            }
        }

        let now = Instant::now();
        if self
            .config_dirty_at
            .is_some_and(|at| now.duration_since(at) >= SAVE_DELAY)
        {
            self.queue_config_save();
        }
        if self
            .settings_dirty_at
            .is_some_and(|at| now.duration_since(at) >= SAVE_DELAY)
        {
            self.queue_settings_save();
        }
    }

    fn current_profile(&self) -> Option<&Profile> {
        self.config.active_profile()
    }

    fn current_profile_mut(&mut self) -> Option<&mut Profile> {
        self.config.active_profile_mut()
    }

    fn current_page(&self) -> Option<&Page> {
        self.current_profile()?.page(self.active_page)
    }

    fn current_page_mut(&mut self) -> Option<&mut Page> {
        let active_page = self.active_page;
        self.current_profile_mut()?.page_mut(active_page)
    }

    fn ensure_selection(&mut self) {
        if self.config.profiles.is_empty() {
            self.config = Config::new("Default", DeviceId::from("local-editor"));
            if let Some(profile) = self.config.active_profile_mut() {
                self.active_page = profile.home;
            }
        }
        if self.current_profile().is_none() {
            self.config.active_profile = self.config.profiles[0].id;
        }
        if self.current_page().is_none()
            && let Some(profile) = self.current_profile()
        {
            self.active_page = profile.home;
        }
    }

    fn refresh_virtual(&mut self, ctx: &egui::Context) {
        if !self.render_dirty {
            return;
        }
        self.render_dirty = false;
        if self.settings.virtual_model != self.virtual_deck.model() {
            self.virtual_deck =
                VirtualDeck::new("local-virtual-deck", self.settings.virtual_model.clone());
            self.textures.clear();
        }

        let Some(page) = self.current_page().cloned() else {
            return;
        };
        let layout = self.virtual_deck.layout().clone();
        let (width, height) = layout.image_size.unwrap_or((72, 72));
        for key in 0..layout.key_count {
            let Some(key_data) = page.keys.get(&key) else {
                let _ = self.virtual_deck.clear_key(key);
                self.textures.remove(&key);
                continue;
            };
            let media_bytes = key_data
                .appearance
                .image
                .as_ref()
                .and_then(|asset| self.asset_bytes(asset));
            let media = media_bytes.as_deref().map(|bytes| {
                match key_data
                    .appearance
                    .image
                    .as_ref()
                    .and_then(|asset| asset.media_type.as_deref())
                {
                    Some("image/gif") => KeyMedia::Gif(bytes),
                    _ => KeyMedia::Raster(bytes),
                }
            });
            match self.renderer.render(
                u32::from(width),
                u32::from(height),
                &key_data.appearance,
                media,
                key_data.appearance.live_status.as_deref(),
            ) {
                Ok(animation) => {
                    if let Err(error) = self.virtual_deck.set_key_animation(key, animation) {
                        self.startup_warning = Some(error.to_string());
                    }
                }
                Err(error) => self.startup_warning = Some(error.to_string()),
            }
        }
        self.sync_textures(ctx);
    }

    fn asset_bytes(&self, asset: &AssetReference) -> Option<Vec<u8>> {
        let file_name = asset.file_name.as_deref()?;
        self.pending_assets
            .get(file_name)
            .cloned()
            .or_else(|| fs::read(self.paths.assets_dir().join(file_name)).ok())
    }

    fn sync_textures(&mut self, ctx: &egui::Context) {
        self.textures
            .retain(|key, _| self.virtual_deck.key_frame(*key).is_some());

        let layout = self.virtual_deck.layout().clone();
        for key in 0..layout.key_count {
            let Some(frame) = self.virtual_deck.key_frame(key) else {
                continue;
            };
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [frame.width() as usize, frame.height() as usize],
                frame.as_raw(),
            );
            match self.textures.get_mut(&key) {
                Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
                None => {
                    self.textures.insert(
                        key,
                        ctx.load_texture(
                            format!("wireless-stream-deck-key-{key}"),
                            image,
                            egui::TextureOptions::LINEAR,
                        ),
                    );
                }
            }
        }
    }

    fn tick_virtual(&mut self, ctx: &egui::Context) {
        match self.virtual_deck.tick(Instant::now()) {
            Ok(changed) if !changed.is_empty() => {
                self.sync_textures(ctx);
                ctx.request_repaint_after(Duration::from_millis(16));
            }
            Ok(_) => {}
            Err(error) => self.startup_warning = Some(error.to_string()),
        }
        match self.virtual_deck.poll_events(Duration::ZERO) {
            Ok(events) => {
                for event in events {
                    self.forward_deck_event("local-virtual-deck", event);
                }
            }
            Err(error) => self.startup_warning = Some(error.to_string()),
        }
    }

    fn handle_dropped_file(&mut self, ctx: &egui::Context) {
        if self.settings.role == Some(AppRole::Client) {
            return;
        }
        let Some(key_index) = self.selected_key else {
            return;
        };
        let files = ctx.input(|input| input.raw.dropped_files.clone());
        for file in files {
            let path = file.path().to_path_buf();
            let Some((extension, media_type)) = media_extension(&path) else {
                self.startup_warning = Some(self.t("Drop PNG, JPEG, or GIF here"));
                continue;
            };
            let bytes = match file.bytes() {
                Ok(bytes) => bytes,
                Err(error) => {
                    self.startup_warning = Some(error);
                    continue;
                }
            };
            if let Err(error) = image::load_from_memory(&bytes) {
                self.startup_warning = Some(error.to_string());
                continue;
            }

            let hash = Sha256::digest(&bytes)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            let file_name = format!("{hash}.{extension}");
            let destination = self.paths.assets_dir().join(&file_name);
            self.pending_assets.insert(file_name.clone(), bytes.clone());
            self.queue_write("asset", destination, bytes, Access::Default);
            let mut changed = false;
            if let Some(key) = self
                .current_page_mut()
                .and_then(|page| page.keys.get_mut(&key_index))
            {
                key.appearance.image = Some(AssetReference {
                    sha256: hash,
                    file_name: Some(file_name),
                    media_type: Some(media_type.into()),
                });
                touch_revision(&mut key.rev);
                changed = true;
            }
            if changed {
                self.mark_config_dirty();
            }
        }
    }

    fn choose_role(&mut self, role: AppRole) {
        self.settings.role = Some(role);
        self.screen = if role == AppRole::Client {
            Screen::VirtualDeck
        } else {
            Screen::Editor
        };
        self.mark_settings_dirty();
        self.restart_network();
    }

    fn refresh_tray_labels(&mut self) {
        let show = self.t("Show window");
        let save = self.t("Save");
        let quit = self.t("Quit");
        let Some(tray) = self.tray.as_mut() else {
            return;
        };
        tray.set_label("show", show);
        tray.set_label("save", save);
        tray.set_label("quit", quit);
    }

    fn set_page_from_profile(&mut self) {
        if let Some(profile) = self.current_profile() {
            self.active_page = profile.home;
        }
        self.selected_key = None;
        self.render_dirty = true;
    }

    fn show_role_wizard(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(36.0);
            ui.heading(self.t("Choose a role"));
            ui.add_space(16.0);
            for (role, description) in [
                (
                    AppRole::Host,
                    "Runs every action and owns the authoritative configuration.",
                ),
                (
                    AppRole::Client,
                    "Connects a physical or virtual deck and reports inputs.",
                ),
                (
                    AppRole::User,
                    "Edits layouts remotely without executing actions locally.",
                ),
            ] {
                ui.group(|ui| {
                    let label = match role {
                        AppRole::Host => self.t("Host"),
                        AppRole::Client => self.t("Client"),
                        AppRole::User => self.t("User"),
                    };
                    ui.heading(label);
                    ui.label(self.t(description));
                    if ui.button(format!("{} →", self.t("Continue"))).clicked() {
                        self.choose_role(role);
                    }
                });
                ui.add_space(8.0);
            }
            ui.horizontal(|ui| {
                ui.label(self.t("Language"));
                for locale in [Locale::English, Locale::German] {
                    if ui
                        .selectable_label(self.settings.locale == locale, locale.native_name())
                        .clicked()
                    {
                        self.settings.locale = locale;
                        self.refresh_tray_labels();
                        self.mark_settings_dirty();
                    }
                }
            });
        });
    }

    fn show_header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(self.t("Wireless Stream Deck"));
            ui.separator();
            if self.settings.role != Some(AppRole::Client)
                && ui
                    .selectable_label(self.screen == Screen::Editor, self.t("Editor"))
                    .clicked()
            {
                self.screen = Screen::Editor;
            }
            if ui
                .selectable_label(self.screen == Screen::VirtualDeck, self.t("Virtual deck"))
                .clicked()
            {
                self.screen = Screen::VirtualDeck;
            }
            if ui
                .selectable_label(self.screen == Screen::Settings, self.t("Settings"))
                .clicked()
            {
                self.screen = Screen::Settings;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !self.pending_peers.is_empty() {
                    ui.colored_label(
                        egui::Color32::YELLOW,
                        format!(
                            "{}: {}",
                            self.t("Pending devices"),
                            self.pending_peers.len()
                        ),
                    );
                }
                if ui.button(self.t("Save")).clicked() {
                    self.save_all();
                }
                ui.label(&self.network_status);
                if !self.save_status.is_empty() {
                    ui.label(&self.save_status);
                }
            });
        });
    }

    fn show_editor(&mut self, ui: &mut egui::Ui) {
        self.ensure_selection();
        ui.columns(3, |columns| {
            self.show_navigation(&mut columns[0]);
            self.show_key_grid(&mut columns[1], true);
            self.show_inspector(&mut columns[2]);
        });
    }

    fn show_navigation(&mut self, ui: &mut egui::Ui) {
        ui.heading(self.t("Profiles"));
        let profiles = self
            .config
            .profiles
            .iter()
            .map(|profile| (profile.id, profile.name.clone()))
            .collect::<Vec<_>>();
        let active_name = profiles
            .iter()
            .find(|(id, _)| *id == self.config.active_profile)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| self.t("Profile"));
        egui::ComboBox::from_id_salt("profile-selector")
            .selected_text(active_name)
            .show_ui(ui, |ui| {
                for (id, name) in profiles {
                    if ui
                        .selectable_label(id == self.config.active_profile, name)
                        .clicked()
                    {
                        self.config.active_profile = id;
                        self.set_page_from_profile();
                    }
                }
            });
        ui.horizontal(|ui| {
            if ui.button(self.t("Add profile")).clicked() {
                let profile = Profile::new("Profile", DeviceId::from("local-editor"));
                self.active_page = profile.home;
                self.config.active_profile = profile.id;
                self.config.profiles.push(profile);
                self.selected_key = None;
                self.mark_config_dirty();
            }
            if self.config.profiles.len() > 1 && ui.button("−").clicked() {
                let active = self.config.active_profile;
                self.config.profiles.retain(|profile| profile.id != active);
                self.config.active_profile = self.config.profiles[0].id;
                self.set_page_from_profile();
                self.mark_config_dirty();
            }
        });

        if let Some(profile) = self.current_profile_mut() {
            let changed = ui.text_edit_singleline(&mut profile.name).changed();
            if changed {
                touch_revision(&mut profile.rev);
                self.mark_config_dirty();
            }
        }

        ui.add_space(18.0);
        ui.heading(self.t("Pages"));
        let pages = self
            .current_profile()
            .map(|profile| {
                profile
                    .pages
                    .iter()
                    .map(|page| (page.id, page.name.clone()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let page_name = pages
            .iter()
            .find(|(id, _)| *id == self.active_page)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| self.t("Page"));
        egui::ComboBox::from_id_salt("page-selector")
            .selected_text(page_name)
            .show_ui(ui, |ui| {
                for (id, name) in pages {
                    if ui.selectable_label(id == self.active_page, name).clicked() {
                        self.active_page = id;
                        self.selected_key = None;
                        self.render_dirty = true;
                    }
                }
            });
        ui.horizontal(|ui| {
            if ui.button(self.t("Add page")).clicked() {
                let page_id = {
                    let page = Page::new("Page", DeviceId::from("local-editor"));
                    let page_id = page.id;
                    if let Some(profile) = self.current_profile_mut() {
                        profile.pages.push(page);
                        touch_revision(&mut profile.rev);
                    }
                    page_id
                };
                self.active_page = page_id;
                self.selected_key = None;
                self.mark_config_dirty();
            }
            let can_remove = self
                .current_profile()
                .is_some_and(|profile| profile.pages.len() > 1);
            if can_remove && ui.button("−").clicked() {
                let active = self.active_page;
                let mut next_page = None;
                if let Some(profile) = self.current_profile_mut() {
                    profile.pages.retain(|page| page.id != active);
                    if profile.home == active {
                        profile.home = profile.pages[0].id;
                    }
                    next_page = Some(profile.home);
                    touch_revision(&mut profile.rev);
                }
                if let Some(next_page) = next_page {
                    self.active_page = next_page;
                }
                self.selected_key = None;
                self.mark_config_dirty();
            }
        });

        if let Some(page) = self.current_page_mut() {
            let changed = ui.text_edit_singleline(&mut page.name).changed();
            if changed {
                touch_revision(&mut page.rev);
                self.mark_config_dirty();
            }
        }
    }

    fn show_key_grid(&mut self, ui: &mut egui::Ui, editable: bool) {
        let layout = self.virtual_deck.layout().clone();
        ui.heading(format!(
            "{} – {}",
            self.t("Page"),
            self.current_page().map_or("", |page| page.name.as_str())
        ));
        ui.label(self.t("Drag keys to reorder them"));
        let mut target = None;
        for row in 0..layout.rows {
            ui.horizontal(|ui| {
                for column in 0..layout.columns {
                    let key = row * layout.columns + column;
                    let texture = self.textures.get(&key).cloned();
                    let sense = if editable {
                        egui::Sense::click_and_drag()
                    } else {
                        egui::Sense::click()
                    };
                    let (rect, response) = ui.allocate_exact_size(egui::vec2(82.0, 82.0), sense);
                    ui.painter().rect_filled(
                        rect,
                        8.0,
                        if self.selected_key == Some(key) {
                            ui.visuals().selection.bg_fill
                        } else {
                            ui.visuals().widgets.inactive.bg_fill
                        },
                    );
                    if let Some(texture) = texture {
                        ui.painter().image(
                            texture.id(),
                            rect.shrink(4.0),
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            egui::Color32::WHITE,
                        );
                    } else {
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            key + 1,
                            egui::FontId::proportional(18.0),
                            ui.visuals().text_color(),
                        );
                    }
                    if self.selected_key == Some(key) {
                        ui.painter().rect_stroke(
                            rect,
                            8.0,
                            egui::Stroke::new(2.0, ui.visuals().selection.stroke.color),
                            egui::StrokeKind::Inside,
                        );
                    }

                    if response.clicked() {
                        if editable {
                            self.selected_key = Some(key);
                        } else {
                            self.push_virtual_event(DeckEvent::KeyDown(key));
                            self.push_virtual_event(DeckEvent::KeyUp(key));
                        }
                    }
                    if editable && response.drag_started() {
                        ui.memory_mut(|memory| {
                            memory.data.insert_temp(egui::Id::new(DRAG_KEY), key)
                        });
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    }
                    if editable && response.dragged() {
                        ui.ctx().request_repaint();
                    }
                    if editable
                        && response.hovered()
                        && ui.input(|input| input.pointer.any_released())
                    {
                        let source = ui.memory_mut(|memory| {
                            memory.data.remove_temp::<u8>(egui::Id::new(DRAG_KEY))
                        });
                        if let Some(source) = source {
                            target = Some((source, key));
                        }
                    }
                }
            });
        }
        if editable && let Some((source, target)) = target {
            self.reorder_keys(source, target);
        }
    }

    fn reorder_keys(&mut self, source: u8, target: u8) {
        if source == target {
            return;
        }
        let Some(page) = self.current_page_mut() else {
            return;
        };
        let source_key = page.keys.remove(&source);
        let target_key = page.keys.remove(&target);
        if let Some(source_key) = source_key {
            page.keys.insert(target, source_key);
        }
        if let Some(target_key) = target_key {
            page.keys.insert(source, target_key);
        }
        touch_revision(&mut page.rev);
        self.selected_key = Some(target);
        self.mark_config_dirty();
    }

    fn show_inspector(&mut self, ui: &mut egui::Ui) {
        let Some(key_index) = self.selected_key else {
            ui.heading(self.t("Key"));
            ui.label(self.t("No key selected"));
            return;
        };
        ui.heading(format!("{} {}", self.t("Key"), key_index + 1));
        let is_present = self
            .current_page()
            .is_some_and(|page| page.keys.contains_key(&key_index));
        if !is_present {
            if ui.button(self.t("Action")).clicked() {
                if let Some(page) = self.current_page_mut() {
                    page.keys.insert(
                        key_index,
                        Key {
                            rev: Rev::new(
                                1,
                                OffsetDateTime::now_utc(),
                                DeviceId::from("local-editor"),
                            ),
                            ..Key::default()
                        },
                    );
                    touch_revision(&mut page.rev);
                }
                self.mark_config_dirty();
            }
            return;
        }

        ui.heading(self.t("Appearance"));
        let locale = self.settings.locale;
        let none_label = self.t("None");
        let drop_label = self.t("Drop PNG, JPEG, or GIF here");
        let action_label = self.t("Action");
        let icon_names = fastframe_icons::lucide::ALL
            .iter()
            .map(|(name, _)| *name)
            .collect::<Vec<_>>();
        let mut changed = false;
        {
            let Some(key) = self
                .current_page_mut()
                .and_then(|page| page.keys.get_mut(&key_index))
            else {
                return;
            };
            changed |= ui.text_edit_singleline(&mut key.appearance.title).changed();
            changed |= ui
                .add(
                    egui::DragValue::new(&mut key.appearance.title_size)
                        .range(8..=32)
                        .suffix(" px"),
                )
                .changed();
            ui.horizontal(|ui| {
                for (position, label) in [
                    (TextPosition::Top, "↑"),
                    (TextPosition::Center, "•"),
                    (TextPosition::Bottom, "↓"),
                ] {
                    if ui
                        .selectable_label(key.appearance.title_position == position, label)
                        .clicked()
                    {
                        key.appearance.title_position = position;
                        changed = true;
                    }
                }
            });

            let selected_icon = key
                .appearance
                .icon
                .clone()
                .unwrap_or_else(|| none_label.clone());
            egui::ComboBox::from_id_salt("key-icon")
                .selected_text(selected_icon)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(key.appearance.icon.is_none(), &none_label)
                        .clicked()
                    {
                        key.appearance.icon = None;
                        changed = true;
                    }
                    for icon in icon_names {
                        if ui
                            .selectable_label(key.appearance.icon.as_deref() == Some(icon), icon)
                            .clicked()
                        {
                            key.appearance.icon = Some(icon.into());
                            changed = true;
                        }
                    }
                });

            ui.label(drop_label);
            ui.add_space(10.0);
            ui.separator();
            ui.heading(action_label);
            changed |= edit_action(ui, &mut key.action, locale);
            if changed {
                touch_revision(&mut key.rev);
            }
        }
        if changed {
            self.mark_config_dirty();
        }
    }

    fn show_virtual_deck(&mut self, ui: &mut egui::Ui) {
        ui.heading(self.t("Virtual deck"));
        if let Some(startup_warning) = self.startup_warning.as_deref() {
            ui.colored_label(egui::Color32::YELLOW, startup_warning);
        }
        self.show_key_grid(ui, false);
        ui.add_space(8.0);
        let layout = self.virtual_deck.layout().clone();
        if layout.dial_count > 0 {
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    for dial in 0..layout.dial_count {
                        if ui.button(format!("− {}", dial + 1)).clicked() {
                            self.push_virtual_event(DeckEvent::DialRotate { dial, delta: -1 });
                        }
                        if ui.button(format!("+ {}", dial + 1)).clicked() {
                            self.push_virtual_event(DeckEvent::DialRotate { dial, delta: 1 });
                        }
                    }
                });
            });
        }
        if let Some(size) = self.virtual_deck.touchstrip_size() {
            let strip = ui.allocate_response(
                egui::vec2(ui.available_width().min(520.0), 72.0),
                egui::Sense::click(),
            );
            ui.painter()
                .rect_filled(strip.rect, 6.0, ui.visuals().widgets.inactive.bg_fill);
            ui.painter().text(
                strip.rect.center(),
                egui::Align2::CENTER_CENTER,
                format!("{}x{}", size.0, size.1),
                egui::FontId::monospace(13.0),
                ui.visuals().text_color(),
            );
            if let Some(position) = strip.interact_pointer_pos() {
                let x =
                    ((position.x - strip.rect.left()) / strip.rect.width() * size.0 as f32) as u16;
                let y =
                    ((position.y - strip.rect.top()) / strip.rect.height() * size.1 as f32) as u16;
                if strip.clicked() {
                    self.push_virtual_event(DeckEvent::TouchPress(wsd_deck::TouchCoordinates {
                        x,
                        y,
                    }));
                }
            }
        }

        ui.separator();
        for event in self.event_log.iter().rev().take(12) {
            ui.monospace(event);
        }
    }

    fn push_virtual_event(&mut self, event: DeckEvent) {
        match self.virtual_deck.push_event(event) {
            Ok(()) => {
                self.push_event_log(format!("{event:?}"));
            }
            Err(error) => self.startup_warning = Some(error.to_string()),
        }
    }

    fn forward_deck_event(&mut self, deck_id: &str, event: DeckEvent) {
        if self.settings.role != Some(AppRole::Client) && self.settings.role != Some(AppRole::User)
        {
            return;
        }
        let host = self
            .network
            .as_ref()
            .and_then(NetworkWorker::host_public_key)
            .map(str::to_owned);
        let Some(host) = host else {
            return;
        };
        let timestamp_ms = OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000;
        let Ok(timestamp_ms) = i64::try_from(timestamp_ms) else {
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
            DeckEvent::TouchPointDown(point) | DeckEvent::TouchPointUp(point) => {
                Message::TouchEvent {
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
                }
            }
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
        self.send_network_message(&host, message);
    }

    fn show_settings(&mut self, ui: &mut egui::Ui) {
        ui.heading(self.t("Settings"));
        ui.horizontal(|ui| {
            ui.label(self.t("Role"));
            for role in [AppRole::Host, AppRole::Client, AppRole::User] {
                let label = match role {
                    AppRole::Host => self.t("Host"),
                    AppRole::Client => self.t("Client"),
                    AppRole::User => self.t("User"),
                };
                if ui
                    .selectable_label(self.settings.role == Some(role), label)
                    .clicked()
                {
                    self.settings.role = Some(role);
                    self.screen = if role == AppRole::Client {
                        Screen::VirtualDeck
                    } else {
                        Screen::Editor
                    };
                    self.mark_settings_dirty();
                    self.restart_network();
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(self.t("Language"));
            for locale in [Locale::English, Locale::German] {
                if ui
                    .selectable_label(self.settings.locale == locale, locale.native_name())
                    .clicked()
                {
                    self.settings.locale = locale;
                    self.refresh_tray_labels();
                    self.mark_settings_dirty();
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(self.t("Theme"));
            for (choice, label) in [
                (ThemePreference::System, self.t("System")),
                (ThemePreference::Light, self.t("Light")),
                (ThemePreference::Dark, self.t("Dark")),
            ] {
                if ui
                    .selectable_label(self.settings.theme == choice, label)
                    .clicked()
                {
                    self.settings.theme = choice;
                    self.mark_settings_dirty();
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(self.t("Deck model"));
            for model in [
                DeckModel::Original,
                DeckModel::Mk2,
                DeckModel::Mini,
                DeckModel::Xl,
                DeckModel::Neo,
                DeckModel::Plus,
            ] {
                let selected = self.settings.virtual_model == model;
                if ui
                    .selectable_label(selected, format!("{model:?}"))
                    .clicked()
                {
                    self.settings.virtual_model = model;
                    self.render_dirty = true;
                    self.mark_settings_dirty();
                }
            }
        });
        ui.separator();
        ui.heading(self.t("Networking"));
        ui.label(format!("{}: {}", self.t("Status"), self.network_status));
        if let Some(room) = self.network.as_ref().and_then(NetworkWorker::room) {
            ui.label(format!("{}: {}", self.t("Room"), room.room_id));
        }
        let mut network_changed = false;
        network_changed |= ui
            .text_edit_singleline(&mut self.settings.network.device_name)
            .on_hover_text(self.t("Device name"))
            .changed();
        network_changed |= ui
            .text_edit_singleline(&mut self.settings.network.api_base_url)
            .on_hover_text(self.t("API base URL"))
            .changed();
        network_changed |= ui
            .text_edit_singleline(&mut self.settings.network.supabase_url)
            .on_hover_text(self.t("Supabase project URL"))
            .changed();
        let anon_key_hint = self.t("Supabase anon key");
        network_changed |= ui
            .add(
                egui::TextEdit::singleline(&mut self.settings.network.anon_key)
                    .password(true)
                    .hint_text(anon_key_hint),
            )
            .changed();
        if network_changed {
            self.mark_settings_dirty();
        }
        ui.horizontal(|ui| {
            if ui.button(self.t("Connect")).clicked() {
                self.restart_network();
            }
            match self.settings.role {
                Some(AppRole::Host) => {
                    if ui.button(self.t("Create room")).clicked() {
                        match self.network.as_ref().map(NetworkWorker::create_room) {
                            Some(Ok(())) => self.network_status = self.t("Creating room"),
                            Some(Err(error)) => self.network_status = error,
                            None => self.network_status = self.t("Networking unavailable"),
                        }
                    }
                    if ui.button(self.t("Generate pairing code")).clicked() {
                        match self
                            .network
                            .as_ref()
                            .map(NetworkWorker::create_pairing_code)
                        {
                            Some(Ok(())) => self.network_status = self.t("Generating code"),
                            Some(Err(error)) => self.network_status = error,
                            None => self.network_status = self.t("Networking unavailable"),
                        }
                    }
                }
                Some(AppRole::Client | AppRole::User) => {
                    ui.text_edit_singleline(&mut self.pairing_code_input);
                    if ui.button(self.t("Pair")).clicked() {
                        match self
                            .network
                            .as_ref()
                            .map(|network| network.join_with_code(&self.pairing_code_input))
                        {
                            Some(Ok(())) => self.network_status = self.t("Pairing"),
                            Some(Err(error)) => self.network_status = error,
                            None => self.network_status = self.t("Networking unavailable"),
                        }
                    }
                }
                None => {}
            }
        });
        if let Some(code) = self.pairing_code.as_deref() {
            ui.heading(code);
            if let Some(expires_at) = self.pairing_expires_at.as_deref() {
                ui.label(format!("{}: {expires_at}", self.t("Expires")));
            }
        }
        if self.settings.role == Some(AppRole::Host) {
            let pending = self
                .pending_peers
                .iter()
                .map(|(device_id, peer)| {
                    (
                        device_id.clone(),
                        peer.device_name.clone(),
                        peer.role,
                        peer.deck_models.clone(),
                        peer.app_version.clone(),
                    )
                })
                .collect::<Vec<_>>();
            let mut decision = None;
            for (device_id, device_name, role, deck_models, app_version) in pending {
                ui.group(|ui| {
                    ui.heading(format!("{device_name} ({role:?})"));
                    ui.label(format!("{deck_models:?}, v{app_version}"));
                    ui.horizontal(|ui| {
                        if ui.button(self.t("Allow")).clicked() {
                            decision = Some((device_id.clone(), true));
                        }
                        if ui.button(self.t("Reject")).clicked() {
                            decision = Some((device_id, false));
                        }
                    });
                });
            }
            if let Some((device_id, approved)) = decision {
                if approved {
                    self.approve_pending_peer(&device_id);
                } else {
                    self.reject_pending_peer(&device_id);
                }
            }
        }
        if self.settings.role == Some(AppRole::Host) || self.is_admin {
            ui.separator();
            ui.heading(self.t("Permission requests"));
            ui.horizontal(|ui| {
                ui.label(self.t("Custom minutes"));
                ui.add(egui::DragValue::new(&mut self.permission_minutes).range(1..=1440));
            });
            let permissions = self
                .pending_permissions
                .iter()
                .map(|(request_id, request)| {
                    (
                        request_id.clone(),
                        request.requester.clone(),
                        request.scopes.clone(),
                        request.description.clone(),
                    )
                })
                .collect::<Vec<_>>();
            let mut permission_decision = None;
            for (request_id, requester, scopes, description) in permissions {
                ui.group(|ui| {
                    ui.heading(description);
                    ui.label(format!("{}: {requester}", self.t("Requesting device")));
                    ui.label(scopes.join(", "));
                    ui.horizontal(|ui| {
                        if ui.button(self.t("Allow once")).clicked() {
                            permission_decision =
                                Some((request_id.clone(), PermissionDecision::Once));
                        }
                        for minutes in [15_u64, 30, 60] {
                            if ui.button(format!("{minutes} min")).clicked() {
                                permission_decision = Some((
                                    request_id.clone(),
                                    PermissionDecision::Timed {
                                        expires_in_seconds: minutes * 60,
                                    },
                                ));
                            }
                        }
                        if ui.button(self.t("Custom")).clicked() {
                            permission_decision = Some((
                                request_id.clone(),
                                PermissionDecision::Timed {
                                    expires_in_seconds: self.permission_minutes * 60,
                                },
                            ));
                        }
                        if ui.button(self.t("Permanent")).clicked() {
                            permission_decision =
                                Some((request_id.clone(), PermissionDecision::Permanent));
                        }
                        if ui.button(self.t("Deny")).clicked() {
                            permission_decision = Some((request_id, PermissionDecision::Deny));
                        }
                    });
                });
            }
            if let Some((request_id, decision)) = permission_decision {
                self.submit_permission_decision(&request_id, decision);
            }
        }
        if self.settings.role == Some(AppRole::Host) {
            ui.separator();
            ui.heading(self.t("Devices and administrators"));
            let peers = self
                .network_peers
                .iter()
                .map(|(device, role)| {
                    (
                        device.clone(),
                        *role,
                        self.config
                            .acl
                            .admins
                            .iter()
                            .any(|admin| admin.as_str() == device),
                    )
                })
                .collect::<Vec<_>>();
            let mut peer_action = None;
            for (device, role, admin) in peers {
                ui.group(|ui| {
                    ui.label(format!("{role:?}: {}", short_device_id(&device)));
                    if role == Role::User
                        && ui
                            .selectable_label(admin, self.t("Administrator"))
                            .clicked()
                    {
                        peer_action = Some((device.clone(), "admin", !admin));
                    }
                    if ui.button(self.t("Kick device")).clicked() {
                        peer_action = Some((device.clone(), "kick", false));
                    }
                    if ui.button(self.t("Block device")).clicked() {
                        peer_action = Some((device, "block", true));
                    }
                });
            }
            for (device, action, value) in peer_action.into_iter() {
                match action {
                    "admin" => self.set_peer_admin(&device, value),
                    "kick" => self.kick_peer(&device, false),
                    "block" => self.kick_peer(&device, true),
                    _ => {}
                }
            }

            let blocked = self.config.acl.blocked.clone();
            if !blocked.is_empty() {
                ui.heading(self.t("Blocked devices"));
                let mut unblock = None;
                for device in blocked {
                    ui.horizontal(|ui| {
                        ui.label(short_device_id(device.as_str()));
                        if ui.button(self.t("Unblock")).clicked() {
                            unblock = Some(device.clone());
                        }
                    });
                }
                if let Some(device) = unblock {
                    self.config.acl.blocked.retain(|blocked| blocked != &device);
                    self.mark_config_dirty();
                    self.record_audit(format!("unblocked {}", device.as_str()));
                }
            }

            ui.heading(self.t("Active permissions"));
            let entries = self.config.acl.entries.clone();
            let mut revoke = None;
            for entry in entries {
                ui.horizontal(|ui| {
                    ui.label(format!(
                        "{} | {} | {:?}",
                        short_device_id(entry.device.as_str()),
                        entry.scope,
                        entry.grant
                    ));
                    if ui.button(self.t("Revoke")).clicked() {
                        revoke = Some((entry.device.as_str().to_owned(), entry.scope.clone()));
                    }
                });
            }
            if let Some((device_id, scope)) = revoke {
                self.revoke_permission(&device_id, &scope);
            }
        }
        if self.settings.role == Some(AppRole::Host) {
            ui.separator();
            ui.heading(self.t("Audit log"));
            for line in self.audit_log.iter().rev().take(30) {
                ui.monospace(line);
            }
        }
        ui.separator();
        ui.label(format!("{}: {}", self.t("Page"), self.paths.mode));
        ui.label(format!("config: {}", self.config_store.path().display()));
        ui.label(format!(
            "settings: {}",
            self.paths.settings_file().display()
        ));
    }
}

impl eframe::App for WirelessStreamDeckApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.process_background(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        crate::theme::apply(ui.ctx(), self.settings.theme, self.system_dark);
        self.handle_dropped_file(ui.ctx());
        self.refresh_virtual(ui.ctx());
        self.tick_virtual(ui.ctx());

        egui::Panel::top("global-header").show(ui, |ui| {
            if self.settings.role.is_some() {
                self.show_header(ui);
            }
        });
        egui::CentralPanel::default().show(ui, |ui| {
            if self.settings.role.is_none() {
                self.show_role_wizard(ui);
                return;
            }
            match self.screen {
                Screen::Editor => self.show_editor(ui),
                Screen::VirtualDeck => self.show_virtual_deck(ui),
                Screen::Settings => self.show_settings(ui),
            }
        });
    }

    fn on_exit(&mut self) {
        self.flush();
    }
}

#[derive(Clone, Debug)]
struct PendingPeer {
    role: Role,
    device_name: String,
    deck_models: Vec<DeckModel>,
    app_version: String,
}

#[derive(Clone, Debug)]
enum DeferredPermission {
    ConfigPatch {
        changes: Vec<wsd_net::ConfigChange>,
        revision: u64,
    },
}

#[derive(Clone, Debug)]
struct PendingPermission {
    requester: String,
    scopes: Vec<String>,
    description: String,
    received_at: Instant,
    deferred: Option<DeferredPermission>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Editor,
    VirtualDeck,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActionKind {
    None,
    Hotkey,
    Launch,
    Url,
    TypeText,
    Media,
    Multi,
    Shell,
    Http,
}

fn action_kind(action: &Action) -> ActionKind {
    match action {
        Action::None => ActionKind::None,
        Action::Hotkey { .. } => ActionKind::Hotkey,
        Action::Launch { .. } => ActionKind::Launch,
        Action::Url { .. } => ActionKind::Url,
        Action::TypeText { .. } => ActionKind::TypeText,
        Action::Media { .. } => ActionKind::Media,
        Action::Multi { .. } => ActionKind::Multi,
        Action::Shell { .. } => ActionKind::Shell,
        Action::Http { .. } => ActionKind::Http,
        _ => ActionKind::None,
    }
}

fn default_action(kind: ActionKind) -> Action {
    match kind {
        ActionKind::None => Action::None,
        ActionKind::Hotkey => Action::Hotkey {
            keys: Vec::new(),
            hold: false,
        },
        ActionKind::Launch => Action::Launch {
            path: String::new(),
            arguments: Vec::new(),
            working_directory: None,
        },
        ActionKind::Url => Action::Url {
            url: String::new(),
            browser: None,
        },
        ActionKind::TypeText => Action::TypeText {
            text: String::new(),
            character_delay_ms: 0,
            press_enter: false,
        },
        ActionKind::Media => Action::Media {
            command: MediaCommand::PlayPause,
        },
        ActionKind::Multi => Action::Multi {
            steps: vec![ActionStep::default()],
        },
        ActionKind::Shell => Action::Shell {
            command: String::new(),
            shell: Shell::default(),
        },
        ActionKind::Http => Action::Http {
            url: String::new(),
            method: HttpMethod::Get,
            headers: BTreeMap::new(),
            body: String::new(),
        },
    }
}

fn edit_action(ui: &mut egui::Ui, action: &mut Action, locale: Locale) -> bool {
    let translate = |source: &'static str| text(locale, source);
    let mut changed = false;
    let mut kind = action_kind(action);
    egui::ComboBox::from_id_salt("action-kind")
        .selected_text(match kind {
            ActionKind::None => translate("None"),
            ActionKind::Hotkey => translate("Hotkey"),
            ActionKind::Launch => translate("Program"),
            ActionKind::Url => translate("URL"),
            ActionKind::TypeText => translate("Text"),
            ActionKind::Media => translate("Media"),
            ActionKind::Multi => "Multi".into(),
            ActionKind::Shell => translate("Shell"),
            ActionKind::Http => translate("HTTP"),
        })
        .show_ui(ui, |ui| {
            for choice in [
                ActionKind::None,
                ActionKind::Hotkey,
                ActionKind::Launch,
                ActionKind::Url,
                ActionKind::TypeText,
                ActionKind::Media,
                ActionKind::Multi,
                ActionKind::Shell,
                ActionKind::Http,
            ] {
                let label = match choice {
                    ActionKind::None => "None",
                    ActionKind::Hotkey => "Hotkey",
                    ActionKind::Launch => "Program",
                    ActionKind::Url => "URL",
                    ActionKind::TypeText => "Text",
                    ActionKind::Media => "Media",
                    ActionKind::Multi => "Multi",
                    ActionKind::Shell => "Shell",
                    ActionKind::Http => "HTTP",
                };
                if ui
                    .selectable_label(kind == choice, translate(label))
                    .clicked()
                {
                    kind = choice;
                    changed = true;
                }
            }
        });
    if changed {
        *action = default_action(kind);
    }

    match action {
        Action::Hotkey { keys, hold } => {
            let mut value = keys.join("+");
            changed |= ui
                .text_edit_singleline(&mut value)
                .on_hover_text(translate("Hotkey"))
                .changed();
            if changed {
                *keys = value
                    .split('+')
                    .map(str::trim)
                    .filter(|key| !key.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
            changed |= ui.checkbox(hold, "Hold").changed();
        }
        Action::Launch {
            path,
            arguments,
            working_directory,
        } => {
            ui.label(translate("Path"));
            changed |= ui.text_edit_singleline(path).changed();
            let mut args = arguments.join(" ");
            if ui.text_edit_singleline(&mut args).changed() {
                *arguments = args.split_whitespace().map(str::to_owned).collect();
                changed = true;
            }
            let mut directory = working_directory.clone().unwrap_or_default();
            if ui.text_edit_singleline(&mut directory).changed() {
                *working_directory = (!directory.is_empty()).then_some(directory);
                changed = true;
            }
        }
        Action::Url { url, .. } => changed |= ui.text_edit_singleline(url).changed(),
        Action::TypeText {
            text,
            character_delay_ms,
            press_enter,
        } => {
            changed |= ui.text_edit_multiline(text).changed();
            changed |= ui
                .add(egui::DragValue::new(character_delay_ms).suffix(" ms"))
                .changed();
            changed |= ui.checkbox(press_enter, "Enter").changed();
        }
        Action::Media { command } => {
            changed |= egui::ComboBox::from_id_salt("media-command")
                .selected_text(format!("{command:?}"))
                .show_ui(ui, |ui| {
                    [
                        MediaCommand::PlayPause,
                        MediaCommand::Next,
                        MediaCommand::Previous,
                        MediaCommand::Stop,
                        MediaCommand::VolumeUp,
                        MediaCommand::VolumeDown,
                        MediaCommand::Mute,
                    ]
                    .into_iter()
                    .any(|candidate| {
                        ui.selectable_value(command, candidate, format!("{candidate:?}"))
                            .clicked()
                    })
                })
                .inner
                .unwrap_or(false);
        }
        Action::Multi { steps } => {
            if ui.button("+ Multi").clicked() {
                steps.push(ActionStep::default());
                changed = true;
            }
            if steps.len() > 1 && ui.button("− Multi").clicked() {
                steps.pop();
                changed = true;
            }
            ui.label(format!("{} {}", steps.len(), translate("Action")));
        }
        Action::Shell { command, .. } => {
            ui.label(translate("Command"));
            changed |= ui.text_edit_singleline(command).changed();
        }
        Action::Http {
            url, method, body, ..
        } => {
            changed |= ui.text_edit_singleline(url).changed();
            egui::ComboBox::from_id_salt("http-method")
                .selected_text(format!("{method:?}"))
                .show_ui(ui, |ui| {
                    for candidate in [
                        HttpMethod::Get,
                        HttpMethod::Post,
                        HttpMethod::Put,
                        HttpMethod::Patch,
                        HttpMethod::Delete,
                    ] {
                        if ui
                            .selectable_value(method, candidate, format!("{candidate:?}"))
                            .clicked()
                        {
                            changed = true;
                        }
                    }
                });
            changed |= ui.text_edit_multiline(body).changed();
        }
        _ => {}
    }
    changed
}

fn touch_revision(revision: &mut Rev) {
    revision.rev = revision.rev.saturating_add(1);
    revision.updated_at = OffsetDateTime::now_utc();
    revision.updated_by = DeviceId::from("local-editor");
}

fn append_warning(slot: &mut Option<String>, warning: impl Into<String>) {
    let warning = warning.into();
    if let Some(existing) = slot.as_mut() {
        existing.push_str("; ");
        existing.push_str(&warning);
    } else {
        *slot = Some(warning);
    }
}

fn remember_asset(assets: &mut BTreeMap<String, Option<String>>, asset: Option<&AssetReference>) {
    if let Some(asset) = asset {
        assets.insert(asset.sha256.clone(), asset.file_name.clone());
    }
}

fn short_device_id(device_id: &str) -> String {
    if device_id.chars().count() <= 16 {
        device_id.to_owned()
    } else {
        let mut short = device_id.chars().take(12).collect::<String>();
        short.push_str("...");
        short
    }
}

#[cfg(test)]
mod tests {
    use fastframe_dirs::Dirs;

    use super::*;

    fn editor(temp: &tempfile::TempDir) -> WirelessStreamDeckApp {
        let (signal_sender, signals) = std::sync::mpsc::channel();
        drop(signal_sender);
        WirelessStreamDeckApp::new(AppStartup {
            paths: AppPaths::for_test(Dirs::inside(temp.path())),
            settings: AppSettings {
                role: Some(AppRole::Host),
                ..AppSettings::default()
            },
            startup_warning: None,
            tray: None,
            signals,
            repaint: Arc::new(Mutex::new(None)),
            system_dark: true,
        })
        .unwrap()
    }

    #[test]
    fn editor_changes_render_on_the_virtual_deck_and_persist() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        app.current_profile_mut().unwrap().name = "Local offline".into();
        let page = app.current_page_mut().unwrap();
        page.keys.insert(
            0,
            Key {
                appearance: wsd_core::KeyAppearance {
                    title: "Scene 1".into(),
                    icon: Some("play".into()),
                    ..Default::default()
                },
                rev: Rev::new(1, OffsetDateTime::now_utc(), DeviceId::from("local-editor")),
                ..Key::default()
            },
        );
        app.settings.locale = Locale::German;
        app.mark_config_dirty();
        app.mark_settings_dirty();
        app.refresh_virtual(&egui::Context::default());
        assert!(app.virtual_deck.key_frame(0).is_some());

        app.queue_config_save();
        app.queue_settings_save();
        assert!(app.file_writer.flush(Duration::from_secs(5)));

        let config = app.config_store.load().unwrap();
        assert_eq!(config.active_profile().unwrap().name, "Local offline");
        assert_eq!(
            config.active_profile().unwrap().pages[0].keys[&0]
                .appearance
                .title,
            "Scene 1"
        );
        let settings = app.paths.load_settings().unwrap().unwrap();
        assert_eq!(settings.locale, Locale::German);
    }

    #[test]
    fn host_queues_a_new_device_until_explicitly_approved() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        app.handle_network_message(
            "client-key".into(),
            Message::Hello {
                role: Role::Client,
                device_name: "Pi".into(),
                deck_models: vec![DeckModel::Mini],
                public_key: "client-key".into(),
                app_version: env!("CARGO_PKG_VERSION").into(),
            },
        );
        assert!(app.pending_peers.contains_key("client-key"));
        assert!(!app.network_peers.contains_key("client-key"));

        let profile_id = app.config.active_profile;
        let page_id = app.config.active_profile().unwrap().home;
        app.handle_network_message(
            "client-key".into(),
            Message::ConfigPatch {
                changes: vec![wsd_net::ConfigChange::Key {
                    profile_id,
                    page_id,
                    index: 0,
                    key: Key {
                        appearance: wsd_core::KeyAppearance {
                            title: "not approved".into(),
                            ..wsd_core::KeyAppearance::default()
                        },
                        rev: Rev::new(9, OffsetDateTime::now_utc(), DeviceId::from("client-key")),
                        ..Key::default()
                    },
                }],
                revision: 1,
            },
        );
        assert!(
            !app.config.active_profile().unwrap().pages[0]
                .keys
                .contains_key(&0)
        );

        app.approve_pending_peer("client-key");
        assert!(!app.pending_peers.contains_key("client-key"));
        assert_eq!(app.network_peers.get("client-key"), Some(&Role::Client));
    }

    #[test]
    fn user_keeps_newer_local_work_when_a_host_snapshot_arrives() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        app.settings.role = Some(AppRole::User);
        let authoritative = app.config.clone();
        let profile_id = app.config.active_profile;
        let page_id = app.config.active_profile().unwrap().home;
        let local_rev = Rev::new(3, OffsetDateTime::now_utc(), DeviceId::from("local-user"));
        app.config.active_profile_mut().unwrap().pages[0]
            .keys
            .insert(
                0,
                Key {
                    appearance: wsd_core::KeyAppearance {
                        title: "Offline edit".into(),
                        ..wsd_core::KeyAppearance::default()
                    },
                    rev: local_rev,
                    ..Key::default()
                },
            );

        app.handle_network_message(
            "host-key".into(),
            Message::ConfigSnapshot {
                config: authoritative,
                revision: 4,
            },
        );

        assert_eq!(
            app.config
                .profiles
                .iter()
                .find(|profile| profile.id == profile_id)
                .unwrap()
                .page(page_id)
                .unwrap()
                .keys[&0]
                .appearance
                .title,
            "Offline edit"
        );
    }

    #[test]
    fn shell_input_requires_one_time_approval_and_consumes_it() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        let user = "user-key";
        app.network_peers.insert(user.into(), Role::User);
        app.current_page_mut().unwrap().keys.insert(
            0,
            Key {
                action: Action::Shell {
                    command: "echo test".into(),
                    shell: Shell::PowerShell,
                },
                rev: Rev::new(1, OffsetDateTime::now_utc(), DeviceId::from("host")),
                ..Key::default()
            },
        );

        let input = Message::KeyEvent {
            deck_id: "virtual-user".into(),
            key: 0,
            pressed: true,
            timestamp_ms: 10,
        };
        app.handle_network_message(user.into(), input.clone());
        assert_eq!(app.pending_permissions.len(), 1);
        assert!(app.config.acl.entries.is_empty());

        let request_id = app.pending_permissions.keys().next().unwrap().clone();
        let decider = app.local_device_id.clone();
        app.process_host_permission_decision(&request_id, PermissionDecision::Once, decider);
        assert!(app.pending_permissions.is_empty());
        assert_eq!(app.config.acl.entries.len(), 1);

        app.handle_network_message(user.into(), input);
        assert!(app.config.acl.entries.is_empty());
        assert!(app.pending_permissions.is_empty());

        app.handle_network_message(
            user.into(),
            Message::KeyEvent {
                deck_id: "virtual-user".into(),
                key: 0,
                pressed: true,
                timestamp_ms: 11,
            },
        );
        assert_eq!(app.pending_permissions.len(), 1);
        assert!(app.audit_log.iter().any(|line| line.contains("authorized")));
    }

    #[test]
    fn sensitive_config_edit_waits_for_signed_admin_approval() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        let user = "user-key";
        let admin = "admin-key";
        app.network_peers.insert(user.into(), Role::User);
        app.network_peers.insert(admin.into(), Role::User);
        app.config.acl.admins.push(DeviceId::from(admin));
        let profile_id = app.config.active_profile;
        let page_id = app.config.active_profile().unwrap().home;
        app.handle_network_message(
            user.into(),
            Message::ConfigPatch {
                changes: vec![wsd_net::ConfigChange::Key {
                    profile_id,
                    page_id,
                    index: 0,
                    key: Key {
                        action: Action::Shell {
                            command: "whoami".into(),
                            shell: Shell::default(),
                        },
                        rev: Rev::new(2, OffsetDateTime::now_utc(), DeviceId::from(user)),
                        ..Key::default()
                    },
                }],
                revision: 1,
            },
        );
        assert_eq!(app.pending_permissions.len(), 1);
        assert!(
            !app.config.active_profile().unwrap().pages[0]
                .keys
                .contains_key(&0)
        );

        let request_id = app.pending_permissions.keys().next().unwrap().clone();
        app.process_host_permission_decision(&request_id, PermissionDecision::Once, admin.into());
        assert!(app.pending_permissions.is_empty());
        assert_eq!(
            app.config.active_profile().unwrap().pages[0].keys[&0].action,
            Action::Shell {
                command: "whoami".into(),
                shell: Shell::default(),
            }
        );
        assert!(app.config.acl.entries.is_empty());
        assert!(
            app.audit_log
                .iter()
                .any(|line| line.contains("applied configuration"))
        );
    }

    #[test]
    fn non_admin_cannot_override_a_host_permission_request() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        app.pending_permissions.insert(
            "request".into(),
            PendingPermission {
                requester: "user".into(),
                scopes: vec!["shell:sha256:test".into()],
                description: "test".into(),
                received_at: Instant::now(),
                deferred: None,
            },
        );
        app.process_host_permission_decision(
            "request",
            PermissionDecision::Permanent,
            "not-admin".into(),
        );
        assert!(app.pending_permissions.contains_key("request"));
        assert!(app.config.acl.entries.is_empty());
    }

    #[test]
    fn timed_permissions_are_removed_and_return_to_required() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        let device = DeviceId::from("user");
        app.config.acl.entries.push(AclEntry {
            device: device.clone(),
            scope: "shell:sha256:test".into(),
            grant: AclGrant::Timed,
            expires_at: Some(OffsetDateTime::UNIX_EPOCH),
            granted_by: DeviceId::from(app.local_device_id.clone()),
            signature: "unused-in-local-policy".into(),
        });
        app.expire_permissions();
        assert!(app.config.acl.entries.is_empty());
        assert_eq!(
            permission_status(
                &app.config.acl,
                &device,
                "shell:sha256:test",
                OffsetDateTime::now_utc()
            ),
            PermissionStatus::Required
        );
    }
}
