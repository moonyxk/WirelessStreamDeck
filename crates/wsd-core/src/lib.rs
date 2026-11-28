pub mod migration;
pub mod model;

pub use migration::{CURRENT_SCHEMA_VERSION, ConfigFormatError};
pub use model::{
    Acl, AclEntry, AclGrant, Action, ActionStep, AssetReference, Color, Config, DeckModel,
    DeviceBinding, DeviceId, DeviceLayout, Dial, HttpMethod, IntegrationOperation, Key,
    KeyAppearance, KeyState, MediaCommand, Page, PageId, Profile, ProfileId, Rev, Shell,
    SystemCommand, TextPosition, Touchstrip, TouchstripSegment,
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
