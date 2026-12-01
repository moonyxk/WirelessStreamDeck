use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use fastframe_autostart::{Autostart, Start as AutostartStart, State as AutostartState};
use fastframe_file::{Access, Writer};
use fastframe_tray::Event as TrayEvent;
use fastframe_tray::Tray;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use wsd_actions::integrations::OptionsJob;
use wsd_actions::{
    ActionFinished, ActionJob, ActionOrigin, ActionOutcome, ActionWorker, IntegrationEvent,
    IntegrationFinished, IntegrationJob, IntegrationProvider, IntegrationWorker, ObsCredentials,
    PermissionStatus, PluginDescriptor, PluginFinished, PluginHost, PluginJob, PluginManager,
    PluginOptionsJob, PluginStatusFinished, PluginStatusJob, PluginWorker, change_scopes,
    consume_once, permission_status, remove_expired, sensitive_scopes,
};
use wsd_core::{
    Acl, AclEntry, AclGrant, Action, ActionStep, AssetReference, Config, ConfigStore,
    ConfigStoreError, DeckModel, DeviceId, DisplayCommand, HttpMethod, IntegrationOperation, Key,
    KeyAppearance, MediaCommand, Page, PageId, Profile, ProfileId, Rev, Shell, SystemCommand,
    TextPosition,
};
use wsd_deck::{DeckDevice, DeckEvent, KeyMedia, Renderer, VirtualDeck};
use wsd_net::{
    ActionResultStatus, DeviceIdentity, Message, OptionsTarget, PermissionDecision,
    RemotePluginActionDescriptor, RemotePluginDescriptor, Role, SessionEvent, UserLevel,
    apply_config_changes, config_changes, sign_acl_entry, verify_acl_entry,
};

use crate::i18n::{Locale, text};
use crate::network::{NetworkUpdate, NetworkWorker};
use crate::settings::{AppPaths, AppRole, AppSettings, ThemePreference, media_extension};
use crate::theme::{self, Tone, space};
use crate::update::{AvailableUpdate, UpdateEvent, UpdateWorker};
use crate::widgets::{self, Field, IconBtn};

mod admin;
mod debug_window;
mod editor;
mod options;
mod shell;
mod tray;

pub(crate) use tray::PROFILE_SLOTS;

const SAVE_DELAY: Duration = Duration::from_millis(800);
const MAX_EVENTS: usize = 80;
/// How long a permission request waits for a decision.
const PERMISSION_REQUEST_TTL: Duration = Duration::from_secs(120);

fn plugin_install_allowed(role: Option<AppRole>) -> bool {
    match role {
        Some(AppRole::Host) => true,
        Some(AppRole::Client | AppRole::User) | None => false,
    }
}

pub(crate) fn remote_plugin_catalog(
    plugin_worker: Option<&PluginWorker>,
) -> Vec<RemotePluginDescriptor> {
    plugin_worker
        .map(PluginWorker::descriptors)
        .into_iter()
        .flatten()
        .map(|plugin| RemotePluginDescriptor {
            id: plugin.id.clone(),
            name: plugin.name.clone(),
            version: plugin.version.clone(),
            capabilities: plugin.capabilities.clone(),
            actions: plugin
                .actions
                .iter()
                .map(|action| RemotePluginActionDescriptor {
                    id: action.id.clone(),
                    name: action.name.clone(),
                    description: action.description.clone(),
                    settings_schema: action.settings_schema.clone(),
                })
                .collect(),
        })
        .collect()
}

pub(crate) fn plugin_options_scopes(
    config: &Config,
    descriptors: &[PluginDescriptor],
    plugin_id: &str,
    action_id: &str,
    field: &str,
    settings: &serde_json::Value,
) -> Result<Vec<String>, String> {
    let plugin = descriptors
        .iter()
        .find(|plugin| plugin.id == plugin_id)
        .ok_or_else(|| "unknown plugin id".to_owned())?;
    let action = plugin
        .actions
        .iter()
        .find(|action| action.id == action_id)
        .ok_or_else(|| "unknown plugin action id".to_owned())?;
    let dynamic = action
        .settings_schema
        .get("properties")
        .and_then(serde_json::Value::as_object)
        .and_then(|properties| properties.get(field))
        .and_then(|definition| definition.get("x-wsd-options"))
        .and_then(serde_json::Value::as_str)
        == Some("dynamic");
    if !dynamic {
        return Err("unknown dynamic plugin options field".into());
    }
    if configured_plugin_action(config, plugin_id, action_id).is_none() {
        return Err("plugin action is not configured on this host".into());
    }
    sensitive_scopes(&Action::Plugin {
        plugin_id: plugin_id.to_owned(),
        action_id: action_id.to_owned(),
        settings: settings.clone(),
    })
    .map_err(|error| error.to_string())
}

fn configured_plugin_action<'a>(
    config: &'a Config,
    plugin_id: &str,
    action_id: &str,
) -> Option<&'a Action> {
    for profile in &config.profiles {
        for page in &profile.pages {
            for key in page.keys.values() {
                if let Some(action) = plugin_action_in(&key.action, plugin_id, action_id) {
                    return Some(action);
                }
                for state in &key.states {
                    if let Some(action) = plugin_action_in(&state.action, plugin_id, action_id) {
                        return Some(action);
                    }
                }
            }
            for dial in page.dials.values() {
                for action in [&dial.turn_left, &dial.turn_right, &dial.press]
                    .into_iter()
                    .flatten()
                {
                    if let Some(action) = plugin_action_in(action, plugin_id, action_id) {
                        return Some(action);
                    }
                }
            }
            if let Some(touchstrip) = page.touchstrip.as_ref() {
                for action in [&touchstrip.swipe_left, &touchstrip.swipe_right]
                    .into_iter()
                    .flatten()
                {
                    if let Some(action) = plugin_action_in(action, plugin_id, action_id) {
                        return Some(action);
                    }
                }
                for segment in &touchstrip.segments {
                    if let Some(action) = segment
                        .tap
                        .as_ref()
                        .and_then(|action| plugin_action_in(action, plugin_id, action_id))
                    {
                        return Some(action);
                    }
                }
            }
        }
    }
    None
}

fn plugin_action_in<'a>(
    action: &'a Action,
    plugin_id: &str,
    action_id: &str,
) -> Option<&'a Action> {
    match action {
        Action::Plugin {
            plugin_id: configured_plugin_id,
            action_id: configured_action_id,
            ..
        } if configured_plugin_id == plugin_id && configured_action_id == action_id => Some(action),
        Action::Multi { steps } => steps
            .iter()
            .find_map(|step| plugin_action_in(&step.action, plugin_id, action_id)),
        _ => None,
    }
}

pub(crate) fn authorize_durable_option_scopes(
    acl: &Acl,
    requester: &str,
    scopes: &[String],
) -> Result<(), (String, PermissionStatus)> {
    let device = DeviceId::from(requester);
    let now = OffsetDateTime::now_utc();
    for scope in scopes {
        let status = permission_status(acl, &device, scope, now);
        if !matches!(
            status,
            PermissionStatus::Allowed(AclGrant::Permanent | AclGrant::Timed)
        ) {
            return Err((scope.clone(), status));
        }
    }
    Ok(())
}

pub(crate) fn plugin_options_permission_error(status: &PermissionStatus) -> &'static str {
    match status {
        PermissionStatus::Allowed(AclGrant::Once) => {
            "plugin options require permanent or timed permission"
        }
        PermissionStatus::Required => "plugin options permission required",
        PermissionStatus::Expired => "plugin options permission expired",
        PermissionStatus::Denied => "plugin options permission denied",
        PermissionStatus::Allowed(_) => "plugin options permission unavailable",
    }
}

pub(crate) fn plugin_options_permission_can_be_requested(status: &PermissionStatus) -> bool {
    matches!(
        status,
        PermissionStatus::Allowed(AclGrant::Once)
            | PermissionStatus::Required
            | PermissionStatus::Expired
    )
}

fn remove_temporary_plugin(path: &std::path::Path, temporary: bool) {
    if temporary
        && let Err(error) = fs::remove_file(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        log::warn!("could not remove temporary plugin package: {error}");
    }
}

#[derive(Clone, Debug)]
pub enum AppSignal {
    Wake,
    Show,
    OpenPackage(PathBuf),
}

pub struct AppStartup {
    pub paths: AppPaths,
    pub settings: AppSettings,
    pub startup_warning: Option<String>,
    pub tray: Option<Tray>,
    pub signals: Receiver<AppSignal>,
    pub repaint: Arc<Mutex<Option<egui::Context>>>,
    pub system_dark: bool,
    pub update_receipt: Option<fastframe_update::Receipt>,
    pub initial_package: Option<PathBuf>,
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
    selected_control: Option<editor::PlusControl>,
    pending_delete: Option<editor::DeleteTarget>,
    admin: admin::AdminUi,
    renaming_page: Option<String>,
    virtual_pressed: Option<u8>,
    screen: Screen,
    renderer: Renderer,
    virtual_deck: VirtualDeck,
    textures: BTreeMap<u8, egui::TextureHandle>,
    touchstrip_texture: Option<egui::TextureHandle>,
    render_dirty: bool,
    file_writer: Writer,
    save_failures: Receiver<(String, PathBuf)>,
    save_failure_sender: Sender<(String, PathBuf)>,
    save_done: Receiver<PathBuf>,
    saving: BTreeSet<PathBuf>,
    save_error: Option<String>,
    config_dirty_at: Option<Instant>,
    settings_dirty_at: Option<Instant>,
    activity: VecDeque<Activity>,
    show_activity: bool,
    show_about: bool,
    pending_assets: BTreeMap<String, Vec<u8>>,
    tray: Option<Tray>,
    tray_menu_labels: Vec<String>,
    tray_hint_open: bool,
    quitting: bool,
    signals: Receiver<AppSignal>,
    startup_warning: Option<String>,
    system_dark: bool,
    network: Option<NetworkWorker>,
    link: Link,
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
    notified_permissions: BTreeSet<String>,
    permission_minutes: u64,
    audit_log: VecDeque<String>,
    action_worker: ActionWorker,
    toggle_states: BTreeMap<ActionOrigin, usize>,
    pending_toggles: BTreeMap<String, (ActionOrigin, usize)>,
    held_key_actions: BTreeMap<(String, String, u8), Action>,
    next_live_refresh: Instant,
    integration_worker: Option<IntegrationWorker>,
    option_ui: Rc<RefCell<options::OptionsUiState>>,
    option_rate_limits: BTreeMap<String, VecDeque<Instant>>,
    pending_integrations: BTreeMap<String, PendingIntegration>,
    integration_status: BTreeMap<IntegrationProvider, String>,
    obs_password: String,
    /// The user replaces the saved OBS password instead of keeping it.
    obs_password_editing: bool,
    obs_host: String,
    obs_port: u16,
    discord_client_secret: String,
    next_integration_refresh: Instant,
    live_integration_status: Option<String>,
    plugin_worker: Option<PluginHost>,
    plugin_catalog_revision: u64,
    remote_plugin_descriptors: Vec<RemotePluginDescriptor>,
    remote_plugin_catalog_revision: u64,
    pending_plugin_options: BTreeSet<(String, String)>,
    plugin_status_next: BTreeMap<String, Instant>,
    plugin_status_pending: BTreeMap<String, PluginStatusTarget>,
    plugin_status_last: BTreeMap<String, String>,
    plugin_status_errors: BTreeMap<String, Instant>,
    display_states: crate::display::DisplayStates,
    update_worker: Option<UpdateWorker>,
    available_update: Option<AvailableUpdate>,
    prepared_update: Option<fastframe_update::Prepared>,
    update_status: String,
    update_failed: bool,
    update_downloading: bool,
    next_update_check: Instant,
    update_receipt: Option<fastframe_update::Receipt>,
    autostart: Autostart,
    autostart_state: Option<AutostartState>,
    autostart_busy: bool,
    autostart_sender: Sender<Result<AutostartState, String>>,
    autostart_results: Receiver<Result<AutostartState, String>>,
    plugin_install_path: String,
    plugin_install_busy: bool,
    plugin_status: Option<(Tone, String)>,
    plugin_error: Option<String>,
    plugin_gallery: Vec<crate::plugin_gallery::GalleryPlugin>,
    plugin_gallery_loaded: bool,
    plugin_gallery_loading: bool,
    plugin_gallery_error: Option<String>,
    plugin_gallery_installing: Option<String>,
    plugin_gallery_sender: Sender<PluginGalleryEvent>,
    plugin_gallery_results: Receiver<PluginGalleryEvent>,
    plugin_install_sender: Sender<Result<PluginDescriptor, String>>,
    plugin_install_results: Receiver<Result<PluginDescriptor, String>>,
    debug: debug_window::DebugUi,
}

impl WirelessStreamDeckApp {
    pub fn new(mut startup: AppStartup) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let initial_package = startup.initial_package.take();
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
        let (save_done_sender, save_done) = std::sync::mpsc::channel();
        let file_writer = Writer::with_write(move |path, contents, access| {
            fastframe_file::write_with(path, access, |file| io::Write::write_all(file, contents))?;
            let _ = save_done_sender.send(path.to_owned());
            Ok(())
        });
        let action_worker = ActionWorker::new().map_err(|error| error.to_string())?;
        let integration_worker = match startup.settings.role {
            Some(AppRole::Host) => {
                crate::headless::start_integration_worker(&startup.paths, &mut startup.settings)
                    .map(Some)
                    .unwrap_or_else(|error| {
                        append_warning(&mut startup_warning, error);
                        None
                    })
            }
            _ => None,
        };
        let (obs_host, obs_port) = saved_obs_endpoint(integration_worker.as_ref());
        let (plugin_worker, plugin_error) = match startup.settings.role {
            Some(AppRole::Host) => match PluginHost::new(startup.paths.plugins_dir()) {
                Ok(worker) => (Some(worker), None),
                Err(error) => (None, Some(error)),
            },
            _ => (None, None),
        };
        let update_worker = match UpdateWorker::new() {
            Ok(worker) => {
                if startup.settings.automatic_updates
                    && let Err(error) = worker.check()
                {
                    append_warning(&mut startup_warning, format!("{error:#}"));
                }
                Some(worker)
            }
            Err(error) => {
                append_warning(&mut startup_warning, format!("{error:#}"));
                None
            }
        };
        let autostart = Autostart::new("wireless-stream-deck", "Wireless Stream Deck");
        let (autostart_sender, autostart_results) = std::sync::mpsc::channel();
        let autostart_reader = autostart.clone();
        let autostart_reader_sender = autostart_sender.clone();
        let autostart_busy = match std::thread::Builder::new()
            .name("wsd-autostart-state".into())
            .spawn(move || {
                let _ = autostart_reader_sender.send(Ok(autostart_reader.state()));
            }) {
            Ok(_) => true,
            Err(error) => {
                append_warning(&mut startup_warning, error.to_string());
                false
            }
        };
        let (plugin_install_sender, plugin_install_results) = std::sync::mpsc::channel();
        let (plugin_gallery_sender, plugin_gallery_results) = std::sync::mpsc::channel();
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
        let automatic_updates = startup.settings.automatic_updates;
        fastframe_file::mark_ui_thread();

        let mut app = Self {
            paths: startup.paths,
            settings: startup.settings,
            config_store,
            config,
            active_page,
            selected_key: None,
            selected_control: None,
            pending_delete: None,
            admin: admin::AdminUi::default(),
            renaming_page: None,
            virtual_pressed: None,
            screen,
            renderer,
            virtual_deck,
            textures: BTreeMap::new(),
            touchstrip_texture: None,
            render_dirty: true,
            file_writer,
            save_failures,
            save_failure_sender,
            save_done,
            saving: BTreeSet::new(),
            save_error: None,
            config_dirty_at: None,
            settings_dirty_at: None,
            activity: VecDeque::new(),
            show_activity: false,
            show_about: false,
            pending_assets: BTreeMap::new(),
            tray: startup.tray,
            tray_menu_labels: Vec::new(),
            tray_hint_open: false,
            quitting: false,
            signals: startup.signals,
            startup_warning,
            system_dark,
            link: if network.is_some() {
                Link::Connecting
            } else {
                Link::Offline
            },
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
            notified_permissions: BTreeSet::new(),
            permission_minutes: 30,
            audit_log,
            action_worker,
            toggle_states: BTreeMap::new(),
            pending_toggles: BTreeMap::new(),
            held_key_actions: BTreeMap::new(),
            next_live_refresh: Instant::now(),
            integration_worker,
            option_ui: Rc::new(RefCell::new(options::OptionsUiState::default())),
            option_rate_limits: BTreeMap::new(),
            pending_integrations: BTreeMap::new(),
            integration_status: BTreeMap::new(),
            obs_password: String::new(),
            obs_password_editing: false,
            obs_host,
            obs_port,
            discord_client_secret: String::new(),
            next_integration_refresh: Instant::now(),
            live_integration_status: None,
            plugin_worker,
            plugin_catalog_revision: 1,
            remote_plugin_descriptors: Vec::new(),
            remote_plugin_catalog_revision: 0,
            pending_plugin_options: BTreeSet::new(),
            plugin_status_next: BTreeMap::new(),
            plugin_status_pending: BTreeMap::new(),
            plugin_status_last: BTreeMap::new(),
            plugin_status_errors: BTreeMap::new(),
            display_states: BTreeMap::new(),
            update_worker,
            available_update: None,
            prepared_update: None,
            update_status: if automatic_updates {
                "Checking for updates".into()
            } else {
                "Automatic updates disabled".into()
            },
            update_failed: false,
            update_downloading: false,
            next_update_check: Instant::now() + fastframe_update::CHECK_INTERVAL,
            update_receipt: startup.update_receipt,
            autostart,
            autostart_state: None,
            autostart_busy,
            autostart_sender,
            autostart_results,
            plugin_install_path: String::new(),
            plugin_install_busy: false,
            plugin_status: None,
            plugin_error,
            plugin_gallery: Vec::new(),
            plugin_gallery_loaded: false,
            plugin_gallery_loading: false,
            plugin_gallery_error: None,
            plugin_gallery_installing: None,
            plugin_gallery_sender,
            plugin_gallery_results,
            plugin_install_sender,
            plugin_install_results,
            debug: debug_window::DebugUi::default(),
        };
        if let Some(path) = initial_package {
            app.open_plugin_package(path);
        }
        Ok(app)
    }

    fn t(&self, source: &'static str) -> String {
        text(self.settings.locale, source)
    }

    fn mark_config_dirty(&mut self) {
        self.config_dirty_at = Some(Instant::now());
        self.render_dirty = true;
    }

    fn restart_network(&mut self) {
        self.network = None;
        self.network_peers.clear();
        self.pending_peers.clear();
        self.pending_permissions.clear();
        self.remote_plugin_descriptors.clear();
        self.remote_plugin_catalog_revision = 0;
        self.restart_integration_worker();
        self.restart_plugin_worker();
        let Some(role) = self.settings.role else {
            self.link = Link::Offline;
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
                self.link = Link::Connecting;
                self.network_status = self.t("Connecting");
            }
            Err(error) => {
                self.link = Link::Failed;
                self.network_status = error.clone();
                self.startup_warning = Some(error);
            }
        }
    }

    fn restart_integration_worker(&mut self) {
        self.integration_worker = None;
        self.pending_integrations.clear();
        self.integration_status.clear();
        if self.settings.role != Some(AppRole::Host) {
            return;
        }
        match crate::headless::start_integration_worker(&self.paths, &mut self.settings) {
            Ok(worker) => self.integration_worker = Some(worker),
            Err(error) => self.startup_warning = Some(error),
        }
        self.reset_obs_form();
    }

    /// Fills the OBS form with the saved endpoint and drops any typed password.
    fn reset_obs_form(&mut self) {
        (self.obs_host, self.obs_port) = saved_obs_endpoint(self.integration_worker.as_ref());
        self.obs_password.clear();
        self.obs_password_editing = false;
    }

    fn forget_integration(&mut self, provider: IntegrationProvider) {
        let result = self
            .integration_worker
            .as_ref()
            .map(|worker| worker.forget(provider));
        match result {
            Some(Ok(())) => {}
            Some(Err(error)) => self.notify(Tone::Danger, error),
            None => self.notify(Tone::Danger, self.t("Integrations unavailable")),
        }
    }

    fn clear_obs_password(&mut self) {
        if let Some(Err(error)) = self
            .integration_worker
            .as_ref()
            .map(IntegrationWorker::clear_obs_password)
        {
            self.notify(Tone::Danger, error);
        }
        self.obs_password.clear();
        self.obs_password_editing = false;
    }

    fn restart_plugin_worker(&mut self) {
        self.invalidate_plugin_requests("plugin worker restarted");
        self.plugin_worker = None;
        self.plugin_status_next.clear();
        self.plugin_status_pending.clear();
        self.plugin_status_last.clear();
        self.plugin_status_errors.clear();
        self.plugin_error = None;
        if self.settings.role != Some(AppRole::Host) {
            return;
        }
        match PluginHost::new(self.paths.plugins_dir()) {
            Ok(worker) => self.plugin_worker = Some(worker),
            Err(error) => self.plugin_error = Some(error),
        }
        self.plugin_catalog_revision = self.plugin_catalog_revision.saturating_add(1);
        self.broadcast_plugin_catalog();
    }

    fn invalidate_plugin_requests(&mut self, reason: &str) {
        self.option_ui
            .borrow_mut()
            .invalidate_plugin_requests(reason);
        for (requester, request_id) in std::mem::take(&mut self.pending_plugin_options) {
            if requester != self.local_device_id {
                self.send_network_message(
                    &requester,
                    Message::OptionsResponse {
                        request_id,
                        choices: Vec::new(),
                        error: Some(reason.to_owned()),
                    },
                );
            }
        }

        let mut completed = Vec::new();
        for (request_id, pending) in &mut self.pending_integrations {
            if pending.plugin_remaining == 0 {
                continue;
            }
            pending.remaining = pending.remaining.saturating_sub(pending.plugin_remaining);
            pending.plugin_remaining = 0;
            pending.failed = true;
            pending.messages.push(reason.to_owned());
            if pending.remaining == 0 {
                completed.push(request_id.clone());
            }
        }
        for request_id in completed {
            if let Some(pending) = self.pending_integrations.remove(&request_id) {
                self.complete_pending_action(request_id, pending, "plugin reload");
            }
        }
    }

    fn send_plugin_catalog(&self, device_id: &str) {
        self.send_network_message(
            device_id,
            Message::PluginCatalog {
                revision: self.plugin_catalog_revision,
                plugins: remote_plugin_catalog(self.plugin_worker.as_deref()),
            },
        );
    }

    fn broadcast_plugin_catalog(&self) {
        if self.settings.role != Some(AppRole::Host) {
            return;
        }
        for (device_id, role) in &self.network_peers {
            if *role == Role::User {
                self.send_plugin_catalog(device_id);
            }
        }
    }

    fn notify(&mut self, tone: Tone, text: impl Into<String>) {
        let text = text.into();
        if text.is_empty() {
            return;
        }
        self.activity.push_back(Activity {
            tone,
            text,
            at: Instant::now(),
        });
        while self.activity.len() > MAX_EVENTS {
            self.activity.pop_front();
        }
    }

    fn create_room(&mut self) {
        match self.network.as_ref().map(NetworkWorker::create_room) {
            Some(Ok(())) => {
                self.link = Link::Connecting;
                self.network_status = self.t("Creating room");
            }
            Some(Err(error)) => self.notify(Tone::Danger, error),
            None => self.notify(Tone::Danger, self.t("Networking unavailable")),
        }
    }

    fn create_pairing_code(&mut self) {
        match self
            .network
            .as_ref()
            .map(NetworkWorker::create_pairing_code)
        {
            Some(Ok(())) => self.network_status = self.t("Generating code"),
            Some(Err(error)) => self.notify(Tone::Danger, error),
            None => self.notify(Tone::Danger, self.t("Networking unavailable")),
        }
    }

    fn pair_with_code(&mut self) {
        match self
            .network
            .as_ref()
            .map(|network| network.join_with_code(self.pairing_code_input.trim()))
        {
            Some(Ok(())) => {
                self.link = Link::Pairing;
                self.network_status = self.t("Pairing");
            }
            Some(Err(error)) => self.notify(Tone::Danger, error),
            None => self.notify(Tone::Danger, self.t("Networking unavailable")),
        }
    }

    fn connect_integration(&mut self, provider: IntegrationProvider) {
        let Some(worker) = self.integration_worker.as_ref() else {
            self.notify(Tone::Danger, self.t("Integrations unavailable"));
            return;
        };
        let result = match provider {
            IntegrationProvider::Obs => worker.connect_obs(ObsCredentials {
                host: self.obs_host.trim().to_owned(),
                port: self.obs_port,
                // Empty keeps the saved password.
                password: self.obs_password.clone(),
            }),
            IntegrationProvider::Discord => worker.connect_discord(
                self.settings.integrations.discord_client_id.clone(),
                self.discord_client_secret.clone(),
                "http://127.0.0.1:17932/callback".into(),
            ),
            IntegrationProvider::Spotify | IntegrationProvider::Twitch => worker.connect(provider),
        };
        match result {
            Ok(()) => {
                self.integration_status
                    .insert(provider, self.t("Connecting"));
            }
            Err(error) => {
                self.integration_status
                    .insert(provider, format!("error: {error}"));
                self.notify(
                    Tone::Danger,
                    format!("{}: {error}", provider_name(provider)),
                );
            }
        }
    }

    fn save_state(&self) -> SaveState {
        if let Some(error) = self.save_error.as_ref() {
            SaveState::Failed(error.clone())
        } else if self.config_dirty_at.is_some() || self.settings_dirty_at.is_some() {
            SaveState::Queued
        } else if !self.saving.is_empty() {
            SaveState::Saving
        } else {
            SaveState::Saved
        }
    }

    fn request_update_check(&mut self) {
        self.update_failed = false;
        let Some(worker) = self.update_worker.as_ref() else {
            self.fail_update(self.t("Updater unavailable"));
            return;
        };
        match worker.check() {
            Ok(()) => {
                self.update_status = self.t("Checking for updates");
                self.next_update_check = Instant::now() + fastframe_update::CHECK_INTERVAL;
            }
            Err(error) => self.fail_update(format!("{error:#}")),
        }
    }

    fn download_available_update(&mut self) {
        self.update_failed = false;
        let Some(update) = self.available_update.as_ref().cloned() else {
            return;
        };
        if !update.installable {
            self.update_status = update
                .reason
                .unwrap_or_else(|| self.t("Update cannot be installed here"));
            return;
        }
        let Some(worker) = self.update_worker.as_ref() else {
            self.fail_update(self.t("Updater unavailable"));
            return;
        };
        match worker.download(update.release) {
            Ok(()) => {
                self.update_downloading = true;
                self.update_status = self.t("Downloading update");
            }
            Err(error) => self.fail_update(format!("{error:#}")),
        }
    }

    fn handle_update_event(&mut self, ctx: &egui::Context, event: UpdateEvent) {
        self.update_failed = false;
        match event {
            UpdateEvent::Checked(Ok(None)) => {
                self.available_update = None;
                self.update_status = self.t("Up to date");
            }
            UpdateEvent::Checked(Ok(Some(update))) => {
                let should_download = self.settings.automatic_updates
                    && update.installable
                    && self.prepared_update.is_none()
                    && !self.update_downloading;
                self.update_status = if update.installable {
                    format!("{}: {}", self.t("Update available"), update.release.version)
                } else {
                    update.reason.clone().unwrap_or_else(|| {
                        format!("{}: {}", self.t("Update available"), update.release.version)
                    })
                };
                self.available_update = Some(update);
                if should_download {
                    self.download_available_update();
                }
            }
            UpdateEvent::Checked(Err(error)) => {
                self.fail_update(format!("{}: {error:#}", self.t("Update check failed")));
            }
            UpdateEvent::Progress { received, total } => {
                self.update_downloading = true;
                self.update_status = if total == 0 {
                    format!("{}: {received}", self.t("Downloading update"),)
                } else {
                    format!("{}: {received}/{total}", self.t("Downloading update"))
                };
            }
            UpdateEvent::Downloaded(Ok(prepared)) => {
                self.update_downloading = false;
                self.update_status = format!("{}: {}", self.t("Update ready"), prepared.version());
                self.prepared_update = Some(prepared);
            }
            UpdateEvent::Downloaded(Err(error)) => {
                self.update_downloading = false;
                self.fail_update(format!("{}: {error:#}", self.t("Update download failed")));
            }
            UpdateEvent::InstallStarted(Ok(())) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            UpdateEvent::InstallStarted(Err(error)) => {
                self.fail_update(format!("{}: {error:#}", self.t("Update handoff failed")));
            }
        }
        ctx.request_repaint();
    }

    fn install_prepared_update(&mut self) {
        self.update_failed = false;
        let Some(prepared) = self.prepared_update.take() else {
            return;
        };
        let Some(worker) = self.update_worker.as_ref() else {
            self.fail_update(self.t("Updater unavailable"));
            return;
        };
        match worker.install(prepared, Vec::new()) {
            Ok(()) => self.update_status = self.t("Restarting to update"),
            Err(error) => self.fail_update(format!("{error:#}")),
        }
    }

    fn fail_update(&mut self, status: String) {
        self.update_status = status;
        self.update_failed = true;
    }

    fn request_autostart(&mut self, start: Option<AutostartStart>) {
        if self.autostart_busy {
            return;
        }
        self.autostart_busy = true;
        let autostart = self.autostart.clone();
        let sender = self.autostart_sender.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("wsd-autostart-set".into())
            .spawn(move || {
                let _ = sender.send(autostart.set(start).map_err(|error| error.to_string()));
            })
        {
            self.autostart_busy = false;
            self.startup_warning = Some(error.to_string());
        }
    }

    fn install_plugin(&mut self) {
        if self.plugin_install_path.trim().is_empty() {
            self.plugin_status = Some((Tone::Warning, self.t("Choose a plugin package")));
            return;
        }
        self.open_plugin_package(PathBuf::from(self.plugin_install_path.trim()));
    }

    fn open_plugin_package(&mut self, path: PathBuf) {
        self.review_plugin_package(path, false);
    }

    fn review_downloaded_plugin_package(&mut self, path: PathBuf) {
        self.review_plugin_package(path, true);
    }

    fn review_plugin_package(&mut self, path: PathBuf, temporary: bool) {
        if !plugin_install_allowed(self.settings.role) {
            let message = self.t("Plugin packages can only be installed on the host.");
            self.plugin_status = Some((Tone::Warning, message.clone()));
            self.startup_warning = Some(message);
            remove_temporary_plugin(&path, temporary);
            return;
        }
        if self.plugin_install_busy {
            self.plugin_status = Some((
                Tone::Warning,
                self.t("Wait for the current plugin installation to finish."),
            ));
            remove_temporary_plugin(&path, temporary);
            return;
        }
        if path
            .extension()
            .is_none_or(|extension| !extension.eq_ignore_ascii_case("wsd"))
        {
            let message = self.t("Choose a .wsd plugin package");
            self.plugin_status = Some((Tone::Danger, message.clone()));
            self.startup_warning = Some(message);
            remove_temporary_plugin(&path, temporary);
            return;
        }
        let path = path.canonicalize().unwrap_or(path);
        let keys = match option_env!("WSD_PLUGIN_PUBKEY") {
            Some(encoded) if !encoded.trim().is_empty() => {
                match wsd_plugin_format::parse_public_keys(encoded) {
                    Ok(keys) => keys,
                    Err(error) => {
                        log::warn!("embedded plugin publisher keys are invalid: {error}");
                        Vec::new()
                    }
                }
            }
            _ => Vec::new(),
        };
        match PluginManager::inspect_package_with_keys(&path, &keys) {
            Ok(info) => {
                self.plugin_status = None;
                if let Some(previous) = self.admin.pending_plugin.take() {
                    remove_temporary_plugin(&previous.path, previous.temporary);
                }
                self.admin.pending_plugin = Some(admin::PendingPluginInstall {
                    path,
                    info,
                    temporary,
                });
            }
            Err(error) => {
                let message = format!(
                    "{}: {error}",
                    self.t("Plugin package could not be verified")
                );
                self.plugin_status = Some((Tone::Danger, message.clone()));
                self.startup_warning = Some(message.clone());
                self.notify(Tone::Danger, message);
                remove_temporary_plugin(&path, temporary);
            }
        }
    }

    fn install_plugin_package(
        &mut self,
        source: PathBuf,
        expected_archive_sha256: String,
        temporary: bool,
    ) {
        if self.plugin_install_busy || !plugin_install_allowed(self.settings.role) {
            return;
        }
        self.plugin_install_busy = true;
        self.plugin_status = Some((Tone::Neutral, self.t("Installing plugin")));
        let destination = self.paths.plugins_dir();
        let sender = self.plugin_install_sender.clone();
        let cleanup_source = source.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("wsd-plugin-install".into())
            .spawn(move || {
                let result = PluginManager::install_package_approved(
                    &source,
                    &destination,
                    Some(&expected_archive_sha256),
                );
                remove_temporary_plugin(&source, temporary);
                let _ = sender.send(result);
            })
        {
            self.plugin_install_busy = false;
            self.plugin_status = Some((Tone::Danger, error.to_string()));
            remove_temporary_plugin(&cleanup_source, temporary);
        }
    }

    fn load_plugin_gallery(&mut self) {
        if self.plugin_gallery_loading {
            return;
        }
        self.plugin_gallery_loading = true;
        self.plugin_gallery_error = None;
        let base_url = self.settings.network.api_base_url.clone();
        let sender = self.plugin_gallery_sender.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("wsd-plugin-gallery-index".into())
            .spawn(move || {
                let result =
                    crate::plugin_gallery::fetch(&base_url).map_err(|error| error.to_string());
                let _ = sender.send(PluginGalleryEvent::Index(result));
            })
        {
            self.plugin_gallery_loading = false;
            self.plugin_gallery_error = Some(error.to_string());
        }
    }

    fn install_gallery_plugin(&mut self, plugin: crate::plugin_gallery::GalleryPlugin) {
        if !plugin_install_allowed(self.settings.role) {
            self.plugin_status = Some((
                Tone::Warning,
                self.t("Plugin packages can only be installed on the host."),
            ));
            return;
        }
        if self.plugin_gallery_installing.is_some() || self.plugin_install_busy {
            return;
        }
        let keys =
            match crate::plugin_gallery::embedded_public_keys() {
                Ok(keys) => keys,
                Err(error) => {
                    self.plugin_status = Some((Tone::Danger, self.t(
                    "The official plugin publisher key is not configured for this app build.",
                )));
                    self.notify(Tone::Danger, error.to_string());
                    return;
                }
            };
        self.plugin_gallery_installing = Some(plugin.id.clone());
        self.plugin_status = Some((
            Tone::Neutral,
            format!(
                "{}: {}",
                self.t("Downloading and verifying plugin"),
                plugin.name
            ),
        ));
        let sender = self.plugin_gallery_sender.clone();
        let directory = self.paths.plugin_downloads_dir();
        if let Err(error) = std::thread::Builder::new()
            .name("wsd-plugin-gallery-download".into())
            .spawn(move || {
                let id = plugin.id.clone();
                let result = crate::plugin_gallery::download(&plugin, &directory, &keys)
                    .map_err(|error| error.to_string());
                let _ = sender.send(PluginGalleryEvent::Download { id, result });
            })
        {
            self.plugin_gallery_installing = None;
            self.plugin_status = Some((Tone::Danger, error.to_string()));
        }
    }

    fn acknowledge_update_receipt(&mut self) {
        let Some(receipt) = self.update_receipt.take() else {
            return;
        };
        let _ = std::thread::Builder::new()
            .name("wsd-update-receipt".into())
            .spawn(move || {
                if let Err(error) = receipt.acknowledge() {
                    log::warn!("could not acknowledge the update receipt: {error:#}");
                }
            });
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
                    self.notify(Tone::Danger, error.clone());
                    log::warn!("could not queue encrypted configuration storage: {error}");
                }
            }
            Err(error) => {
                self.notify(Tone::Danger, error.clone());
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
                self.notify(Tone::Accent, self.t("Pairing code ready"));
            }
            NetworkUpdate::Error(error) => {
                self.link = Link::Failed;
                self.network_status = error.clone();
                log::warn!("network error: {error}");
            }
            NetworkUpdate::Session(event) => self.handle_session_event(event),
        }
    }

    fn handle_session_event(&mut self, event: SessionEvent) {
        match event {
            SessionEvent::Connected => {
                self.link = Link::Connecting;
                self.network_status = self.t("Transport connected");
            }
            SessionEvent::Joined => {
                self.link = Link::Connected;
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
            SessionEvent::PresenceState(_) | SessionEvent::PresenceDiff(_) => {}
            SessionEvent::Reconnecting(delay) => {
                self.link = Link::Reconnecting;
                self.network_status =
                    format!("{} {} s", self.t("Reconnecting in"), delay.as_secs().max(1));
            }
            SessionEvent::Closed => {
                self.link = Link::Offline;
                self.network_status = self.t("Offline");
                if self.settings.role == Some(AppRole::User) {
                    self.remote_plugin_descriptors.clear();
                    self.remote_plugin_catalog_revision = 0;
                    self.option_ui
                        .borrow_mut()
                        .invalidate_plugin_requests("host disconnected");
                }
            }
            SessionEvent::Error(error) => {
                self.link = Link::Failed;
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
        self.notify(Tone::Warning, self.t("Permission approval required"));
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
                self.notify(Tone::Danger, error.to_string());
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
                self.notify(Tone::Danger, error.to_string());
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
        origin: ActionOrigin,
        toggle_state: Option<usize>,
    ) -> bool {
        let Some(action) = action else {
            self.send_network_message(
                from,
                Message::ActionResult {
                    request_id,
                    status: ActionResultStatus::Error,
                    message: Some("no action is configured".into()),
                },
            );
            return false;
        };
        let scopes = match sensitive_scopes(&action) {
            Ok(scopes) => scopes,
            Err(error) => {
                let message = error.to_string();
                self.notify(Tone::Danger, message.clone());
                self.record_audit(format!("invalid action scope from {from}: {message}"));
                self.send_network_message(
                    from,
                    Message::ActionResult {
                        request_id,
                        status: ActionResultStatus::Error,
                        message: Some(message),
                    },
                );
                return false;
            }
        };
        if from != self.local_device_id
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
            let permission_id = self.queue_permission_request(from, scopes, description, None);
            self.send_network_message(
                from,
                Message::ActionResult {
                    request_id,
                    status: ActionResultStatus::PermissionRequired,
                    message: Some(format!("approval required ({permission_id})")),
                },
            );
            return false;
        }
        self.push_event_log(format!("{from}: {description} authorized"));
        self.record_audit(format!("authorized input from {from}: {description}"));
        if let Some(toggle_state) = toggle_state {
            self.pending_toggles
                .insert(request_id.clone(), (origin.clone(), toggle_state));
        }
        if let Err(error) = self.action_worker.execute(ActionJob {
            request_id: request_id.clone(),
            requester: from.to_owned(),
            action,
            origin,
        }) {
            self.pending_toggles.remove(&request_id);
            self.send_network_message(
                from,
                Message::ActionResult {
                    request_id,
                    status: ActionResultStatus::Error,
                    message: Some(error),
                },
            );
            false
        } else {
            true
        }
    }

    fn prepare_key_action(&self, key: u8) -> (ActionOrigin, Option<Action>, Option<usize>) {
        let origin = ActionOrigin::Key {
            profile: self.config.active_profile,
            page: self.active_page,
            index: key,
        };
        let Some(binding) = self.current_page().and_then(|page| page.keys.get(&key)) else {
            return (origin, None, None);
        };
        if binding.action != Action::Toggle {
            return (origin, Some(binding.action.clone()), None);
        }
        if binding.states.is_empty() {
            return (origin, None, None);
        }
        let state =
            (self.toggle_states.get(&origin).copied().unwrap_or(0) + 1) % binding.states.len();
        (
            origin,
            binding.states.get(state).map(|state| state.action.clone()),
            Some(state),
        )
    }

    fn runtime_key_appearance<'a>(
        &'a self,
        key: &'a Key,
        origin: &ActionOrigin,
    ) -> &'a wsd_core::KeyAppearance {
        self.toggle_states
            .get(origin)
            .and_then(|index| key.states.get(*index))
            .map_or(&key.appearance, |state| &state.appearance)
    }

    fn has_dynamic_live_status(&self) -> bool {
        self.display_states
            .values()
            .any(|display| display.is_running(Instant::now()))
            || self.config.profiles.iter().any(|profile| {
                profile.pages.iter().any(|page| {
                    page.keys.values().any(|key| {
                        dynamic_live_status(key.appearance.live_status.as_deref())
                            || key.states.iter().any(|state| {
                                dynamic_live_status(state.appearance.live_status.as_deref())
                            })
                    }) || page
                        .dials
                        .values()
                        .any(|dial| dynamic_live_status(dial.appearance.live_status.as_deref()))
                        || page.touchstrip.as_ref().is_some_and(|strip| {
                            strip.segments.iter().any(|segment| {
                                dynamic_live_status(segment.appearance.live_status.as_deref())
                            })
                        })
                })
            })
    }

    fn handle_host_release(
        &mut self,
        from: &str,
        request_id: String,
        action: Action,
        origin: ActionOrigin,
    ) {
        if matches!(action, Action::Hotkey { hold: true, .. })
            && let Err(error) = self.action_worker.release(ActionJob {
                request_id: request_id.clone(),
                requester: from.to_owned(),
                action,
                origin,
            })
        {
            self.send_network_message(
                from,
                Message::ActionResult {
                    request_id,
                    status: ActionResultStatus::Error,
                    message: Some(error),
                },
            );
        }
    }

    fn handle_action_finished(&mut self, finished: ActionFinished) {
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
                            if self
                                .current_profile()
                                .is_some_and(|profile| profile.page(page).is_some())
                            {
                                self.active_page = page;
                                self.render_dirty = true;
                            } else {
                                message = "page does not exist in the active profile".into();
                            }
                        }
                        ActionOutcome::SwitchProfile(profile) => {
                            if self
                                .config
                                .profiles
                                .iter()
                                .any(|candidate| candidate.id == profile)
                            {
                                self.config.active_profile = profile;
                                self.set_page_from_profile();
                                message = "profile switched".into();
                            } else {
                                message = "profile does not exist".into();
                            }
                        }
                        ActionOutcome::Toggle => {
                            if let ActionOrigin::Key {
                                profile,
                                page,
                                index,
                            } = &finished.origin
                                && self
                                    .config
                                    .profiles
                                    .iter()
                                    .find(|candidate| candidate.id == *profile)
                                    .and_then(|profile| profile.page(*page))
                                    .and_then(|page| page.keys.get(index))
                                    .is_some_and(|key| !key.states.is_empty())
                            {
                                let state_count = self
                                    .config
                                    .profiles
                                    .iter()
                                    .find(|candidate| candidate.id == *profile)
                                    .and_then(|profile| profile.page(*page))
                                    .and_then(|page| page.keys.get(index))
                                    .map_or(1, |key| key.states.len());
                                let next = (self
                                    .toggle_states
                                    .get(&finished.origin)
                                    .copied()
                                    .unwrap_or(0)
                                    + 1)
                                    % state_count;
                                self.toggle_states.insert(finished.origin.clone(), next);
                                self.render_dirty = true;
                            }
                        }
                        ActionOutcome::Display { command } => {
                            let display = crate::display::apply(
                                &mut self.display_states,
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
                            self.render_dirty = true;
                        }
                        ActionOutcome::SetDeckBrightness(percent) => {
                            if let Err(error) = self.virtual_deck.set_brightness(percent) {
                                message = error.to_string();
                            }
                            self.render_dirty = true;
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
                if let Some((origin, state)) = self.pending_toggles.remove(&finished.request_id) {
                    self.toggle_states.insert(origin, state);
                    self.render_dirty = true;
                }
                self.record_audit(format!(
                    "action completed for {}: {message}",
                    finished.requester
                ));
                if !integration_requests.is_empty() || !plugin_requests.is_empty() {
                    let has_integration_requests = !integration_requests.is_empty();
                    let has_plugin_requests = !plugin_requests.is_empty();
                    let mut pending = PendingIntegration {
                        remaining: 0,
                        plugin_remaining: 0,
                        requester: finished.requester.clone(),
                        messages: vec![message.clone()],
                        failed: false,
                    };
                    if let Some(worker) = self.integration_worker.as_ref() {
                        for (provider, operation) in integration_requests {
                            match worker.execute(IntegrationJob {
                                request_id: finished.request_id.clone(),
                                requester: finished.requester.clone(),
                                provider,
                                operation,
                            }) {
                                Ok(()) => {
                                    pending.remaining += 1;
                                }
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
                    if let Some(worker) = self.plugin_worker.as_ref() {
                        for (plugin_id, action_id, settings) in plugin_requests {
                            match worker.execute(PluginJob {
                                request_id: finished.request_id.clone(),
                                requester: finished.requester.clone(),
                                plugin_id,
                                action_id,
                                settings,
                            }) {
                                Ok(()) => {
                                    pending.remaining += 1;
                                    pending.plugin_remaining += 1;
                                }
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
                        self.pending_integrations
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
                self.pending_toggles.remove(&finished.request_id);
                message = error.clone();
                self.record_audit(format!("action failed for {}: {error}", finished.requester));
                ActionResultStatus::Error
            }
        };
        self.notify(result_tone(status), message.clone());
        if status == ActionResultStatus::Ok {
            self.send_network_message(
                "*",
                Message::RenderHint {
                    profile_id: Some(self.config.active_profile),
                    page_id: Some(self.active_page),
                    status: vec![message.clone()],
                },
            );
        }
        if finished.requester != self.local_device_id {
            self.send_network_message(
                &finished.requester,
                Message::ActionResult {
                    request_id: finished.request_id,
                    status,
                    message: Some(message),
                },
            );
        }
    }

    fn handle_integration_event(&mut self, event: IntegrationEvent) {
        match event {
            IntegrationEvent::Connected(provider, message)
            | IntegrationEvent::Status(provider, message) => {
                if provider == IntegrationProvider::Obs {
                    self.obs_password.clear();
                    self.obs_password_editing = false;
                } else if provider == IntegrationProvider::Discord {
                    self.discord_client_secret.clear();
                }
                self.integration_status.insert(provider, message.clone());
                self.live_integration_status = Some(message.clone());
                self.notify(Tone::Neutral, message.clone());
                self.render_dirty = true;
                self.send_network_message(
                    "*",
                    Message::RenderHint {
                        profile_id: Some(self.config.active_profile),
                        page_id: Some(self.active_page),
                        status: vec![message],
                    },
                );
            }
            IntegrationEvent::Error(provider, error) => {
                let status = format!("error: {error}");
                let changed = self.integration_status.get(&provider) != Some(&status);
                self.integration_status.insert(provider, status.clone());
                if changed && integration_needs_attention(&status) {
                    self.notify(
                        Tone::Danger,
                        format!("{}: {error}", provider_name(provider)),
                    );
                }
            }
            IntegrationEvent::Waiting(provider, _) => {
                self.integration_status
                    .insert(provider, INTEGRATION_WAITING.to_owned());
            }
            IntegrationEvent::Forgotten(provider) => {
                self.integration_status.remove(&provider);
                if provider == IntegrationProvider::Obs {
                    self.reset_obs_form();
                }
                self.notify(
                    Tone::Neutral,
                    format!(
                        "{}: {}",
                        provider_name(provider),
                        self.t("Saved sign-in removed")
                    ),
                );
            }
            IntegrationEvent::Finished(finished) => {
                self.handle_integration_finished(finished);
            }
            IntegrationEvent::Options(finished) => {
                let (choices, error) = match finished.result {
                    Ok(choices) => (choices, None),
                    Err(error) => (Vec::new(), Some(error)),
                };
                if finished.requester == self.local_device_id {
                    self.option_ui
                        .borrow_mut()
                        .finish(&finished.request_id, choices, error);
                } else {
                    self.send_network_message(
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
    }

    fn process_option_requests(&mut self) {
        let requests = self.option_ui.borrow_mut().take_requests();
        for request in requests {
            match self.settings.role {
                Some(AppRole::Host) => match request.target {
                    OptionsTarget::Integration { source } => {
                        let Some(worker) = self.integration_worker.as_ref() else {
                            self.option_ui
                                .borrow_mut()
                                .fail(&request.request_id, "integration worker unavailable");
                            continue;
                        };
                        if let Err(error) = worker.list_options(OptionsJob {
                            request_id: request.request_id.clone(),
                            requester: self.local_device_id.clone(),
                            source,
                            settings: request.settings,
                            query: request.query,
                        }) {
                            self.option_ui.borrow_mut().fail(&request.request_id, error);
                        }
                    }
                    OptionsTarget::Plugin {
                        plugin_id,
                        action_id,
                        field,
                    } => {
                        let Some(worker) = self.plugin_worker.as_ref() else {
                            self.option_ui
                                .borrow_mut()
                                .fail(&request.request_id, "plugin worker unavailable");
                            continue;
                        };
                        if let Err(error) = worker.list_options(PluginOptionsJob {
                            request_id: request.request_id.clone(),
                            requester: self.local_device_id.clone(),
                            plugin_id,
                            action_id,
                            field,
                            settings: request.settings,
                            query: request.query,
                        }) {
                            self.option_ui.borrow_mut().fail(&request.request_id, error);
                        } else {
                            self.pending_plugin_options
                                .insert((self.local_device_id.clone(), request.request_id.clone()));
                        }
                    }
                },
                Some(AppRole::User) => {
                    let Some(network) = self.network.as_ref() else {
                        self.option_ui
                            .borrow_mut()
                            .fail(&request.request_id, "network unavailable");
                        continue;
                    };
                    let Some(host) = network.host_public_key().map(str::to_owned) else {
                        self.option_ui
                            .borrow_mut()
                            .fail(&request.request_id, "host unavailable");
                        continue;
                    };
                    if let Err(error) = network.send(
                        &host,
                        Message::OptionsRequest {
                            request_id: request.request_id.clone(),
                            target: request.target,
                            settings: request.settings,
                            query: request.query,
                        },
                    ) {
                        self.option_ui.borrow_mut().fail(&request.request_id, error);
                    }
                }
                Some(AppRole::Client) | None => self
                    .option_ui
                    .borrow_mut()
                    .fail(&request.request_id, "this role cannot edit options"),
            }
        }
    }

    fn allow_option_request(&mut self, requester: &str) -> bool {
        let now = Instant::now();
        let recent = self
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

    fn host_options_request_error(&mut self, requester: &str) -> Option<&'static str> {
        if self.network_peers.get(requester) != Some(&Role::User) {
            Some("only approved users can request options")
        } else if !self.allow_option_request(requester) {
            Some("too many option requests")
        } else {
            None
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_host_plugin_options_job(
        &mut self,
        requester: &str,
        request_id: String,
        plugin_id: String,
        action_id: String,
        field: String,
        settings: serde_json::Value,
        query: String,
    ) -> Result<PluginOptionsJob, String> {
        let scopes = {
            let worker = self
                .plugin_worker
                .as_ref()
                .ok_or_else(|| "plugin worker unavailable".to_owned())?;
            plugin_options_scopes(
                &self.config,
                worker.descriptors(),
                &plugin_id,
                &action_id,
                &field,
                &settings,
            )?
        };
        if let Err((scope, status)) =
            authorize_durable_option_scopes(&self.config.acl, requester, &scopes)
        {
            if status == PermissionStatus::Expired {
                self.send_network_message(
                    requester,
                    Message::PermissionExpired {
                        scope: scope.clone(),
                    },
                );
            }
            let error = plugin_options_permission_error(&status);
            if plugin_options_permission_can_be_requested(&status) {
                let permission_id = self.queue_permission_request(
                    requester,
                    scopes,
                    format!("plugin options for {plugin_id}.{action_id}"),
                    None,
                );
                return Err(format!("{error} ({permission_id})"));
            }
            return Err(error.to_owned());
        }
        Ok(PluginOptionsJob {
            request_id,
            requester: requester.to_owned(),
            plugin_id,
            action_id,
            field,
            settings,
            query,
        })
    }

    fn handle_host_options_request(
        &mut self,
        requester: String,
        request_id: String,
        target: OptionsTarget,
        settings: serde_json::Value,
        query: String,
    ) {
        let error = self.host_options_request_error(&requester);
        if let Some(error) = error {
            self.send_network_message(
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
                let Some(worker) = self.integration_worker.as_ref() else {
                    self.send_network_message(
                        &requester,
                        Message::OptionsResponse {
                            request_id,
                            choices: Vec::new(),
                            error: Some("integration worker unavailable".into()),
                        },
                    );
                    return;
                };
                if let Err(error) = worker.list_options(OptionsJob {
                    request_id: request_id.clone(),
                    requester: requester.clone(),
                    source,
                    settings,
                    query,
                }) {
                    self.send_network_message(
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
                let job = match self.prepare_host_plugin_options_job(
                    &requester,
                    request_id.clone(),
                    plugin_id,
                    action_id,
                    field,
                    settings,
                    query,
                ) {
                    Ok(job) => job,
                    Err(error) => {
                        self.send_network_message(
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
                let Some(worker) = self.plugin_worker.as_ref() else {
                    self.send_network_message(
                        &requester,
                        Message::OptionsResponse {
                            request_id,
                            choices: Vec::new(),
                            error: Some("plugin worker unavailable".into()),
                        },
                    );
                    return;
                };
                if let Err(error) = worker.list_options(job) {
                    self.send_network_message(
                        &requester,
                        Message::OptionsResponse {
                            request_id,
                            choices: Vec::new(),
                            error: Some(error),
                        },
                    );
                } else {
                    self.pending_plugin_options.insert((requester, request_id));
                }
            }
        }
    }

    fn handle_integration_finished(&mut self, finished: IntegrationFinished) {
        let Some(mut pending) = self.pending_integrations.remove(&finished.request_id) else {
            self.startup_warning = Some(format!(
                "integration result without pending action: {}",
                finished.request_id
            ));
            return;
        };
        match finished.result {
            Ok(result) => {
                pending.messages.push(result.message);
                if let Some(status) = result.status.first() {
                    self.integration_status
                        .insert(finished.provider, status.clone());
                    pending.messages.push(status.clone());
                }
            }

            Err(error) => {
                pending.failed = true;
                pending.messages.push(error);
            }
        }
        pending.remaining = pending.remaining.saturating_sub(1);
        if pending.remaining > 0 {
            self.pending_integrations
                .insert(finished.request_id, pending);
            return;
        }
        self.complete_pending_action(finished.request_id, pending, "integration");
    }

    fn complete_pending_action(
        &mut self,
        request_id: String,
        pending: PendingIntegration,
        source: &str,
    ) {
        let message = pending.messages.join("; ");
        let status = if pending.failed {
            ActionResultStatus::Error
        } else {
            ActionResultStatus::Ok
        };
        self.notify(result_tone(status), message.clone());
        self.record_audit(format!(
            "{} {source} action for {}: {message}",
            if pending.failed {
                "failed"
            } else {
                "completed"
            },
            pending.requester
        ));
        if status == ActionResultStatus::Ok {
            self.send_network_message(
                "*",
                Message::RenderHint {
                    profile_id: Some(self.config.active_profile),
                    page_id: Some(self.active_page),
                    status: vec![message.clone()],
                },
            );
        }
        if pending.requester != self.local_device_id {
            self.send_network_message(
                &pending.requester,
                Message::ActionResult {
                    request_id,
                    status,
                    message: Some(message),
                },
            );
        }
    }

    fn handle_plugin_finished(&mut self, finished: PluginFinished) {
        let Some(mut pending) = self.pending_integrations.remove(&finished.request_id) else {
            self.startup_warning = Some(format!(
                "plugin result without pending action: {}",
                finished.request_id
            ));
            return;
        };
        match finished.result {
            Ok(result) => pending.messages.push(result),
            Err(error) => {
                pending.failed = true;
                pending.messages.push(error);
            }
        }
        pending.plugin_remaining = pending.plugin_remaining.saturating_sub(1);
        pending.remaining = pending.remaining.saturating_sub(1);
        if pending.remaining > 0 {
            self.pending_integrations
                .insert(finished.request_id, pending);
            return;
        }
        self.complete_pending_action(finished.request_id, pending, "plugin");
    }

    fn poll_plugin_status(&mut self) {
        let targets = self.visible_plugin_status_targets();
        let visible_keys = targets
            .iter()
            .map(|target| target.key.clone())
            .collect::<BTreeSet<_>>();
        self.plugin_status_next
            .retain(|key, _| visible_keys.contains(key));
        let removed_status = self
            .plugin_status_last
            .iter()
            .filter(|(key, _)| !visible_keys.contains(*key))
            .map(|(_, status)| status.clone())
            .collect::<BTreeSet<_>>();
        self.plugin_status_last
            .retain(|key, _| visible_keys.contains(key));
        if self
            .live_integration_status
            .as_ref()
            .is_some_and(|status| removed_status.contains(status))
        {
            self.live_integration_status = None;
            self.render_dirty = true;
        }
        let pending = self
            .plugin_status_pending
            .values()
            .map(|target| target.key.clone())
            .collect::<BTreeSet<_>>();
        let Some(worker) = self.plugin_worker.as_ref() else {
            return;
        };
        let now = Instant::now();
        for target in targets {
            if pending.contains(&target.key)
                || self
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
                    self.plugin_status_next
                        .insert(target.key.clone(), now + target.interval);
                    self.plugin_status_pending.insert(request_id, target);
                }
                Err(error) => {
                    self.plugin_status_next.insert(
                        target.key.clone(),
                        now + target.interval.max(Duration::from_secs(30)),
                    );
                    if self
                        .plugin_status_errors
                        .get(&target.key)
                        .is_none_or(|last| now.duration_since(*last) >= Duration::from_secs(30))
                    {
                        log::warn!(
                            "plugin status {}.{}: {error}",
                            target.plugin_id,
                            target.action_id
                        );
                        self.plugin_status_errors.insert(target.key, now);
                    }
                }
            }
        }
    }

    fn handle_plugin_status_finished(&mut self, finished: PluginStatusFinished) {
        let Some(target) = self.plugin_status_pending.remove(&finished.request_id) else {
            return;
        };
        if !self
            .visible_plugin_status_targets()
            .iter()
            .any(|visible| visible.key == target.key)
        {
            return;
        }
        let now = Instant::now();
        match finished.result {
            Ok(status) if !status.trim().is_empty() => {
                self.plugin_status_errors.remove(&target.key);
                self.plugin_status_next
                    .insert(target.key.clone(), now + target.interval);
                let value = format!(
                    "plugin {}.{}: {}",
                    target.plugin_id,
                    target.action_id,
                    status.trim()
                );
                if self.plugin_status_last.get(&target.key) != Some(&value) {
                    self.plugin_status_last.insert(target.key, value.clone());
                    self.live_integration_status = Some(value.clone());
                    self.render_dirty = true;
                    self.send_network_message(
                        "*",
                        Message::RenderHint {
                            profile_id: Some(self.config.active_profile),
                            page_id: Some(self.active_page),
                            status: vec![value],
                        },
                    );
                }
            }
            Ok(_) => {
                self.plugin_status_errors.remove(&target.key);
                self.plugin_status_next
                    .insert(target.key.clone(), now + target.interval);
                if let Some(previous) = self.plugin_status_last.remove(&target.key)
                    && self.live_integration_status.as_ref() == Some(&previous)
                {
                    self.live_integration_status = None;
                }
                self.render_dirty = true;
            }
            Err(error) => {
                self.plugin_status_next.insert(
                    target.key.clone(),
                    now + target.interval.max(Duration::from_secs(30)),
                );
                if self
                    .plugin_status_errors
                    .get(&target.key)
                    .is_none_or(|last| now.duration_since(*last) >= Duration::from_secs(30))
                {
                    log::warn!(
                        "plugin status {}.{}: {error}",
                        target.plugin_id,
                        target.action_id
                    );
                    self.plugin_status_errors.insert(target.key, now);
                }
            }
        }
    }

    fn visible_plugin_status_targets(&self) -> Vec<PluginStatusTarget> {
        let Some(page) = self.current_page() else {
            return Vec::new();
        };
        let Some(worker) = self.plugin_worker.as_ref() else {
            return Vec::new();
        };
        let descriptors = worker.descriptors();
        let mut actions = BTreeMap::new();
        for (index, key) in &page.keys {
            let origin = ActionOrigin::Key {
                profile: self.config.active_profile,
                page: self.active_page,
                index: *index,
            };
            let action = if key.action == Action::Toggle {
                self.toggle_states
                    .get(&origin)
                    .and_then(|state| key.states.get(*state))
                    .map(|state| &state.action)
            } else {
                Some(&key.action)
            };
            collect_plugin_actions(action, &mut actions);
        }
        for dial in page.dials.values() {
            collect_plugin_actions(dial.turn_left.as_ref(), &mut actions);
            collect_plugin_actions(dial.turn_right.as_ref(), &mut actions);
            collect_plugin_actions(dial.press.as_ref(), &mut actions);
        }
        if let Some(strip) = &page.touchstrip {
            collect_plugin_actions(strip.swipe_left.as_ref(), &mut actions);
            collect_plugin_actions(strip.swipe_right.as_ref(), &mut actions);
            for segment in &strip.segments {
                collect_plugin_actions(segment.tap.as_ref(), &mut actions);
            }
        }
        actions
            .into_iter()
            .filter_map(|(key, (plugin_id, action_id, settings))| {
                let descriptor = descriptors.iter().find(|plugin| plugin.id == plugin_id)?;
                descriptor
                    .actions
                    .iter()
                    .any(|action| action.id == action_id)
                    .then_some(())?;
                let interval = descriptor.status_interval_ms?;
                Some(PluginStatusTarget {
                    key,
                    plugin_id,
                    action_id,
                    settings,
                    interval: Duration::from_millis(interval)
                        .min(Duration::from_secs(24 * 60 * 60)),
                })
            })
            .collect()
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
            self.notify(Tone::Warning, self.t("Permission approval required"));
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
            self.notify(Tone::Warning, self.t("Admin permission required"));
            return;
        }
        let Some(host) = self
            .network
            .as_ref()
            .and_then(NetworkWorker::host_public_key)
            .map(str::to_owned)
        else {
            self.notify(Tone::Warning, self.t("Offline"));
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
        self.notify(Tone::Neutral, self.t("Decision sent"));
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
                    self.notify(Tone::Danger, self.t("Invalid permission duration"));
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
                self.notify(Tone::Danger, error.to_string());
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
                self.notify(Tone::Danger, error.to_string());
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
                (pending.received_at.elapsed() >= PERMISSION_REQUEST_TTL)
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
            self.notify(Tone::Danger, self.t("Host key unavailable"));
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
                    self.send_network_message(
                        &from,
                        Message::Reject {
                            reason: reason.into(),
                        },
                    );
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
                    self.notify(Tone::Warning, self.t("Device approval required"));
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
                Message::OptionsRequest {
                    request_id,
                    target,
                    settings,
                    query,
                },
            ) => self.handle_host_options_request(from, request_id, target, settings, query),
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
            ) => self.process_host_permission_decision(&request_id, decision, from),
            (
                AppRole::Host,
                Message::KeyEvent {
                    deck_id,
                    key,
                    pressed,
                    timestamp_ms,
                },
            ) => {
                let (origin, mut action, toggle_state) = self.prepare_key_action(key);
                let held_id = (from.clone(), deck_id.clone(), key);
                if !pressed {
                    action = self.held_key_actions.remove(&held_id);
                }
                let request_id = format!("{from}:{timestamp_ms}:{key}");
                if pressed {
                    let held_action = match action.clone() {
                        Some(action @ Action::Hotkey { hold: true, .. }) => Some(action),
                        _ => None,
                    };
                    let queued = self.handle_host_input(
                        &from,
                        request_id,
                        format!("deck {deck_id} key {key} down at {timestamp_ms}"),
                        action,
                        origin,
                        toggle_state,
                    );
                    if queued && let Some(action) = held_action {
                        self.held_key_actions.insert(held_id, action);
                    }
                } else if let Some(action) = action {
                    self.handle_host_release(&from, request_id, action, origin);
                }
            }
            (
                AppRole::Host,
                Message::DialEvent {
                    deck_id,
                    dial,
                    rotation,
                    pressed,
                    timestamp_ms,
                },
            ) => {
                let origin = ActionOrigin::Dial {
                    profile: self.config.active_profile,
                    page: self.active_page,
                    index: dial,
                };
                let binding = self
                    .current_page()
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
                if action.is_some() {
                    self.handle_host_input(
                        &from,
                        format!("{from}:{timestamp_ms}:dial:{dial}"),
                        format!(
                            "deck {deck_id} dial {dial}, rotate {rotation:?}, pressed {pressed:?}"
                        ),
                        action,
                        origin,
                        None,
                    );
                }
            }
            (
                AppRole::Host,
                Message::TouchEvent {
                    deck_id,
                    kind,
                    x,
                    y,
                    end_x,
                    end_y,
                    timestamp_ms,
                },
            ) => {
                let origin = ActionOrigin::Touch {
                    profile: self.config.active_profile,
                    page: self.active_page,
                };
                let touchstrip = self.current_page().and_then(|page| page.touchstrip.clone());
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
                if let Some(action) = action {
                    self.handle_host_input(
                        &from,
                        format!("{from}:{timestamp_ms}:touch:{kind}"),
                        format!("deck {deck_id} touch {kind} {x},{y} -> {end_x:?},{end_y:?}"),
                        Some(action),
                        origin,
                        None,
                    );
                }
            }
            (AppRole::Client | AppRole::User, Message::ConfigSnapshot { config, revision }) => {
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
            (AppRole::Client | AppRole::User, Message::ConfigPatch { changes, revision }) => {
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
                        self.notify(Tone::Danger, error.to_string());
                        log::warn!("rejected host config patch: {error}");
                    }
                }
            }
            (
                AppRole::User,
                Message::OptionsResponse {
                    request_id,
                    choices,
                    error,
                },
            ) => self
                .option_ui
                .borrow_mut()
                .finish(&request_id, choices, error),
            (AppRole::User, Message::PluginCatalog { revision, plugins }) => {
                if revision >= self.remote_plugin_catalog_revision {
                    self.remote_plugin_catalog_revision = revision;
                    self.option_ui
                        .borrow_mut()
                        .invalidate_plugin_requests("plugin catalog changed");
                    self.remote_plugin_descriptors = plugins;
                    self.render_dirty = true;
                }
            }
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
                if role == AppRole::User {
                    self.remote_plugin_descriptors.clear();
                    self.remote_plugin_catalog_revision = 0;
                    self.option_ui
                        .borrow_mut()
                        .invalidate_plugin_requests("host connection changed");
                }
                self.link = Link::Connected;
                self.network_status = self.t("Paired");
                self.notify(Tone::Connected, self.t("Paired with host"));
            }
            (AppRole::Client | AppRole::User, Message::Reject { reason }) => {
                self.link = Link::Failed;
                self.network_status = format!("{}: {reason}", self.t("Connection rejected"));
                self.startup_warning = Some(self.network_status.clone());
            }
            (AppRole::Client | AppRole::User, Message::Kick) => {
                self.link = Link::Offline;
                self.network_status = self.t("Removed from room");
                self.startup_warning = Some(self.network_status.clone());
                if let Some(network) = self.network.as_mut() {
                    network.close_session();
                }
            }
            (
                AppRole::Client | AppRole::User,
                Message::ActionResult {
                    status, message, ..
                },
            ) => {
                let tone = result_tone(status);
                let text = message.unwrap_or_else(|| result_label(self.settings.locale, status));
                self.notify(tone, text);
            }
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
            (AppRole::Client | AppRole::User, Message::PermissionGranted { scope, .. }) => {
                self.notify(
                    Tone::Connected,
                    format!("{}: {scope}", self.t("Permission granted")),
                );
            }
            (AppRole::Client | AppRole::User, Message::PermissionDenied { reason, .. }) => {
                self.notify(
                    Tone::Warning,
                    format!("{}: {reason}", self.t("Permission denied")),
                );
            }
            (AppRole::Client | AppRole::User, Message::PermissionExpired { scope }) => {
                self.notify(
                    Tone::Warning,
                    format!("{}: {scope}", self.t("Permission expired")),
                );
            }
            (AppRole::Client | AppRole::User, Message::PermissionRevoked { scope }) => {
                self.notify(
                    Tone::Warning,
                    format!("{}: {scope}", self.t("Permission revoked")),
                );
            }
            (AppRole::Client | AppRole::User, Message::AclUpdate { entries }) => {
                let Some(host) = self
                    .network
                    .as_ref()
                    .and_then(NetworkWorker::host_public_key)
                    .map(str::to_owned)
                else {
                    self.notify(Tone::Danger, self.t("Host key unavailable"));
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
                Message::RenderHint {
                    profile_id,
                    page_id,
                    status,
                },
            ) => {
                if let Some(profile_id) = profile_id
                    && self
                        .config
                        .profiles
                        .iter()
                        .any(|profile| profile.id == profile_id)
                {
                    self.config.active_profile = profile_id;
                }
                if let Some(page_id) = page_id
                    && self
                        .current_profile()
                        .is_some_and(|profile| profile.page(page_id).is_some())
                {
                    self.active_page = page_id;
                }
                if let Some(status) = status.first() {
                    self.notify(Tone::Neutral, status.clone());
                    if is_integration_status(status) {
                        self.live_integration_status = Some(status.clone());
                    }
                }
                self.render_dirty = true;
            }
            (AppRole::Client | AppRole::User, Message::SetAdmin { device_id, admin })
                if device_id.as_str() == self.local_device_id =>
            {
                self.is_admin = admin;
                let message = if admin {
                    self.t("Admin access granted")
                } else {
                    self.t("Admin access revoked")
                };
                self.notify(Tone::Accent, message);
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
        if role == Role::User {
            self.send_plugin_catalog(device_id);
        }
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
        self.notify(Tone::Neutral, event);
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
                    .and_then(|name| crate::assets::asset_path(&self.paths.assets_dir(), name).ok())
                    .is_some_and(|path| path.is_file());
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
        let bytes = self.pending_assets.get(&file_name).cloned().or_else(|| {
            let path = crate::assets::asset_path(&self.paths.assets_dir(), &file_name).ok()?;
            fs::read(path).ok()
        })?;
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
        let path = crate::assets::asset_path(&self.paths.assets_dir(), &file_name)?;
        self.pending_assets.insert(file_name.clone(), bytes.clone());
        self.queue_write("asset", path, bytes, Access::Default);
        self.render_dirty = true;
        Ok(())
    }

    fn mark_settings_dirty(&mut self) {
        self.settings_dirty_at = Some(Instant::now());
    }

    fn queue_config_save(&mut self) {
        match self.config.to_json() {
            Ok(bytes) => {
                self.sync_network_config();
                self.queue_write(
                    "configuration",
                    self.config_store.path().to_owned(),
                    bytes,
                    Access::Default,
                );
            }
            Err(error) => {
                self.save_error = Some(error.to_string());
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
                self.save_error = Some(error.to_string());
                log::error!("settings save rejected: {error}");
            }
        }
        self.settings_dirty_at = None;
    }

    fn queue_write(&mut self, label: &'static str, path: PathBuf, bytes: Vec<u8>, access: Access) {
        let failures = self.save_failure_sender.clone();
        self.saving.insert(path.clone());
        let failed = path.clone();
        self.file_writer.write_or(&path, bytes, access, move || {
            let _ = failures.send((label.to_owned(), failed));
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
        self.process_option_requests();
        self.expire_permissions();
        let autostart_results = self.autostart_results.try_iter().collect::<Vec<_>>();
        for result in autostart_results {
            self.autostart_busy = false;
            match result {
                Ok(state) => self.autostart_state = Some(state),
                Err(error) => self.startup_warning = Some(error),
            }
        }
        let plugin_install_results = self.plugin_install_results.try_iter().collect::<Vec<_>>();
        for result in plugin_install_results {
            self.plugin_install_busy = false;
            match result {
                Ok(plugin) => {
                    self.plugin_status = Some((
                        Tone::Connected,
                        format!(
                            "{}: {} v{}",
                            self.t("Plugin installed"),
                            plugin.name,
                            plugin.version
                        ),
                    ));
                    self.restart_plugin_worker();
                }
                Err(error) => self.plugin_status = Some((Tone::Danger, error)),
            }
        }
        let gallery_events = self.plugin_gallery_results.try_iter().collect::<Vec<_>>();
        for event in gallery_events {
            match event {
                PluginGalleryEvent::Index(result) => {
                    self.plugin_gallery_loading = false;
                    self.plugin_gallery_loaded = true;
                    match result {
                        Ok(plugins) => {
                            self.plugin_gallery = plugins;
                            self.plugin_gallery_error = None;
                        }
                        Err(error) => {
                            self.plugin_gallery_error = Some(error);
                        }
                    }
                }
                PluginGalleryEvent::Download { id, result } => {
                    if self.plugin_gallery_installing.as_deref() == Some(&id) {
                        self.plugin_gallery_installing = None;
                    }
                    match result {
                        Ok(path) => self.review_downloaded_plugin_package(path),
                        Err(error) => {
                            self.plugin_status = Some((
                                Tone::Danger,
                                format!(
                                    "{}: {error}",
                                    self.t("Plugin package could not be verified")
                                ),
                            ))
                        }
                    }
                }
            }
            ctx.request_repaint();
        }
        let update_events = self
            .update_worker
            .as_ref()
            .map(UpdateWorker::poll)
            .unwrap_or_default();
        for event in update_events {
            self.handle_update_event(ctx, event);
        }
        if self.settings.automatic_updates && Instant::now() >= self.next_update_check {
            self.request_update_check();
        }
        let actions = self.action_worker.poll();
        for finished in actions {
            self.handle_action_finished(finished);
        }
        let integrations = self
            .integration_worker
            .as_ref()
            .map(IntegrationWorker::poll)
            .unwrap_or_default();
        for event in integrations {
            self.handle_integration_event(event);
        }
        let plugin_results = self
            .plugin_worker
            .as_deref()
            .map(PluginWorker::poll)
            .unwrap_or_default();
        for finished in plugin_results {
            self.handle_plugin_finished(finished);
        }
        let plugin_options = self
            .plugin_worker
            .as_deref()
            .map(PluginWorker::poll_options)
            .unwrap_or_default();
        for finished in plugin_options {
            self.pending_plugin_options
                .remove(&(finished.requester.clone(), finished.request_id.clone()));
            let (choices, error) = match finished.result {
                Ok(choices) => (choices, None),
                Err(error) => (Vec::new(), Some(error)),
            };
            if finished.requester == self.local_device_id {
                self.option_ui
                    .borrow_mut()
                    .finish(&finished.request_id, choices, error);
            } else {
                self.send_network_message(
                    &finished.requester,
                    Message::OptionsResponse {
                        request_id: finished.request_id,
                        choices,
                        error,
                    },
                );
            }
        }
        self.poll_plugin_status();
        let plugin_status = self
            .plugin_worker
            .as_deref()
            .map(PluginWorker::poll_status)
            .unwrap_or_default();
        for finished in plugin_status {
            self.handle_plugin_status_finished(finished);
        }
        if self.settings.role == Some(AppRole::Host)
            && Instant::now() >= self.next_integration_refresh
            && let Some(worker) = self.integration_worker.as_ref()
        {
            self.next_integration_refresh = Instant::now() + Duration::from_secs(30);
            for provider in [
                IntegrationProvider::Obs,
                IntegrationProvider::Spotify,
                IntegrationProvider::Twitch,
                IntegrationProvider::Discord,
            ] {
                if let Err(error) = worker.status(provider) {
                    self.integration_status
                        .insert(provider, format!("error: {error}"));
                }
            }
        }
        let network_updates = self
            .network
            .as_mut()
            .map(NetworkWorker::poll)
            .unwrap_or_default();
        for update in network_updates {
            self.handle_network_update(update);
        }
        for (failure, path) in self.save_failures.try_iter().collect::<Vec<_>>() {
            self.saving.remove(&path);
            self.save_error = Some(self.t("Saving failed; try again"));
            log::warn!("could not save {failure}");
        }
        for path in self.save_done.try_iter().collect::<Vec<_>>() {
            self.saving.remove(&path);
            if self.saving.is_empty() {
                self.save_error = None;
            }
        }
        for signal in self.signals.try_iter().collect::<Vec<_>>() {
            match signal {
                AppSignal::Show => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                AppSignal::Wake => {}
                AppSignal::OpenPackage(path) => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    self.open_plugin_package(path);
                }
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
                TrayEvent::Menu("quit") => self.quit_from_tray(ctx),
                TrayEvent::Menu(id) => {
                    self.handle_tray_profile(id);
                }
            }
        }
        self.refresh_tray_menu();
        self.notify_new_permissions(ctx);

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
            self.touchstrip_texture = None;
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
            let origin = ActionOrigin::Key {
                profile: self.config.active_profile,
                page: self.active_page,
                index: key,
            };
            let mut appearance = self.runtime_key_appearance(key_data, &origin).clone();
            if let Some(display) = self.display_states.get(&origin) {
                appearance.live_status = Some(display.text(Instant::now()));
            }
            if key == 0
                && let Some(status) = self.live_integration_status.as_deref()
            {
                appearance.live_status = Some(status.to_owned());
            }
            let runtime_action = if key_data.action == Action::Toggle {
                self.toggle_states
                    .get(&origin)
                    .and_then(|index| key_data.states.get(*index))
                    .map(|state| &state.action)
            } else {
                Some(&key_data.action)
            };
            if let Some(status) = plugin_status_for_action(runtime_action, &self.plugin_status_last)
            {
                appearance.live_status = Some(status);
            }
            let media_bytes = appearance
                .image
                .as_ref()
                .and_then(|asset| self.asset_bytes(asset));
            let media = media_bytes.as_deref().map(|bytes| {
                match appearance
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
                &appearance,
                media,
                appearance.live_status.as_deref(),
            ) {
                Ok(animation) => {
                    if let Err(error) = self.virtual_deck.set_key_animation(key, animation) {
                        self.startup_warning = Some(error.to_string());
                    }
                }
                Err(error) => self.startup_warning = Some(error.to_string()),
            }
        }
        if let Some((width, height)) = self.virtual_deck.touchstrip_size() {
            match page.touchstrip.as_ref() {
                Some(touchstrip) if !touchstrip.segments.is_empty() => {
                    let media_bytes = touchstrip
                        .segments
                        .iter()
                        .map(|segment| {
                            segment
                                .appearance
                                .image
                                .as_ref()
                                .and_then(|asset| self.asset_bytes(asset))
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
                    match self.renderer.render_touchstrip(width, height, &segments) {
                        Ok(frame) => {
                            if let Err(error) = self.virtual_deck.set_touchstrip(frame) {
                                self.startup_warning = Some(error.to_string());
                            }
                        }
                        Err(error) => self.startup_warning = Some(error.to_string()),
                    }
                }
                _ => {
                    if let Err(error) = self.virtual_deck.clear_touchstrip() {
                        self.startup_warning = Some(error.to_string());
                    }
                }
            }
        }
        self.sync_textures(ctx);
    }

    fn asset_bytes(&self, asset: &AssetReference) -> Option<Vec<u8>> {
        let file_name = asset.file_name.as_deref()?;
        let path = crate::assets::asset_path(&self.paths.assets_dir(), file_name).ok()?;
        self.pending_assets
            .get(file_name)
            .cloned()
            .or_else(|| fs::read(path).ok())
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
        if let Some(frame) = self.virtual_deck.touchstrip_frame() {
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [frame.width() as usize, frame.height() as usize],
                frame.as_raw(),
            );
            match self.touchstrip_texture.as_mut() {
                Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
                None => {
                    self.touchstrip_texture = Some(ctx.load_texture(
                        "wireless-stream-deck-touchstrip",
                        image,
                        egui::TextureOptions::LINEAR,
                    ));
                }
            }
        } else {
            self.touchstrip_texture = None;
        }
    }

    fn tick_virtual(&mut self, ctx: &egui::Context) {
        if crate::display::finish_expired(&mut self.display_states, Instant::now()) {
            self.render_dirty = true;
        }
        if Instant::now() >= self.next_live_refresh && self.has_dynamic_live_status() {
            self.render_dirty = true;
            self.next_live_refresh = Instant::now() + Duration::from_secs(1);
            ctx.request_repaint_after(Duration::from_secs(1));
        }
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
        let files = ctx.input(|input| input.raw.dropped_files.clone());
        for file in files {
            let path = file.path().to_path_buf();
            if path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("wsd"))
            {
                self.open_plugin_package(path);
                continue;
            }
            if self.settings.role == Some(AppRole::Client) {
                continue;
            }
            let Some(key_index) = self.selected_key else {
                continue;
            };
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
        self.screen = Screen::home(role);
        self.mark_settings_dirty();
        self.restart_network();
    }

    fn refresh_tray_labels(&mut self) {
        let show = self.t("Show window");
        let save = self.t("Save");
        let quit = self.t("Quit");
        self.tray_menu_labels.clear();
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
        self.selected_control = None;
        self.renaming_page = None;
        self.virtual_pressed = None;
        self.render_dirty = true;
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

    fn push_virtual_event(&mut self, event: DeckEvent) {
        if let Err(error) = self.virtual_deck.push_event(event) {
            self.startup_warning = Some(error.to_string());
        }
    }

    fn handle_local_deck_event(&mut self, deck_id: &str, event: DeckEvent) {
        let timestamp_ms = OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000;
        let Ok(timestamp_ms) = i64::try_from(timestamp_ms) else {
            return;
        };
        let requester = self.local_device_id.clone();
        match event {
            DeckEvent::KeyDown(key) | DeckEvent::KeyUp(key) => {
                let (origin, action, toggle_state) = self.prepare_key_action(key);
                let held_id = (requester.clone(), deck_id.to_owned(), key);
                let request_id = format!("{requester}:{timestamp_ms}:{key}");
                if matches!(event, DeckEvent::KeyDown(_)) {
                    let held_action = match action.clone() {
                        Some(action @ Action::Hotkey { hold: true, .. }) => Some(action),
                        _ => None,
                    };
                    let queued = self.handle_host_input(
                        &requester,
                        request_id,
                        format!("local deck {deck_id} key {key}"),
                        action,
                        origin,
                        toggle_state,
                    );
                    if queued && let Some(action) = held_action {
                        self.held_key_actions.insert(held_id, action);
                    }
                } else if let Some(held_action) = self.held_key_actions.remove(&held_id) {
                    self.handle_host_release(&requester, request_id, held_action, origin);
                }
            }
            DeckEvent::DialDown(dial) | DeckEvent::DialRotate { dial, .. } => {
                let binding = self
                    .current_page()
                    .and_then(|page| page.dials.get(&dial))
                    .cloned();
                let action = match event {
                    DeckEvent::DialDown(_) => binding.and_then(|dial| dial.press),
                    DeckEvent::DialRotate { delta, .. } if delta < 0 => {
                        binding.and_then(|dial| dial.turn_left)
                    }
                    DeckEvent::DialRotate { delta, .. } if delta > 0 => {
                        binding.and_then(|dial| dial.turn_right)
                    }
                    _ => None,
                };
                if let Some(action) = action {
                    self.handle_host_input(
                        &requester,
                        format!("{requester}:{timestamp_ms}:dial:{dial}"),
                        format!("local deck {deck_id} dial {dial}"),
                        Some(action),
                        ActionOrigin::Dial {
                            profile: self.config.active_profile,
                            page: self.active_page,
                            index: dial,
                        },
                        None,
                    );
                }
            }
            DeckEvent::TouchPress(position) | DeckEvent::TouchLongPress(position) => {
                let width = self.virtual_deck.touchstrip_size().map_or(1, |size| size.0);
                let segment = self.touch_segment(position.x, width);
                let action = self
                    .current_page()
                    .and_then(|page| page.touchstrip.as_ref())
                    .and_then(|strip| strip.segments.get(segment))
                    .and_then(|segment| segment.tap.clone());
                if let Some(action) = action {
                    self.handle_host_input(
                        &requester,
                        format!("{requester}:{timestamp_ms}:touch:{segment}"),
                        format!("local deck {deck_id} touch {segment}"),
                        Some(action),
                        ActionOrigin::Touch {
                            profile: self.config.active_profile,
                            page: self.active_page,
                        },
                        None,
                    );
                }
            }
            DeckEvent::TouchSwipe { from, to } => {
                let action = if to.x > from.x {
                    self.current_page()
                        .and_then(|page| page.touchstrip.as_ref())
                        .and_then(|strip| strip.swipe_right.clone())
                } else {
                    self.current_page()
                        .and_then(|page| page.touchstrip.as_ref())
                        .and_then(|strip| strip.swipe_left.clone())
                };
                if let Some(action) = action {
                    self.handle_host_input(
                        &requester,
                        format!("{requester}:{timestamp_ms}:swipe"),
                        format!("local deck {deck_id} swipe"),
                        Some(action),
                        ActionOrigin::Touch {
                            profile: self.config.active_profile,
                            page: self.active_page,
                        },
                        None,
                    );
                }
            }
            _ => {}
        }
    }

    fn touch_segment(&self, x: u16, width: u32) -> usize {
        let segments = self
            .current_page()
            .and_then(|page| page.touchstrip.as_ref())
            .map_or(1, |strip| strip.segments.len());
        ((u64::from(x) * segments as u64) / u64::from(width.max(1))).min((segments - 1) as u64)
            as usize
    }

    fn forward_deck_event(&mut self, deck_id: &str, event: DeckEvent) {
        if self.settings.role == Some(AppRole::Host) {
            self.handle_local_deck_event(deck_id, event);
            return;
        }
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
                kind: format!(
                    "tap:{}",
                    self.touch_segment(
                        position.x,
                        self.virtual_deck.touchstrip_size().map_or(1, |size| size.0),
                    )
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
                    self.touch_segment(
                        position.x,
                        self.virtual_deck.touchstrip_size().map_or(1, |size| size.0),
                    )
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
        self.send_network_message(&host, message);
    }
}

impl eframe::App for WirelessStreamDeckApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.process_background(ctx);
        self.process_debug(ctx);
        self.handle_close_request(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        crate::theme::apply(ui.ctx(), self.settings.theme, self.system_dark);
        self.handle_dropped_file(ui.ctx());
        self.refresh_virtual(ui.ctx());
        self.tick_virtual(ui.ctx());
        self.show_shell(ui);
        self.show_plugin_install_dialog(ui.ctx());
        self.show_debug(ui);
        self.show_tray_dialogs(ui.ctx());
        self.acknowledge_update_receipt();
    }

    fn on_exit(&mut self) {
        if let Some(pending) = self.admin.pending_plugin.take() {
            remove_temporary_plugin(&pending.path, pending.temporary);
        }
        self.flush();
    }
}

enum PluginGalleryEvent {
    Index(Result<Vec<crate::plugin_gallery::GalleryPlugin>, String>),
    Download {
        id: String,
        result: Result<PathBuf, String>,
    },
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

#[derive(Clone, Debug)]
struct PluginStatusTarget {
    key: String,
    plugin_id: String,
    action_id: String,
    settings: serde_json::Value,
    interval: Duration,
}

#[derive(Clone, Debug)]
struct PendingIntegration {
    remaining: usize,
    plugin_remaining: usize,
    requester: String,
    messages: Vec<String>,
    failed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Editor,
    VirtualDeck,
    Connections,
    Integrations,
    Plugins,
    Permissions,
    Settings,
}

impl Screen {
    const ALL: [Self; 7] = [
        Self::Editor,
        Self::VirtualDeck,
        Self::Connections,
        Self::Integrations,
        Self::Plugins,
        Self::Permissions,
        Self::Settings,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Editor => "Editor",
            Self::VirtualDeck => "Virtual deck",
            Self::Connections => "Connections",
            Self::Integrations => "Integrations",
            Self::Plugins => "Plugins",
            Self::Permissions => "Permissions",
            Self::Settings => "Settings",
        }
    }

    /// Whether `role` may open this screen; `admin` is a User or Client the host promoted.
    fn allowed(self, role: AppRole, admin: bool) -> bool {
        match self {
            Self::Editor => role != AppRole::Client,
            Self::Integrations | Self::Plugins => role == AppRole::Host,
            Self::Permissions => role == AppRole::Host || admin,
            Self::VirtualDeck | Self::Connections | Self::Settings => true,
        }
    }

    fn home(role: AppRole) -> Self {
        if role == AppRole::Client {
            Self::VirtualDeck
        } else {
            Self::Editor
        }
    }
}

/// Connection state shown in the shell, separate from integration and permission messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Link {
    Offline,
    Connecting,
    Pairing,
    Connected,
    Reconnecting,
    Failed,
}

impl Link {
    fn label(self) -> &'static str {
        match self {
            Self::Offline => "Offline",
            Self::Connecting => "Connecting",
            Self::Pairing => "Pairing",
            Self::Connected => "Connected",
            Self::Reconnecting => "Reconnecting",
            Self::Failed => "Connection error",
        }
    }

    fn status(self) -> crate::widgets::Status {
        use crate::widgets::Status;
        match self {
            Self::Offline => Status::Neutral,
            Self::Connecting | Self::Pairing | Self::Reconnecting => Status::Waiting,
            Self::Connected => Status::Connected,
            Self::Failed => Status::Error,
        }
    }
}

#[derive(Clone, Debug)]
struct Activity {
    tone: Tone,
    text: String,
    at: Instant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SaveState {
    Saved,
    Queued,
    Saving,
    Failed(String),
}

fn provider_name(provider: IntegrationProvider) -> &'static str {
    match provider {
        IntegrationProvider::Obs => "OBS",
        IntegrationProvider::Spotify => "Spotify",
        IntegrationProvider::Twitch => "Twitch",
        IntegrationProvider::Discord => "Discord",
    }
}

/// A failed integration, as opposed to one that simply has not been connected yet.
fn integration_needs_attention(status: &str) -> bool {
    status.starts_with("error") && !status.contains("integration is not connected")
}

/// Status of a saved integration that is not reachable yet and retried quietly.
const INTEGRATION_WAITING: &str = "waiting";

/// The saved OBS endpoint, or OBS's default when nothing is saved.
fn saved_obs_endpoint(worker: Option<&IntegrationWorker>) -> (String, u16) {
    worker.and_then(|worker| worker.saved().obs).map_or_else(
        || ("127.0.0.1".to_owned(), 4455),
        |obs| (obs.host, obs.port),
    )
}

fn result_tone(status: ActionResultStatus) -> Tone {
    match status {
        ActionResultStatus::Ok => Tone::Connected,
        ActionResultStatus::PermissionRequired => Tone::Warning,
        ActionResultStatus::Error => Tone::Danger,
    }
}

fn result_label(locale: Locale, status: ActionResultStatus) -> String {
    text(
        locale,
        match status {
            ActionResultStatus::Ok => "Action finished",
            ActionResultStatus::PermissionRequired => "Permission required",
            ActionResultStatus::Error => "Action failed",
        },
    )
}

#[derive(Clone, Copy)]
struct ActionEditorContext<'a> {
    locale: Locale,
    plugins: &'a [RemotePluginDescriptor],
    profiles: &'a [(ProfileId, String)],
    pages: &'a [(PageId, String)],
    options: &'a RefCell<options::OptionsUiState>,
    depth: usize,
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
    OpenPage,
    SwitchProfile,
    Toggle,
    Display,
    System,
    Shell,
    Http,
    Obs,
    Spotify,
    Twitch,
    Discord,
    Plugin,
}

const ACTION_KINDS: [ActionKind; 19] = [
    ActionKind::None,
    ActionKind::Hotkey,
    ActionKind::Launch,
    ActionKind::Url,
    ActionKind::TypeText,
    ActionKind::Media,
    ActionKind::Multi,
    ActionKind::OpenPage,
    ActionKind::SwitchProfile,
    ActionKind::Toggle,
    ActionKind::Display,
    ActionKind::System,
    ActionKind::Shell,
    ActionKind::Http,
    ActionKind::Obs,
    ActionKind::Spotify,
    ActionKind::Twitch,
    ActionKind::Discord,
    ActionKind::Plugin,
];

fn action_kind_allowed_at_depth(kind: ActionKind, depth: usize) -> bool {
    depth == 0
        || !matches!(
            kind,
            ActionKind::Obs
                | ActionKind::Spotify
                | ActionKind::Twitch
                | ActionKind::Discord
                | ActionKind::Plugin
        )
}

fn action_kind_name(kind: ActionKind) -> &'static str {
    match kind {
        ActionKind::None => "None",
        ActionKind::Hotkey => "Hotkey",
        ActionKind::Launch => "Program",
        ActionKind::Url => "URL",
        ActionKind::TypeText => "Text",
        ActionKind::Media => "Media",
        ActionKind::Multi => "Multi",
        ActionKind::OpenPage => "Open page",
        ActionKind::SwitchProfile => "Switch profile",
        ActionKind::Toggle => "Toggle",
        ActionKind::Display => "Display",
        ActionKind::System => "System",
        ActionKind::Shell => "Shell",
        ActionKind::Http => "HTTP",
        ActionKind::Obs => "OBS",
        ActionKind::Spotify => "Spotify",
        ActionKind::Twitch => "Twitch",
        ActionKind::Discord => "Discord",
        ActionKind::Plugin => "Plugin",
    }
}

fn action_kind_description(kind: ActionKind) -> &'static str {
    match kind {
        ActionKind::None => "Does nothing when pressed.",
        ActionKind::Hotkey => "Sends a keyboard shortcut to the focused app.",
        ActionKind::Launch => "Starts a program.",
        ActionKind::Url => "Opens a web address.",
        ActionKind::TypeText => "Types text into the focused app.",
        ActionKind::Media => "Controls media playback and volume.",
        ActionKind::Multi => "Runs several actions one after another.",
        ActionKind::OpenPage => "Shows another page of this profile.",
        ActionKind::SwitchProfile => "Switches the deck to another profile.",
        ActionKind::Toggle => "Cycles through states, each with its own look and action.",
        ActionKind::Display => "Shows a stopwatch, timer, or counter on the key.",
        ActionKind::System => "Locks, sleeps, or controls audio and windows.",
        ActionKind::Shell => "Runs a shell command.",
        ActionKind::Http => "Sends an HTTP request.",
        ActionKind::Obs => "Controls OBS Studio.",
        ActionKind::Spotify => "Controls Spotify playback.",
        ActionKind::Twitch => "Runs a Twitch action.",
        ActionKind::Discord => "Controls Discord voice.",
        ActionKind::Plugin => "Runs an action from an installed plugin.",
    }
}

/// Edits title, layout, icon, and colors. `live_status` also shows the live status field.
fn edit_key_appearance(
    ui: &mut egui::Ui,
    appearance: &mut KeyAppearance,
    locale: Locale,
    editor_id: &str,
    live_status: bool,
) -> bool {
    ui.push_id(editor_id, |ui| {
        let mut changed = false;
        let translate = |source: &'static str| text(locale, source);
        ui.spacing_mut().item_spacing.y = space::M;
        changed |= widgets::text_field(
            ui,
            &translate("Title"),
            &mut appearance.title,
            &translate("No title"),
        )
        .changed();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::M;
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = space::XS;
                ui.label(widgets::meta(ui, translate("Title position")));
                changed |= widgets::segmented(
                    ui,
                    &mut appearance.title_position,
                    &[
                        (TextPosition::Top, translate("Top")),
                        (TextPosition::Center, translate("Middle")),
                        (TextPosition::Bottom, translate("Bottom")),
                    ],
                );
            });
            changed |= Field::new(&translate("Size"))
                .show(ui, |ui| {
                    ui.add(
                        egui::DragValue::new(&mut appearance.title_size)
                            .range(8..=32)
                            .suffix(" px"),
                    )
                })
                .changed();
        });
        let none = translate("None");
        let selected_icon = appearance.icon.clone().unwrap_or_else(|| none.clone());
        Field::new(&translate("Icon")).show(ui, |ui| {
            let width = ui.available_width();
            egui::ComboBox::from_id_salt("icon")
                .selected_text(selected_icon)
                .width(width)
                .height(280.0)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(appearance.icon.is_none(), &none)
                        .clicked()
                    {
                        appearance.icon = None;
                        changed = true;
                    }
                    for (icon, _) in fastframe_icons::lucide::ALL {
                        if ui
                            .selectable_label(appearance.icon.as_deref() == Some(*icon), *icon)
                            .clicked()
                        {
                            appearance.icon = Some((*icon).into());
                            changed = true;
                        }
                    }
                })
                .response
        });
        if live_status {
            changed |= edit_live_status(ui, appearance, locale);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::L;
            Field::new(&translate("Text color")).show(ui, |ui| {
                let response = edit_core_color(ui, &mut appearance.text_color);
                changed |= response.changed();
                response
            });
            Field::new(&translate("Background")).show(ui, |ui| {
                let response = edit_core_color(ui, &mut appearance.background);
                changed |= response.changed();
                response
            });
            ui.vertical(|ui| {
                ui.add_space(theme::text::META + space::XS + 4.0);
                changed |= ui
                    .checkbox(&mut appearance.outline, translate("Outline"))
                    .changed();
            });
        });
        changed
    })
    .inner
}

fn edit_live_status(ui: &mut egui::Ui, appearance: &mut KeyAppearance, locale: Locale) -> bool {
    let translate = |source: &'static str| text(locale, source);
    let mut live_status = appearance.live_status.clone().unwrap_or_default();
    let response = Field::new(&translate("Live status"))
        .hint(&translate(
            "Shown on the key instead of the title. Supports clock, date, timer, and counter.",
        ))
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut live_status)
                    .hint_text(translate("None"))
                    .desired_width(f32::INFINITY),
            )
        });
    if !response.changed() {
        return false;
    }
    appearance.live_status = (!live_status.trim().is_empty()).then_some(live_status);
    true
}

fn edit_core_color(ui: &mut egui::Ui, color: &mut wsd_core::Color) -> egui::Response {
    let mut displayed = egui::Color32::from_rgba_unmultiplied(color.r, color.g, color.b, color.a);
    let mut response = ui.color_edit_button_srgba(&mut displayed);
    if response.changed() {
        [color.r, color.g, color.b, color.a] = displayed.to_array();
        response.mark_changed();
    }
    response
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
        Action::OpenPage { .. } => ActionKind::OpenPage,
        Action::SwitchProfile { .. } => ActionKind::SwitchProfile,
        Action::Toggle => ActionKind::Toggle,
        Action::Display { .. } => ActionKind::Display,
        Action::System { .. } => ActionKind::System,
        Action::Shell { .. } => ActionKind::Shell,
        Action::Http { .. } => ActionKind::Http,
        Action::Obs { .. } => ActionKind::Obs,
        Action::Spotify { .. } => ActionKind::Spotify,
        Action::Twitch { .. } => ActionKind::Twitch,
        Action::Discord { .. } => ActionKind::Discord,
        Action::Plugin { .. } => ActionKind::Plugin,
    }
}

fn default_action(
    kind: ActionKind,
    profiles: &[(ProfileId, String)],
    pages: &[(PageId, String)],
) -> Action {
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
        ActionKind::OpenPage => Action::OpenPage {
            page: pages.first().map_or_else(PageId::nil, |(id, _)| *id),
        },
        ActionKind::SwitchProfile => Action::SwitchProfile {
            profile: profiles.first().map_or_else(ProfileId::nil, |(id, _)| *id),
        },
        ActionKind::Toggle => Action::Toggle,
        ActionKind::Display => Action::Display {
            command: DisplayCommand::ToggleStopwatch,
        },
        ActionKind::System => Action::System {
            command: SystemCommand::Lock,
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
        ActionKind::Obs => Action::Obs {
            operation: IntegrationOperation {
                name: "set_scene".into(),
                parameters: BTreeMap::new(),
            },
        },
        ActionKind::Spotify => Action::Spotify {
            operation: IntegrationOperation {
                name: "play_pause".into(),
                parameters: BTreeMap::new(),
            },
        },
        ActionKind::Twitch => Action::Twitch {
            operation: IntegrationOperation {
                name: "marker".into(),
                parameters: BTreeMap::new(),
            },
        },
        ActionKind::Discord => Action::Discord {
            operation: IntegrationOperation {
                name: "toggle_mute".into(),
                parameters: BTreeMap::new(),
            },
        },
        ActionKind::Plugin => Action::Plugin {
            plugin_id: String::new(),
            action_id: String::new(),
            settings: serde_json::json!({}),
        },
    }
}

fn edit_action(
    ui: &mut egui::Ui,
    action: &mut Action,
    editor_id: &str,
    context: ActionEditorContext<'_>,
) -> bool {
    ui.push_id(editor_id, |ui| edit_action_inner(ui, action, context))
        .inner
}

fn edit_action_inner(
    ui: &mut egui::Ui,
    action: &mut Action,
    context: ActionEditorContext<'_>,
) -> bool {
    let ActionEditorContext {
        locale,
        plugins,
        profiles,
        pages,
        options,
        depth,
    } = context;
    let translate = |source: &'static str| text(locale, source);
    let mut changed = false;
    ui.spacing_mut().item_spacing.y = space::M;
    let mut kind = action_kind(action);
    let kinds = ACTION_KINDS
        .iter()
        .filter(|kind| action_kind_allowed_at_depth(**kind, depth))
        .map(|kind| (*kind, translate(action_kind_name(*kind))))
        .collect::<Vec<_>>();
    Field::new(&translate("Type"))
        .hint(&translate(action_kind_description(kind)))
        .show(ui, |ui| {
            let width = ui.available_width();
            let response = egui::ComboBox::from_id_salt("action-kind")
                .selected_text(translate(action_kind_name(kind)))
                .width(width)
                .height(320.0)
                .show_ui(ui, |ui| {
                    for (choice, label) in &kinds {
                        if ui.selectable_label(kind == *choice, label).clicked() && kind != *choice
                        {
                            kind = *choice;
                            changed = true;
                        }
                    }
                });
            response.response
        });
    if changed {
        *action = default_action(kind, profiles, pages);
    }

    match action {
        Action::Hotkey { keys, hold } => {
            let mut value = keys.join("+");
            if Field::new(&translate("Shortcut"))
                .hint(&translate(
                    "Separate keys with +, for example Ctrl+Shift+M.",
                ))
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut value)
                            .hint_text("Ctrl+Shift+M")
                            .desired_width(f32::INFINITY),
                    )
                })
                .changed()
            {
                *keys = value
                    .split('+')
                    .map(str::trim)
                    .filter(|key| !key.is_empty())
                    .map(str::to_owned)
                    .collect();
                changed = true;
            }
            changed |= ui
                .checkbox(hold, translate("Hold while the key is pressed"))
                .changed();
        }
        Action::Launch {
            path,
            arguments,
            working_directory,
        } => {
            changed |=
                widgets::text_field(ui, &translate("Path"), path, "C:\\Program Files\\…").changed();
            changed |= edit_json(
                ui,
                "launch-arguments",
                &translate("Arguments"),
                &translate("JSON array, for example [\"--profile\", \"work\"]"),
                arguments,
            );
            let mut directory = working_directory.clone().unwrap_or_default();
            if widgets::text_field(
                ui,
                &translate("Working folder"),
                &mut directory,
                &translate("Optional"),
            )
            .changed()
            {
                *working_directory = (!directory.is_empty()).then_some(directory);
                changed = true;
            }
        }
        Action::Url { url, browser } => {
            changed |= widgets::text_field(ui, &translate("Address"), url, "https://").changed();
            let mut browser_text = browser.clone().unwrap_or_default();
            if widgets::text_field(
                ui,
                &translate("Browser"),
                &mut browser_text,
                &translate("Default browser"),
            )
            .changed()
            {
                *browser = (!browser_text.trim().is_empty()).then_some(browser_text);
                changed = true;
            }
        }
        Action::TypeText {
            text: typed,
            character_delay_ms,
            press_enter,
        } => {
            changed |= Field::new(&translate("Text"))
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(typed)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY),
                    )
                })
                .changed();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::L;
                changed |= Field::new(&translate("Delay per character"))
                    .show(ui, |ui| {
                        ui.add(
                            egui::DragValue::new(character_delay_ms)
                                .range(0..=1_000)
                                .suffix(" ms"),
                        )
                    })
                    .changed();
                ui.vertical(|ui| {
                    ui.add_space(theme::text::META + space::XS + 4.0);
                    changed |= ui
                        .checkbox(press_enter, translate("Press Enter after"))
                        .changed();
                });
            });
        }
        Action::Media { command } => {
            let options = [
                (MediaCommand::PlayPause, translate("Play or pause")),
                (MediaCommand::Next, translate("Next track")),
                (MediaCommand::Previous, translate("Previous track")),
                (MediaCommand::Stop, translate("Stop")),
                (MediaCommand::VolumeUp, translate("Volume up")),
                (MediaCommand::VolumeDown, translate("Volume down")),
                (MediaCommand::Mute, translate("Mute")),
            ];
            changed |= widgets::select(
                ui,
                "media-command",
                &translate("Command"),
                command,
                &options,
            );
        }
        Action::Multi { steps } => {
            if depth < 4 {
                changed |= edit_steps(ui, steps, context);
            } else {
                widgets::inline_error(
                    ui,
                    &translate("Steps can be nested at most four levels deep."),
                );
            }
        }
        Action::OpenPage { page } => {
            let options = pages
                .iter()
                .map(|(id, name)| (*id, name.clone()))
                .collect::<Vec<_>>();
            changed |= widgets::select(ui, "target-page", &translate("Page"), page, &options);
        }
        Action::SwitchProfile { profile } => {
            let options = profiles
                .iter()
                .map(|(id, name)| (*id, name.clone()))
                .collect::<Vec<_>>();
            changed |= widgets::select(
                ui,
                "target-profile",
                &translate("Profile"),
                profile,
                &options,
            );
        }
        Action::Toggle => {}
        Action::Display { command } => changed |= edit_display_command(ui, command, locale),
        Action::System { command } => changed |= edit_system_command(ui, command, locale),
        Action::Shell { command, shell } => {
            changed |= Field::new(&translate("Command"))
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(command)
                            .code_editor()
                            .desired_rows(2)
                            .desired_width(f32::INFINITY),
                    )
                })
                .changed();
            let options = [
                (Shell::Cmd, "cmd".to_owned()),
                (Shell::PowerShell, "PowerShell".to_owned()),
                (Shell::Sh, "sh".to_owned()),
                (Shell::Bash, "bash".to_owned()),
            ];
            changed |= widgets::select(ui, "shell-kind", &translate("Shell"), shell, &options);
        }
        Action::Http {
            url,
            method,
            headers,
            body,
        } => {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::S;
                let options = [
                    (HttpMethod::Get, "GET".to_owned()),
                    (HttpMethod::Post, "POST".to_owned()),
                    (HttpMethod::Put, "PUT".to_owned()),
                    (HttpMethod::Patch, "PATCH".to_owned()),
                    (HttpMethod::Delete, "DELETE".to_owned()),
                ];
                ui.allocate_ui_with_layout(
                    egui::vec2(104.0, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        changed |= widgets::select(
                            ui,
                            "http-method",
                            &translate("Method"),
                            method,
                            &options,
                        );
                    },
                );
                ui.vertical(|ui| {
                    changed |=
                        widgets::text_field(ui, &translate("Address"), url, "https://").changed();
                });
            });
            changed |= edit_json(
                ui,
                "http-headers",
                &translate("Headers"),
                &translate("JSON object, for example {\"X-Key\": \"value\"}"),
                headers,
            );
            changed |= Field::new(&translate("Body"))
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(body)
                            .code_editor()
                            .desired_rows(3)
                            .desired_width(f32::INFINITY),
                    )
                })
                .changed();
        }
        Action::Obs { operation } => {
            changed |=
                options::edit_integration(ui, IntegrationProvider::Obs, operation, locale, options)
        }
        Action::Spotify { operation } => {
            changed |= options::edit_integration(
                ui,
                IntegrationProvider::Spotify,
                operation,
                locale,
                options,
            )
        }
        Action::Twitch { operation } => {
            changed |= options::edit_integration(
                ui,
                IntegrationProvider::Twitch,
                operation,
                locale,
                options,
            )
        }
        Action::Discord { operation } => {
            changed |= options::edit_integration(
                ui,
                IntegrationProvider::Discord,
                operation,
                locale,
                options,
            )
        }
        Action::Plugin {
            plugin_id,
            action_id,
            settings,
        } => {
            if plugins.is_empty() {
                changed |=
                    widgets::text_field(ui, &translate("Plugin ID"), plugin_id, "").changed();
                changed |=
                    widgets::text_field(ui, &translate("Action ID"), action_id, "").changed();
            } else {
                let plugin_options = plugins
                    .iter()
                    .map(|plugin| (plugin.id.clone(), plugin.name.clone()))
                    .collect::<Vec<_>>();
                let mut chosen = plugin_id.clone();
                if widgets::select(
                    ui,
                    "plugin-id",
                    &translate("Plugin"),
                    &mut chosen,
                    &plugin_options,
                ) {
                    if let Some(plugin) = plugins.iter().find(|plugin| plugin.id == chosen) {
                        if let Some(action) = plugin.actions.first() {
                            action_id.clone_from(&action.id);
                        }
                        *settings = serde_json::json!({});
                    }
                    *plugin_id = chosen;
                    changed = true;
                }
                if let Some(plugin) = plugins.iter().find(|plugin| plugin.id == *plugin_id) {
                    let action_options = plugin
                        .actions
                        .iter()
                        .map(|action| (action.id.clone(), action.name.clone()))
                        .collect::<Vec<_>>();
                    changed |= widgets::select(
                        ui,
                        "plugin-action-id",
                        &translate("Plugin action"),
                        action_id,
                        &action_options,
                    );
                    if let Some(action) =
                        plugin.actions.iter().find(|action| action.id == *action_id)
                    {
                        if !action.description.is_empty() {
                            ui.label(widgets::meta(ui, &action.description));
                        }
                        changed |= options::edit_plugin_settings(
                            ui,
                            plugin_id,
                            action_id,
                            &action.settings_schema,
                            settings,
                            locale,
                            options,
                        );
                    }
                }
            }
            ui.collapsing(translate("Advanced"), |ui| {
                changed |= edit_json(
                    ui,
                    "plugin-settings",
                    &translate("Settings"),
                    &translate("JSON value passed to the plugin"),
                    settings,
                );
            });
        }
        Action::None => {}
    }

    if action.validate().is_err() {
        widgets::inline_error(
            ui,
            &translate(
                "Plugin and integration actions cannot be used inside a Multi action. \
                 Configure them as separate top-level actions.",
            ),
        );
    }

    if depth == 0 && sensitive_scopes(action).is_ok_and(|scopes| !scopes.is_empty()) {
        let palette = widgets::palette(ui);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = space::S;
            ui.add(crate::icons::image(
                ui.ctx(),
                crate::icons::Icon::Lock,
                14.0,
                palette.secondary,
            ));
            ui.label(widgets::meta(
                ui,
                translate("Sensitive: other devices need approval from the host before this runs."),
            ));
        });
    }
    changed
}

fn edit_steps(
    ui: &mut egui::Ui,
    steps: &mut Vec<ActionStep>,
    context: ActionEditorContext<'_>,
) -> bool {
    let translate = |source: &'static str| text(context.locale, source);
    let mut changed = false;
    let count = steps.len();
    let mut remove = None;
    let mut swap = None;
    let step_label = translate("Step");
    let up = translate("Move up");
    let down = translate("Move down");
    let delete = translate("Remove step");
    let approval = translate("Needs approval");
    for (index, step) in steps.iter_mut().enumerate() {
        ui.push_id(("step", context.depth, index), |ui| {
            widgets::group_frame(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = space::M;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = space::S;
                    ui.label(widgets::strong(format!("{step_label} {}", index + 1)));
                    if sensitive_scopes(&step.action).is_ok_and(|scopes| !scopes.is_empty()) {
                        widgets::tone_badge(
                            ui,
                            Tone::Warning,
                            Some(crate::icons::Icon::Lock),
                            &approval,
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if ui
                            .add(IconBtn::new(crate::icons::Icon::Trash, &delete).small())
                            .clicked()
                        {
                            remove = Some(index);
                        }
                        if ui
                            .add_enabled(
                                index + 1 < count,
                                IconBtn::new(crate::icons::Icon::ChevronDown, &down).small(),
                            )
                            .clicked()
                        {
                            swap = Some((index, index + 1));
                        }
                        if ui
                            .add_enabled(
                                index > 0,
                                IconBtn::new(crate::icons::Icon::ChevronUp, &up).small(),
                            )
                            .clicked()
                        {
                            swap = Some((index - 1, index));
                        }
                    });
                });
                changed |= edit_action(
                    ui,
                    &mut step.action,
                    "step-action",
                    ActionEditorContext {
                        depth: context.depth + 1,
                        ..context
                    },
                );
                changed |= Field::new(&translate("Delay after"))
                    .show(ui, |ui| {
                        ui.add(
                            egui::DragValue::new(&mut step.delay_after_ms)
                                .range(0..=60_000)
                                .suffix(" ms"),
                        )
                    })
                    .changed();
            });
        });
    }
    if let Some((first, second)) = swap {
        steps.swap(first, second);
        changed = true;
    }
    if let Some(index) = remove {
        steps.remove(index);
        changed = true;
    }
    if ui
        .add(widgets::Btn::secondary(&translate("Add step")).icon(crate::icons::Icon::Plus))
        .clicked()
    {
        steps.push(ActionStep::default());
        changed = true;
    }
    changed
}

fn edit_optional_action(
    ui: &mut egui::Ui,
    slot: &mut Option<Action>,
    editor_id: &str,
    label: String,
    context: ActionEditorContext<'_>,
) -> bool {
    ui.label(widgets::strong(label));
    let before = slot.clone();
    let mut action = slot.clone().unwrap_or(Action::None);
    let mut changed = edit_action(ui, &mut action, editor_id, context);
    *slot = if action == Action::None {
        None
    } else {
        Some(action)
    };
    changed |= slot != &before;
    changed
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DisplayCommandKind {
    ToggleStopwatch,
    ResetStopwatch,
    StartTimer,
    ToggleTimer,
    ResetTimer,
    AdjustCounter,
    ResetCounter,
}

fn display_command_kind(command: &DisplayCommand) -> DisplayCommandKind {
    match command {
        DisplayCommand::ToggleStopwatch => DisplayCommandKind::ToggleStopwatch,
        DisplayCommand::ResetStopwatch => DisplayCommandKind::ResetStopwatch,
        DisplayCommand::StartTimer { .. } => DisplayCommandKind::StartTimer,
        DisplayCommand::ToggleTimer => DisplayCommandKind::ToggleTimer,
        DisplayCommand::ResetTimer => DisplayCommandKind::ResetTimer,
        DisplayCommand::AdjustCounter { .. } => DisplayCommandKind::AdjustCounter,
        DisplayCommand::ResetCounter => DisplayCommandKind::ResetCounter,
    }
}

fn default_display_command(kind: DisplayCommandKind) -> DisplayCommand {
    match kind {
        DisplayCommandKind::ToggleStopwatch => DisplayCommand::ToggleStopwatch,
        DisplayCommandKind::ResetStopwatch => DisplayCommand::ResetStopwatch,
        DisplayCommandKind::StartTimer => DisplayCommand::StartTimer { seconds: 60 },
        DisplayCommandKind::ToggleTimer => DisplayCommand::ToggleTimer,
        DisplayCommandKind::ResetTimer => DisplayCommand::ResetTimer,
        DisplayCommandKind::AdjustCounter => DisplayCommand::AdjustCounter { delta: 1 },
        DisplayCommandKind::ResetCounter => DisplayCommand::ResetCounter,
    }
}

fn edit_display_command(ui: &mut egui::Ui, command: &mut DisplayCommand, locale: Locale) -> bool {
    let translate = |source: &'static str| text(locale, source);
    let options = [
        (DisplayCommandKind::ToggleStopwatch, "Stopwatch play/pause"),
        (DisplayCommandKind::ResetStopwatch, "Reset stopwatch"),
        (DisplayCommandKind::StartTimer, "Start timer"),
        (DisplayCommandKind::ToggleTimer, "Timer play/pause"),
        (DisplayCommandKind::ResetTimer, "Reset timer"),
        (DisplayCommandKind::AdjustCounter, "Adjust counter"),
        (DisplayCommandKind::ResetCounter, "Reset counter"),
    ]
    .map(|(kind, label)| (kind, translate(label)));
    let mut kind = display_command_kind(command);
    let mut changed = false;
    if widgets::select(
        ui,
        "display-command-kind",
        &translate("Command"),
        &mut kind,
        &options,
    ) {
        *command = default_display_command(kind);
        changed = true;
    }
    match command {
        DisplayCommand::StartTimer { seconds } => {
            changed |= Field::new(&translate("Duration"))
                .show(ui, |ui| {
                    ui.add(egui::DragValue::new(seconds).range(1..=86_400).suffix(" s"))
                })
                .changed();
        }
        DisplayCommand::AdjustCounter { delta } => {
            changed |= Field::new(&translate("Change by"))
                .show(ui, |ui| {
                    ui.add(egui::DragValue::new(delta).range(-1_000_000..=1_000_000))
                })
                .changed();
        }
        _ => {}
    }
    changed
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SystemCommandKind {
    Lock,
    SignOut,
    Sleep,
    Restart,
    Shutdown,
    SetAudioDevice,
    SetApplicationVolume,
    MuteMicrophone,
    FocusWindow,
    MinimizeWindow,
    SetDeckBrightness,
}

fn system_command_kind(command: &SystemCommand) -> SystemCommandKind {
    match command {
        SystemCommand::Lock => SystemCommandKind::Lock,
        SystemCommand::SignOut => SystemCommandKind::SignOut,
        SystemCommand::Sleep => SystemCommandKind::Sleep,
        SystemCommand::Restart => SystemCommandKind::Restart,
        SystemCommand::Shutdown => SystemCommandKind::Shutdown,
        SystemCommand::SetAudioDevice { .. } => SystemCommandKind::SetAudioDevice,
        SystemCommand::SetApplicationVolume { .. } => SystemCommandKind::SetApplicationVolume,
        SystemCommand::MuteMicrophone => SystemCommandKind::MuteMicrophone,
        SystemCommand::FocusWindow { .. } => SystemCommandKind::FocusWindow,
        SystemCommand::MinimizeWindow { .. } => SystemCommandKind::MinimizeWindow,
        SystemCommand::SetDeckBrightness { .. } => SystemCommandKind::SetDeckBrightness,
    }
}

fn default_system_command(kind: SystemCommandKind) -> SystemCommand {
    match kind {
        SystemCommandKind::Lock => SystemCommand::Lock,
        SystemCommandKind::SignOut => SystemCommand::SignOut,
        SystemCommandKind::Sleep => SystemCommand::Sleep,
        SystemCommandKind::Restart => SystemCommand::Restart,
        SystemCommandKind::Shutdown => SystemCommand::Shutdown,
        SystemCommandKind::SetAudioDevice => SystemCommand::SetAudioDevice {
            device: String::new(),
        },
        SystemCommandKind::SetApplicationVolume => SystemCommand::SetApplicationVolume {
            application: String::new(),
            volume_percent: 50,
        },
        SystemCommandKind::MuteMicrophone => SystemCommand::MuteMicrophone,
        SystemCommandKind::FocusWindow => SystemCommand::FocusWindow {
            title: String::new(),
        },
        SystemCommandKind::MinimizeWindow => SystemCommand::MinimizeWindow {
            title: String::new(),
        },
        SystemCommandKind::SetDeckBrightness => SystemCommand::SetDeckBrightness {
            brightness_percent: 50,
        },
    }
}

fn edit_system_command(ui: &mut egui::Ui, command: &mut SystemCommand, locale: Locale) -> bool {
    let translate = |source: &'static str| text(locale, source);
    let options = [
        (SystemCommandKind::Lock, "Lock"),
        (SystemCommandKind::SignOut, "Sign out"),
        (SystemCommandKind::Sleep, "Sleep"),
        (SystemCommandKind::Restart, "Restart"),
        (SystemCommandKind::Shutdown, "Shutdown"),
        (SystemCommandKind::SetAudioDevice, "Set audio device"),
        (
            SystemCommandKind::SetApplicationVolume,
            "Set application volume",
        ),
        (SystemCommandKind::MuteMicrophone, "Mute microphone"),
        (SystemCommandKind::FocusWindow, "Focus window"),
        (SystemCommandKind::MinimizeWindow, "Minimize window"),
        (SystemCommandKind::SetDeckBrightness, "Set deck brightness"),
    ]
    .map(|(kind, label)| (kind, translate(label)));
    let mut kind = system_command_kind(command);
    let mut changed = false;
    if widgets::select(
        ui,
        "system-command-kind",
        &translate("Command"),
        &mut kind,
        &options,
    ) {
        *command = default_system_command(kind);
        changed = true;
    }
    let percent = |ui: &mut egui::Ui, label: &str, value: &mut u8| {
        Field::new(label)
            .show(ui, |ui| {
                ui.add(egui::DragValue::new(value).range(0..=100).suffix("%"))
            })
            .changed()
    };
    match command {
        SystemCommand::SetAudioDevice { device } => {
            changed |= widgets::text_field(ui, &translate("Audio device"), device, "").changed();
        }
        SystemCommand::SetApplicationVolume {
            application,
            volume_percent,
        } => {
            changed |=
                widgets::text_field(ui, &translate("Application"), application, "").changed();
            changed |= percent(ui, &translate("Volume"), volume_percent);
        }
        SystemCommand::FocusWindow { title } | SystemCommand::MinimizeWindow { title } => {
            changed |= widgets::text_field(ui, &translate("Window title"), title, "").changed();
        }
        SystemCommand::SetDeckBrightness { brightness_percent } => {
            changed |= percent(ui, &translate("Brightness"), brightness_percent);
        }
        _ => {}
    }
    changed
}

/// JSON text field. Edits that don't parse stay in the field with their error until fixed.
fn edit_json<T: serde::Serialize + serde::de::DeserializeOwned>(
    ui: &mut egui::Ui,
    id_salt: &str,
    label: &str,
    hint: &str,
    value: &mut T,
) -> bool {
    type Draft = (String, Option<String>, String);
    let id = ui.make_persistent_id(("wsd-json-draft", id_salt));
    let current = serde_json::to_string_pretty(value).unwrap_or_else(|error| error.to_string());
    // A draft only applies to the value it was typed against.
    let draft = ui
        .data(|data| data.get_temp::<Draft>(id))
        .filter(|(_, _, base)| *base == current);
    let (mut draft_text, error) = draft.map_or_else(
        || (current.clone(), None),
        |(draft_text, error, _)| (draft_text, error),
    );
    let response = Field::new(label)
        .hint(hint)
        .error(error.as_deref())
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut draft_text)
                    .code_editor()
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            )
        });
    if response.changed() {
        return match serde_json::from_str::<T>(&draft_text) {
            Ok(parsed) => {
                *value = parsed;
                let base =
                    serde_json::to_string_pretty(value).unwrap_or_else(|error| error.to_string());
                ui.data_mut(|data| data.insert_temp::<Draft>(id, (draft_text, None, base)));
                true
            }
            Err(error) => {
                let draft = (draft_text, Some(error.to_string()), current);
                ui.data_mut(|data| data.insert_temp::<Draft>(id, draft));
                false
            }
        };
    }
    if error.is_none() && !response.has_focus() {
        ui.data_mut(|data| data.remove::<Draft>(id));
    }
    false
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

fn dynamic_live_status(status: Option<&str>) -> bool {
    matches!(
        status
            .map(str::trim)
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("clock" | "{clock}" | "date" | "{date}")
    )
}

fn is_integration_status(status: &str) -> bool {
    let status = status.trim().to_ascii_lowercase();
    ["obs", "spotify", "twitch", "discord", "plugin "]
        .iter()
        .any(|provider| status.starts_with(provider))
}

pub(crate) fn collect_plugin_actions(
    action: Option<&Action>,
    actions: &mut BTreeMap<String, (String, String, serde_json::Value)>,
) {
    let Some(action) = action else {
        return;
    };
    match action {
        Action::Plugin {
            plugin_id,
            action_id,
            settings,
        } => {
            let key = plugin_status_key(plugin_id, action_id, settings);
            actions.insert(
                key,
                (plugin_id.clone(), action_id.clone(), settings.clone()),
            );
        }
        Action::Multi { steps } => {
            for step in steps {
                collect_plugin_actions(Some(&step.action), actions);
            }
        }

        _ => {}
    }
}

fn plugin_status_key(plugin_id: &str, action_id: &str, settings: &serde_json::Value) -> String {
    let serialized = serde_json::to_string(settings).unwrap_or_else(|_| "{}".into());
    format!("{plugin_id}\0{action_id}\0{serialized}")
}

pub(crate) fn plugin_status_for_action(
    action: Option<&Action>,
    statuses: &BTreeMap<String, String>,
) -> Option<String> {
    let mut actions = BTreeMap::new();
    collect_plugin_actions(action, &mut actions);
    actions.keys().find_map(|key| statuses.get(key).cloned())
}

#[cfg(test)]
mod tests {
    use fastframe_dirs::Dirs;

    use super::*;

    pub(super) fn editor(temp: &tempfile::TempDir) -> WirelessStreamDeckApp {
        let (signal_sender, signals) = std::sync::mpsc::channel();
        drop(signal_sender);
        WirelessStreamDeckApp::new(AppStartup {
            paths: AppPaths::for_test(Dirs::inside(temp.path())),
            settings: AppSettings {
                role: Some(AppRole::Host),
                automatic_updates: false,
                ..AppSettings::default()
            },
            startup_warning: None,
            tray: None,
            signals,
            repaint: Arc::new(Mutex::new(None)),
            system_dark: true,
            update_receipt: None,
            initial_package: None,
        })
        .unwrap()
    }

    fn install_sample_plugin(app: &mut WirelessStreamDeckApp) {
        let sample = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join("plugins")
            .join("sample");
        let package = app
            .paths
            .settings_file()
            .with_file_name("sample-options.wsd");
        wsd_plugin_format::package_directory(&sample, &package, None).unwrap();
        PluginManager::install_package(&package, &app.paths.plugins_dir()).unwrap();
        app.restart_plugin_worker();
    }

    fn configure_sample_plugin(app: &mut WirelessStreamDeckApp) {
        app.current_page_mut().unwrap().keys.insert(
            0,
            Key {
                action: Action::Plugin {
                    plugin_id: "sample".into(),
                    action_id: "echo".into(),
                    settings: serde_json::json!({}),
                },
                ..Key::default()
            },
        );
    }

    fn plugin_acl_entry(
        app: &WirelessStreamDeckApp,
        requester: &str,
        settings: serde_json::Value,
        grant: AclGrant,
    ) -> AclEntry {
        let scope = sensitive_scopes(&Action::Plugin {
            plugin_id: "sample".into(),
            action_id: "echo".into(),
            settings,
        })
        .unwrap()
        .pop()
        .unwrap();
        AclEntry {
            device: DeviceId::from(requester),
            scope,
            grant,
            expires_at: None,
            granted_by: DeviceId::from(app.local_device_id.clone()),
            signature: "unused-in-local-policy".into(),
        }
    }

    #[test]
    fn option_requests_are_limited_to_five_per_second_per_user() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        for _ in 0..5 {
            assert!(app.allow_option_request("user"));
        }
        assert!(!app.allow_option_request("user"));
        assert!(app.allow_option_request("another-user"));
    }

    #[test]
    fn gui_host_authorizes_plugin_options_before_calling_the_worker() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        install_sample_plugin(&mut app);
        configure_sample_plugin(&mut app);
        let settings = serde_json::json!({"choice": "alpha"});
        let target = OptionsTarget::Plugin {
            plugin_id: "sample".into(),
            action_id: "echo".into(),
            field: "choice".into(),
        };

        app.network_peers.insert("client".into(), Role::Client);
        app.handle_host_options_request(
            "client".into(),
            "client".into(),
            target.clone(),
            settings.clone(),
            String::new(),
        );
        assert!(app.pending_plugin_options.is_empty());

        app.network_peers.insert("user".into(), Role::User);
        app.config.acl.entries = vec![plugin_acl_entry(
            &app,
            "user",
            settings.clone(),
            AclGrant::Once,
        )];
        let error = app
            .prepare_host_plugin_options_job(
                "user",
                "once".into(),
                "sample".into(),
                "echo".into(),
                "choice".into(),
                settings.clone(),
                String::new(),
            )
            .unwrap_err();
        assert!(error.contains("permanent or timed permission"));
        assert_eq!(app.config.acl.entries.len(), 1);
        app.pending_permissions.clear();

        app.config.acl.entries = vec![plugin_acl_entry(
            &app,
            "user",
            settings.clone(),
            AclGrant::Denied,
        )];
        app.handle_host_options_request(
            "user".into(),
            "denied".into(),
            target.clone(),
            settings.clone(),
            String::new(),
        );
        assert!(app.pending_plugin_options.is_empty());

        app.config.acl.entries = vec![plugin_acl_entry(
            &app,
            "user",
            serde_json::json!({"choice": "beta"}),
            AclGrant::Permanent,
        )];
        app.handle_host_options_request(
            "user".into(),
            "wrong-settings".into(),
            target.clone(),
            settings.clone(),
            String::new(),
        );
        assert!(app.pending_plugin_options.is_empty());
        assert!(!app.pending_permissions.is_empty());
        app.pending_permissions.clear();

        for (request_id, plugin_id, action_id) in [
            ("unknown-plugin", "missing", "echo"),
            ("unknown-action", "sample", "missing"),
        ] {
            app.handle_host_options_request(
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
        assert!(app.pending_plugin_options.is_empty());
        assert!(
            app.plugin_worker
                .as_ref()
                .unwrap()
                .poll_options()
                .is_empty()
        );

        app.config.acl.entries = vec![plugin_acl_entry(
            &app,
            "user",
            settings.clone(),
            AclGrant::Permanent,
        )];
        app.handle_host_options_request(
            "user".into(),
            "allowed".into(),
            target,
            settings,
            "al".into(),
        );
        assert!(
            app.pending_plugin_options
                .contains(&("user".into(), "allowed".into()))
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let mut finished = app
                .plugin_worker
                .as_deref()
                .map(PluginWorker::poll_options)
                .unwrap_or_default();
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
    fn user_editor_uses_remote_plugin_schema_for_dynamic_options() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        app.settings.role = Some(AppRole::User);
        app.plugin_worker = None;
        let schema = serde_json::json!({
            "type": "object",
            "properties": {
                "choice": {
                    "type": "string",
                    "title": "Choice",
                    "x-wsd-options": "dynamic"
                }
            }
        });
        app.handle_network_message(
            "host".into(),
            Message::PluginCatalog {
                revision: 1,
                plugins: vec![RemotePluginDescriptor {
                    id: "sample".into(),
                    name: "Sample".into(),
                    version: "1.0.0".into(),
                    capabilities: vec!["input".into()],
                    actions: vec![RemotePluginActionDescriptor {
                        id: "echo".into(),
                        name: "Echo".into(),
                        description: "Echoes settings".into(),
                        settings_schema: schema.clone(),
                    }],
                }],
            },
        );
        let (plugins, profiles, pages) = app.editor_lists();
        assert_eq!(plugins[0].actions[0].settings_schema, schema);

        let options = RefCell::new(options::OptionsUiState::default());
        let mut harness = egui_kittest::Harness::builder().build_ui_state(
            |ui, action: &mut Action| {
                edit_action(
                    ui,
                    action,
                    "remote-plugin",
                    ActionEditorContext {
                        locale: Locale::English,
                        plugins: &plugins,
                        profiles: &profiles,
                        pages: &pages,
                        options: &options,
                        depth: 0,
                    },
                );
            },
            Action::Plugin {
                plugin_id: "sample".into(),
                action_id: "echo".into(),
                settings: serde_json::json!({}),
            },
        );
        harness.run_steps(2);
        let requests = options.borrow_mut().take_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0].target,
            OptionsTarget::Plugin {
                plugin_id: "sample".into(),
                action_id: "echo".into(),
                field: "choice".into()
            }
        );
    }

    #[test]
    fn plugin_reload_fails_pending_options_and_actions() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        app.pending_plugin_options
            .insert(("user".into(), "options".into()));
        app.pending_integrations.insert(
            "action".into(),
            PendingIntegration {
                remaining: 1,
                plugin_remaining: 1,
                requester: app.local_device_id.clone(),
                messages: vec!["started".into()],
                failed: false,
            },
        );
        app.pending_integrations.insert(
            "integration".into(),
            PendingIntegration {
                remaining: 1,
                plugin_remaining: 0,
                requester: app.local_device_id.clone(),
                messages: vec!["integration started".into()],
                failed: false,
            },
        );
        app.restart_plugin_worker();
        assert!(app.pending_plugin_options.is_empty());
        assert!(!app.pending_integrations.contains_key("action"));
        assert!(app.pending_integrations.contains_key("integration"));
        assert!(
            app.activity
                .iter()
                .any(|event| event.text.contains("plugin worker restarted"))
        );
    }

    #[test]
    fn editor_defaults_cover_every_action_kind() {
        let profile_id = uuid::Uuid::new_v4();
        let page_id = uuid::Uuid::new_v4();
        let profiles = vec![(profile_id, "Main".into())];
        let pages = vec![(page_id, "Home".into())];
        for kind in [
            ActionKind::None,
            ActionKind::Hotkey,
            ActionKind::Launch,
            ActionKind::Url,
            ActionKind::TypeText,
            ActionKind::Media,
            ActionKind::Multi,
            ActionKind::OpenPage,
            ActionKind::SwitchProfile,
            ActionKind::Toggle,
            ActionKind::Display,
            ActionKind::System,
            ActionKind::Shell,
            ActionKind::Http,
            ActionKind::Obs,
            ActionKind::Spotify,
            ActionKind::Twitch,
            ActionKind::Discord,
            ActionKind::Plugin,
        ] {
            assert_eq!(action_kind(&default_action(kind, &profiles, &pages)), kind);
        }
    }

    #[test]
    fn multi_editor_excludes_deferred_action_kinds() {
        for kind in [
            ActionKind::Obs,
            ActionKind::Spotify,
            ActionKind::Twitch,
            ActionKind::Discord,
            ActionKind::Plugin,
        ] {
            assert!(action_kind_allowed_at_depth(kind, 0));
            assert!(!action_kind_allowed_at_depth(kind, 1));
        }
        assert!(action_kind_allowed_at_depth(ActionKind::Hotkey, 1));
        assert!(action_kind_allowed_at_depth(ActionKind::Multi, 1));
    }

    #[test]
    fn json_field_keeps_an_invalid_draft_without_changing_the_value() {
        use egui::accesskit::Role;
        use egui_kittest::kittest::Queryable;

        let original = vec!["--flag".to_owned()];
        let mut harness = egui_kittest::Harness::builder().build_ui_state(
            |ui, value: &mut Vec<String>| {
                edit_json(ui, "args", "Arguments", "JSON array", value);
            },
            original.clone(),
        );
        harness.get_by_role(Role::MultilineTextInput).focus();
        harness.run_steps(2);
        harness.get_by_role(Role::MultilineTextInput).type_text("x");
        harness.run_steps(2);
        assert_eq!(harness.state(), &original);

        harness.key_press(egui::Key::Escape);
        harness.run_steps(3);
        let draft = harness
            .get_by_role(Role::MultilineTextInput)
            .value()
            .unwrap_or_default();
        assert!(draft.contains('x'), "draft was dropped: {draft:?}");
        assert_eq!(harness.state(), &original);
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
    fn package_install_requires_host_and_waits_for_confirmation() {
        let temp = tempfile::tempdir().unwrap();
        let mut host = editor(&temp);
        let sample = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join("plugins")
            .join("sample");
        let package_dir = tempfile::tempdir().unwrap();
        let package = package_dir.path().join("sample-0.1.0.wsd");
        wsd_plugin_format::package_directory(&sample, &package, None).unwrap();

        host.open_plugin_package(package.clone());

        let pending = host.admin.pending_plugin.as_ref().unwrap();
        assert_eq!(pending.info.id, "sample");
        assert_eq!(
            pending.info.signature,
            wsd_actions::SignatureStatus::Unsigned
        );
        assert!(
            PluginManager::discover(&host.paths.plugins_dir())
                .unwrap()
                .descriptors()
                .is_empty()
        );

        host.settings.role = Some(AppRole::Client);
        host.admin.pending_plugin = None;
        host.open_plugin_package(package);
        assert!(host.admin.pending_plugin.is_none());
    }

    #[test]
    fn plugin_status_polls_only_visible_actions_and_updates_live_status() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        let sample = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join("plugins")
            .join("sample");
        let package = temp.path().join("sample-status.wsd");
        wsd_plugin_format::package_directory(&sample, &package, None).unwrap();
        PluginManager::install_package(&package, &app.paths.plugins_dir()).unwrap();
        app.restart_plugin_worker();
        app.current_page_mut().unwrap().keys.insert(
            0,
            Key {
                action: Action::Plugin {
                    plugin_id: "sample".into(),
                    action_id: "echo".into(),
                    settings: serde_json::json!({}),
                },
                ..Key::default()
            },
        );
        assert_eq!(app.visible_plugin_status_targets().len(), 1);

        app.poll_plugin_status();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let finished = app
                .plugin_worker
                .as_deref()
                .map(PluginWorker::poll_status)
                .unwrap_or_default();
            if let Some(finished) = finished.into_iter().next() {
                app.handle_plugin_status_finished(finished);
                break;
            }
            assert!(Instant::now() < deadline, "plugin status did not finish");
            std::thread::yield_now();
        }
        assert!(
            app.live_integration_status
                .as_deref()
                .is_some_and(|status| status.contains("sample plugin ready"))
        );

        let hidden = Page::new("Hidden", DeviceId::from("test"));
        let hidden_id = hidden.id;
        app.current_profile_mut().unwrap().pages.push(hidden);
        app.active_page = hidden_id;
        assert!(app.visible_plugin_status_targets().is_empty());
        app.poll_plugin_status();
        assert!(app.plugin_status_pending.is_empty());
    }

    #[test]
    fn gui_plugin_action_finishes_after_the_real_guest_result() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        let sample = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join("plugins")
            .join("sample");
        let package_dir = tempfile::tempdir().unwrap();
        let package = package_dir.path().join("sample-0.1.0.wsd");
        wsd_plugin_format::package_directory(&sample, &package, None).unwrap();
        PluginManager::install_package(&package, &app.paths.plugins_dir()).unwrap();
        app.restart_plugin_worker();

        let request_id = "plugin-gui".to_owned();
        app.handle_action_finished(ActionFinished {
            request_id: request_id.clone(),
            requester: app.local_device_id.clone(),
            origin: ActionOrigin::None,
            result: Ok(wsd_actions::ActionReport::outcome(ActionOutcome::Plugin {
                plugin_id: "sample".into(),
                action_id: "echo".into(),
                settings: serde_json::json!({"source": "gui"}),
            })),
        });
        assert!(app.pending_integrations.contains_key(&request_id));
        assert_eq!(app.pending_integrations[&request_id].plugin_remaining, 1);

        let mut finished = Vec::new();
        for _ in 0..500 {
            finished = app
                .plugin_worker
                .as_deref()
                .map(PluginWorker::poll)
                .unwrap_or_default();
            if !finished.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(finished.len(), 1);
        app.handle_plugin_finished(finished.remove(0));
        assert!(!app.pending_integrations.contains_key(&request_id));
        assert!(
            app.activity
                .iter()
                .any(|event| event.text.contains(r#"sample-plugin: {"source":"gui"}"#))
        );
    }

    #[test]
    fn gui_display_action_updates_counter_state() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        let origin = ActionOrigin::Key {
            profile: app.config.active_profile,
            page: app.active_page,
            index: 1,
        };
        app.handle_action_finished(ActionFinished {
            request_id: "display".into(),
            requester: app.local_device_id.clone(),
            origin: origin.clone(),
            result: Ok(wsd_actions::ActionReport::outcome(ActionOutcome::Display {
                command: DisplayCommand::AdjustCounter { delta: 3 },
            })),
        });
        assert_eq!(app.display_states[&origin].text(Instant::now()), "3");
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
    fn invalid_deferred_multi_config_patch_is_rejected_before_approval() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        let user = "user-key";
        app.network_peers.insert(user.into(), Role::User);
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
                        action: Action::Multi {
                            steps: vec![ActionStep {
                                action: Action::Plugin {
                                    plugin_id: "sample".into(),
                                    action_id: "run".into(),
                                    settings: serde_json::json!({}),
                                },
                                delay_after_ms: 0,
                            }],
                        },
                        rev: Rev::new(2, OffsetDateTime::now_utc(), DeviceId::from(user)),
                        ..Key::default()
                    },
                }],
                revision: 1,
            },
        );

        assert!(app.pending_permissions.is_empty());
        assert!(
            !app.config.active_profile().unwrap().pages[0]
                .keys
                .contains_key(&0)
        );
        assert!(
            app.audit_log
                .iter()
                .any(|line| line.contains("invalid config permission scope"))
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

    #[test]
    fn local_host_actions_apply_navigation_and_toggle_effects() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        let profile_id = app.config.active_profile;
        let page = Page::new("Second", DeviceId::from("host"));
        let page_id = page.id;
        app.config.active_profile_mut().unwrap().pages.push(page);
        app.current_page_mut().unwrap().keys.insert(
            0,
            Key {
                action: Action::OpenPage { page: page_id },
                ..Key::default()
            },
        );
        app.handle_local_deck_event("local", DeckEvent::KeyDown(0));
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let finished = app.action_worker.poll();
            if !finished.is_empty() {
                for result in finished {
                    app.handle_action_finished(result);
                }
                break;
            }
            assert!(Instant::now() < deadline, "local action did not complete");
            std::thread::yield_now();
        }
        assert_eq!(app.active_page, page_id);

        app.current_page_mut().unwrap().keys.insert(
            1,
            Key {
                action: Action::Toggle,
                states: vec![
                    wsd_core::KeyState {
                        name: "Off".into(),
                        action: Action::None,
                        appearance: wsd_core::KeyAppearance {
                            title: "Off".into(),
                            ..wsd_core::KeyAppearance::default()
                        },
                    },
                    wsd_core::KeyState {
                        name: "On".into(),
                        action: Action::None,
                        appearance: wsd_core::KeyAppearance {
                            title: "On".into(),
                            ..wsd_core::KeyAppearance::default()
                        },
                    },
                ],
                ..Key::default()
            },
        );
        app.handle_local_deck_event("local", DeckEvent::KeyDown(1));
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let finished = app.action_worker.poll();
            if !finished.is_empty() {
                for result in finished {
                    app.handle_action_finished(result);
                }
                break;
            }
            assert!(Instant::now() < deadline, "toggle action did not complete");
            std::thread::yield_now();
        }
        let origin = ActionOrigin::Key {
            profile: profile_id,
            page: page_id,
            index: 1,
        };
        assert_eq!(app.toggle_states.get(&origin), Some(&1));
    }

    #[test]
    fn integration_results_replace_immediate_action_success() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        app.handle_action_finished(ActionFinished {
            request_id: "integration-request".into(),
            requester: "remote-device".into(),
            origin: ActionOrigin::None,
            result: Ok(wsd_actions::ActionReport::outcome(
                ActionOutcome::Integration {
                    provider: IntegrationProvider::Spotify,
                    operation: wsd_core::IntegrationOperation {
                        name: "status".into(),
                        parameters: BTreeMap::new(),
                    },
                },
            )),
        });
        assert!(app.pending_integrations.contains_key("integration-request"));
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let events = app
                .integration_worker
                .as_ref()
                .map(IntegrationWorker::poll)
                .unwrap_or_default();
            for event in events {
                app.handle_integration_event(event);
            }
            if !app.pending_integrations.contains_key("integration-request") {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "integration action did not complete"
            );
            std::thread::yield_now();
        }
        assert!(
            app.activity
                .iter()
                .any(|event| event.text.contains("not connected") || event.text.contains("Spotify"))
        );
    }
}

#[cfg(test)]
#[path = "ui_capture.rs"]
mod ui_capture;
