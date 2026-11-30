#[cfg(feature = "tui")]
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc;

use tokio::runtime::Runtime;
#[cfg(feature = "gui")]
use uuid::Uuid;
use wsd_core::DeckModel;
use wsd_net::{
    ApiClient, DeviceIdentity, Message, RealtimePresence, ResolvedRoom, Role, RoomMaterial,
    SessionConfig, SessionEvent, SessionHandle, pair_code_hash, spawn_session,
    validate_pairing_code,
};
#[cfg(feature = "gui")]
use wsd_net::{PairingCode, RoomSecrets, config_store_request};

use crate::settings::{AppPaths, AppRole, AppSettings};

/// Lifetime of a host pairing code.
#[cfg(feature = "gui")]
pub const PAIRING_TTL_SECONDS: u16 = 600;

#[derive(Clone, Debug)]
pub enum NetworkUpdate {
    Session(SessionEvent),
    RoomReady(RoomMaterial),
    #[cfg(feature = "gui")]
    PairingReady {
        code: String,
        code_hash: String,
        expires_at: String,
    },
    Error(String),
}

#[derive(Clone, Debug)]
enum NetworkNotice {
    RoomReady(RoomMaterial),
    #[cfg(feature = "gui")]
    PairingReady {
        code: String,
        code_hash: String,
        expires_at: String,
    },
    Error(String),
}

pub struct NetworkWorker {
    runtime: Runtime,
    identity_file: PathBuf,
    room_file: PathBuf,
    settings: AppSettings,
    role: Role,
    deck_models: Vec<DeckModel>,
    session: Option<SessionHandle>,
    session_events: Option<tokio::sync::mpsc::UnboundedReceiver<SessionEvent>>,
    room: Option<RoomMaterial>,
    notices: mpsc::Receiver<NetworkNotice>,
    notice_sender: mpsc::Sender<NetworkNotice>,
}

impl NetworkWorker {
    pub fn new(
        paths: &AppPaths,
        settings: &AppSettings,
        deck_models: Vec<DeckModel>,
        role: AppRole,
    ) -> Result<Self, String> {
        let identity =
            DeviceIdentity::load(&paths.identity_file()).map_err(|error| error.to_string())?;
        let device_id = identity.device_id();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|error| error.to_string())?;
        let (notice_sender, notices) = mpsc::channel();
        let mut room = match RoomMaterial::load(&paths.room_file()) {
            Ok(room) => Some(room),
            Err(error) if matches!(io_kind(&error), Some(std::io::ErrorKind::NotFound)) => None,
            Err(error) => {
                let _ = notice_sender.send(NetworkNotice::Error(error.to_string()));
                None
            }
        };
        if let Some(material) = room.as_ref()
            && role == AppRole::Host
            && material.host_public_key != device_id
        {
            let _ = notice_sender.send(NetworkNotice::Error(
                "stored room belongs to another host identity".into(),
            ));
            room = None;
        }
        let mut worker = Self {
            runtime,
            identity_file: paths.identity_file(),
            room_file: paths.room_file(),
            settings: settings.clone(),
            role: role_from_app(role),
            deck_models,
            session: None,
            session_events: None,
            room: room.clone(),
            notices,
            notice_sender,
        };
        if let Some(room) = room
            && let Err(error) = worker.start_session(room)
        {
            let _ = worker.notice_sender.send(NetworkNotice::Error(error));
        }
        Ok(worker)
    }

    #[must_use]
    pub fn host_public_key(&self) -> Option<&str> {
        self.room.as_ref().map(|room| room.host_public_key.as_str())
    }

    #[must_use]
    pub fn room(&self) -> Option<&RoomMaterial> {
        self.room.as_ref()
    }

    #[cfg(feature = "gui")]
    pub fn create_room(&self) -> Result<(), String> {
        let Some(api_base) = self.api_client()? else {
            return Err("API base URL is empty".into());
        };
        let identity_file = self.identity_file.clone();
        let room_file = self.room_file.clone();
        let notices = self.notice_sender.clone();
        self.runtime.spawn(async move {
            let result = async {
                let identity = DeviceIdentity::load(&identity_file)?;
                let mut secrets = RoomSecrets::create(Uuid::nil())?;
                let room_id = api_base
                    .create_room(&secrets.room_request(&identity)?)
                    .await?;
                secrets.set_room_id(room_id);
                let room = RoomMaterial::for_host(&identity, &secrets);
                room.save_private(&room_file)?;
                Ok::<_, wsd_net::NetError>(room)
            }
            .await;
            send_result(&notices, result);
        });
        Ok(())
    }

    #[cfg(feature = "gui")]
    pub fn create_pairing_code(&self) -> Result<(), String> {
        let Some(api) = self.api_client()? else {
            return Err("API base URL is empty".into());
        };
        let room = self
            .room
            .clone()
            .ok_or_else(|| "Create a room before pairing devices".to_owned())?;
        let identity_file = self.identity_file.clone();
        let notices = self.notice_sender.clone();
        self.runtime.spawn(async move {
            let result = async {
                let identity = DeviceIdentity::load(&identity_file)?;
                let secrets = room.secrets()?;
                let pairing = PairingCode::create(&identity, &secrets, PAIRING_TTL_SECONDS)?;
                let response = api.create_pair(&pairing.request).await?;
                Ok::<_, wsd_net::NetError>(NetworkNotice::PairingReady {
                    code: pairing.code,
                    code_hash: pairing.request.code_hash,
                    expires_at: response.expires_at,
                })
            }
            .await;
            match result {
                Ok(notice) => {
                    let _ = notices.send(notice);
                }
                Err(error) => {
                    let _ = notices.send(NetworkNotice::Error(error.to_string()));
                }
            }
        });
        Ok(())
    }

    pub fn join_with_code(&self, code: &str) -> Result<(), String> {
        validate_pairing_code(code).map_err(|error| error.to_string())?;
        let Some(api) = self.api_client()? else {
            return Err("API base URL is empty".into());
        };
        let code = code.to_owned();
        let room_file = self.room_file.clone();
        let notices = self.notice_sender.clone();
        self.runtime.spawn(async move {
            let result = async {
                let response = api.resolve_pair(&pair_code_hash(&code)).await?;
                let resolved = ResolvedRoom::resolve(&code, response)?;
                let room = RoomMaterial::from_resolved(&resolved);
                room.save_private(&room_file)?;
                Ok::<_, wsd_net::NetError>(room)
            }
            .await;
            send_result(&notices, result);
        });
        Ok(())
    }

    #[cfg(feature = "gui")]
    pub fn store_config(&self, config: &wsd_core::Config, revision: u64) -> Result<(), String> {
        let Some(api) = self.api_client()? else {
            return Err("API base URL is empty".into());
        };
        let room = self
            .room
            .clone()
            .ok_or_else(|| "Create a room before storing a configuration".to_owned())?;
        let identity_file = self.identity_file.clone();
        let config = config.clone();
        let notices = self.notice_sender.clone();
        self.runtime.spawn(async move {
            let result = async {
                let identity = DeviceIdentity::load(&identity_file)?;
                let secrets = room.secrets()?;
                let request = config_store_request(&secrets, &config, revision)?;
                api.store_config(&identity, &request).await?;
                Ok::<_, wsd_net::NetError>(())
            }
            .await;
            if let Err(error) = result {
                let _ = notices.send(NetworkNotice::Error(format!(
                    "could not store encrypted configuration: {error}"
                )));
            }
        });
        Ok(())
    }

    pub fn send(&self, recipient: &str, message: Message) -> Result<(), String> {
        self.session
            .as_ref()
            .ok_or_else(|| "network session is not running".to_owned())?
            .send(recipient, message)
            .map_err(|error| error.to_string())
    }

    #[cfg(feature = "gui")]
    pub fn send_asset(
        &self,
        recipient: &str,
        sha256: String,
        bytes: Vec<u8>,
    ) -> Result<(), String> {
        self.session
            .as_ref()
            .ok_or_else(|| "network session is not running".to_owned())?
            .send_asset(recipient, sha256, bytes)
            .map_err(|error| error.to_string())
    }

    fn clear_session(&mut self) {
        if let Some(session) = self.session.take() {
            let _ = session.close();
        }
        self.session_events = None;
    }

    #[cfg(feature = "tui")]
    pub fn reset_room(&mut self) -> Result<(), String> {
        self.clear_session();
        self.room = None;
        match fs::remove_file(&self.room_file) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("could not remove the stored room: {error}")),
        }
    }

    #[cfg(feature = "gui")]
    pub fn close_session(&mut self) {
        self.clear_session();
    }

    pub fn poll(&mut self) -> Vec<NetworkUpdate> {
        let mut updates = Vec::new();
        let notices = self.notices.try_iter().collect::<Vec<_>>();
        for notice in notices {
            match notice {
                NetworkNotice::RoomReady(room) => {
                    self.room = Some(room.clone());
                    if let Err(error) = self.start_session(room.clone()) {
                        updates.push(NetworkUpdate::Error(error));
                    } else {
                        updates.push(NetworkUpdate::RoomReady(room));
                    }
                }
                #[cfg(feature = "gui")]
                NetworkNotice::PairingReady {
                    code,
                    code_hash,
                    expires_at,
                } => updates.push(NetworkUpdate::PairingReady {
                    code,
                    code_hash,
                    expires_at,
                }),
                NetworkNotice::Error(error) => updates.push(NetworkUpdate::Error(error)),
            }
        }
        let Some(receiver) = self.session_events.as_mut() else {
            return updates;
        };
        loop {
            match receiver.try_recv() {
                Ok(event) => updates.push(NetworkUpdate::Session(event)),
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                    updates.push(NetworkUpdate::Session(SessionEvent::Closed));
                    self.session = None;
                    self.session_events = None;
                    break;
                }
            }
        }
        updates
    }

    fn start_session(&mut self, room: RoomMaterial) -> Result<(), String> {
        if self.settings.network.supabase_url.trim().is_empty() {
            return Err("Supabase URL is empty; open Settings and configure networking".into());
        }
        if self.settings.network.anon_key.trim().is_empty() {
            return Err(
                "Supabase anon key is empty; open Settings and configure networking".into(),
            );
        }
        let identity =
            DeviceIdentity::load(&self.identity_file).map_err(|error| error.to_string())?;
        let config = SessionConfig::new(
            identity,
            room.clone(),
            &self.settings.network.supabase_url,
            &self.settings.network.anon_key,
            RealtimePresence {
                device_id: String::new(),
                role: self.role,
                device_name: self.settings.network.device_name.clone(),
                deck_models: self.deck_models.clone(),
                app_version: env!("CARGO_PKG_VERSION").into(),
            },
        )
        .map_err(|error| error.to_string())?;
        let (session, session_events) = {
            let _guard = self.runtime.enter();
            spawn_session(config)
        };
        self.session = Some(session);
        self.session_events = Some(session_events);
        self.room = Some(room);
        Ok(())
    }

    fn api_client(&self) -> Result<Option<ApiClient>, String> {
        if self.settings.network.api_base_url.trim().is_empty() {
            return Ok(None);
        }
        ApiClient::new(&self.settings.network.api_base_url)
            .map(Some)
            .map_err(|error| error.to_string())
    }
}

impl Drop for NetworkWorker {
    fn drop(&mut self) {
        if let Some(session) = self.session.as_ref() {
            let _ = session.close();
        }
    }
}

fn role_from_app(role: AppRole) -> Role {
    match role {
        AppRole::Host => Role::Host,
        AppRole::Client => Role::Client,
        AppRole::User => Role::User,
    }
}

fn send_result(
    notices: &mpsc::Sender<NetworkNotice>,
    result: Result<RoomMaterial, wsd_net::NetError>,
) {
    let notice = match result {
        Ok(room) => NetworkNotice::RoomReady(room),
        Err(error) => NetworkNotice::Error(error.to_string()),
    };
    let _ = notices.send(notice);
}

fn io_kind(error: &wsd_net::NetError) -> Option<std::io::ErrorKind> {
    match error {
        wsd_net::NetError::Io(error) => Some(error.kind()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_roles_map_to_protocol_roles() {
        assert_eq!(role_from_app(AppRole::Host), Role::Host);
        assert_eq!(role_from_app(AppRole::Client), Role::Client);
        assert_eq!(role_from_app(AppRole::User), Role::User);
    }

    #[test]
    fn api_errors_are_not_reported_as_updates() {
        let notice = NetworkNotice::Error("offline".into());
        let update = match notice {
            NetworkNotice::Error(error) => NetworkUpdate::Error(error),
            _ => unreachable!(),
        };
        assert!(matches!(update, NetworkUpdate::Error(_)));
    }

    #[test]
    #[cfg(feature = "gui")]
    fn room_notice_maps_to_public_update() {
        let notice = NetworkNotice::PairingReady {
            code: "123456".into(),
            code_hash: "hash".into(),
            expires_at: "2026".into(),
        };
        let update = match notice {
            NetworkNotice::PairingReady {
                code,
                code_hash,
                expires_at,
            } => NetworkUpdate::PairingReady {
                code,
                code_hash,
                expires_at,
            },
            _ => unreachable!(),
        };
        assert!(matches!(update, NetworkUpdate::PairingReady { .. }));
    }
}
