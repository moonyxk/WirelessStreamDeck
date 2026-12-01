use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock, mpsc};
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

pub trait AppBridge: Send + Sync {
    fn call(&self, method: &str, args_json: &str) -> Result<String, String>;
}

#[derive(Clone, Default)]
pub struct BridgeRegistry {
    bridges: Arc<RwLock<BTreeMap<String, Arc<dyn AppBridge>>>>,
}

impl BridgeRegistry {
    #[must_use]
    pub fn register(
        &self,
        name: impl Into<String>,
        bridge: impl AppBridge + 'static,
    ) -> BridgeHandle {
        let name = name.into();
        self.bridges
            .write()
            .expect("bridge registry lock is not poisoned")
            .insert(name.clone(), Arc::new(bridge));
        BridgeHandle {
            registry: self.clone(),
            name,
        }
    }

    fn call(&self, name: &str, method: &str, args_json: &str) -> Result<String, String> {
        let bridge = self
            .bridges
            .read()
            .expect("bridge registry lock is not poisoned")
            .get(name)
            .cloned()
            .ok_or_else(|| format!("application bridge {name:?} is unsupported"))?;
        bridge.call(method, args_json)
    }
}

pub struct BridgeHandle {
    registry: BridgeRegistry,
    name: String,
}

impl Drop for BridgeHandle {
    fn drop(&mut self) {
        self.registry
            .bridges
            .write()
            .expect("bridge registry lock is not poisoned")
            .remove(&self.name);
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
struct PluginApprovalRecord {
    plugin_id: String,
    version: String,
    capability_hash: String,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct PluginApprovalStore {
    format: u8,
    grants: BTreeMap<String, PluginApprovalRecord>,
}

impl PluginApprovalStore {
    fn load(directory: &Path) -> Result<Self, String> {
        let path = directory.join(PLUGIN_APPROVALS_FILE);
        let metadata = match fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => {
                return Err(format!(
                    "could not read plugin approvals {}: {error}",
                    path.display()
                ));
            }
        };
        if metadata.len() > MAX_MANIFEST_BYTES {
            return Err(format!("plugin approvals {} exceed 1 MiB", path.display()));
        }
        let contents = fs::read_to_string(&path).map_err(|error| {
            format!(
                "could not read plugin approvals {}: {error}",
                path.display()
            )
        })?;
        let store: Self = serde_json::from_str(&contents)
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

    fn is_approved(&self, manifest: &PluginManifest) -> Result<bool, String> {
        let record = approval_record(manifest)?;
        Ok(self.grants.get(&approval_key(&record)) == Some(&record))
    }

    fn grant_and_save(directory: &Path, manifest: &PluginManifest) -> Result<(), String> {
        fs::create_dir_all(directory)
            .map_err(|error| format!("could not create plugin directory: {error}"))?;
        let mut store = Self::load(directory)?;
        store.format = PLUGIN_APPROVALS_VERSION;
        let record = approval_record(manifest)?;
        store.grants.insert(approval_key(&record), record);
        save_plugin_approvals(directory, &store)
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

fn save_plugin_approvals(directory: &Path, approvals: &PluginApprovalStore) -> Result<(), String> {
    let mut bytes = serde_json::to_vec_pretty(approvals)
        .map_err(|error| format!("could not encode plugin approvals: {error}"))?;
    bytes.push(b'\n');
    let token = uuid::Uuid::new_v4();
    let temporary = directory.join(format!(".grants-{token}.json"));
    let destination = directory.join(PLUGIN_APPROVALS_FILE);
    fs::write(&temporary, bytes)
        .map_err(|error| format!("could not stage plugin approvals: {error}"))?;
    if destination.exists() {
        let backup = directory.join(format!(".grants-{token}.backup"));
        fs::rename(&destination, &backup)
            .map_err(|error| format!("could not back up plugin approvals: {error}"))?;
        if let Err(error) = fs::rename(&temporary, &destination) {
            let _ = fs::rename(&backup, &destination);
            return Err(format!("could not replace plugin approvals: {error}"));
        }
        fs::remove_file(&backup)
            .map_err(|error| format!("could not remove plugin approval backup: {error}"))?;
    } else {
        fs::rename(&temporary, &destination)
            .map_err(|error| format!("could not save plugin approvals: {error}"))?;
    }
    Ok(())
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
        let approvals = PluginApprovalStore::load(directory)?;
        let mut plugins = BTreeMap::new();
        let mut rejected = Vec::new();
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
        ensure_unprivileged_install(directory, &plugin.manifest)?;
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
            &plugin.manifest,
            &manifest_bytes,
            &plugin.manifest.component,
            &component_bytes,
            None,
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
        ensure_unprivileged_install(directory, &verified.manifest)?;
        install_validated(
            &engine,
            directory,
            &verified.manifest,
            &verified.plugin_toml,
            &verified.manifest.component,
            &verified.component,
            verified.icon.as_deref(),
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
        let descriptor = install_validated(
            &engine,
            directory,
            &verified.manifest,
            &verified.plugin_toml,
            &verified.manifest.component,
            &verified.component,
            verified.icon.as_deref(),
        )?;
        PluginApprovalStore::grant_and_save(directory, &verified.manifest)?;
        Ok(descriptor)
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
        let mut values = read_storage(&self.directory)?;
        values.insert(key, value);
        write_storage(&self.directory, &values)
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

fn read_storage(directory: &Path) -> Result<BTreeMap<String, String>, String> {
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
    serde_json::from_slice(&bytes)
        .map_err(|error| format!("plugin storage JSON is invalid: {error}"))
}

fn write_storage(directory: &Path, values: &BTreeMap<String, String>) -> Result<(), String> {
    let mut bytes =
        serde_json::to_vec(values).map_err(|error| format!("could not encode storage: {error}"))?;
    bytes.push(b'\n');
    if bytes.len() > MAX_STORAGE_BYTES {
        return Err("plugin storage exceeds 64 KiB".into());
    }
    let token = uuid::Uuid::new_v4();
    let temporary = directory.join(format!(".storage-{token}.json"));
    let destination = directory.join("storage.json");
    fs::write(&temporary, &bytes)
        .map_err(|error| format!("could not stage plugin storage: {error}"))?;
    if destination.exists() {
        let backup = directory.join(format!(".storage-{token}.backup"));
        fs::rename(&destination, &backup)
            .map_err(|error| format!("could not back up plugin storage: {error}"))?;
        if let Err(error) = fs::rename(&temporary, &destination) {
            let _ = fs::rename(&backup, &destination);
            return Err(format!("could not replace plugin storage: {error}"));
        }
        fs::remove_file(&backup)
            .map_err(|error| format!("could not remove plugin storage backup: {error}"))?;
    } else {
        fs::rename(&temporary, &destination)
            .map_err(|error| format!("could not save plugin storage: {error}"))?;
    }
    Ok(())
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

fn install_validated(
    engine: &Engine,
    directory: &Path,
    manifest: &PluginManifest,
    manifest_bytes: &[u8],
    component_name: &str,
    component_bytes: &[u8],
    icon: Option<&[u8]>,
) -> Result<PluginDescriptor, String> {
    fs::create_dir_all(directory)
        .map_err(|error| format!("could not create {}: {error}", directory.display()))?;
    let token = uuid::Uuid::new_v4();
    let staging = directory.join(format!(".{}-install-{token}", manifest.id));
    let backup = directory.join(format!(".{}-backup-{token}", manifest.id));
    fs::create_dir_all(&staging).map_err(|error| format!("could not stage plugin: {error}"))?;
    let mut installed_descriptor = None;
    let install_result = (|| {
        fs::write(staging.join("plugin.toml"), manifest_bytes)
            .map_err(|error| format!("could not stage plugin manifest: {error}"))?;
        let staged_component = safe_component_path(&staging, component_name)?;
        if let Some(parent) = staged_component.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("could not stage component directory: {error}"))?;
        }
        fs::write(&staged_component, component_bytes)
            .map_err(|error| format!("could not stage plugin component: {error}"))?;
        if let Some(icon) = icon {
            fs::write(staging.join("icon.png"), icon)
                .map_err(|error| format!("could not stage plugin icon: {error}"))?;
        }
        let staged_plugin = load_plugin(engine, &staging, None)?;
        let destination = directory.join(&manifest.id);
        let had_previous = destination.exists();
        if had_previous {
            let old_storage = destination.join("storage.json");
            match fs::symlink_metadata(&old_storage) {
                Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {
                    fs::copy(&old_storage, staging.join("storage.json"))
                        .map_err(|error| format!("could not preserve plugin storage: {error}"))?;
                }
                Ok(_) => return Err("installed plugin storage is not a regular file".into()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(format!("could not inspect plugin storage: {error}")),
            }
        }
        installed_descriptor = Some(descriptor(&staged_plugin));
        if had_previous {
            fs::rename(&destination, &backup)
                .map_err(|error| format!("could not back up installed plugin: {error}"))?;
        }
        if let Err(error) = fs::rename(&staging, &destination) {
            if had_previous && let Err(rollback) = fs::rename(&backup, &destination) {
                return Err(format!(
                    "could not install plugin: {error}; rollback also failed: {rollback}"
                ));
            }
            return Err(format!("could not install plugin: {error}"));
        }
        if had_previous {
            fs::remove_dir_all(&backup)
                .map_err(|error| format!("could not remove old plugin backup: {error}"))?;
        }
        Ok(())
    })();
    if let Err(install_error) = &install_result
        && let Err(cleanup) = fs::remove_dir_all(&staging)
        && staging.exists()
    {
        return Err(format!(
            "{install_error}; staging cleanup also failed: {cleanup}"
        ));
    }
    install_result?;
    installed_descriptor.ok_or_else(|| "plugin installation produced no descriptor".into())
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

fn ensure_unprivileged_install(directory: &Path, manifest: &PluginManifest) -> Result<(), String> {
    if wsd_plugin_format::parse_capabilities(&manifest.capabilities)?.is_empty() {
        return Ok(());
    }
    if PluginApprovalStore::load(directory)?.is_approved(manifest)? {
        return Ok(());
    }
    Err(format!(
        "plugin {} requires explicit capability approval",
        manifest.id
    ))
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
}
