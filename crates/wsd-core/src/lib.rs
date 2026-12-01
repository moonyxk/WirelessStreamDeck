pub mod merge;
pub mod migration;
pub mod model;
pub mod storage;

pub use merge::MergeReport;
pub use migration::{CURRENT_SCHEMA_VERSION, ConfigFormatError};
pub use model::{
    Acl, AclEntry, AclGrant, Action, ActionStep, ActionValidationError, AssetReference, Color,
    Config, DeckModel, DeviceBinding, DeviceId, DeviceLayout, Dial, DisplayCommand, HttpMethod,
    IntegrationOperation, Key, KeyAppearance, KeyState, MediaCommand, Page, PageId, Profile,
    ProfileId, Rev, Shell, SystemCommand, TextPosition, Touchstrip, TouchstripSegment,
};
pub use storage::{ConfigDirectoryMode, ConfigStore, ConfigStoreError};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
