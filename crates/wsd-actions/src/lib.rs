pub const VERSION: &str = wsd_core::VERSION;

pub mod executor;
pub mod permissions;
pub mod platform;
pub mod worker;

pub use executor::{
    ActionBackend, ActionError, ActionExecutor, ActionOutcome, ActionReport, Trigger,
};
pub use permissions::{
    ActionRisk, PermissionError, PermissionStatus, action_risk, change_scopes, consume_once,
    permission_status, remove_expired, sensitive_scopes,
};
pub use worker::{ActionFinished, ActionJob, ActionOrigin, ActionWorker};
