#[cfg(test)]
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use reqwest::Method;
use reqwest::header::{HeaderName, HeaderValue};
use reqwest::redirect::Policy;
use reqwest::{Client, RequestBuilder};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;
use wasmtime::component::{Component, HasSelf, Linker, ResourceTable};
use wasmtime::{Config, Engine, Store, StoreLimits, StoreLimitsBuilder, UpdateDeadline};
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};
use wsd_net::{Choice, limit_choices};
pub use wsd_plugin_format::{
    PackageInfo, PluginAction, PluginCapability, PluginManifest, SignatureStatus, VerifiedPackage,
};

use crate::bridges::powerpoint::powerpoint_bridge_registry;
pub use crate::bridges::{AppBridge, BridgeHandle, BridgeRegistry};

mod bindings_v1 {
    wasmtime::component::bindgen!({
        world: "plugin",
        path: "wit/plugin-0.1.wit",
    });
}

mod bindings_v2 {
    wasmtime::component::bindgen!({
        world: "plugin",
        path: "wit/plugin.wit",
    });
}

use crate::executor::{ActionError, ActionExecutor};
use crate::plugin_transactions::{
    FileReplacementFault, TransactionError, path_exists, recover_file_replacement,
    remove_regular_file_if_present, replace_file_recoverably, sha256_bytes, sha256_directory,
    sha256_file, sync_directory, sync_file, write_new_synced_file,
};
use wsd_core::Action;

const MAX_COMPONENT_BYTES: u64 = 16 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_MEMORY_BYTES: usize = 32 * 1024 * 1024;
const MAX_FUEL: u64 = 20_000_000;
const MAX_RESULT_BYTES: usize = 64 * 1024;
const MAX_REQUEST_BYTES: usize = 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_STORAGE_BYTES: usize = 64 * 1024;
const MAX_INPUT_BYTES: usize = 64 * 1024;
const MAX_QUEUED_PRIORITY_COMMANDS: usize = 64;
const MAX_QUEUED_STATUS_COMMANDS: usize = 32;
const PLUGIN_CALL_TIMEOUT: Duration = Duration::from_secs(30);
const PLUGIN_EPOCH_TICK: Duration = Duration::from_millis(25);
const PLUGIN_SHUTDOWN_WAIT: Duration = Duration::from_secs(2);
const PLUGIN_APPROVALS_FILE: &str = "grants.json";
const PLUGIN_APPROVALS_VERSION: u8 = 1;
const PLUGIN_TRANSACTION_FILE: &str = ".plugin-transaction.json";
const PLUGIN_TRANSACTION_FORMAT: u8 = 1;
const MAX_PLUGIN_TRANSACTION_BYTES: u64 = 64 * 1024;
const MAX_PLUGIN_TREE_BYTES: u64 = 64 * 1024 * 1024;

static PLUGIN_STATE_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

fn lock_plugin_state() -> std::sync::MutexGuard<'static, ()> {
    PLUGIN_STATE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginDescriptor {
    pub id: String,
    pub name: String,
    pub version: String,
    pub capabilities: Vec<String>,
    pub status_interval_ms: Option<u64>,
    pub interface_version: PluginInterfaceVersion,
    pub actions: Vec<PluginActionDescriptor>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginActionDescriptor {
    pub id: String,
    pub name: String,
    pub description: String,
    pub settings_schema: Value,
}

#[derive(Clone, Debug)]
pub struct PluginJob {
    pub request_id: String,
    pub requester: String,
    pub plugin_id: String,
    pub action_id: String,
    pub settings: Value,
}

#[derive(Clone, Debug)]
pub struct PluginFinished {
    pub request_id: String,
    pub requester: String,
    pub plugin_id: String,
    pub result: Result<String, String>,
}

#[derive(Clone, Debug)]
pub struct PluginOptionsJob {
    pub request_id: String,
    pub requester: String,
    pub plugin_id: String,
    pub action_id: String,
    pub field: String,
    pub settings: Value,
    pub query: String,
}

#[derive(Clone, Debug)]
pub struct PluginOptionsFinished {
    pub request_id: String,
    pub requester: String,
    pub result: Result<Vec<Choice>, String>,
}

#[derive(Clone, Debug)]
pub struct PluginStatusJob {
    pub request_id: String,
    pub plugin_id: String,
    pub action_id: String,
    pub settings: Value,
}

#[derive(Clone, Debug)]
pub struct PluginStatusFinished {
    pub request_id: String,
    pub plugin_id: String,
    pub result: Result<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginInterfaceVersion {
    V0_1,
    V0_2,
}

struct InstalledPlugin {
    manifest: PluginManifest,
    component: Component,
    directory: PathBuf,
    capabilities: BTreeSet<PluginCapability>,
    interface: PluginInterfaceVersion,
}

struct PluginState {
    limits: StoreLimits,
    wasi: WasiCtx,
    table: ResourceTable,
    plugin_id: String,
    directory: PathBuf,
    capabilities: BTreeSet<PluginCapability>,
    bridges: BridgeRegistry,
    client: Option<Client>,
    runtime: Option<tokio::runtime::Runtime>,
    cancelled: Arc<AtomicBool>,
    deadline: Instant,
}

impl WasiView for PluginState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
struct PluginApprovalRecord {
    plugin_id: String,
    version: String,
    capability_hash: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default, deny_unknown_fields)]
struct PluginApprovalStore {
    format: u8,
    grants: BTreeMap<String, PluginApprovalRecord>,
}

impl PluginApprovalStore {
    #[cfg(test)]
    fn load(directory: &Path) -> Result<Self, String> {
        let _state = lock_plugin_state();
        let engine = plugin_engine()?;
        let reports = recover_plugin_transactions(&engine, directory)?;
        let (store, grant_reports) = Self::load_recovered(directory)?;
        let reports = reports.into_iter().chain(grant_reports).collect::<Vec<_>>();
        if reports.is_empty() {
            Ok(store)
        } else {
            Err(format!(
                "plugin state recovery completed; retry after reinitialization ({})",
                reports.join("; ")
            ))
        }
    }

    fn load_recovered(directory: &Path) -> Result<(Self, Vec<String>), String> {
        let mut reports = recover_file_replacement(directory, PLUGIN_APPROVALS_FILE, |path| {
            parse_plugin_approvals(path).map(|_| ())
        })?;
        reports.extend(recover_legacy_file_replacements(
            directory,
            PLUGIN_APPROVALS_FILE,
            ".grants-",
            |path| parse_plugin_approvals(path).map(|_| ()),
        )?);
        let store = Self::load_current(directory)?;
        Ok((store, reports))
    }

    fn load_current(directory: &Path) -> Result<Self, String> {
        let path = directory.join(PLUGIN_APPROVALS_FILE);
        match fs::symlink_metadata(&path) {
            Ok(_) => Ok(parse_plugin_approvals(&path)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!(
                "could not read plugin approvals {}: {error}",
                path.display()
            )),
        }
    }

    fn is_approved(&self, manifest: &PluginManifest) -> Result<bool, String> {
        let record = approval_record(manifest)?;
        Ok(self.grants.get(&approval_key(&record)) == Some(&record))
    }

    fn with_grant(&self, manifest: &PluginManifest) -> Result<Self, String> {
        let mut store = self.clone();
        store.format = PLUGIN_APPROVALS_VERSION;
        let record = approval_record(manifest)?;
        store.grants.insert(approval_key(&record), record);
        Ok(store)
    }
}

fn approval_record(manifest: &PluginManifest) -> Result<PluginApprovalRecord, String> {
    Ok(PluginApprovalRecord {
        plugin_id: manifest.id.clone(),
        version: manifest.version.clone(),
        capability_hash: wsd_plugin_format::capability_hash(&manifest.capabilities)?,
    })
}

fn approval_key(grant: &PluginApprovalRecord) -> String {
    format!(
        "{}@{}#{}",
        grant.plugin_id, grant.version, grant.capability_hash
    )
}

fn serialize_plugin_approvals(approvals: &PluginApprovalStore) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec_pretty(approvals)
        .map_err(|error| format!("could not encode plugin approvals: {error}"))?;
    bytes.push(b'\n');
    let parsed = parse_plugin_approvals_bytes(&bytes, Path::new(PLUGIN_APPROVALS_FILE))?;
    if &parsed != approvals {
        return Err("plugin approvals changed while serializing".into());
    }
    Ok(bytes)
}

fn parse_plugin_approvals(path: &Path) -> Result<PluginApprovalStore, String> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        format!(
            "could not read plugin approvals {}: {error}",
            path.display()
        )
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(format!(
            "plugin approvals {} are not a regular file",
            path.display()
        ));
    }
    if metadata.len() > MAX_MANIFEST_BYTES {
        return Err(format!("plugin approvals {} exceed 1 MiB", path.display()));
    }
    let bytes =
        fs::read(path).map_err(|error| format!("could not read plugin approvals: {error}"))?;
    parse_plugin_approvals_bytes(&bytes, path)
}

fn parse_plugin_approvals_bytes(bytes: &[u8], path: &Path) -> Result<PluginApprovalStore, String> {
    let store: PluginApprovalStore = serde_json::from_slice(bytes)
        .map_err(|error| format!("invalid plugin approvals {}: {error}", path.display()))?;
    if store.format != PLUGIN_APPROVALS_VERSION {
        return Err(format!(
            "unsupported plugin approval format {}",
            store.format
        ));
    }
    for (key, grant) in &store.grants {
        if *key != approval_key(grant) {
            return Err("plugin approval key does not match its record".into());
        }
    }
    Ok(store)
}

pub struct PluginManager {
    engine: Engine,
    plugins: BTreeMap<String, InstalledPlugin>,
    rejected: Vec<String>,
    bridges: BridgeRegistry,
}

impl PluginManager {
    /// Loads every valid plugin in `directory`. Invalid or duplicate plugins are
    /// skipped and reported by [`Self::rejected`] instead of failing the whole set.
    pub fn discover(directory: &Path) -> Result<Self, String> {
        Self::discover_with_bridges(directory, BridgeRegistry::default())
    }

    pub fn discover_with_bridges(
        directory: &Path,
        bridges: BridgeRegistry,
    ) -> Result<Self, String> {
        let engine = plugin_engine()?;
        Self::discover_with_engine(engine, directory, bridges)
    }

    fn discover_with_engine(
        engine: Engine,
        directory: &Path,
        bridges: BridgeRegistry,
    ) -> Result<Self, String> {
        let _state = lock_plugin_state();
        let mut rejected = recover_plugin_transactions(&engine, directory)?;
        let (approvals, approval_recovery) = PluginApprovalStore::load_recovered(directory)?;
        rejected.extend(approval_recovery);
        let mut plugins = BTreeMap::new();
        let mut duplicates = BTreeSet::new();
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self {
                    engine,
                    plugins,
                    rejected,
                    bridges,
                });
            }
            Err(error) => return Err(error.to_string()),
        };
        for entry in entries {
            let entry = entry.map_err(|error| error.to_string())?;
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if !entry
                .file_type()
                .map_err(|error| error.to_string())?
                .is_dir()
            {
                continue;
            }
            let directory = entry.path();
            let storage_recovery = recover_storage_replacement(&directory)?;
            rejected.extend(
                storage_recovery
                    .into_iter()
                    .map(|message| format!("plugin {}: {message}", directory.display())),
            );
            if let Err(error) = read_storage_unrecovered(&directory) {
                rejected.push(error);
                continue;
            }
            let plugin = match load_plugin(&engine, &directory, Some(&approvals)) {
                Ok(plugin) => plugin,
                Err(error) => {
                    rejected.push(error);
                    continue;
                }
            };
            let id = plugin.manifest.id.clone();
            if duplicates.contains(&id) || plugins.insert(id.clone(), plugin).is_some() {
                plugins.remove(&id);
                if duplicates.insert(id.clone()) {
                    rejected.push(format!("duplicate plugin ID {id} in plugin directory"));
                }
            }
        }
        Ok(Self {
            engine,
            plugins,
            rejected,
            bridges,
        })
    }

    /// Reasons for plugins that were found but not loaded.
    #[must_use]
    pub fn rejected(&self) -> &[String] {
        &self.rejected
    }

    pub fn install(source: &Path, directory: &Path) -> Result<PluginDescriptor, String> {
        let engine = plugin_engine()?;
        let plugin = load_plugin(&engine, source, None)?;
        let canonical_source = fs::canonicalize(source)
            .map_err(|error| format!("could not resolve {}: {error}", source.display()))?;
        let component_path =
            canonical_component_path(&canonical_source, &plugin.manifest.component)?;
        let manifest_bytes = fs::read(source.join("plugin.toml"))
            .map_err(|error| format!("could not read plugin manifest: {error}"))?;
        let component_bytes = fs::read(&component_path)
            .map_err(|error| format!("could not read plugin component: {error}"))?;
        install_validated(
            &engine,
            directory,
            ValidatedPluginInstall {
                manifest: &plugin.manifest,
                manifest_bytes: &manifest_bytes,
                component_name: &plugin.manifest.component,
                component_bytes: &component_bytes,
                icon: None,
                approve_capabilities: false,
            },
        )
    }

    /// Verifies and atomically installs a `.wsd` package. Existing unpacked
    /// plugin directories remain discoverable for backwards compatibility.
    pub fn install_package(package: &Path, directory: &Path) -> Result<PluginDescriptor, String> {
        Self::install_package_if_unchanged(package, directory, None)
    }

    /// Installs a `.wsd` only if it is still byte-for-byte identical to the
    /// archive shown in the confirmation dialog.
    pub fn install_package_if_unchanged(
        package: &Path,
        directory: &Path,
        expected_archive_sha256: Option<&str>,
    ) -> Result<PluginDescriptor, String> {
        let engine = plugin_engine()?;
        let verified =
            wsd_plugin_format::verify_package(package, &[]).map_err(|error| error.to_string())?;
        if expected_archive_sha256.is_some_and(|expected| verified.info.archive_sha256 != expected)
        {
            return Err("plugin package changed after verification; review it again".into());
        }
        validate_manifest(&verified.manifest, package)?;
        install_validated(
            &engine,
            directory,
            ValidatedPluginInstall {
                manifest: &verified.manifest,
                manifest_bytes: &verified.plugin_toml,
                component_name: &verified.manifest.component,
                component_bytes: &verified.component,
                icon: verified.icon.as_deref(),
                approve_capabilities: false,
            },
        )
    }

    /// Verifies, grants, and installs a package after the user accepted its
    /// capability list. The grant is bound to ID, version, and capability hash.
    pub fn install_package_approved(
        package: &Path,
        directory: &Path,
        expected_archive_sha256: Option<&str>,
    ) -> Result<PluginDescriptor, String> {
        let engine = plugin_engine()?;
        let verified =
            wsd_plugin_format::verify_package(package, &[]).map_err(|error| error.to_string())?;
        if expected_archive_sha256.is_some_and(|expected| verified.info.archive_sha256 != expected)
        {
            return Err("plugin package changed after verification; review it again".into());
        }
        validate_manifest(&verified.manifest, package)?;
        install_validated(
            &engine,
            directory,
            ValidatedPluginInstall {
                manifest: &verified.manifest,
                manifest_bytes: &verified.plugin_toml,
                component_name: &verified.manifest.component,
                component_bytes: &verified.component,
                icon: verified.icon.as_deref(),
                approve_capabilities: true,
            },
        )
    }

    /// Reads a `.wsd` package for the installation confirmation without
    /// changing the plugin directory.
    pub fn inspect_package(package: &Path) -> Result<PackageInfo, String> {
        Self::inspect_package_with_keys(package, &[])
    }

    /// Reads a `.wsd` package and classifies its signature using the configured
    /// publisher key set.
    pub fn inspect_package_with_keys(
        package: &Path,
        trusted_public_keys: &[ed25519_dalek::VerifyingKey],
    ) -> Result<PackageInfo, String> {
        let engine = plugin_engine()?;
        let verified = wsd_plugin_format::verify_package(package, trusted_public_keys)
            .map_err(|error| error.to_string())?;
        validate_manifest(&verified.manifest, package)?;
        let component = Component::new(&engine, verified.component)
            .map_err(|error| format!("invalid component in {}: {error}", package.display()))?;
        detect_interface_version(&engine, &component)
            .map_err(|error| format!("invalid component in {}: {error}", package.display()))?;
        Ok(verified.info)
    }

    #[must_use]
    pub fn descriptors(&self) -> Vec<PluginDescriptor> {
        self.plugins.values().map(descriptor).collect()
    }

    pub fn execute(
        &self,
        plugin_id: &str,
        action_id: &str,
        settings: &Value,
    ) -> Result<String, ActionError> {
        self.execute_cancellable(
            plugin_id,
            action_id,
            settings,
            &Arc::new(AtomicBool::new(false)),
        )
    }

    fn execute_cancellable(
        &self,
        plugin_id: &str,
        action_id: &str,
        settings: &Value,
        cancelled: &Arc<AtomicBool>,
    ) -> Result<String, ActionError> {
        let plugin = self.plugin(plugin_id, action_id)?;
        let settings = serde_json::to_string(settings)
            .map_err(|error| ActionError::Invalid(error.to_string()))?;
        let mut store = self.store(plugin, cancelled)?;
        let linker = component_linker(&self.engine, plugin.interface)?;
        let result = match plugin.interface {
            PluginInterfaceVersion::V0_1 => {
                let instance =
                    bindings_v1::Plugin::instantiate(&mut store, &plugin.component, &linker)
                        .map_err(|error| ActionError::Host(error.to_string()))?;
                instance
                    .call_execute(&mut store, action_id, &settings)
                    .map_err(|error| ActionError::Host(error.to_string()))?
            }
            PluginInterfaceVersion::V0_2 => {
                let instance =
                    bindings_v2::Plugin::instantiate(&mut store, &plugin.component, &linker)
                        .map_err(|error| ActionError::Host(error.to_string()))?;
                instance
                    .call_execute(&mut store, action_id, &settings)
                    .map_err(|error| ActionError::Host(error.to_string()))?
            }
        };
        bounded_text_result(result)
    }

    pub fn options(
        &self,
        plugin_id: &str,
        action_id: &str,
        field: &str,
        settings: &Value,
        query: &str,
    ) -> Result<Vec<Choice>, ActionError> {
        self.options_cancellable(
            plugin_id,
            action_id,
            field,
            settings,
            query,
            &Arc::new(AtomicBool::new(false)),
        )
    }

    fn options_cancellable(
        &self,
        plugin_id: &str,
        action_id: &str,
        field: &str,
        settings: &Value,
        query: &str,
        cancelled: &Arc<AtomicBool>,
    ) -> Result<Vec<Choice>, ActionError> {
        let plugin = self.plugin(plugin_id, action_id)?;
        if plugin.interface != PluginInterfaceVersion::V0_2 {
            return Err(ActionError::Invalid(
                "dynamic plugin options require wsd:plugin@0.2.0".into(),
            ));
        }
        let settings = serde_json::to_string(settings)
            .map_err(|error| ActionError::Invalid(error.to_string()))?;
        let mut store = self.store(plugin, cancelled)?;
        let linker = component_linker(&self.engine, plugin.interface)?;
        let instance = bindings_v2::Plugin::instantiate(&mut store, &plugin.component, &linker)
            .map_err(|error| ActionError::Host(error.to_string()))?;
        let result = instance
            .call_options(&mut store, action_id, field, &settings, query)
            .map_err(|error| ActionError::Host(error.to_string()))?
            .map_err(ActionError::Host)?;
        Ok(limit_choices(
            result
                .into_iter()
                .map(|(value, label)| Choice::new(value, label))
                .collect(),
        ))
    }

    pub fn status(
        &self,
        plugin_id: &str,
        action_id: &str,
        settings: &Value,
    ) -> Result<String, ActionError> {
        self.status_cancellable(
            plugin_id,
            action_id,
            settings,
            &Arc::new(AtomicBool::new(false)),
        )
    }

    fn status_cancellable(
        &self,
        plugin_id: &str,
        action_id: &str,
        settings: &Value,
        cancelled: &Arc<AtomicBool>,
    ) -> Result<String, ActionError> {
        let plugin = self.plugin(plugin_id, action_id)?;
        let settings = serde_json::to_string(settings)
            .map_err(|error| ActionError::Invalid(error.to_string()))?;
        let mut store = self.store(plugin, cancelled)?;
        let linker = component_linker(&self.engine, plugin.interface)?;
        let result = match plugin.interface {
            PluginInterfaceVersion::V0_1 => {
                let instance =
                    bindings_v1::Plugin::instantiate(&mut store, &plugin.component, &linker)
                        .map_err(|error| ActionError::Host(error.to_string()))?;
                Ok(instance
                    .call_status(&mut store)
                    .map_err(|error| ActionError::Host(error.to_string()))?)
            }
            PluginInterfaceVersion::V0_2 => {
                let instance =
                    bindings_v2::Plugin::instantiate(&mut store, &plugin.component, &linker)
                        .map_err(|error| ActionError::Host(error.to_string()))?;
                instance
                    .call_status(&mut store, action_id, &settings)
                    .map_err(|error| ActionError::Host(error.to_string()))?
            }
        };
        bounded_text_result(result)
    }

    fn plugin(&self, plugin_id: &str, action_id: &str) -> Result<&InstalledPlugin, ActionError> {
        let plugin = self
            .plugins
            .get(plugin_id)
            .ok_or_else(|| ActionError::Host(format!("plugin {plugin_id} is not installed")))?;
        if !plugin
            .manifest
            .actions
            .iter()
            .any(|action| action.id == action_id)
        {
            return Err(ActionError::Invalid(format!(
                "plugin {plugin_id} has no action {action_id}"
            )));
        }
        Ok(plugin)
    }

    fn store(
        &self,
        plugin: &InstalledPlugin,
        cancelled: &Arc<AtomicBool>,
    ) -> Result<Store<PluginState>, ActionError> {
        let limits = StoreLimitsBuilder::new()
            .memory_size(MAX_MEMORY_BYTES)
            .instances(4)
            .tables(16)
            .memories(4)
            .table_elements(10_000)
            .build();
        let mut store = Store::new(
            &self.engine,
            PluginState {
                limits,
                wasi: WasiCtxBuilder::new().build(),
                table: ResourceTable::new(),
                plugin_id: plugin.manifest.id.clone(),
                directory: plugin.directory.clone(),
                capabilities: plugin.capabilities.clone(),
                bridges: self.bridges.clone(),
                client: None,
                runtime: None,
                cancelled: cancelled.clone(),
                deadline: Instant::now() + PLUGIN_CALL_TIMEOUT,
            },
        );
        store.limiter(|state| &mut state.limits);
        store
            .set_fuel(MAX_FUEL)
            .map_err(|error| ActionError::Host(error.to_string()))?;
        store.set_epoch_deadline(1);
        store.epoch_deadline_callback(|state| {
            if state.data().cancelled.load(Ordering::Acquire) {
                return Err(wasmtime::Error::msg("plugin call cancelled"));
            }
            if Instant::now() >= state.data().deadline {
                return Err(wasmtime::Error::msg("plugin call timed out"));
            }
            Ok(UpdateDeadline::Continue(1))
        });
        Ok(store)
    }
}

fn bounded_text_result(result: Result<String, String>) -> Result<String, ActionError> {
    match result {
        Ok(message) if message.len() <= MAX_RESULT_BYTES => Ok(message),
        Ok(_) => Err(ActionError::Host("plugin result exceeds 64 KiB".into())),
        Err(error) if error.len() <= MAX_RESULT_BYTES => Err(ActionError::Host(error)),
        Err(_) => Err(ActionError::Host("plugin error exceeds 64 KiB".into())),
    }
}

impl bindings_v2::wsd::plugin::host_net::Host for PluginState {
    fn fetch(
        &mut self,
        request: bindings_v2::wsd::plugin::host_net::Request,
    ) -> Result<bindings_v2::wsd::plugin::host_net::Response, String> {
        self.check_cancelled()?;
        self.require_network(&request.url)?;
        if request.headers.len() > 128 {
            return Err("network request has too many headers".into());
        }
        if request
            .body
            .as_ref()
            .is_some_and(|body| body.len() > MAX_REQUEST_BYTES)
        {
            return Err("network request body exceeds 1 MiB".into());
        }
        let method =
            Method::from_bytes(request.method.as_bytes()).map_err(|error| error.to_string())?;
        let client = if let Some(client) = self.client.as_ref() {
            client
        } else {
            self.client = Some(
                Client::builder()
                    .user_agent(format!("wireless-stream-deck/{}", wsd_core::VERSION))
                    .timeout(Duration::from_secs(30))
                    .redirect(Policy::none())
                    .build()
                    .map_err(|error| error.to_string())?,
            );
            self.client
                .as_ref()
                .expect("the network client was initialized")
        };
        let mut builder = client.request(method, &request.url);
        for (name, value) in request.headers {
            let name =
                HeaderName::from_bytes(name.as_bytes()).map_err(|error| error.to_string())?;
            if matches!(
                name.as_str(),
                "host" | "proxy-authorization" | "connection" | "content-length"
            ) {
                return Err(format!("network header {:?} is not allowed", name.as_str()));
            }
            let value = HeaderValue::from_str(&value).map_err(|error| error.to_string())?;
            builder = builder.header(name, value);
        }
        if let Some(body) = request.body {
            builder = builder.body(body);
        }
        let timeout = self.remaining_time()?;
        let cancelled = self.cancelled.clone();
        if self.runtime.is_none() {
            self.runtime = Some(
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|error| error.to_string())?,
            );
        }
        self.runtime
            .as_ref()
            .expect("the network runtime was initialized")
            .block_on(cancellable_network_request(builder, timeout, cancelled))
    }
}

async fn cancellable_network_request(
    request: RequestBuilder,
    timeout: Duration,
    cancelled: Arc<AtomicBool>,
) -> Result<bindings_v2::wsd::plugin::host_net::Response, String> {
    tokio::select! {
        biased;
        () = wait_for_network_cancellation(cancelled) => Err("plugin call cancelled".into()),
        result = tokio::time::timeout(timeout, network_request(request)) => {
            result.map_err(|_| "plugin call timed out".to_owned())?
        }
    }
}

async fn wait_for_network_cancellation(cancelled: Arc<AtomicBool>) {
    while !cancelled.load(Ordering::Acquire) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn network_request(
    request: RequestBuilder,
) -> Result<bindings_v2::wsd::plugin::host_net::Response, String> {
    let mut response = request.send().await.map_err(|error| error.to_string())?;
    if response
        .content_length()
        .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
    {
        return Err("network response exceeds 1 MiB".into());
    }
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_owned(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect::<Vec<_>>();
    let header_bytes = headers
        .iter()
        .map(|(name, value)| name.len() + value.len())
        .sum::<usize>();
    if header_bytes > MAX_RESULT_BYTES {
        return Err("network response headers exceed 64 KiB".into());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        append_limited_bytes(&mut body, &chunk, MAX_RESPONSE_BYTES)
            .map_err(|error| error.to_string())?;
    }
    Ok(bindings_v2::wsd::plugin::host_net::Response {
        status,
        headers,
        body: String::from_utf8(body)
            .map_err(|_| "network response body is not valid UTF-8".to_owned())?,
    })
}

impl bindings_v2::wsd::plugin::host_input::Host for PluginState {
    fn send_keys(&mut self, combo: String) -> Result<(), String> {
        self.require_capability("input")?;
        if combo.len() > MAX_INPUT_BYTES {
            return Err("keyboard shortcut exceeds 64 KiB".into());
        }
        let keys = combo
            .split('+')
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if keys.is_empty() {
            return Err("keyboard shortcut is empty".into());
        }
        self.run_input(Action::Hotkey { keys, hold: false })?;
        Ok(())
    }

    fn type_text(&mut self, text: String) -> Result<(), String> {
        self.require_capability("input")?;
        if text.len() > MAX_INPUT_BYTES {
            return Err("text input exceeds 64 KiB".into());
        }
        self.run_input(Action::TypeText {
            text,
            character_delay_ms: 0,
            press_enter: false,
        })?;
        Ok(())
    }
}

impl bindings_v2::wsd::plugin::host_storage::Host for PluginState {
    fn get(&mut self, key: String) -> Option<String> {
        self.require_capability("storage").ok()?;
        validate_storage_key(&key).ok()?;
        read_storage(&self.directory).ok()?.remove(&key)
    }

    fn set(&mut self, key: String, value: String) -> Result<(), String> {
        self.require_capability("storage")?;
        validate_storage_key(&key)?;
        update_storage(&self.directory, key, value)
    }
}

impl bindings_v2::wsd::plugin::host_bridge::Host for PluginState {
    fn call(
        &mut self,
        bridge: String,
        method: String,
        args_json: String,
    ) -> Result<String, String> {
        self.check_cancelled()?;
        if !self.capabilities.contains(&PluginCapability::AppBridge {
            name: bridge.clone(),
        }) {
            return Err(format!(
                "plugin {} did not receive app-bridge:{bridge}",
                self.plugin_id
            ));
        }
        if method.is_empty() || method.len() > MAX_RESULT_BYTES {
            return Err("application bridge method is invalid".into());
        }
        if args_json.len() > MAX_REQUEST_BYTES {
            return Err("application bridge arguments exceed 1 MiB".into());
        }
        serde_json::from_str::<Value>(&args_json)
            .map_err(|error| format!("application bridge arguments are not JSON: {error}"))?;
        let result = self.bridges.call(&bridge, &method, &args_json)?;
        self.check_cancelled()?;
        if result.len() > MAX_RESULT_BYTES {
            return Err("application bridge result exceeds 64 KiB".into());
        }
        Ok(result)
    }
}

impl PluginState {
    fn require_capability(&self, label: &str) -> Result<(), String> {
        let allowed = match label {
            "input" => self.capabilities.contains(&PluginCapability::Input),
            "storage" => self.capabilities.contains(&PluginCapability::Storage),
            _ => false,
        };
        if allowed {
            Ok(())
        } else {
            Err(format!(
                "plugin {} did not receive capability {label:?}",
                self.plugin_id
            ))
        }
    }

    fn require_network(&self, raw_url: &str) -> Result<(), String> {
        let url = Url::parse(raw_url).map_err(|error| format!("invalid network URL: {error}"))?;
        let authority = raw_url
            .split_once("://")
            .map(|(_, remainder)| remainder.split(['/', '?', '#']).next().unwrap_or_default())
            .unwrap_or_default();
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
            || authority
                .rsplit('@')
                .next()
                .unwrap_or_default()
                .contains(':')
        {
            return Err(
                "network URL must be HTTP(S) without credentials or an explicit port".into(),
            );
        }
        let host = url
            .host_str()
            .ok_or_else(|| "network URL has no host".to_owned())?;
        if !self.capabilities.iter().any(|capability| {
            matches!(capability, PluginCapability::Network { host: allowed } if allowed == host)
        }) {
            return Err(format!(
                "plugin {} did not receive net:{host}",
                self.plugin_id
            ));
        }
        Ok(())
    }

    fn run_input(&mut self, action: Action) -> Result<(), String> {
        self.check_cancelled()?;
        let mut executor = ActionExecutor::platform().map_err(|error| error.to_string())?;
        executor
            .execute_cancellable(&action, &self.cancelled)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn check_cancelled(&self) -> Result<(), String> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err("plugin call cancelled".into());
        }
        if Instant::now() >= self.deadline {
            return Err("plugin call timed out".into());
        }
        Ok(())
    }

    fn remaining_time(&self) -> Result<Duration, String> {
        self.check_cancelled()?;
        Ok(self.deadline.saturating_duration_since(Instant::now()))
    }
}

fn append_limited_bytes(bytes: &mut Vec<u8>, chunk: &[u8], maximum: usize) -> io::Result<()> {
    if chunk.len() > maximum.saturating_sub(bytes.len()) {
        return Err(io::Error::other(format!(
            "network response exceeds {maximum} bytes"
        )));
    }
    bytes.extend_from_slice(chunk);
    Ok(())
}

fn validate_storage_key(key: &str) -> Result<(), String> {
    if key.is_empty() || key.len() > 256 || key.chars().any(char::is_control) {
        return Err("storage key must contain 1-256 non-control bytes".into());
    }
    Ok(())
}

fn recover_storage_replacement(directory: &Path) -> Result<Vec<String>, String> {
    let mut reports = recover_file_replacement(directory, "storage.json", validate_storage_file)?;
    reports.extend(recover_legacy_file_replacements(
        directory,
        "storage.json",
        ".storage-",
        validate_storage_file,
    )?);
    Ok(reports)
}

fn recover_legacy_file_replacements<V>(
    directory: &Path,
    destination_name: &str,
    prefix: &str,
    validate: V,
) -> Result<Vec<String>, String>
where
    V: Fn(&Path) -> Result<(), String>,
{
    if !path_exists(directory)? {
        return Ok(Vec::new());
    }
    let destination = directory.join(destination_name);
    let mut entries = fs::read_dir(directory)
        .map_err(|error| format!("could not scan {}: {error}", directory.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("could not scan {}: {error}", directory.display()))?;
    entries.sort_by_key(|entry| entry.file_name());
    let mut backups = Vec::new();
    let mut temporary = Vec::new();
    for entry in entries {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with(prefix) {
            continue;
        }
        if name.ends_with(".backup") {
            backups.push(entry.path());
        } else if name.ends_with(".json") {
            temporary.push(entry.path());
        }
    }

    let mut reports = Vec::new();
    for backup in backups {
        if path_exists(&destination)? && validate(&destination).is_ok() {
            remove_regular_file_if_present(&backup)?;
            reports.push(format!("removed stale legacy backup {}", backup.display()));
            continue;
        }
        validate(&backup)?;
        if path_exists(&destination)? {
            remove_regular_file_if_present(&destination)?;
        }
        fs::rename(&backup, &destination).map_err(|error| {
            format!(
                "could not restore {} from legacy backup {}: {error}",
                destination.display(),
                backup.display()
            )
        })?;
        reports.push(format!(
            "restored {} from legacy backup {}",
            destination.display(),
            backup.display()
        ));
    }
    for path in temporary {
        if path_exists(&path)? {
            remove_regular_file_if_present(&path)?;
            reports.push(format!(
                "removed stale legacy staged file {}",
                path.display()
            ));
        }
    }
    if !reports.is_empty() {
        sync_directory(directory)?;
    }
    Ok(reports)
}

fn validate_storage_file(path: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("could not read plugin storage {}: {error}", path.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(format!(
            "plugin storage {} is not a regular file",
            path.display()
        ));
    }
    if metadata.len() > MAX_STORAGE_BYTES as u64 {
        return Err(format!("plugin storage {} exceeds 64 KiB", path.display()));
    }
    let bytes =
        fs::read(path).map_err(|error| format!("could not read plugin storage: {error}"))?;
    parse_storage_bytes(&bytes)
        .map(|_| ())
        .map_err(|error| format!("plugin storage {} is invalid: {error}", path.display()))
}

fn read_storage(directory: &Path) -> Result<BTreeMap<String, String>, String> {
    let _state = lock_plugin_state();
    let reports = recover_storage_replacement(directory)?;
    if !reports.is_empty() {
        return Err(format!(
            "plugin storage recovery completed; retry the read ({})",
            reports.join("; ")
        ));
    }
    read_storage_unrecovered(directory)
}

fn read_storage_unrecovered(directory: &Path) -> Result<BTreeMap<String, String>, String> {
    let path = directory.join("storage.json");
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
            return Err("plugin storage is not a regular file".into());
        }
        Ok(metadata) if metadata.len() > MAX_STORAGE_BYTES as u64 => {
            return Err("plugin storage exceeds 64 KiB".into());
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(format!("could not read plugin storage: {error}")),
    }
    let bytes =
        fs::read(&path).map_err(|error| format!("could not read plugin storage: {error}"))?;
    parse_storage_bytes(&bytes).map_err(|error| format!("plugin storage JSON is invalid: {error}"))
}

fn parse_storage_bytes(bytes: &[u8]) -> Result<BTreeMap<String, String>, String> {
    serde_json::from_slice(bytes).map_err(|error| error.to_string())
}

fn update_storage(directory: &Path, key: String, value: String) -> Result<(), String> {
    let _state = lock_plugin_state();
    let reports = recover_storage_replacement(directory)?;
    if !reports.is_empty() {
        return Err(format!(
            "plugin storage recovery completed; retry the write ({})",
            reports.join("; ")
        ));
    }
    let mut values = read_storage_unrecovered(directory)?;
    values.insert(key, value);
    write_storage_locked(directory, &values)
}

fn write_storage_locked(directory: &Path, values: &BTreeMap<String, String>) -> Result<(), String> {
    let mut bytes =
        serde_json::to_vec(values).map_err(|error| format!("could not encode storage: {error}"))?;
    bytes.push(b'\n');
    if bytes.len() > MAX_STORAGE_BYTES {
        return Err("plugin storage exceeds 64 KiB".into());
    }
    let replacement = replace_file_recoverably(
        directory,
        "storage.json",
        &bytes,
        validate_storage_file,
        inject_file_replacement_fault,
    );
    replacement.map_err(|error| error.into_message().0)
}

pub struct PluginWorker {
    queue: Arc<PluginCommandQueue>,
    finished: mpsc::Receiver<PluginFinished>,
    finished_sender: mpsc::Sender<PluginFinished>,
    options_finished: mpsc::Receiver<PluginOptionsFinished>,
    options_finished_sender: mpsc::Sender<PluginOptionsFinished>,
    status_finished: mpsc::Receiver<PluginStatusFinished>,
    status_finished_sender: mpsc::Sender<PluginStatusFinished>,
    engine: Engine,
    thread: Option<JoinHandle<()>>,
    descriptors: Vec<PluginDescriptor>,
    rejected: Vec<String>,
}

pub struct PluginHost {
    worker: PluginWorker,
    _bridge_handle: BridgeHandle,
}

impl PluginHost {
    pub fn new(directory: PathBuf) -> Result<Self, String> {
        let (bridges, bridge_handle) = powerpoint_bridge_registry()?;
        let worker = PluginWorker::new_with_bridges(directory, bridges)?;
        Ok(Self {
            worker,
            _bridge_handle: bridge_handle,
        })
    }
}

impl std::ops::Deref for PluginHost {
    type Target = PluginWorker;

    fn deref(&self) -> &Self::Target {
        &self.worker
    }
}

impl std::ops::DerefMut for PluginHost {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.worker
    }
}

impl Drop for PluginHost {
    fn drop(&mut self) {
        let _ = self.worker.shutdown();
    }
}

impl PluginWorker {
    pub fn new(directory: PathBuf) -> Result<Self, String> {
        Self::new_with_bridges(directory, BridgeRegistry::default())
    }

    pub fn new_with_bridges(directory: PathBuf, bridges: BridgeRegistry) -> Result<Self, String> {
        let engine = plugin_engine()?;
        let worker_engine = engine.clone();
        let queue = Arc::new(PluginCommandQueue::default());
        let worker_queue = queue.clone();
        let (finished_sender, finished) = mpsc::channel();
        let worker_finished_sender = finished_sender.clone();
        let (options_finished_sender, options_finished) = mpsc::channel();
        let worker_options_finished_sender = options_finished_sender.clone();
        let (status_finished_sender, status_finished) = mpsc::channel();
        let worker_status_finished_sender = status_finished_sender.clone();
        let (startup_sender, startup_receiver) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("wsd-plugin-worker".into())
            .spawn(move || {
                let manager = match PluginManager::discover_with_engine(
                    worker_engine.clone(),
                    &directory,
                    bridges,
                ) {
                    Ok(manager) => manager,
                    Err(error) => {
                        let _ = startup_sender.send(Err(error));
                        return;
                    }
                };
                let (ticker_stop_sender, ticker_stop_receiver) = mpsc::channel::<()>();
                let ticker_engine = worker_engine.clone();
                let ticker = match thread::Builder::new()
                    .name("wsd-plugin-epoch".into())
                    .spawn(move || {
                        while let Err(mpsc::RecvTimeoutError::Timeout) =
                            ticker_stop_receiver.recv_timeout(PLUGIN_EPOCH_TICK)
                        {
                            ticker_engine.increment_epoch();
                        }
                    }) {
                    Ok(ticker) => ticker,
                    Err(error) => {
                        let _ = startup_sender.send(Err(error.to_string()));
                        return;
                    }
                };
                let descriptors = manager.descriptors();
                let _ = startup_sender.send(Ok((descriptors, manager.rejected().to_vec())));
                while let Some(queued) = worker_queue.dequeue() {
                    match queued.command {
                        PluginCommand::Execute(job) => {
                            let result = manager
                                .execute_cancellable(
                                    &job.plugin_id,
                                    &job.action_id,
                                    &job.settings,
                                    &queued.cancelled,
                                )
                                .map_err(|error| error.to_string());
                            let _ = worker_finished_sender.send(PluginFinished {
                                request_id: job.request_id,
                                requester: job.requester,
                                plugin_id: job.plugin_id,
                                result,
                            });
                        }
                        PluginCommand::Options(job) => {
                            let result = manager
                                .options_cancellable(
                                    &job.plugin_id,
                                    &job.action_id,
                                    &job.field,
                                    &job.settings,
                                    &job.query,
                                    &queued.cancelled,
                                )
                                .map_err(|error| error.to_string());
                            let _ = worker_options_finished_sender.send(PluginOptionsFinished {
                                request_id: job.request_id,
                                requester: job.requester,
                                result,
                            });
                        }
                        PluginCommand::Status(job) => {
                            let result = manager
                                .status_cancellable(
                                    &job.plugin_id,
                                    &job.action_id,
                                    &job.settings,
                                    &queued.cancelled,
                                )
                                .map_err(|error| error.to_string());
                            let _ = worker_status_finished_sender.send(PluginStatusFinished {
                                request_id: job.request_id,
                                plugin_id: job.plugin_id,
                                result,
                            });
                        }
                    }
                    worker_queue.finish(&queued.cancelled);
                }
                drop(ticker_stop_sender);
                let _ = ticker.join();
            })
            .map_err(|error| error.to_string())?;
        let startup = startup_receiver.recv();
        let (descriptors, rejected) = match startup {
            Ok(Ok(startup)) => startup,
            Ok(Err(error)) => {
                let _ = thread.join();
                return Err(error);
            }
            Err(error) => {
                let _ = thread.join();
                return Err(error.to_string());
            }
        };
        Ok(Self {
            queue,
            finished,
            finished_sender,
            options_finished,
            options_finished_sender,
            status_finished,
            status_finished_sender,
            engine,
            thread: Some(thread),
            descriptors,
            rejected,
        })
    }

    pub fn execute(&self, job: PluginJob) -> Result<(), String> {
        self.queue
            .enqueue_priority(PluginCommand::Execute(job))
            .inspect(|()| self.engine.increment_epoch())
    }

    pub fn list_options(&self, job: PluginOptionsJob) -> Result<(), String> {
        self.queue
            .enqueue_priority(PluginCommand::Options(job))
            .inspect(|()| self.engine.increment_epoch())
    }

    pub fn status(&self, job: PluginStatusJob) -> Result<(), String> {
        let superseded = self.queue.enqueue_status(job)?;
        for superseded in superseded {
            let _ = self.status_finished_sender.send(PluginStatusFinished {
                request_id: superseded.request_id,
                plugin_id: superseded.plugin_id,
                result: Err("plugin status request superseded".into()),
            });
        }
        Ok(())
    }

    #[must_use]
    pub fn poll(&self) -> Vec<PluginFinished> {
        self.finished.try_iter().collect()
    }

    #[must_use]
    pub fn poll_options(&self) -> Vec<PluginOptionsFinished> {
        self.options_finished.try_iter().collect()
    }

    #[must_use]
    pub fn poll_status(&self) -> Vec<PluginStatusFinished> {
        self.status_finished.try_iter().collect()
    }

    #[must_use]
    pub fn descriptors(&self) -> &[PluginDescriptor] {
        &self.descriptors
    }

    /// Reasons for plugins that were found but not loaded.
    #[must_use]
    pub fn rejected(&self) -> &[String] {
        &self.rejected
    }

    pub fn shutdown(&mut self) -> Result<(), String> {
        self.request_shutdown();
        let Some(thread) = self.thread.as_ref() else {
            return Ok(());
        };
        let deadline = Instant::now() + PLUGIN_SHUTDOWN_WAIT;
        while !thread.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        if !thread.is_finished() {
            return Err(format!(
                "plugin worker is still cancelling its in-flight call after {} seconds",
                PLUGIN_SHUTDOWN_WAIT.as_secs()
            ));
        }
        let thread = self
            .thread
            .take()
            .expect("the unfinished plugin thread was present");
        thread
            .join()
            .map_err(|_| "plugin worker thread panicked".to_owned())
    }

    fn request_shutdown(&self) {
        for command in self.queue.stop() {
            self.finish_cancelled(command);
        }
        self.engine.increment_epoch();
    }

    fn finish_cancelled(&self, command: PluginCommand) {
        match command {
            PluginCommand::Execute(job) => {
                let _ = self.finished_sender.send(PluginFinished {
                    request_id: job.request_id,
                    requester: job.requester,
                    plugin_id: job.plugin_id,
                    result: Err("plugin worker stopped".into()),
                });
            }
            PluginCommand::Options(job) => {
                let _ = self.options_finished_sender.send(PluginOptionsFinished {
                    request_id: job.request_id,
                    requester: job.requester,
                    result: Err("plugin worker stopped".into()),
                });
            }
            PluginCommand::Status(job) => {
                let _ = self.status_finished_sender.send(PluginStatusFinished {
                    request_id: job.request_id,
                    plugin_id: job.plugin_id,
                    result: Err("plugin worker stopped".into()),
                });
            }
        }
    }
}

enum PluginCommand {
    Execute(PluginJob),
    Options(PluginOptionsJob),
    Status(PluginStatusJob),
}

struct QueuedPluginCommand {
    command: PluginCommand,
    cancelled: Arc<AtomicBool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PluginCommandKind {
    Execute,
    Options,
    Status,
}

struct ActivePluginCommand {
    kind: PluginCommandKind,
    status: Option<PluginStatusJob>,
    cancelled: Arc<AtomicBool>,
}

#[derive(Default)]
struct PluginCommandQueue {
    state: Mutex<PluginCommandQueueState>,
    ready: Condvar,
}

#[derive(Default)]
struct PluginCommandQueueState {
    stopped: bool,
    priority: VecDeque<PluginCommand>,
    status: VecDeque<PluginStatusJob>,
    active: Option<ActivePluginCommand>,
}

impl PluginCommandQueue {
    fn enqueue_priority(&self, command: PluginCommand) -> Result<(), String> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.stopped {
            return Err("plugin worker stopped".into());
        }
        if state.priority.len() >= MAX_QUEUED_PRIORITY_COMMANDS {
            return Err("plugin command queue is full".into());
        }
        if let Some(active) = state.active.as_ref()
            && active.kind == PluginCommandKind::Status
        {
            active.cancelled.store(true, Ordering::Release);
        }
        state.priority.push_back(command);
        drop(state);
        self.ready.notify_one();
        Ok(())
    }

    fn enqueue_status(&self, job: PluginStatusJob) -> Result<Vec<PluginStatusJob>, String> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.stopped {
            return Err("plugin worker stopped".into());
        }
        let mut superseded = Vec::new();
        if let Some(active) = state.active.as_mut()
            && active.kind == PluginCommandKind::Status
            && active
                .status
                .as_ref()
                .is_some_and(|active| same_status_target(active, &job))
        {
            active.cancelled.store(true, Ordering::Release);
        }
        if let Some(index) = state
            .status
            .iter()
            .position(|queued| same_status_target(queued, &job))
            && let Some(old) = state.status.remove(index)
        {
            superseded.push(old);
        }
        if state.status.len() >= MAX_QUEUED_STATUS_COMMANDS
            && let Some(old) = state.status.pop_front()
        {
            superseded.push(old);
        }
        state.status.push_back(job);
        drop(state);
        self.ready.notify_one();
        Ok(superseded)
    }

    fn dequeue(&self) -> Option<QueuedPluginCommand> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            if state.stopped {
                return None;
            }
            let cancelled = Arc::new(AtomicBool::new(false));
            if let Some(command) = state.priority.pop_front() {
                let kind = match &command {
                    PluginCommand::Execute(_) => PluginCommandKind::Execute,
                    PluginCommand::Options(_) => PluginCommandKind::Options,
                    PluginCommand::Status(_) => unreachable!("status uses its own queue"),
                };
                state.active = Some(ActivePluginCommand {
                    kind,
                    status: None,
                    cancelled: cancelled.clone(),
                });
                return Some(QueuedPluginCommand { command, cancelled });
            }
            if let Some(job) = state.status.pop_front() {
                state.active = Some(ActivePluginCommand {
                    kind: PluginCommandKind::Status,
                    status: Some(job.clone()),
                    cancelled: cancelled.clone(),
                });
                return Some(QueuedPluginCommand {
                    command: PluginCommand::Status(job),
                    cancelled,
                });
            }
            state = self
                .ready
                .wait(state)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }

    fn finish(&self, cancelled: &Arc<AtomicBool>) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state
            .active
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(&active.cancelled, cancelled))
        {
            state.active = None;
        }
    }

    fn stop(&self) -> Vec<PluginCommand> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.stopped {
            return Vec::new();
        }
        state.stopped = true;
        if let Some(active) = state.active.as_ref() {
            active.cancelled.store(true, Ordering::Release);
        }
        let mut commands = state.priority.drain(..).collect::<Vec<_>>();
        commands.extend(state.status.drain(..).map(PluginCommand::Status));
        drop(state);
        self.ready.notify_all();
        commands
    }
}

fn same_status_target(left: &PluginStatusJob, right: &PluginStatusJob) -> bool {
    left.plugin_id == right.plugin_id
        && left.action_id == right.action_id
        && left.settings == right.settings
}

impl Drop for PluginWorker {
    fn drop(&mut self) {
        self.request_shutdown();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum PluginTransactionPhase {
    Prepared,
    PluginBackedUp,
    PluginInstalled,
    GrantBackedUp,
    GrantInstalled,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PluginTransactionJournal {
    format: u8,
    operation: String,
    generation: String,
    phase: PluginTransactionPhase,
    plugin_id: String,
    transaction_directory: String,
    plugin_destination: String,
    plugin_stage: String,
    plugin_backup: String,
    previous_plugin_sha256: Option<String>,
    staged_plugin_sha256: String,
    grant_destination: Option<String>,
    grant_stage: Option<String>,
    grant_backup: Option<String>,
    previous_grant_sha256: Option<String>,
    staged_grant_sha256: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PluginTransactionFault {
    PluginBackup,
    PluginStage,
    GrantBackup,
    GrantStage,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FileTransactionFault {
    AfterBackupRename,
    AfterStageRename,
}

struct ValidatedPluginInstall<'a> {
    manifest: &'a PluginManifest,
    manifest_bytes: &'a [u8],
    component_name: &'a str,
    component_bytes: &'a [u8],
    icon: Option<&'a [u8]>,
    approve_capabilities: bool,
}

fn install_validated(
    engine: &Engine,
    directory: &Path,
    install: ValidatedPluginInstall<'_>,
) -> Result<PluginDescriptor, String> {
    let ValidatedPluginInstall {
        manifest,
        manifest_bytes,
        component_name,
        component_bytes,
        icon,
        approve_capabilities,
    } = install;
    let _state = lock_plugin_state();
    let mut startup_reports = recover_plugin_transactions(engine, directory)?;
    let (approvals, grant_reports) = PluginApprovalStore::load_recovered(directory)?;
    startup_reports.extend(grant_reports);
    fs::create_dir_all(directory)
        .map_err(|error| format!("could not create {}: {error}", directory.display()))?;
    let transaction_destination = directory.join(&manifest.id);
    let destination_storage_reports = if path_exists(&transaction_destination)? {
        recover_storage_replacement(&transaction_destination)?
    } else {
        Vec::new()
    };
    if !startup_reports.is_empty() || !destination_storage_reports.is_empty() {
        let reports = startup_reports
            .into_iter()
            .chain(destination_storage_reports)
            .collect::<Vec<_>>();
        return Err(format!(
            "plugin state recovery completed; retry the installation ({})",
            reports.join("; ")
        ));
    }
    if !approve_capabilities
        && !wsd_plugin_format::parse_capabilities(&manifest.capabilities)?.is_empty()
        && !approvals.is_approved(manifest)?
    {
        return Err(format!(
            "plugin {} requires explicit capability approval",
            manifest.id
        ));
    }
    let staged_grants = if approve_capabilities {
        Some(approvals.with_grant(manifest)?)
    } else {
        None
    };
    let serialized_grants = staged_grants
        .as_ref()
        .map(serialize_plugin_approvals)
        .transpose()?;

    let generation = uuid::Uuid::new_v4().to_string();
    let transaction_name = format!(".plugin-transaction-{generation}");
    let transaction_directory = directory.join(&transaction_name);
    fs::create_dir(&transaction_directory)
        .map_err(|error| format!("could not create plugin transaction directory: {error}"))?;
    let prepare_result = (|| -> Result<(PluginTransactionJournal, PluginDescriptor), String> {
        let staging = transaction_directory.join("plugin.stage");
        fs::create_dir(&staging)
            .map_err(|error| format!("could not create staged plugin directory: {error}"))?;
        let destination = directory.join(&manifest.id);
        let previous_plugin_sha256 = if path_exists(&destination)? {
            let metadata = fs::symlink_metadata(&destination).map_err(|error| {
                format!(
                    "could not inspect installed plugin {}: {error}",
                    destination.display()
                )
            })?;
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(format!(
                    "installed plugin {} is not a directory",
                    destination.display()
                ));
            }
            let storage = destination.join("storage.json");
            if path_exists(&storage)? {
                validate_storage_file(&storage)?;
                fs::copy(&storage, staging.join("storage.json"))
                    .map_err(|error| format!("could not preserve plugin storage: {error}"))?;
                sync_file(&staging.join("storage.json"))?;
            }
            Some(sha256_directory(&destination, MAX_PLUGIN_TREE_BYTES)?)
        } else {
            None
        };

        write_new_synced_file(&staging.join("plugin.toml"), manifest_bytes)
            .map_err(|error| format!("could not stage plugin manifest: {error}"))?;
        let staged_component = safe_component_path(&staging, component_name)?;
        if let Some(parent) = staged_component.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("could not stage component directory: {error}"))?;
        }
        write_new_synced_file(&staged_component, component_bytes)
            .map_err(|error| format!("could not stage plugin component: {error}"))?;
        if let Some(icon) = icon {
            write_new_synced_file(&staging.join("icon.png"), icon)
                .map_err(|error| format!("could not stage plugin icon: {error}"))?;
        }
        let staged_plugin = load_plugin(engine, &staging, None)?;
        if path_exists(&staging.join("storage.json"))? {
            read_storage_unrecovered(&staging)?;
        }
        let staged_plugin_sha256 = sha256_directory(&staging, MAX_PLUGIN_TREE_BYTES)?;
        sync_directory(&staging)?;

        let grant_destination = directory.join(PLUGIN_APPROVALS_FILE);
        let previous_grant_sha256 =
            if serialized_grants.is_some() && path_exists(&grant_destination)? {
                Some(sha256_file(&grant_destination)?)
            } else {
                None
            };
        let (grant_stage, staged_grant_sha256) =
            if let Some(grant_bytes) = serialized_grants.as_deref() {
                let grant_stage = transaction_directory.join("grants.stage");
                write_new_synced_file(&grant_stage, grant_bytes)
                    .map_err(|error| format!("could not stage plugin approvals: {error}"))?;
                parse_plugin_approvals(&grant_stage)?;
                (Some(grant_stage), Some(sha256_bytes(grant_bytes)))
            } else {
                (None, None)
            };
        sync_directory(&transaction_directory)?;

        Ok((
            PluginTransactionJournal {
                format: PLUGIN_TRANSACTION_FORMAT,
                operation: "plugin-install".into(),
                generation,
                phase: PluginTransactionPhase::Prepared,
                plugin_id: manifest.id.clone(),
                transaction_directory: transaction_name,
                plugin_destination: manifest.id.clone(),
                plugin_stage: format!(
                    "{}/plugin.stage",
                    transaction_directory.file_name().unwrap().to_string_lossy()
                ),
                plugin_backup: format!(
                    "{}/plugin.backup",
                    transaction_directory.file_name().unwrap().to_string_lossy()
                ),
                previous_plugin_sha256,
                staged_plugin_sha256,
                grant_destination: staged_grants.as_ref().map(|_| PLUGIN_APPROVALS_FILE.into()),
                grant_stage: grant_stage.as_ref().map(|_| {
                    format!(
                        "{}/grants.stage",
                        transaction_directory.file_name().unwrap().to_string_lossy()
                    )
                }),
                grant_backup: staged_grants.as_ref().map(|_| {
                    format!(
                        "{}/grants.backup",
                        transaction_directory.file_name().unwrap().to_string_lossy()
                    )
                }),
                previous_grant_sha256,
                staged_grant_sha256,
            },
            descriptor(&staged_plugin),
        ))
    })();
    let (journal, installed_descriptor) = match prepare_result {
        Ok(prepared) => prepared,
        Err(error) => {
            if let Err(cleanup) = fs::remove_dir_all(&transaction_directory) {
                return Err(format!(
                    "{error}; transaction cleanup also failed: {cleanup}"
                ));
            }
            return Err(error);
        }
    };
    if let Err(error) = write_plugin_transaction_journal(directory, &journal) {
        let _ = fs::remove_dir_all(&transaction_directory);
        return Err(error);
    }
    let commit_result = commit_plugin_transaction(directory, journal.clone());
    if let Err(commit_error) = commit_result {
        let (message, simulated_crash) = commit_error.into_message();
        if simulated_crash {
            return Err(format!(
                "simulated crash during plugin transaction: {message}"
            ));
        }
        return match rollback_plugin_transaction(directory, &journal) {
            Ok(()) => Err(message),
            Err(rollback) => Err(format!("{message}; rollback also failed: {rollback}")),
        };
    }
    if let Err(error) = finalize_plugin_transaction(directory, &journal) {
        return match rollback_plugin_transaction(directory, &journal) {
            Ok(()) => Err(error),
            Err(rollback) => Err(format!("{error}; rollback also failed: {rollback}")),
        };
    }
    Ok(installed_descriptor)
}

#[derive(Clone)]
struct ResolvedPluginTransaction {
    plugin_destination: PathBuf,
    plugin_stage: PathBuf,
    plugin_backup: PathBuf,
    transaction_directory: PathBuf,
    grant_destination: Option<PathBuf>,
    grant_stage: Option<PathBuf>,
    grant_backup: Option<PathBuf>,
}

fn commit_plugin_transaction(
    directory: &Path,
    mut journal: PluginTransactionJournal,
) -> Result<(), TransactionError> {
    let paths =
        resolve_plugin_transaction(directory, &journal).map_err(TransactionError::Failure)?;
    if let Some(previous) = journal.previous_plugin_sha256.as_deref() {
        ensure_directory_hash(
            &paths.plugin_destination,
            previous,
            "installed plugin destination",
        )
        .map_err(TransactionError::Failure)?;
        fs::rename(&paths.plugin_destination, &paths.plugin_backup).map_err(|error| {
            TransactionError::Failure(format!(
                "could not back up installed plugin {}: {error}",
                paths.plugin_destination.display()
            ))
        })?;
        sync_plugin_rename(directory, &paths.transaction_directory)
            .map_err(TransactionError::Failure)?;
        inject_plugin_transaction_fault(PluginTransactionFault::PluginBackup)?;
        journal.phase = PluginTransactionPhase::PluginBackedUp;
        write_plugin_transaction_journal(directory, &journal).map_err(TransactionError::Failure)?;
    }
    fs::rename(&paths.plugin_stage, &paths.plugin_destination).map_err(|error| {
        TransactionError::Failure(format!(
            "could not publish staged plugin {}: {error}",
            paths.plugin_destination.display()
        ))
    })?;
    sync_plugin_rename(directory, &paths.transaction_directory)
        .map_err(TransactionError::Failure)?;
    inject_plugin_transaction_fault(PluginTransactionFault::PluginStage)?;
    journal.phase = PluginTransactionPhase::PluginInstalled;
    write_plugin_transaction_journal(directory, &journal).map_err(TransactionError::Failure)?;

    if let (Some(grant_destination), Some(grant_stage)) =
        (&paths.grant_destination, &paths.grant_stage)
    {
        if let Some(previous) = journal.previous_grant_sha256.as_deref() {
            ensure_file_hash(grant_destination, previous, "plugin approval destination")
                .map_err(TransactionError::Failure)?;
            let grant_backup = paths
                .grant_backup
                .as_ref()
                .expect("grant replacement has a backup path");
            fs::rename(grant_destination, grant_backup).map_err(|error| {
                TransactionError::Failure(format!(
                    "could not back up plugin approvals {}: {error}",
                    grant_destination.display()
                ))
            })?;
            sync_plugin_rename(directory, &paths.transaction_directory)
                .map_err(TransactionError::Failure)?;
            inject_plugin_transaction_fault(PluginTransactionFault::GrantBackup)?;
            journal.phase = PluginTransactionPhase::GrantBackedUp;
            write_plugin_transaction_journal(directory, &journal)
                .map_err(TransactionError::Failure)?;
        }
        fs::rename(grant_stage, grant_destination).map_err(|error| {
            TransactionError::Failure(format!(
                "could not publish staged plugin approvals {}: {error}",
                grant_destination.display()
            ))
        })?;
        sync_plugin_rename(directory, &paths.transaction_directory)
            .map_err(TransactionError::Failure)?;
        inject_plugin_transaction_fault(PluginTransactionFault::GrantStage)?;
        journal.phase = PluginTransactionPhase::GrantInstalled;
        write_plugin_transaction_journal(directory, &journal).map_err(TransactionError::Failure)?;
    }
    Ok(())
}

fn finalize_plugin_transaction(
    directory: &Path,
    journal: &PluginTransactionJournal,
) -> Result<(), String> {
    let paths = resolve_plugin_transaction(directory, journal)?;
    ensure_directory_hash(
        &paths.plugin_destination,
        &journal.staged_plugin_sha256,
        "published plugin",
    )?;
    if let (Some(grant_destination), Some(expected)) = (
        &paths.grant_destination,
        journal.staged_grant_sha256.as_deref(),
    ) {
        ensure_file_hash(grant_destination, expected, "published plugin approvals")?;
        parse_plugin_approvals(grant_destination)?;
    }
    let completed_directory = completed_transaction_directory(directory, journal)?;
    if path_exists(&paths.transaction_directory)? {
        if path_exists(&completed_directory)? {
            return Err(format!(
                "completed transaction path {} already exists",
                completed_directory.display()
            ));
        }
        fs::rename(&paths.transaction_directory, &completed_directory).map_err(|error| {
            format!(
                "could not mark plugin transaction {} committed: {error}",
                journal.generation
            )
        })?;
        sync_directory(directory)?;
    }
    if let Err(error) = clear_plugin_transaction_journal(directory) {
        if path_exists(&completed_directory)? {
            fs::rename(&completed_directory, &paths.transaction_directory).map_err(|restore| {
                format!(
                    "{error}; could not restore transaction journal data for rollback: {restore}"
                )
            })?;
            sync_directory(directory)?;
        }
        return Err(error);
    }
    // The cleared journal is the commit point. Cleanup failures can only leave
    // a hidden orphan; startup removes it and reports the recovery.
    if path_exists(&completed_directory)? {
        let _ = fs::remove_dir_all(&completed_directory);
    }
    let _ = sync_directory(directory);
    Ok(())
}

fn rollback_plugin_transaction(
    directory: &Path,
    journal: &PluginTransactionJournal,
) -> Result<(), String> {
    let paths = resolve_plugin_transaction(directory, journal)?;
    let completed_directory = completed_transaction_directory(directory, journal)?;
    if !path_exists(&paths.transaction_directory)? && path_exists(&completed_directory)? {
        fs::rename(&completed_directory, &paths.transaction_directory).map_err(|error| {
            format!("could not restore plugin transaction data for rollback: {error}")
        })?;
        sync_directory(directory)?;
    }
    restore_plugin_from_transaction(&paths, journal)?;
    if let Some(grant_destination) = &paths.grant_destination {
        restore_file_from_transaction(
            grant_destination,
            paths
                .grant_stage
                .as_deref()
                .expect("grant replacement has a staged path"),
            paths
                .grant_backup
                .as_deref()
                .expect("grant replacement has a backup path"),
            journal.previous_grant_sha256.as_deref(),
            journal
                .staged_grant_sha256
                .as_deref()
                .expect("grant replacement has a staged digest"),
        )?;
        parse_plugin_approvals(grant_destination).or_else(|error| {
            if journal.previous_grant_sha256.is_none() && !path_exists(grant_destination)? {
                Ok(PluginApprovalStore::default())
            } else {
                Err(error)
            }
        })?;
    }
    if path_exists(&paths.transaction_directory)? {
        fs::remove_dir_all(&paths.transaction_directory).map_err(|error| {
            format!(
                "could not remove rolled back plugin transaction {}: {error}",
                paths.transaction_directory.display()
            )
        })?;
    }
    clear_plugin_transaction_journal(directory)?;
    sync_directory(directory)
}

fn recover_plugin_transactions(engine: &Engine, directory: &Path) -> Result<Vec<String>, String> {
    if !path_exists(directory)? {
        return Ok(Vec::new());
    }
    let (journal, mut reports) = match read_plugin_transaction_journal(directory)? {
        Some(journal) => journal,
        None => {
            let reports = cleanup_orphan_plugin_transactions(directory)?;
            return cleanup_legacy_plugin_replacements(directory, reports);
        }
    };
    validate_plugin_transaction_journal(&journal)?;
    let paths = resolve_plugin_transaction(directory, &journal)?;

    let plugin_destination_state = classify_directory_state(
        &paths.plugin_destination,
        journal.previous_plugin_sha256.as_deref(),
        &journal.staged_plugin_sha256,
    )?;
    let plugin_stage_state =
        classify_directory_state(&paths.plugin_stage, None, &journal.staged_plugin_sha256)?;
    let recovered_manifest = validate_recovery_plugin(engine, &paths, &journal);
    let mut invalid_reason = recovered_manifest.as_ref().err().cloned();

    let mut grant_valid = Ok(());
    if let (Some(grant_destination), Some(grant_stage), Some(staged_grant_sha256)) = (
        paths.grant_destination.as_deref(),
        paths.grant_stage.as_deref(),
        journal.staged_grant_sha256.as_deref(),
    ) {
        let grant_destination_state = classify_file_state(
            grant_destination,
            journal.previous_grant_sha256.as_deref(),
            staged_grant_sha256,
        )?;
        let grant_stage_state = classify_file_state(grant_stage, None, staged_grant_sha256)?;
        if !matches!(
            grant_destination_state,
            TransactionPathState::New
                | TransactionPathState::Previous
                | TransactionPathState::Missing
        ) || !matches!(
            grant_stage_state,
            TransactionPathState::New | TransactionPathState::Missing
        ) || (!matches!(grant_destination_state, TransactionPathState::New)
            && !matches!(grant_stage_state, TransactionPathState::New))
        {
            grant_valid = Err(format!(
                "staged plugin approvals for {} are missing or invalid",
                journal.plugin_id
            ));
        } else if validate_grant_transaction_file(
            if matches!(grant_destination_state, TransactionPathState::New) {
                grant_destination
            } else {
                grant_stage
            },
            staged_grant_sha256,
            recovered_manifest.as_ref().ok(),
        )
        .is_err()
        {
            grant_valid = Err(format!(
                "staged plugin approvals for {} failed validation",
                journal.plugin_id
            ));
        }
    }
    if invalid_reason.is_none() && grant_valid.is_err() {
        invalid_reason = grant_valid.err();
    }
    if invalid_reason.is_none()
        && !matches!(
            plugin_destination_state,
            TransactionPathState::New
                | TransactionPathState::Previous
                | TransactionPathState::Missing
        )
    {
        invalid_reason = Some("installed plugin destination is invalid".into());
    }
    if invalid_reason.is_none()
        && !matches!(
            plugin_stage_state,
            TransactionPathState::New | TransactionPathState::Missing
        )
    {
        invalid_reason = Some("staged plugin is invalid".into());
    }
    if invalid_reason.is_none()
        && !matches!(plugin_destination_state, TransactionPathState::New)
        && !matches!(plugin_stage_state, TransactionPathState::New)
    {
        invalid_reason = Some("new plugin state is missing".into());
    }

    if let Some(reason) = invalid_reason {
        rollback_plugin_transaction(directory, &journal).map_err(|rollback| {
            format!(
                "could not recover plugin transaction {}: {reason}; rollback failed: {rollback}",
                journal.generation
            )
        })?;
        reports.push(format!(
            "rolled back interrupted plugin transaction {}: {reason}",
            journal.generation
        ));
        return Ok(reports);
    }

    finish_plugin_transaction_recovery(directory, &journal)?;
    reports.push(format!(
        "completed interrupted plugin transaction {}",
        journal.generation
    ));
    Ok(reports)
}

fn finish_plugin_transaction_recovery(
    directory: &Path,
    journal: &PluginTransactionJournal,
) -> Result<(), String> {
    let paths = resolve_plugin_transaction(directory, journal)?;
    let plugin_destination_state = classify_directory_state(
        &paths.plugin_destination,
        journal.previous_plugin_sha256.as_deref(),
        &journal.staged_plugin_sha256,
    )?;
    if !matches!(plugin_destination_state, TransactionPathState::New) {
        if path_exists(&paths.plugin_destination)? {
            if path_exists(&paths.plugin_backup)? {
                remove_directory_path(&paths.plugin_destination)?;
            } else {
                fs::rename(&paths.plugin_destination, &paths.plugin_backup).map_err(|error| {
                    format!("could not preserve plugin while finishing recovery: {error}")
                })?;
                sync_plugin_rename(directory, &paths.transaction_directory)?;
            }
        }
        fs::rename(&paths.plugin_stage, &paths.plugin_destination)
            .map_err(|error| format!("could not finish plugin transaction recovery: {error}"))?;
        sync_plugin_rename(directory, &paths.transaction_directory)?;
    } else if path_exists(&paths.plugin_stage)? {
        remove_directory_path(&paths.plugin_stage)?;
    }

    if let (
        Some(grant_destination),
        Some(grant_stage),
        Some(grant_backup),
        Some(staged_grant_sha256),
    ) = (
        paths.grant_destination.as_deref(),
        paths.grant_stage.as_deref(),
        paths.grant_backup.as_deref(),
        journal.staged_grant_sha256.as_deref(),
    ) {
        let grant_destination_state = classify_file_state(
            grant_destination,
            journal.previous_grant_sha256.as_deref(),
            staged_grant_sha256,
        )?;
        if !matches!(grant_destination_state, TransactionPathState::New) {
            if path_exists(grant_destination)? {
                if path_exists(grant_backup)? {
                    remove_regular_file_if_present(grant_destination)?;
                } else {
                    fs::rename(grant_destination, grant_backup).map_err(|error| {
                        format!("could not preserve approvals while finishing recovery: {error}")
                    })?;
                    sync_plugin_rename(directory, &paths.transaction_directory)?;
                }
            }
            fs::rename(grant_stage, grant_destination)
                .map_err(|error| format!("could not finish approval recovery: {error}"))?;
            sync_plugin_rename(directory, &paths.transaction_directory)?;
        } else if path_exists(grant_stage)? {
            remove_regular_file_if_present(grant_stage)?;
        }
    }
    finalize_plugin_transaction(directory, journal)
}

fn sync_plugin_rename(directory: &Path, transaction_directory: &Path) -> Result<(), String> {
    sync_directory(directory)?;
    if path_exists(transaction_directory)? {
        sync_directory(transaction_directory)?;
    }
    Ok(())
}

fn completed_transaction_directory(
    directory: &Path,
    journal: &PluginTransactionJournal,
) -> Result<PathBuf, String> {
    validate_plugin_transaction_journal(journal)?;
    Ok(directory.join(format!(
        ".plugin-transaction-complete-{}",
        journal.generation
    )))
}

fn validate_recovery_plugin(
    engine: &Engine,
    paths: &ResolvedPluginTransaction,
    journal: &PluginTransactionJournal,
) -> Result<PluginManifest, String> {
    let destination_state = classify_directory_state(
        &paths.plugin_destination,
        journal.previous_plugin_sha256.as_deref(),
        &journal.staged_plugin_sha256,
    )?;
    let stage_state =
        classify_directory_state(&paths.plugin_stage, None, &journal.staged_plugin_sha256)?;
    let candidate = if matches!(destination_state, TransactionPathState::New) {
        Some(&paths.plugin_destination)
    } else if matches!(stage_state, TransactionPathState::New) {
        Some(&paths.plugin_stage)
    } else {
        None
    };
    let Some(candidate) = candidate else {
        return Err("no valid new plugin state is recoverable".into());
    };
    let plugin = load_plugin(engine, candidate, None)?;
    if plugin.manifest.id != journal.plugin_id {
        return Err("recovered plugin ID does not match the transaction".into());
    }
    read_storage_unrecovered(candidate)?;
    Ok(plugin.manifest)
}

fn validate_grant_transaction_file(
    path: &Path,
    expected_sha256: &str,
    manifest: Option<&PluginManifest>,
) -> Result<(), String> {
    ensure_file_hash(path, expected_sha256, "staged plugin approvals")?;
    let approvals = parse_plugin_approvals(path)?;
    if let Some(manifest) = manifest
        && !approvals.is_approved(manifest)?
    {
        return Err(format!(
            "staged plugin approvals do not authorize {}@{}",
            manifest.id, manifest.version
        ));
    }
    Ok(())
}

fn restore_plugin_from_transaction(
    paths: &ResolvedPluginTransaction,
    journal: &PluginTransactionJournal,
) -> Result<(), String> {
    if let Some(previous) = journal.previous_plugin_sha256.as_deref() {
        if path_exists(&paths.plugin_backup)? {
            ensure_directory_hash(&paths.plugin_backup, previous, "plugin backup")?;
            if path_exists(&paths.plugin_destination)? {
                if directory_matches_hash(&paths.plugin_destination, previous)? {
                    remove_directory_path(&paths.plugin_backup)?;
                } else {
                    remove_directory_path(&paths.plugin_destination)?;
                }
            }
            if path_exists(&paths.plugin_backup)? {
                fs::rename(&paths.plugin_backup, &paths.plugin_destination)
                    .map_err(|error| format!("could not restore installed plugin: {error}"))?;
            }
        } else {
            ensure_directory_hash(
                &paths.plugin_destination,
                previous,
                "original installed plugin",
            )?;
        }
    } else if path_exists(&paths.plugin_destination)? {
        ensure_directory_hash(
            &paths.plugin_destination,
            &journal.staged_plugin_sha256,
            "new installed plugin",
        )?;
        remove_directory_path(&paths.plugin_destination)?;
    }
    if path_exists(&paths.plugin_stage)? {
        remove_directory_path(&paths.plugin_stage)?;
    }
    Ok(())
}

fn restore_file_from_transaction(
    destination: &Path,
    stage: &Path,
    backup: &Path,
    previous_sha256: Option<&str>,
    staged_sha256: &str,
) -> Result<(), String> {
    if let Some(previous) = previous_sha256 {
        if path_exists(backup)? {
            ensure_file_hash(backup, previous, "plugin approval backup")?;
            if path_exists(destination)? {
                if file_matches_hash(destination, previous)? {
                    remove_regular_file_if_present(backup)?;
                } else {
                    remove_regular_file_if_present(destination)?;
                }
            }
            if path_exists(backup)? {
                fs::rename(backup, destination)
                    .map_err(|error| format!("could not restore plugin approvals: {error}"))?;
            }
        } else {
            ensure_file_hash(destination, previous, "original plugin approvals")?;
        }
    } else if path_exists(destination)? {
        ensure_file_hash(destination, staged_sha256, "new plugin approvals")?;
        remove_regular_file_if_present(destination)?;
    }
    remove_regular_file_if_present(stage)
}

fn write_plugin_transaction_journal(
    directory: &Path,
    journal: &PluginTransactionJournal,
) -> Result<(), String> {
    let mut bytes = serde_json::to_vec_pretty(journal)
        .map_err(|error| format!("could not encode plugin transaction journal: {error}"))?;
    bytes.push(b'\n');
    let destination = directory.join(PLUGIN_TRANSACTION_FILE);
    let temporary = directory.join(format!("{PLUGIN_TRANSACTION_FILE}.tmp"));
    let backup = directory.join(format!("{PLUGIN_TRANSACTION_FILE}.bak"));
    remove_regular_file_if_present(&temporary)?;
    if path_exists(&backup)? {
        remove_regular_file_if_present(&backup)?;
    }
    if let Err(error) = write_new_synced_file(&temporary, &bytes) {
        let cleanup = remove_regular_file_if_present(&temporary);
        return Err(match cleanup {
            Ok(()) => format!("could not stage plugin transaction journal: {error}"),
            Err(cleanup) => format!(
                "could not stage plugin transaction journal: {error}; cleanup also failed: {cleanup}"
            ),
        });
    }
    let had_destination = path_exists(&destination)?;
    if had_destination {
        fs::rename(&destination, &backup)
            .map_err(|error| format!("could not back up plugin transaction journal: {error}"))?;
    }
    if let Err(error) = fs::rename(&temporary, &destination) {
        if had_destination && path_exists(&backup)? && !path_exists(&destination)? {
            let _ = fs::rename(&backup, &destination);
        }
        let _ = remove_regular_file_if_present(&temporary);
        return Err(format!(
            "could not publish plugin transaction journal: {error}"
        ));
    }
    sync_directory(directory)?;
    if had_destination {
        remove_regular_file_if_present(&backup)?;
        sync_directory(directory)?;
    }
    Ok(())
}

fn read_plugin_transaction_journal(
    directory: &Path,
) -> Result<Option<(PluginTransactionJournal, Vec<String>)>, String> {
    let candidates = [
        directory.join(PLUGIN_TRANSACTION_FILE),
        directory.join(format!("{PLUGIN_TRANSACTION_FILE}.tmp")),
        directory.join(format!("{PLUGIN_TRANSACTION_FILE}.bak")),
    ];
    let mut selected: Option<PluginTransactionJournal> = None;
    let mut reports = Vec::new();
    for path in candidates {
        if !path_exists(&path)? {
            continue;
        }
        match read_plugin_transaction_journal_file(&path) {
            Ok(journal) => {
                if selected
                    .as_ref()
                    .is_none_or(|current| same_plugin_transaction(current, &journal))
                {
                    if selected.is_none() {
                        selected = Some(journal);
                    }
                } else {
                    return Err(format!(
                        "conflicting plugin transaction journals were found at {}",
                        path.display()
                    ));
                }
            }
            Err(error) => reports.push(error),
        }
    }
    match selected {
        Some(journal) => Ok(Some((journal, reports))),
        None if reports.is_empty() => Ok(None),
        None => Err(reports.join("; ")),
    }
}

fn read_plugin_transaction_journal_file(path: &Path) -> Result<PluginTransactionJournal, String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("could not inspect plugin transaction journal: {error}"))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(format!(
            "plugin transaction journal {} is not a regular file",
            path.display()
        ));
    }
    if metadata.len() > MAX_PLUGIN_TRANSACTION_BYTES {
        return Err(format!(
            "plugin transaction journal {} exceeds 64 KiB",
            path.display()
        ));
    }
    serde_json::from_slice(
        &fs::read(path)
            .map_err(|error| format!("could not read plugin transaction journal: {error}"))?,
    )
    .map_err(|error| {
        format!(
            "plugin transaction journal {} is invalid: {error}",
            path.display()
        )
    })
}

fn clear_plugin_transaction_journal(directory: &Path) -> Result<(), String> {
    for name in [
        PLUGIN_TRANSACTION_FILE.to_owned(),
        format!("{PLUGIN_TRANSACTION_FILE}.tmp"),
        format!("{PLUGIN_TRANSACTION_FILE}.bak"),
    ] {
        remove_regular_file_if_present(&directory.join(name))?;
    }
    sync_directory(directory)
}

fn validate_plugin_transaction_journal(journal: &PluginTransactionJournal) -> Result<(), String> {
    let generation = uuid::Uuid::parse_str(&journal.generation)
        .map_err(|_| "plugin transaction generation is invalid".to_owned())?
        .to_string();
    let transaction_directory = format!(".plugin-transaction-{generation}");
    let expected_prefix = format!("{transaction_directory}/");
    let grant_paths_present = [
        journal.grant_destination.as_ref(),
        journal.grant_stage.as_ref(),
        journal.grant_backup.as_ref(),
        journal.staged_grant_sha256.as_ref(),
    ]
    .into_iter()
    .all(|value| value.is_some());
    let grant_paths_absent = [
        journal.grant_destination.as_ref(),
        journal.grant_stage.as_ref(),
        journal.grant_backup.as_ref(),
        journal.staged_grant_sha256.as_ref(),
    ]
    .into_iter()
    .all(|value| value.is_none());
    if journal.format != PLUGIN_TRANSACTION_FORMAT
        || journal.operation != "plugin-install"
        || journal.transaction_directory != transaction_directory
        || journal.plugin_destination != journal.plugin_id
        || journal.plugin_stage != format!("{expected_prefix}plugin.stage")
        || journal.plugin_backup != format!("{expected_prefix}plugin.backup")
        || !valid_digest(&journal.staged_plugin_sha256)
        || journal
            .previous_plugin_sha256
            .as_deref()
            .is_some_and(|digest| !valid_digest(digest))
        || journal
            .previous_grant_sha256
            .as_deref()
            .is_some_and(|digest| !valid_digest(digest))
        || (grant_paths_absent && journal.previous_grant_sha256.is_some())
        || (grant_paths_present
            && journal.previous_grant_sha256.is_none()
            && journal.phase == PluginTransactionPhase::GrantBackedUp)
        || (!grant_paths_present && !grant_paths_absent)
        || journal
            .staged_grant_sha256
            .as_deref()
            .is_some_and(|digest| !valid_digest(digest))
        || journal
            .grant_destination
            .as_deref()
            .is_some_and(|path| path != PLUGIN_APPROVALS_FILE)
        || journal
            .grant_stage
            .as_deref()
            .is_some_and(|path| path != format!("{expected_prefix}grants.stage"))
        || journal
            .grant_backup
            .as_deref()
            .is_some_and(|path| path != format!("{expected_prefix}grants.backup"))
        || journal.plugin_id.is_empty()
        || !matches!(
            Path::new(&journal.plugin_id)
                .components()
                .collect::<Vec<_>>()
                .as_slice(),
            [std::path::Component::Normal(_)]
        )
    {
        return Err("plugin transaction journal is inconsistent".into());
    }
    Ok(())
}

fn resolve_plugin_transaction(
    directory: &Path,
    journal: &PluginTransactionJournal,
) -> Result<ResolvedPluginTransaction, String> {
    validate_plugin_transaction_journal(journal)?;
    Ok(ResolvedPluginTransaction {
        plugin_destination: directory.join(&journal.plugin_destination),
        plugin_stage: directory.join(&journal.plugin_stage),
        plugin_backup: directory.join(&journal.plugin_backup),
        transaction_directory: directory.join(&journal.transaction_directory),
        grant_destination: journal
            .grant_destination
            .as_deref()
            .map(|path| directory.join(path)),
        grant_stage: journal
            .grant_stage
            .as_deref()
            .map(|path| directory.join(path)),
        grant_backup: journal
            .grant_backup
            .as_deref()
            .map(|path| directory.join(path)),
    })
}

fn same_plugin_transaction(
    left: &PluginTransactionJournal,
    right: &PluginTransactionJournal,
) -> bool {
    left.format == right.format
        && left.operation == right.operation
        && left.generation == right.generation
        && left.plugin_id == right.plugin_id
        && left.transaction_directory == right.transaction_directory
        && left.plugin_destination == right.plugin_destination
        && left.plugin_stage == right.plugin_stage
        && left.plugin_backup == right.plugin_backup
        && left.previous_plugin_sha256 == right.previous_plugin_sha256
        && left.staged_plugin_sha256 == right.staged_plugin_sha256
        && left.grant_destination == right.grant_destination
        && left.grant_stage == right.grant_stage
        && left.grant_backup == right.grant_backup
        && left.previous_grant_sha256 == right.previous_grant_sha256
        && left.staged_grant_sha256 == right.staged_grant_sha256
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TransactionPathState {
    Missing,
    Previous,
    New,
    Invalid,
}

fn classify_directory_state(
    path: &Path,
    previous_sha256: Option<&str>,
    staged_sha256: &str,
) -> Result<TransactionPathState, String> {
    let Some(metadata) = path_metadata(path)? else {
        return Ok(TransactionPathState::Missing);
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Ok(TransactionPathState::Invalid);
    }
    let digest = sha256_directory(path, MAX_PLUGIN_TREE_BYTES)?;
    if digest == staged_sha256 {
        Ok(TransactionPathState::New)
    } else if previous_sha256 == Some(digest.as_str()) {
        Ok(TransactionPathState::Previous)
    } else {
        Ok(TransactionPathState::Invalid)
    }
}

fn classify_file_state(
    path: &Path,
    previous_sha256: Option<&str>,
    staged_sha256: &str,
) -> Result<TransactionPathState, String> {
    let Some(metadata) = path_metadata(path)? else {
        return Ok(TransactionPathState::Missing);
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Ok(TransactionPathState::Invalid);
    }
    let digest = sha256_file(path)?;
    if digest == staged_sha256 {
        Ok(TransactionPathState::New)
    } else if previous_sha256 == Some(digest.as_str()) {
        Ok(TransactionPathState::Previous)
    } else {
        Ok(TransactionPathState::Invalid)
    }
}

fn path_metadata(path: &Path) -> Result<Option<fs::Metadata>, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("could not inspect {}: {error}", path.display())),
    }
}

fn ensure_directory_hash(path: &Path, expected: &str, label: &str) -> Result<(), String> {
    if !directory_matches_hash(path, expected)? {
        return Err(format!(
            "{label} {} does not match the transaction journal",
            path.display()
        ));
    }
    Ok(())
}

fn directory_matches_hash(path: &Path, expected: &str) -> Result<bool, String> {
    let metadata = path_metadata(path)?;
    if metadata.is_none_or(|metadata| metadata.file_type().is_symlink() || !metadata.is_dir()) {
        return Ok(false);
    }
    Ok(sha256_directory(path, MAX_PLUGIN_TREE_BYTES)? == expected)
}

fn ensure_file_hash(path: &Path, expected: &str, label: &str) -> Result<(), String> {
    if !file_matches_hash(path, expected)? {
        return Err(format!(
            "{label} {} does not match the transaction journal",
            path.display()
        ));
    }
    Ok(())
}

fn file_matches_hash(path: &Path, expected: &str) -> Result<bool, String> {
    let metadata = path_metadata(path)?;
    if metadata.is_none_or(|metadata| metadata.file_type().is_symlink() || !metadata.is_file()) {
        return Ok(false);
    }
    Ok(sha256_file(path)? == expected)
}

fn remove_directory_path(path: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("could not inspect {}: {error}", path.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(format!("{} is not a directory", path.display()));
    }
    fs::remove_dir_all(path)
        .map_err(|error| format!("could not remove {}: {error}", path.display()))
}

fn valid_digest(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .chars()
            .all(|character| character.is_ascii_hexdigit())
}

fn cleanup_orphan_plugin_transactions(directory: &Path) -> Result<Vec<String>, String> {
    let mut entries = fs::read_dir(directory)
        .map_err(|error| {
            format!(
                "could not scan plugin directory {}: {error}",
                directory.display()
            )
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("could not scan plugin directory: {error}"))?;
    entries.sort_by_key(|entry| entry.file_name());
    let mut reports = Vec::new();
    for entry in entries {
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with(".plugin-transaction-") {
            continue;
        }
        let path = entry.path();
        let metadata = entry
            .file_type()
            .map_err(|error| format!("could not inspect {}: {error}", path.display()))?;
        if !metadata.is_dir() || metadata.is_symlink() {
            return Err(format!(
                "orphaned plugin transaction path {} is not a directory",
                path.display()
            ));
        }
        remove_directory_path(&path)?;
        reports.push(format!(
            "removed orphaned plugin transaction {}",
            path.display()
        ));
    }
    if !reports.is_empty() {
        sync_directory(directory)?;
    }
    Ok(reports)
}

fn cleanup_legacy_plugin_replacements(
    directory: &Path,
    mut reports: Vec<String>,
) -> Result<Vec<String>, String> {
    let mut entries = fs::read_dir(directory)
        .map_err(|error| {
            format!(
                "could not scan plugin directory {}: {error}",
                directory.display()
            )
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("could not scan plugin directory: {error}"))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let (plugin_id, is_backup) = if let Some((plugin_id, _)) = name
            .strip_prefix('.')
            .and_then(|name| name.rsplit_once("-backup-"))
        {
            (plugin_id.to_owned(), true)
        } else if let Some((plugin_id, _)) = name
            .strip_prefix('.')
            .and_then(|name| name.rsplit_once("-install-"))
        {
            (plugin_id.to_owned(), false)
        } else {
            continue;
        };
        let path = entry.path();
        let metadata = entry
            .file_type()
            .map_err(|error| format!("could not inspect {}: {error}", path.display()))?;
        if !metadata.is_dir() || metadata.is_symlink() {
            return Err(format!(
                "legacy plugin recovery path {} is not a directory",
                path.display()
            ));
        }
        let destination = directory.join(&plugin_id);
        if is_backup && !path_exists(&destination)? {
            fs::rename(&path, &destination).map_err(|error| {
                format!(
                    "could not restore legacy plugin backup {}: {error}",
                    path.display()
                )
            })?;
            reports.push(format!(
                "restored legacy plugin backup {} to {}",
                path.display(),
                destination.display()
            ));
        } else {
            remove_directory_path(&path)?;
            reports.push(format!(
                "removed obsolete plugin recovery path {}",
                path.display()
            ));
        }
    }
    if !reports.is_empty() {
        sync_directory(directory)?;
    }
    Ok(reports)
}

fn inject_plugin_transaction_fault(point: PluginTransactionFault) -> Result<(), TransactionError> {
    #[cfg(not(test))]
    {
        let _ = point;
        Ok(())
    }
    #[cfg(test)]
    {
        consume_test_fault(TestFault::Plugin(point))
    }
}

fn inject_file_replacement_fault(point: FileReplacementFault) -> Result<(), TransactionError> {
    #[cfg(not(test))]
    {
        let _ = point;
        Ok(())
    }
    #[cfg(test)]
    {
        let point = match point {
            FileReplacementFault::AfterBackupRename => FileTransactionFault::AfterBackupRename,
            FileReplacementFault::AfterStageRename => FileTransactionFault::AfterStageRename,
        };
        consume_test_fault(TestFault::File(point))
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TestFault {
    Plugin(PluginTransactionFault),
    File(FileTransactionFault),
}

#[cfg(test)]
thread_local! {
    static TEST_TRANSACTION_FAULT: Cell<Option<(TestFault, bool)>> = const { Cell::new(None) };
}

#[cfg(test)]
fn consume_test_fault(fault: TestFault) -> Result<(), TransactionError> {
    TEST_TRANSACTION_FAULT.with(|configured| {
        let Some((expected, simulated_crash)) = configured.get() else {
            return Ok(());
        };
        if expected != fault {
            return Ok(());
        }
        configured.set(None);
        let message = format!("fault injected at {fault:?}");
        if simulated_crash {
            Err(TransactionError::SimulatedCrash(message))
        } else {
            Err(TransactionError::Failure(message))
        }
    })
}

fn validate_manifest(manifest: &PluginManifest, directory: &Path) -> Result<(), String> {
    wsd_plugin_format::validate_plugin_manifest(manifest).map_err(|error| {
        format!(
            "plugin manifest {} is invalid: {error}",
            directory.display()
        )
    })?;
    Ok(())
}

fn plugin_engine() -> Result<Engine, String> {
    let mut config = Config::new();
    config.wasm_component_model(true);
    config.consume_fuel(true);
    config.epoch_interruption(true);
    Engine::new(&config).map_err(|error| error.to_string())
}

fn component_linker(
    engine: &Engine,
    interface: PluginInterfaceVersion,
) -> Result<Linker<PluginState>, ActionError> {
    let mut linker = Linker::new(engine);
    wasmtime_wasi::p2::add_to_linker_sync(&mut linker)
        .map_err(|error| ActionError::Host(error.to_string()))?;
    if interface == PluginInterfaceVersion::V0_2 {
        bindings_v2::Plugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)
            .map_err(|error| ActionError::Host(error.to_string()))?;
    }
    Ok(linker)
}

fn load_plugin(
    engine: &Engine,
    directory: &Path,
    approvals: Option<&PluginApprovalStore>,
) -> Result<InstalledPlugin, String> {
    let manifest_path = directory.join("plugin.toml");
    let metadata = fs::metadata(&manifest_path)
        .map_err(|error| format!("could not read {}: {error}", manifest_path.display()))?;
    if !metadata.is_file() {
        return Err(format!(
            "plugin manifest {} is not a file",
            manifest_path.display()
        ));
    }
    if metadata.len() > MAX_MANIFEST_BYTES {
        return Err(format!(
            "plugin manifest {} exceeds 1 MiB",
            manifest_path.display()
        ));
    }
    let manifest: PluginManifest = toml::from_str(
        &fs::read_to_string(&manifest_path)
            .map_err(|error| format!("could not read {}: {error}", manifest_path.display()))?,
    )
    .map_err(|error| {
        format!(
            "invalid plugin manifest {}: {error}",
            manifest_path.display()
        )
    })?;
    validate_manifest(&manifest, directory)?;
    let capabilities = wsd_plugin_format::parse_capabilities(&manifest.capabilities)
        .map_err(|error| format!("plugin {} is invalid: {error}", manifest.id))?;
    if let Some(approvals) = approvals
        && !capabilities.is_empty()
        && !approvals.is_approved(&manifest)?
    {
        return Err(format!(
            "plugin {} has unapproved capabilities; reinstall and review it again",
            manifest.id
        ));
    }
    let canonical_directory = fs::canonicalize(directory)
        .map_err(|error| format!("could not resolve {}: {error}", directory.display()))?;
    let component_path = canonical_component_path(&canonical_directory, &manifest.component)?;
    let metadata = fs::metadata(&component_path)
        .map_err(|error| format!("could not read {}: {error}", component_path.display()))?;
    if !metadata.is_file() {
        return Err(format!(
            "plugin component {} is not a file",
            component_path.display()
        ));
    }
    if metadata.len() > MAX_COMPONENT_BYTES {
        return Err(format!(
            "plugin component {} exceeds 16 MiB",
            component_path.display()
        ));
    }
    let component = Component::from_file(engine, &component_path)
        .map_err(|error| format!("invalid component {}: {error}", component_path.display()))?;
    let interface = detect_interface_version(engine, &component)?;
    Ok(InstalledPlugin {
        manifest,
        component,
        directory: canonical_directory,
        capabilities,
        interface,
    })
}

fn detect_interface_version(
    engine: &Engine,
    component: &Component,
) -> Result<PluginInterfaceVersion, String> {
    let v1 = component_linker(engine, PluginInterfaceVersion::V0_1)
        .and_then(|linker| {
            linker
                .instantiate_pre(component)
                .map_err(|error| ActionError::Host(error.to_string()))
                .and_then(|pre| {
                    bindings_v1::PluginPre::new(pre)
                        .map_err(|error| ActionError::Host(error.to_string()))
                })
                .map(|_| ())
        })
        .map_err(|error| error.to_string());
    if v1.is_ok() {
        return Ok(PluginInterfaceVersion::V0_1);
    }

    let v2 = component_linker(engine, PluginInterfaceVersion::V0_2)
        .and_then(|linker| {
            linker
                .instantiate_pre(component)
                .map_err(|error| ActionError::Host(error.to_string()))
                .and_then(|pre| {
                    bindings_v2::PluginPre::new(pre)
                        .map_err(|error| ActionError::Host(error.to_string()))
                })
                .map(|_| ())
        })
        .map_err(|error| error.to_string());
    if v2.is_ok() {
        return Ok(PluginInterfaceVersion::V0_2);
    }
    Err(format!(
        "component does not match wsd:plugin@0.1.0 or wsd:plugin@0.2.0 (0.1: {}; 0.2: {})",
        v1.expect_err("v1 validation failed"),
        v2.expect_err("v2 validation failed")
    ))
}

fn descriptor(plugin: &InstalledPlugin) -> PluginDescriptor {
    let manifest = &plugin.manifest;
    PluginDescriptor {
        id: manifest.id.clone(),
        name: manifest.name.clone(),
        version: manifest.version.clone(),
        capabilities: manifest.capabilities.clone(),
        status_interval_ms: manifest.status_interval_ms,
        interface_version: plugin.interface,
        actions: manifest
            .actions
            .iter()
            .map(|action| PluginActionDescriptor {
                id: action.id.clone(),
                name: action.name.clone(),
                description: action.description.clone(),
                settings_schema: action.settings_schema.clone(),
            })
            .collect(),
    }
}

fn safe_component_path(directory: &Path, component: &str) -> Result<PathBuf, String> {
    let relative = Path::new(component);
    if relative.is_absolute()
        || relative
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err("plugin component must stay inside its plugin directory".into());
    }
    Ok(directory.join(relative))
}

fn canonical_component_path(directory: &Path, component: &str) -> Result<PathBuf, String> {
    let path = safe_component_path(directory, component)?;
    let canonical = fs::canonicalize(&path).map_err(|error| {
        format!(
            "could not resolve plugin component {}: {error}",
            path.display()
        )
    })?;
    if !canonical.starts_with(directory) {
        return Err("plugin component resolves outside its plugin directory".into());
    }
    Ok(canonical)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_source() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join("plugins")
            .join("sample")
    }

    fn sample_package(directory: &Path) -> PathBuf {
        let package = directory.join("sample-0.1.0.wsd");
        wsd_plugin_format::package_directory(&sample_source(), &package, None).unwrap();
        package
    }

    fn sample_package_version(directory: &Path, version: &str, capabilities: &[&str]) -> PathBuf {
        let source = directory.join(format!("sample-source-{version}"));
        fs::create_dir(&source).unwrap();
        fs::copy(
            sample_source().join("plugin.wasm"),
            source.join("plugin.wasm"),
        )
        .unwrap();
        let capabilities = capabilities
            .iter()
            .map(|capability| format!(r#""{capability}""#))
            .collect::<Vec<_>>()
            .join(", ");
        let manifest = fs::read_to_string(sample_source().join("plugin.toml"))
            .unwrap()
            .replace("version = \"0.1.0\"", &format!("version = \"{version}\""))
            .replace(
                "capabilities = []",
                &format!("capabilities = [{capabilities}]"),
            );
        fs::write(source.join("plugin.toml"), manifest).unwrap();
        let package = directory.join(format!("sample-{version}.wsd"));
        wsd_plugin_format::package_directory(&source, &package, None).unwrap();
        package
    }

    fn set_test_transaction_fault(fault: TestFault, simulated_crash: bool) {
        TEST_TRANSACTION_FAULT.with(|configured| {
            assert!(configured.replace(Some((fault, simulated_crash))).is_none());
        });
    }

    fn assert_no_plugin_transaction_artifacts(directory: &Path) {
        assert!(!directory.join(PLUGIN_TRANSACTION_FILE).exists());
        assert!(
            !directory
                .join(format!("{PLUGIN_TRANSACTION_FILE}.tmp"))
                .exists()
        );
        assert!(
            !directory
                .join(format!("{PLUGIN_TRANSACTION_FILE}.bak"))
                .exists()
        );
        assert!(fs::read_dir(directory).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".plugin-transaction-")
        }));
    }

    fn install_sample(directory: &Path) -> PluginManager {
        let staging = tempfile::tempdir().unwrap();
        let package = sample_package(staging.path());
        PluginManager::install_package(&package, directory).unwrap();
        PluginManager::discover(directory).unwrap()
    }

    fn plugin_state(directory: &Path, capabilities: BTreeSet<PluginCapability>) -> PluginState {
        PluginState {
            limits: StoreLimitsBuilder::new().build(),
            wasi: WasiCtxBuilder::new().build(),
            table: ResourceTable::new(),
            plugin_id: "test".into(),
            directory: directory.to_path_buf(),
            capabilities,
            bridges: BridgeRegistry::default(),
            client: None,
            runtime: None,
            cancelled: Arc::new(AtomicBool::new(false)),
            deadline: Instant::now() + PLUGIN_CALL_TIMEOUT,
        }
    }

    fn wrong_v1_wat() -> &'static str {
        r#"
                (component
                    (core module $implementation
                        (type $two (func (param i32 i32) (result i32)))
                        (func $execute (type $two) (i32.const 0))
                        (func $status (result i32) (i32.const 0))
                        (export "execute" (func $execute))
                        (export "status" (func $status))
                    )
                    (core instance $instance (instantiate $implementation))
                    (type $execute-type
                        (func
                            (param "action-id" u32)
                            (param "settings-json" u32)
                            (result u32)
                        )
                    )
                    (type $status-type (func (result u32)))
                    (alias core export $instance "execute" (core func $execute-core))
                    (alias core export $instance "status" (core func $status-core))
                    (func $execute-export
                        (type $execute-type)
                        (canon lift (core func $execute-core))
                    )
                    (func $status-export
                        (type $status-type)
                        (canon lift (core func $status-core))
                    )
                    (export "execute" (func $execute-export))
                    (export "status" (func $status-export))
                )
            "#
    }

    fn wrong_v1_component(engine: &Engine) -> Component {
        Component::new(engine, wrong_v1_wat()).unwrap()
    }

    fn wrong_v2_wat() -> &'static str {
        r#"
                (component
                    (core module $implementation
                        (type $two (func (param i32 i32) (result i32)))
                        (type $four (func (param i32 i32 i32 i32) (result i32)))
                        (func $execute (type $two) (i32.const 0))
                        (func $status (type $two) (i32.const 0))
                        (func $options (type $four) (i32.const 0))
                        (export "execute" (func $execute))
                        (export "status" (func $status))
                        (export "options" (func $options))
                    )
                    (core instance $instance (instantiate $implementation))
                    (type $two-args
                        (func
                            (param "action-id" u32)
                            (param "settings-json" u32)
                            (result u32)
                        )
                    )
                    (type $four-args
                        (func
                            (param "action-id" u32)
                            (param "field" u32)
                            (param "settings-json" u32)
                            (param "query" u32)
                            (result u32)
                        )
                    )
                    (alias core export $instance "execute" (core func $execute-core))
                    (alias core export $instance "status" (core func $status-core))
                    (alias core export $instance "options" (core func $options-core))
                    (func $execute-export
                        (type $two-args)
                        (canon lift (core func $execute-core))
                    )
                    (func $status-export
                        (type $two-args)
                        (canon lift (core func $status-core))
                    )
                    (func $options-export
                        (type $four-args)
                        (canon lift (core func $options-core))
                    )
                    (export "execute" (func $execute-export))
                    (export "status" (func $status-export))
                    (export "options" (func $options-export))
                )
            "#
    }

    fn wrong_v2_component(engine: &Engine) -> Component {
        Component::new(engine, wrong_v2_wat()).unwrap()
    }

    #[test]
    fn manifest_rejects_escape_and_undeclared_capabilities() {
        assert!(safe_component_path(Path::new("plugin"), "../secret.wasm").is_err());
        let manifest = PluginManifest {
            id: "sample".into(),
            name: "Sample".into(),
            capabilities: vec!["net".into()],
            ..PluginManifest::default()
        };
        assert!(validate_manifest(&manifest, Path::new("plugin")).is_err());
    }

    #[test]
    fn component_signatures_are_validated_beyond_export_arity() {
        let engine = plugin_engine().unwrap();
        for component in [wrong_v1_component(&engine), wrong_v2_component(&engine)] {
            let error = detect_interface_version(&engine, &component)
                .expect_err("component with scalar signatures must be rejected");
            assert!(error.contains("does not match wsd:plugin"));
        }
    }

    #[test]
    fn package_inspection_rejects_incompatible_component_signatures() {
        let source = tempfile::tempdir().unwrap();
        fs::write(
            source.path().join("plugin.toml"),
            br#"id = "wrong"
name = "Wrong"
version = "0.1.0"
component = "plugin.wasm"
capabilities = []

[[actions]]
id = "echo"
name = "Echo"
description = "wrong signature"
settings_schema = {}
"#,
        )
        .unwrap();
        fs::write(source.path().join("plugin.wasm"), wrong_v1_wat()).unwrap();
        let package = source.path().join("wrong.wsd");
        wsd_plugin_format::package_directory(source.path(), &package, None).unwrap();

        let error = PluginManager::inspect_package(&package).unwrap_err();
        assert!(error.contains("does not match wsd:plugin"), "{error}");
    }

    #[test]
    fn status_queue_is_bounded_and_coalesces_old_requests() {
        let queue = PluginCommandQueue::default();
        let mut superseded = Vec::new();
        for index in 0..(MAX_QUEUED_STATUS_COMMANDS + 5) {
            superseded.extend(
                queue
                    .enqueue_status(PluginStatusJob {
                        request_id: format!("request-{index}"),
                        plugin_id: "plugin".into(),
                        action_id: format!("action-{index}"),
                        settings: Value::Null,
                    })
                    .unwrap(),
            );
        }
        assert_eq!(superseded.len(), 5);
        assert_eq!(superseded[0].request_id, "request-0");
        assert_eq!(superseded[4].request_id, "request-4");

        let duplicate = queue
            .enqueue_status(PluginStatusJob {
                request_id: "replacement".into(),
                plugin_id: "plugin".into(),
                action_id: format!("action-{}", MAX_QUEUED_STATUS_COMMANDS + 4),
                settings: Value::Null,
            })
            .unwrap();
        assert_eq!(duplicate.len(), 1);
        assert_eq!(
            duplicate[0].request_id,
            format!("request-{}", MAX_QUEUED_STATUS_COMMANDS + 4)
        );
        let state = queue
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(state.status.len(), MAX_QUEUED_STATUS_COMMANDS);
    }

    #[test]
    fn priority_work_interrupts_and_overtakes_queued_status() {
        let queue = Arc::new(PluginCommandQueue::default());
        for index in 0..MAX_QUEUED_STATUS_COMMANDS {
            queue
                .enqueue_status(PluginStatusJob {
                    request_id: format!("status-{index}"),
                    plugin_id: "plugin".into(),
                    action_id: format!("action-{index}"),
                    settings: Value::Null,
                })
                .unwrap();
        }
        let (started_sender, started_receiver) = mpsc::channel();
        let (finished_sender, finished_receiver) = mpsc::channel();
        let worker_queue = queue.clone();
        let worker = thread::spawn(move || {
            while let Some(queued) = worker_queue.dequeue() {
                match &queued.command {
                    PluginCommand::Status(_) => {
                        let _ = started_sender.send(());
                        while !queued.cancelled.load(Ordering::Acquire) {
                            thread::sleep(Duration::from_millis(2));
                        }
                    }
                    PluginCommand::Execute(job) => {
                        let _ = finished_sender.send(job.request_id.clone());
                    }
                    PluginCommand::Options(_) => {}
                }
                worker_queue.finish(&queued.cancelled);
            }
        });
        started_receiver
            .recv_timeout(Duration::from_secs(1))
            .unwrap();

        queue
            .enqueue_priority(PluginCommand::Execute(PluginJob {
                request_id: "execute".into(),
                requester: "test".into(),
                plugin_id: "plugin".into(),
                action_id: "action".into(),
                settings: Value::Null,
            }))
            .unwrap();
        assert_eq!(
            finished_receiver
                .recv_timeout(Duration::from_secs(1))
                .unwrap(),
            "execute"
        );
        queue.stop();
        worker.join().unwrap();
    }

    #[test]
    fn worker_shutdown_joins_and_delivers_queued_failures() {
        let directory = tempfile::tempdir().unwrap();
        let mut worker = PluginWorker::new(directory.path().to_path_buf()).unwrap();
        for index in 0..2 {
            worker
                .execute(PluginJob {
                    request_id: format!("request-{index}"),
                    requester: "test".into(),
                    plugin_id: "missing".into(),
                    action_id: "action".into(),
                    settings: Value::Null,
                })
                .unwrap();
        }
        worker.shutdown().unwrap();
        assert!(worker.thread.is_none());
        assert!(
            worker
                .execute(PluginJob {
                    request_id: "after-stop".into(),
                    requester: "test".into(),
                    plugin_id: "missing".into(),
                    action_id: "action".into(),
                    settings: Value::Null,
                })
                .is_err()
        );
        let finished = worker.poll();
        assert_eq!(finished.len(), 2);
        assert!(finished.iter().all(|result| result.result.is_err()));
    }

    #[test]
    fn oversized_manifests_are_rejected_before_parsing() {
        let temporary = tempfile::tempdir().unwrap();
        fs::write(
            temporary.path().join("plugin.toml"),
            "x".repeat(MAX_MANIFEST_BYTES as usize + 1),
        )
        .unwrap();
        let error = load_plugin(&plugin_engine().unwrap(), temporary.path(), None)
            .err()
            .unwrap();
        assert!(error.contains("exceeds 1 MiB"));
    }

    #[test]
    fn sample_component_executes_inside_the_sandbox() {
        let directory = tempfile::tempdir().unwrap();
        let manager = install_sample(directory.path());
        assert!(
            manager
                .descriptors()
                .iter()
                .any(|plugin| plugin.id == "sample")
        );
        assert_eq!(
            manager
                .execute("sample", "echo", &serde_json::json!({"hello": "world"}))
                .unwrap(),
            r#"sample-plugin: {"hello":"world"}"#
        );
        assert_eq!(
            manager
                .execute("sample", "status", &serde_json::json!({}))
                .unwrap(),
            "sample plugin ready"
        );
        assert_eq!(
            manager
                .status("sample", "echo", &serde_json::json!({}))
                .unwrap(),
            "sample plugin ready"
        );
    }

    #[test]
    fn wit_v1_component_remains_compatible() {
        let temporary = tempfile::tempdir().unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("plugin-v0.1");
        let package = temporary.path().join("sample-v1.wsd");
        wsd_plugin_format::package_directory(&fixture, &package, None).unwrap();
        PluginManager::install_package(&package, temporary.path()).unwrap();
        let manager = PluginManager::discover(temporary.path()).unwrap();
        assert_eq!(
            manager.descriptors()[0].interface_version,
            PluginInterfaceVersion::V0_1
        );
        assert_eq!(
            manager
                .execute("sample", "echo", &serde_json::json!({"legacy": true}))
                .unwrap(),
            r#"sample-plugin: {"legacy":true}"#
        );
        assert_eq!(
            manager
                .status("sample", "echo", &serde_json::json!({}))
                .unwrap(),
            "sample plugin ready"
        );
    }

    #[test]
    fn wit_v2_dynamic_options_are_limited_choices() {
        let directory = tempfile::tempdir().unwrap();
        let manager = install_sample(directory.path());
        let choices = manager
            .options("sample", "echo", "choice", &serde_json::json!({}), "a")
            .unwrap();
        assert_eq!(
            choices,
            vec![Choice::new("alpha", "Alpha"), Choice::new("beta", "Beta")]
        );
    }

    #[test]
    fn capability_approval_is_bound_to_version_and_hash() {
        let source = tempfile::tempdir().unwrap();
        let manifest = fs::read_to_string(sample_source().join("plugin.toml"))
            .unwrap()
            .replace("capabilities = []", "capabilities = [\"input\"]");
        fs::write(source.path().join("plugin.toml"), manifest).unwrap();
        fs::copy(
            sample_source().join("plugin.wasm"),
            source.path().join("plugin.wasm"),
        )
        .unwrap();
        let package = source.path().join("input.wsd");
        wsd_plugin_format::package_directory(source.path(), &package, None).unwrap();
        let destination = tempfile::tempdir().unwrap();
        assert!(
            PluginManager::install_package(&package, destination.path())
                .unwrap_err()
                .contains("explicit capability approval")
        );

        PluginManager::install_package_approved(&package, destination.path(), None).unwrap();
        assert!(PluginManager::discover(destination.path()).is_ok());

        let original: PluginManifest =
            toml::from_str(&fs::read_to_string(source.path().join("plugin.toml")).unwrap())
                .unwrap();
        let changed = PluginManifest {
            version: "0.1.1".into(),
            ..original.clone()
        };
        let grants = PluginApprovalStore::load(destination.path()).unwrap();
        assert!(!grants.is_approved(&changed).unwrap());
        let changed_capabilities = PluginManifest {
            capabilities: vec!["storage".into()],
            ..original
        };
        assert!(!grants.is_approved(&changed_capabilities).unwrap());
    }

    #[test]
    fn network_allowlist_rejects_other_hosts_ports_and_wildcards() {
        let temporary = tempfile::tempdir().unwrap();
        let state = plugin_state(
            temporary.path(),
            BTreeSet::from([PluginCapability::Network {
                host: "api.example.com".into(),
            }]),
        );
        assert!(
            state
                .require_network("https://api.example.com/v1/items")
                .is_ok()
        );
        for url in [
            "https://other.example.com/v1",
            "https://api.example.com:443/v1",
            "https://user@api.example.com/v1",
            "file://api.example.com/v1",
        ] {
            assert!(state.require_network(url).is_err(), "accepted {url}");
        }
        let mut response = Vec::new();
        assert!(
            append_limited_bytes(
                &mut response,
                &vec![b'x'; MAX_RESPONSE_BYTES + 1],
                MAX_RESPONSE_BYTES
            )
            .is_err()
        );
    }

    #[test]
    fn network_requests_are_aborted_when_the_call_is_cancelled() {
        use std::io::Read;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            let mut request = [0_u8; 1024];
            let _ = stream.read(&mut request);
            thread::sleep(Duration::from_millis(100));
        });
        let request = Client::new().get(format!("http://{address}/slow"));
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancel = cancelled.clone();
        let interrupter = thread::spawn(move || {
            thread::sleep(Duration::from_millis(25));
            cancel.store(true, Ordering::Release);
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let started = Instant::now();
        let error = runtime
            .block_on(cancellable_network_request(
                request,
                Duration::from_secs(5),
                cancelled,
            ))
            .unwrap_err();
        assert!(error.contains("cancelled"));
        assert!(started.elapsed() < Duration::from_millis(500));
        interrupter.join().unwrap();
        server.join().unwrap();
    }

    #[test]
    fn storage_is_per_plugin_json_and_bounded() {
        use bindings_v2::wsd::plugin::host_storage::Host as _;

        let temporary = tempfile::tempdir().unwrap();
        let mut state = plugin_state(
            temporary.path(),
            BTreeSet::from([PluginCapability::Storage]),
        );
        state.set("slide".into(), "42".into()).unwrap();
        assert_eq!(state.get("slide".into()), Some("42".into()));
        let values: BTreeMap<String, String> =
            serde_json::from_slice(&fs::read(temporary.path().join("storage.json")).unwrap())
                .unwrap();
        assert_eq!(values.get("slide").map(String::as_str), Some("42"));
        assert!(
            state
                .set("large".into(), "x".repeat(MAX_STORAGE_BYTES))
                .unwrap_err()
                .contains("64 KiB")
        );
    }

    #[test]
    fn ungranted_input_and_storage_imports_are_rejected_at_runtime() {
        use bindings_v2::wsd::plugin::host_input::Host as _;
        use bindings_v2::wsd::plugin::host_storage::Host as _;

        let temporary = tempfile::tempdir().unwrap();
        let mut state = plugin_state(temporary.path(), BTreeSet::new());
        assert!(
            state
                .send_keys("CTRL+C".into())
                .unwrap_err()
                .contains("input")
        );
        assert!(
            state
                .set("key".into(), "value".into())
                .unwrap_err()
                .contains("storage")
        );
        assert!(state.get("key".into()).is_none());
    }

    #[test]
    fn bridge_registry_is_unregistered_by_default() {
        use bindings_v2::wsd::plugin::host_bridge::Host as _;

        let temporary = tempfile::tempdir().unwrap();
        let mut state = plugin_state(
            temporary.path(),
            BTreeSet::from([PluginCapability::AppBridge {
                name: "example".into(),
            }]),
        );
        let error = state
            .call("example".into(), "status".into(), "{}".into())
            .unwrap_err();
        assert!(error.contains("unsupported"));
    }

    #[test]
    fn granted_bridge_call_reaches_registered_implementation() {
        use bindings_v2::wsd::plugin::host_bridge::Host as _;

        let temporary = tempfile::tempdir().unwrap();
        let mut state = plugin_state(
            temporary.path(),
            BTreeSet::from([PluginCapability::AppBridge {
                name: "powerpoint".into(),
            }]),
        );
        let registry = BridgeRegistry::default();
        let _handle = registry.register(
            "powerpoint",
            crate::bridges::powerpoint::mock::MockPowerPointBridge::new(4),
        );
        state.bridges = registry;

        let state_json = state
            .call("powerpoint".into(), "state".into(), "{}".into())
            .unwrap();
        assert_eq!(state_json, r#"{"running":false,"slide":0,"total":0}"#);
        state
            .call("powerpoint".into(), "start".into(), r#"{"from":3}"#.into())
            .unwrap();
        assert_eq!(
            state
                .call("powerpoint".into(), "state".into(), "{}".into())
                .unwrap(),
            r#"{"running":true,"slide":3,"total":4}"#
        );
    }

    #[test]
    fn sample_component_results_are_bounded() {
        let directory = tempfile::tempdir().unwrap();
        let manager = install_sample(directory.path());
        let settings = serde_json::json!({"text": "x".repeat(MAX_RESULT_BYTES)});
        let error = manager.execute("sample", "echo", &settings).unwrap_err();
        assert!(error.to_string().contains("exceeds 64 KiB"));
    }

    #[test]
    fn installs_and_validates_a_package_atomically() {
        let temporary = tempfile::tempdir().unwrap();
        let package = sample_package(temporary.path());
        let destination = tempfile::tempdir().unwrap();
        let installed = PluginManager::install_package(&package, destination.path()).unwrap();
        assert_eq!(installed.id, "sample");
        let manager = PluginManager::discover(destination.path()).unwrap();
        assert_eq!(
            manager
                .execute("sample", "echo", &serde_json::json!({"installed": true}))
                .unwrap(),
            r#"sample-plugin: {"installed":true}"#
        );
    }

    #[test]
    fn invalid_replacement_keeps_the_installed_plugin_and_ignores_recovery_folders() {
        let temporary = tempfile::tempdir().unwrap();
        let package = sample_package(temporary.path());
        let destination = tempfile::tempdir().unwrap();
        PluginManager::install_package(&package, destination.path()).unwrap();

        let invalid = tempfile::tempdir().unwrap();
        fs::write(
            invalid.path().join("plugin.toml"),
            fs::read(sample_source().join("plugin.toml")).unwrap(),
        )
        .unwrap();
        fs::write(invalid.path().join("plugin.wasm"), b"not a component").unwrap();
        let invalid_package = invalid.path().join("invalid.wsd");
        wsd_plugin_format::package_directory(invalid.path(), &invalid_package, None).unwrap();
        assert!(PluginManager::install_package(&invalid_package, destination.path()).is_err());

        let recovery = destination.path().join(".sample-install-interrupted");
        fs::create_dir(&recovery).unwrap();
        fs::write(recovery.join("plugin.toml"), "invalid").unwrap();
        let manager = PluginManager::discover(destination.path()).unwrap();
        assert_eq!(manager.descriptors().len(), 1);
        assert_eq!(
            manager
                .execute("sample", "status", &serde_json::json!({}))
                .unwrap(),
            "sample plugin ready"
        );
    }

    #[test]
    fn a_rejected_plugin_does_not_hide_the_valid_ones() {
        let temporary = tempfile::tempdir().unwrap();
        let package = sample_package(temporary.path());
        let destination = tempfile::tempdir().unwrap();
        PluginManager::install_package(&package, destination.path()).unwrap();
        let broken = destination.path().join("broken");
        fs::create_dir(&broken).unwrap();
        fs::write(
            broken.join("plugin.toml"),
            "id = \"broken\"\nname = \"Broken\"\ncapabilities = [\"net\"]\n",
        )
        .unwrap();

        let manager = PluginManager::discover(destination.path()).unwrap();
        let descriptors = manager.descriptors();
        assert_eq!(descriptors.len(), 1);
        assert_eq!(descriptors[0].id, "sample");
        assert_eq!(manager.rejected().len(), 1);
        assert!(manager.rejected()[0].contains("unsupported capability"));
    }

    #[test]
    fn existing_directory_plugins_remain_loadable() {
        let plugins = sample_source().parent().unwrap().to_path_buf();
        let manager = PluginManager::discover(&plugins).unwrap();
        assert!(
            manager
                .descriptors()
                .iter()
                .any(|plugin| plugin.id == "sample")
        );
    }

    #[test]
    fn confirmed_package_cannot_change_before_installation() {
        let source = sample_source();
        let fixture = tempfile::tempdir().unwrap();
        let original = fixture.path().join("sample.wsd");
        wsd_plugin_format::package_directory(&source, &original, None).unwrap();
        let digest = PluginManager::inspect_package(&original)
            .unwrap()
            .archive_sha256;

        let changed = fixture.path().join("changed");
        fs::create_dir(&changed).unwrap();
        fs::copy(source.join("plugin.toml"), changed.join("plugin.toml")).unwrap();
        fs::copy(source.join("plugin.wasm"), changed.join("plugin.wasm")).unwrap();
        let mut manifest = fs::read_to_string(changed.join("plugin.toml")).unwrap();
        manifest = manifest.replace("version = \"0.1.0\"", "version = \"0.1.1\"");
        fs::write(changed.join("plugin.toml"), manifest).unwrap();
        wsd_plugin_format::package_directory(&changed, &original, None).unwrap();

        let error =
            PluginManager::install_package_if_unchanged(&original, fixture.path(), Some(&digest))
                .unwrap_err();
        assert!(error.contains("changed after verification"));
    }

    #[test]
    fn corrupt_grants_reject_approved_update_without_touching_plugin() {
        let packages = tempfile::tempdir().unwrap();
        let old_package = sample_package_version(packages.path(), "0.1.0", &["input", "storage"]);
        let new_package = sample_package_version(packages.path(), "0.2.0", &["input", "storage"]);
        let destination = tempfile::tempdir().unwrap();
        PluginManager::install_package_approved(&old_package, destination.path(), None).unwrap();
        let plugin_manifest = destination.path().join("sample").join("plugin.toml");
        let old_plugin = fs::read(&plugin_manifest).unwrap();
        let grants_path = destination.path().join(PLUGIN_APPROVALS_FILE);
        fs::write(&grants_path, b"{invalid grants\n").unwrap();
        let corrupt_grants = fs::read(&grants_path).unwrap();
        let corrupt_hash = sha256_bytes(&corrupt_grants);

        let error = PluginManager::install_package_approved(&new_package, destination.path(), None)
            .unwrap_err();
        assert!(error.contains("invalid plugin approvals"), "{error}");
        assert_eq!(fs::read(plugin_manifest).unwrap(), old_plugin);
        assert_eq!(fs::read(&grants_path).unwrap(), corrupt_grants);
        assert_eq!(sha256_file(&grants_path).unwrap(), corrupt_hash);
        assert_no_plugin_transaction_artifacts(destination.path());
        assert!(
            PluginManager::discover(destination.path())
                .err()
                .expect("corrupt approvals must reject manager initialization")
                .contains("invalid plugin approvals")
        );
    }

    #[test]
    fn failed_transaction_rolls_back_plugin_and_grant_bytes() {
        let packages = tempfile::tempdir().unwrap();
        let old_package = sample_package_version(packages.path(), "0.1.0", &["input", "storage"]);
        let new_package = sample_package_version(packages.path(), "0.2.0", &["input", "storage"]);
        let destination = tempfile::tempdir().unwrap();
        PluginManager::install_package_approved(&old_package, destination.path(), None).unwrap();
        update_storage(
            &destination.path().join("sample"),
            "deck".into(),
            "preserved".into(),
        )
        .unwrap();
        let plugin_manifest = destination.path().join("sample").join("plugin.toml");
        let old_plugin = fs::read(&plugin_manifest).unwrap();
        let grants_path = destination.path().join(PLUGIN_APPROVALS_FILE);
        let old_grants = fs::read(&grants_path).unwrap();
        let old_grant_hash = sha256_bytes(&old_grants);
        set_test_transaction_fault(TestFault::Plugin(PluginTransactionFault::GrantStage), false);

        let error = PluginManager::install_package_approved(&new_package, destination.path(), None)
            .unwrap_err();
        assert!(error.contains("fault injected"), "{error}");
        assert_eq!(fs::read(plugin_manifest).unwrap(), old_plugin);
        assert_eq!(fs::read(&grants_path).unwrap(), old_grants);
        assert_eq!(sha256_file(&grants_path).unwrap(), old_grant_hash);
        assert_eq!(
            read_storage(&destination.path().join("sample"))
                .unwrap()
                .get("deck")
                .map(String::as_str),
            Some("preserved")
        );
        let manager = PluginManager::discover(destination.path()).unwrap();
        assert_eq!(manager.descriptors()[0].version, "0.1.0");
        assert_no_plugin_transaction_artifacts(destination.path());
    }

    #[test]
    fn interrupted_plugin_replacement_finishes_only_valid_new_state() {
        for fault in [
            PluginTransactionFault::PluginBackup,
            PluginTransactionFault::PluginStage,
            PluginTransactionFault::GrantBackup,
            PluginTransactionFault::GrantStage,
        ] {
            let packages = tempfile::tempdir().unwrap();
            let old_package =
                sample_package_version(packages.path(), "0.1.0", &["input", "storage"]);
            let new_package =
                sample_package_version(packages.path(), "0.2.0", &["input", "storage"]);
            let destination = tempfile::tempdir().unwrap();
            PluginManager::install_package_approved(&old_package, destination.path(), None)
                .unwrap();
            update_storage(
                &destination.path().join("sample"),
                "deck".into(),
                "preserved".into(),
            )
            .unwrap();
            set_test_transaction_fault(TestFault::Plugin(fault), true);

            let error =
                PluginManager::install_package_approved(&new_package, destination.path(), None)
                    .unwrap_err();
            assert!(error.contains("simulated crash"), "{error}");
            let manager = PluginManager::discover(destination.path()).unwrap();
            assert_eq!(manager.descriptors()[0].version, "0.2.0");
            assert!(
                manager
                    .rejected()
                    .iter()
                    .any(|message| message.contains("completed interrupted plugin transaction"))
            );
            assert_eq!(
                read_storage(&destination.path().join("sample"))
                    .unwrap()
                    .get("deck")
                    .map(String::as_str),
                Some("preserved")
            );
            let manifest: PluginManifest = toml::from_str(
                &fs::read_to_string(destination.path().join("sample").join("plugin.toml")).unwrap(),
            )
            .unwrap();
            assert!(
                PluginApprovalStore::load(destination.path())
                    .unwrap()
                    .is_approved(&manifest)
                    .unwrap()
            );
            assert_no_plugin_transaction_artifacts(destination.path());
        }
    }

    #[test]
    fn invalid_staged_grant_reverts_interrupted_plugin_transaction() {
        let packages = tempfile::tempdir().unwrap();
        let old_package = sample_package_version(packages.path(), "0.1.0", &["input", "storage"]);
        let new_package = sample_package_version(packages.path(), "0.2.0", &["input", "storage"]);
        let destination = tempfile::tempdir().unwrap();
        PluginManager::install_package_approved(&old_package, destination.path(), None).unwrap();
        let old_grants = fs::read(destination.path().join(PLUGIN_APPROVALS_FILE)).unwrap();
        set_test_transaction_fault(TestFault::Plugin(PluginTransactionFault::PluginStage), true);
        assert!(
            PluginManager::install_package_approved(&new_package, destination.path(), None)
                .unwrap_err()
                .contains("simulated crash")
        );
        let (journal, _) = read_plugin_transaction_journal(destination.path())
            .unwrap()
            .unwrap();
        let paths = resolve_plugin_transaction(destination.path(), &journal).unwrap();
        fs::write(paths.grant_stage.as_ref().unwrap(), b"{broken").unwrap();

        let manager = PluginManager::discover(destination.path()).unwrap();
        assert_eq!(manager.descriptors()[0].version, "0.1.0");
        assert!(
            manager
                .rejected()
                .iter()
                .any(|message| message.contains("rolled back interrupted plugin transaction"))
        );
        assert_eq!(
            fs::read(destination.path().join(PLUGIN_APPROVALS_FILE)).unwrap(),
            old_grants
        );
        assert_no_plugin_transaction_artifacts(destination.path());
    }

    #[test]
    fn storage_replacement_recovers_and_rolls_back_corrupt_stage() {
        let directory = tempfile::tempdir().unwrap();
        let package = sample_package(directory.path());
        let destination = tempfile::tempdir().unwrap();
        PluginManager::install_package(&package, destination.path()).unwrap();
        let plugin_directory = destination.path().join("sample");
        update_storage(&plugin_directory, "value".into(), "old".into()).unwrap();
        set_test_transaction_fault(
            TestFault::File(FileTransactionFault::AfterBackupRename),
            true,
        );
        assert!(
            update_storage(&plugin_directory, "value".into(), "new".into())
                .unwrap_err()
                .contains("fault injected")
        );

        let manager = PluginManager::discover(destination.path()).unwrap();
        assert_eq!(manager.rejected().len(), 1);
        assert_eq!(
            read_storage(&plugin_directory).unwrap().get("value"),
            Some(&"new".to_owned())
        );

        set_test_transaction_fault(
            TestFault::File(FileTransactionFault::AfterBackupRename),
            true,
        );
        assert!(
            update_storage(&plugin_directory, "value".into(), "broken".into())
                .unwrap_err()
                .contains("fault injected")
        );
        fs::write(plugin_directory.join("storage.json.tmp"), b"{broken").unwrap();
        let manager = PluginManager::discover(destination.path()).unwrap();
        assert_eq!(manager.rejected().len(), 1);
        assert!(manager.rejected()[0].contains("rolled back incomplete replacement"));
        assert_eq!(
            read_storage(&plugin_directory).unwrap().get("value"),
            Some(&"new".to_owned())
        );
        assert!(!plugin_directory.join("storage.json.bak").exists());
        assert!(!plugin_directory.join("storage.json.tmp").exists());
        assert!(!plugin_directory.join(".storage.json.replace.json").exists());

        set_test_transaction_fault(
            TestFault::File(FileTransactionFault::AfterStageRename),
            false,
        );
        assert!(
            update_storage(&plugin_directory, "value".into(), "failed".into())
                .unwrap_err()
                .contains("fault injected")
        );
        assert_eq!(
            read_storage(&plugin_directory).unwrap().get("value"),
            Some(&"new".to_owned())
        );
        assert!(!plugin_directory.join("storage.json.bak").exists());
        assert!(!plugin_directory.join("storage.json.tmp").exists());
        assert!(!plugin_directory.join(".storage.json.replace.json").exists());
    }

    #[test]
    fn stale_grant_and_storage_files_are_cleaned_and_reported() {
        let packages = tempfile::tempdir().unwrap();
        let package = sample_package_version(packages.path(), "0.1.0", &["input", "storage"]);
        let destination = tempfile::tempdir().unwrap();
        PluginManager::install_package_approved(&package, destination.path(), None).unwrap();
        let grant_path = destination.path().join(PLUGIN_APPROVALS_FILE);
        fs::copy(&grant_path, destination.path().join(".grants-old.backup")).unwrap();
        fs::write(destination.path().join(".grants-old.json"), b"{broken").unwrap();
        let plugin_directory = destination.path().join("sample");
        update_storage(&plugin_directory, "key".into(), "value".into()).unwrap();
        fs::copy(
            plugin_directory.join("storage.json"),
            plugin_directory.join("storage.json.bak"),
        )
        .unwrap();
        fs::write(plugin_directory.join("storage.json.tmp"), b"{broken").unwrap();

        let manager = PluginManager::discover(destination.path()).unwrap();
        assert_eq!(manager.descriptors().len(), 1);
        assert!(
            manager
                .rejected()
                .iter()
                .any(|message| message.contains("stale legacy backup"))
        );
        assert!(
            manager
                .rejected()
                .iter()
                .any(|message| message.contains("orphaned staged file"))
        );
        assert!(!destination.path().join(".grants-old.backup").exists());
        assert!(!destination.path().join(".grants-old.json").exists());
        assert!(!plugin_directory.join("storage.json.bak").exists());
        assert!(!plugin_directory.join("storage.json.tmp").exists());
    }

    #[test]
    fn repeated_approved_install_is_idempotent_and_preserves_storage() {
        let packages = tempfile::tempdir().unwrap();
        let initial_package =
            sample_package_version(packages.path(), "0.1.0", &["input", "storage"]);
        let update_package =
            sample_package_version(packages.path(), "0.2.0", &["input", "storage"]);
        let destination = tempfile::tempdir().unwrap();
        PluginManager::install_package_approved(&initial_package, destination.path(), None)
            .unwrap();
        update_storage(
            &destination.path().join("sample"),
            "deck".into(),
            "42".into(),
        )
        .unwrap();
        let grant_path = destination.path().join(PLUGIN_APPROVALS_FILE);
        PluginManager::install_package_approved(&update_package, destination.path(), None).unwrap();
        let grant_after_update = sha256_file(&grant_path).unwrap();

        for _ in 0..2 {
            PluginManager::install_package_approved(&update_package, destination.path(), None)
                .unwrap();
        }
        assert_eq!(sha256_file(&grant_path).unwrap(), grant_after_update);
        assert_eq!(
            read_storage(&destination.path().join("sample"))
                .unwrap()
                .get("deck"),
            Some(&"42".to_owned())
        );
        let manager = PluginManager::discover(destination.path()).unwrap();
        assert_eq!(manager.descriptors().len(), 1);
        assert_eq!(manager.descriptors()[0].version, "0.2.0");
        assert!(manager.rejected().is_empty());
        assert_no_plugin_transaction_artifacts(destination.path());
    }
}
