pub mod crypto;
pub mod error;
pub mod identity;
pub mod pairing;
pub mod protocol;
pub mod secure;

pub use api::{ApiClient, StoreConfigRequest};
pub use error::{NetError, NetResult};
pub use identity::DeviceIdentity;
pub use pairing::{PairingCode, PairingRequest, PairingResolveResponse, ResolvedRoom, RoomSecrets};
pub use protocol::{
    ActionResultStatus, AssetChunk, ConfigChange, Envelope, Message, PermissionDecision, Role,
    UserLevel,
};
pub use secure::SecureChannel;

pub const VERSION: &str = wsd_core::VERSION;
pub mod api;
