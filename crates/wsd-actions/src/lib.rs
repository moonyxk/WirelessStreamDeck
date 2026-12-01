pub const VERSION: &str = wsd_core::VERSION;

pub mod executor;
pub mod integrations;
pub mod permissions;
pub mod platform;
mod plugin_transactions;
pub mod plugins;
pub mod worker;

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
    AppBridge, BridgeHandle, BridgeRegistry, PackageInfo, PluginActionDescriptor, PluginDescriptor,
    PluginFinished, PluginInterfaceVersion, PluginJob, PluginManager, PluginOptionsFinished,
    PluginOptionsJob, PluginStatusFinished, PluginStatusJob, PluginWorker, SignatureStatus,
};
pub use worker::{ActionFinished, ActionJob, ActionOrigin, ActionWorker};
