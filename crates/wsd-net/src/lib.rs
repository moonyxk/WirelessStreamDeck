pub mod crypto;
pub mod error;
pub mod identity;
pub mod pairing;
pub mod permissions;
pub mod protocol;
pub mod realtime;
pub mod secure;
pub mod session;
pub mod sync;

pub use api::{ApiClient, StoreConfigRequest};
pub use error::{NetError, NetResult};
pub use identity::DeviceIdentity;
pub use pairing::RoomMaterial;
pub use pairing::{
    PairingCode, PairingRequest, PairingResolveResponse, ResolvedRoom, RoomSecrets, pair_code_hash,
    validate_pairing_code,
};
pub use permissions::{acl_signature_message, sign_acl_entry, verify_acl_entry};
pub use protocol::{
    ActionResultStatus, AssetChunk, Choice, ConfigChange, Envelope, MAX_OPTION_BYTES,
    MAX_OPTION_CHOICES, Message, OptionSource, OptionsTarget, PermissionDecision,
    PluginCatalogChunk, RemotePluginActionDescriptor, RemotePluginDescriptor, Role, UserLevel,
    limit_choices,
};
pub use realtime::{
    RealtimeCommand, RealtimeConfig, RealtimeEvent, RealtimeHandle, RealtimePresence,
    spawn_realtime,
};
pub use secure::SecureChannel;
pub use session::{SessionCommand, SessionConfig, SessionEvent, SessionHandle, spawn_session};
pub use sync::{
    ASSET_CHUNK_BYTES, DecodedMessage, MAX_TRANSFER_BYTES, MessageAssembler, apply_config_changes,
    asset_messages, config_changes, config_snapshot_messages, config_store_request,
    plugin_catalog_messages,
};

pub const VERSION: &str = wsd_core::VERSION;
pub mod api;
