use std::collections::BTreeMap;
#[cfg(feature = "hardware")]
use std::fs;
use std::io;
use std::time::SystemTime;

use wsd_core::{AssetReference, Config, ConfigStore, ConfigStoreError, DeckModel, PageId};
use wsd_net::DeviceIdentity;
use wsd_net::{ActionResultStatus, Message, SessionEvent, apply_config_changes};

use crate::network::{NetworkUpdate, NetworkWorker};
use crate::settings::{AppPaths, AppRole, AppSettings};

use super::pairing::PairingInput;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionFeedback {
    pub status: ActionResultStatus,
    pub message: String,
}

pub struct Client {
    pub config: Config,
    pub active_page: PageId,
    pub pairing: PairingInput,
    pub status: String,
    pub feedback: Option<ActionFeedback>,
    pub revision: u64,
    pub render_generation: u64,
    model: DeckModel,
    network: NetworkWorker,
    paths: AppPaths,
    join_started: bool,
}

impl Client {
    pub fn new(
        paths: &AppPaths,
        mut settings: AppSettings,
        pair_code: Option<String>,
    ) -> Result<Self, String> {
        settings.role = Some(AppRole::Client);
        DeviceIdentity::load_or_create(&paths.identity_file())
            .map_err(|error| error.to_string())?;
        let config = match ConfigStore::at(paths.dirs.config.clone()).load() {
            Ok(config) => config,
            Err(ConfigStoreError::Read { source, .. })
                if source.kind() == io::ErrorKind::NotFound =>
            {
                Config::default()
            }
            Err(error) => {
                log::warn!("could not load TUI configuration: {error}");
                Config::default()
            }
        };
        let active_page = config
            .active_profile()
            .map_or(PageId::nil(), |profile| profile.home);
        let model = settings.virtual_model.clone();
        let network = NetworkWorker::new(paths, &settings, vec![model.clone()], AppRole::Client)?;
        let mut client = Self {
            config,
            active_page,
            pairing: PairingInput::default(),
            status: if network.room().is_some() {
                "Connecting to host".into()
            } else {
                "Waiting for pairing code".into()
            },
            feedback: None,
            revision: 0,
            render_generation: 1,
            model,
            network,
            paths: AppPaths {
                dirs: paths.dirs.clone(),
                mode: paths.mode.clone(),
            },
            join_started: false,
        };
        if let Some(code) = pair_code {
            client.pairing.replace(code);
            client.submit_pairing();
        }
        Ok(client)
    }

    #[must_use]
    pub fn is_pairing(&self) -> bool {
        self.network.room().is_none()
    }

    #[must_use]
    pub fn join_started(&self) -> bool {
        self.join_started
    }

    #[must_use]
    pub fn model(&self) -> DeckModel {
        self.model.clone()
    }

    #[must_use]
    pub fn host_label(&self) -> String {
        self.network.host_public_key().map_or_else(
            || "Host not selected".into(),
            |key| format!("Host {}", &key[..key.len().min(8)]),
        )
    }

    #[must_use]
    pub fn room_label(&self) -> Option<String> {
        self.network
            .room()
            .map(|room| format!("Room {}", room.room_id))
    }

    pub fn submit_pairing(&mut self) {
        if self.join_started || !self.pairing.ready() {
            return;
        }
        match self.network.join_with_code(self.pairing.code()) {
            Ok(()) => {
                self.join_started = true;
                self.status = "Pairing with host".into();
                self.render_generation += 1;
            }
            Err(error) => {
                self.status = error;
                self.join_started = false;
                self.render_generation += 1;
            }
        }
    }

    pub fn poll(&mut self) {
        let updates = self.network.poll();
        for update in updates {
            if matches!(update, NetworkUpdate::Error(_)) {
                self.join_started = false;
            }
            self.handle_update(update);
        }
    }

    pub fn press(&mut self, deck_id: &str, key: u8) {
        self.feedback = None;
        let timestamp = unix_timestamp_ms();
        for message in key_messages(deck_id, key, timestamp) {
            self.send(message);
        }
    }

    #[cfg(feature = "hardware")]
    pub fn send_deck_message(&mut self, message: Message) {
        self.feedback = None;
        self.send(message);
    }

    #[cfg(feature = "hardware")]
    #[must_use]
    pub fn asset_bytes(&self, asset: &AssetReference) -> Option<Vec<u8>> {
        let file_name = asset.file_name.as_deref()?;
        let path = crate::assets::asset_path(&self.paths.assets_dir(), file_name).ok()?;
        fs::read(path).ok()
    }

    fn send(&mut self, message: Message) {
        let Some(host) = self.network.host_public_key().map(str::to_owned) else {
            self.status = "Not connected to a host".into();
            self.render_generation += 1;
            return;
        };
        if let Err(error) = self.network.send(&host, message) {
            self.status = error;
            self.render_generation += 1;
        }
    }

    fn handle_update(&mut self, update: NetworkUpdate) {
        match update {
            NetworkUpdate::RoomReady(room) => {
                self.join_started = false;
                self.status = format!("Pairing completed; room {}", room.room_id);
            }
            #[cfg(feature = "gui")]
            NetworkUpdate::PairingReady { .. } => {
                self.status = "A TUI client cannot create pairing codes".into();
            }
            NetworkUpdate::Error(error) => {
                self.status = error;
                log::warn!("TUI network error: {}", self.status);
            }
            NetworkUpdate::Session(SessionEvent::Connected) => {
                self.status = "Transport connected".into();
            }
            NetworkUpdate::Session(SessionEvent::Joined) => {
                self.status = "Pairing accepted; waiting for host".into();
            }
            NetworkUpdate::Session(SessionEvent::Reconnecting(delay)) => {
                self.status = format!("Reconnecting in {delay:?}");
            }
            NetworkUpdate::Session(SessionEvent::Closed) => {
                self.status = "Offline".into();
            }
            NetworkUpdate::Session(SessionEvent::Error(error)) => {
                self.status = error;
                log::warn!("TUI session error: {}", self.status);
            }
            NetworkUpdate::Session(SessionEvent::Message { message, .. }) => {
                self.handle_message(message);
            }
            NetworkUpdate::Session(SessionEvent::Asset { sha256, bytes }) => {
                if let Err(error) = self.save_asset(&sha256, bytes) {
                    self.status = error;
                    log::warn!("could not save TUI asset: {}", self.status);
                }
            }
            NetworkUpdate::Session(
                SessionEvent::PresenceState(_) | SessionEvent::PresenceDiff(_),
            ) => {}
        }
        self.render_generation += 1;
    }

    fn handle_message(&mut self, message: Message) {
        match message {
            Message::Welcome {
                config_revision, ..
            } => {
                self.revision = self.revision.max(config_revision);
                self.status = format!("Paired and online (revision {config_revision})");
            }
            Message::Reject { reason } => {
                self.reset_pairing(format!("Rejected: {reason}"));
            }
            Message::Kick => {
                self.reset_pairing("Removed from room".into());
            }
            Message::ConfigSnapshot { config, revision } => {
                self.config = config;
                self.active_page = self
                    .config
                    .active_profile()
                    .map_or(PageId::nil(), |profile| profile.home);
                self.revision = revision;
                self.status = format!("Config revision {revision}");
                self.persist_config();
                self.request_missing_assets();
            }
            Message::ConfigPatch { changes, revision } => {
                match apply_config_changes(&mut self.config, changes) {
                    Ok(report) if report.changed() => {
                        self.revision = self.revision.max(revision);
                        self.status = format!("Config revision {revision}");
                        self.persist_config();
                        self.request_missing_assets();
                    }
                    Ok(_) => {}
                    Err(error) => {
                        self.status = format!("Invalid config patch: {error}");
                        log::warn!("TUI rejected config patch: {error}");
                    }
                }
            }
            Message::RenderHint {
                profile_id,
                page_id,
                status,
            } => {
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
                        .config
                        .active_profile()
                        .is_some_and(|profile| profile.page(page_id).is_some())
                {
                    self.active_page = page_id;
                }
                if let Some(status) = status.first() {
                    self.status = status.clone();
                }
            }
            Message::ActionResult {
                status, message, ..
            } => {
                let message = message.unwrap_or_else(|| match status {
                    ActionResultStatus::Ok => "Action completed".into(),
                    ActionResultStatus::Error => "Action failed".into(),
                    ActionResultStatus::PermissionRequired => "Permission required".into(),
                });
                self.status = message.clone();
                self.feedback = Some(ActionFeedback { status, message });
            }
            Message::PermissionRequest { description, .. } => {
                self.status = format!("Permission requested: {description}");
            }
            Message::PermissionGranted { scope, .. } => {
                self.status = format!("Permission granted: {scope}");
            }
            Message::PermissionDenied { reason, .. } => {
                self.status = format!("Permission denied: {reason}");
            }
            Message::PermissionExpired { scope } => {
                self.status = format!("Permission expired: {scope}");
            }
            Message::PermissionRevoked { scope } => {
                self.status = format!("Permission revoked: {scope}");
            }
            _ => {}
        }
    }

    fn persist_config(&self) {
        if let Err(error) = ConfigStore::at(self.paths.dirs.config.clone()).save(&self.config) {
            log::warn!("could not persist TUI configuration: {error}");
        }
    }

    fn reset_pairing(&mut self, status: String) {
        self.pairing = PairingInput::default();
        self.join_started = false;
        self.feedback = None;
        self.status = match self.network.reset_room() {
            Ok(()) => status,
            Err(error) => format!("{status}; {error}"),
        };
    }

    fn request_missing_assets(&mut self) {
        let host = self.network.host_public_key().map(str::to_owned);
        let Some(host) = host else {
            return;
        };
        for (sha256, file_name) in configured_assets(&self.config) {
            if file_name.as_deref().is_none_or(|name| {
                !crate::assets::asset_path(&self.paths.assets_dir(), name)
                    .is_ok_and(|path| path.is_file())
            }) && let Err(error) = self.network.send(
                &host,
                Message::AssetRequest {
                    sha256: sha256.clone(),
                },
            ) {
                self.status = error;
            }
        }
    }

    fn save_asset(&self, sha256: &str, bytes: Vec<u8>) -> Result<(), String> {
        let file_name = configured_assets(&self.config)
            .get(sha256)
            .and_then(Clone::clone)
            .ok_or_else(|| format!("received unreferenced asset {sha256}"))?;
        let path = crate::assets::asset_path(&self.paths.assets_dir(), &file_name)?;
        fastframe_file::write(&path, bytes).map_err(|error| error.to_string())
    }
}

fn configured_assets(config: &Config) -> BTreeMap<String, Option<String>> {
    let mut assets = BTreeMap::new();
    for profile in &config.profiles {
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

fn remember_asset(assets: &mut BTreeMap<String, Option<String>>, asset: Option<&AssetReference>) {
    if let Some(asset) = asset {
        assets.insert(asset.sha256.clone(), asset.file_name.clone());
    }
}

fn unix_timestamp_ms() -> i64 {
    let elapsed = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
}

fn key_messages(deck_id: &str, key: u8, timestamp_ms: i64) -> [Message; 2] {
    [
        Message::KeyEvent {
            deck_id: deck_id.into(),
            key,
            pressed: true,
            timestamp_ms,
        },
        Message::KeyEvent {
            deck_id: deck_id.into(),
            key,
            pressed: false,
            timestamp_ms,
        },
    ]
}

#[cfg(test)]
mod tests {
    use fastframe_dirs::Dirs;
    use wsd_core::{Config, DeviceId, Page};
    use wsd_net::{ActionResultStatus, Message};

    use super::{Client, key_messages};
    use crate::settings::{AppPaths, AppSettings};

    #[test]
    fn key_press_emits_down_and_up_with_one_timestamp() {
        let messages = key_messages("tui", 4, 1234);
        assert_eq!(
            messages,
            [
                Message::KeyEvent {
                    deck_id: "tui".into(),
                    key: 4,
                    pressed: true,
                    timestamp_ms: 1234,
                },
                Message::KeyEvent {
                    deck_id: "tui".into(),
                    key: 4,
                    pressed: false,
                    timestamp_ms: 1234,
                },
            ]
        );
    }

    #[test]
    fn client_applies_snapshot_page_hint_and_action_result() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(Dirs::inside(temp.path()));
        std::fs::create_dir_all(&paths.dirs.config).unwrap();
        let mut client = Client::new(&paths, AppSettings::default(), None).unwrap();
        let mut config = Config::new("Host", DeviceId::from("host"));
        let profile = config.profiles.first_mut().unwrap();
        let second_page = Page::new("Second", DeviceId::from("host"));
        let second_page_id = second_page.id;
        profile.pages.push(second_page);

        client.handle_message(Message::ConfigSnapshot {
            config,
            revision: 7,
        });
        assert_eq!(client.revision, 7);

        client.handle_message(Message::RenderHint {
            profile_id: Some(client.config.active_profile),
            page_id: Some(second_page_id),
            status: vec!["Page switched".into()],
        });
        assert_eq!(client.active_page, second_page_id);
        assert_eq!(client.status, "Page switched");

        client.handle_message(Message::ActionResult {
            request_id: "request".into(),
            status: ActionResultStatus::Ok,
            message: Some("Done".into()),
        });
        assert_eq!(client.feedback.unwrap().message, "Done");
    }
}
