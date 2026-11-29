pub const VERSION: &str = wsd_core::VERSION;

pub mod permissions;

pub use permissions::{
    ActionRisk, PermissionError, PermissionStatus, action_risk, change_scopes, consume_once,
    permission_status, remove_expired, sensitive_scopes,
};
