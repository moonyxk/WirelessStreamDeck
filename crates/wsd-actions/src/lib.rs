pub const VERSION: &str = wsd_core::VERSION;

pub mod bridges;
pub mod executor;
pub mod integrations;
pub mod permissions;
pub mod platform;
mod plugin_transactions;
pub mod plugins;
pub mod worker;

pub use bridges::powerpoint::powerpoint_bridge_registry;
pub use bridges::{AppBridge, BridgeHandle, BridgeRegistry};
pub use executor::{
    ActionBackend, ActionError, ActionExecutor, ActionOutcome, ActionReport, IntegrationProvider,
    Trigger,
};
pub use integrations::{
    DiscordTokens, IntegrationConfig, IntegrationError, IntegrationEvent, IntegrationFinished,
    IntegrationJob, IntegrationTokens, IntegrationVault, IntegrationWorker, OAuthTokens,
    ObsCredentials, SIGN_IN_AGAIN, SavedIntegrations, SavedObs,
};
pub use permissions::{
    ActionRisk, PermissionError, PermissionStatus, action_risk, change_scopes, consume_once,
    permission_status, remove_expired, sensitive_scopes,
};
pub use plugins::{
    PackageInfo, PluginActionDescriptor, PluginDescriptor, PluginFinished, PluginHost,
    PluginInterfaceVersion, PluginJob, PluginManager, PluginOptionsFinished, PluginOptionsJob,
    PluginStatusFinished, PluginStatusJob, PluginWorker, SignatureStatus,
};
pub use worker::{ActionFinished, ActionJob, ActionOrigin, ActionWorker};
