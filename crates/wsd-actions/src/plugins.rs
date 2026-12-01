use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use serde_json::Value;
use wasmtime::component::{Component, Linker, ResourceTable};
use wasmtime::{Config, Engine, Store, StoreLimits, StoreLimitsBuilder};
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};
pub use wsd_plugin_format::{
    PackageInfo, PluginAction, PluginManifest, SignatureStatus, VerifiedPackage,
};

mod bindings {
    wasmtime::component::bindgen!({
        world: "plugin",
        path: "wit/plugin.wit",
    });
}

use crate::executor::ActionError;

const MAX_COMPONENT_BYTES: u64 = 16 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_MEMORY_BYTES: usize = 32 * 1024 * 1024;
const MAX_FUEL: u64 = 20_000_000;
const MAX_RESULT_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginDescriptor {
    pub id: String,
    pub name: String,
    pub version: String,
    pub capabilities: Vec<String>,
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

struct InstalledPlugin {
    manifest: PluginManifest,
    component: Component,
}

struct PluginState {
    limits: StoreLimits,
    wasi: WasiCtx,
    table: ResourceTable,
}

impl WasiView for PluginState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

pub struct PluginManager {
    engine: Engine,
    plugins: BTreeMap<String, InstalledPlugin>,
    rejected: Vec<String>,
}

impl PluginManager {
    /// Loads every valid plugin in `directory`. Invalid or duplicate plugins are
    /// skipped and reported by [`Self::rejected`] instead of failing the whole set.
    pub fn discover(directory: &Path) -> Result<Self, String> {
        let engine = plugin_engine()?;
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
            let plugin = match load_plugin(&engine, &directory) {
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
        })
    }

    /// Reasons for plugins that were found but not loaded.
    #[must_use]
    pub fn rejected(&self) -> &[String] {
        &self.rejected
    }

    pub fn install(source: &Path, directory: &Path) -> Result<PluginDescriptor, String> {
        let engine = plugin_engine()?;
        let plugin = load_plugin(&engine, source)?;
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
        Component::new(&engine, verified.component)
            .map_err(|error| format!("invalid component in {}: {error}", package.display()))?;
        Ok(verified.info)
    }

    #[must_use]
    pub fn descriptors(&self) -> Vec<PluginDescriptor> {
        self.plugins
            .values()
            .map(|plugin| descriptor(&plugin.manifest))
            .collect()
    }

    pub fn execute(
        &self,
        plugin_id: &str,
        action_id: &str,
        settings: &Value,
    ) -> Result<String, ActionError> {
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
            },
        );
        store.limiter(|state| &mut state.limits);
        store
            .set_fuel(MAX_FUEL)
            .map_err(|error| ActionError::Host(error.to_string()))?;
        let mut linker = Linker::new(&self.engine);
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker)
            .map_err(|error| ActionError::Host(error.to_string()))?;
        let instance = bindings::Plugin::instantiate(&mut store, &plugin.component, &linker)
            .map_err(|error| ActionError::Host(error.to_string()))?;
        let settings = serde_json::to_string(settings)
            .map_err(|error| ActionError::Invalid(error.to_string()))?;
        let result = instance
            .call_execute(&mut store, action_id, &settings)
            .map_err(|error| ActionError::Host(error.to_string()))?;
        match result {
            Ok(message) if message.len() <= MAX_RESULT_BYTES => Ok(message),
            Ok(_) => Err(ActionError::Host("plugin result exceeds 64 KiB".into())),
            Err(error) if error.len() <= MAX_RESULT_BYTES => Err(ActionError::Host(error)),
            Err(_) => Err(ActionError::Host("plugin error exceeds 64 KiB".into())),
        }
    }
}

pub struct PluginWorker {
    commands: Option<mpsc::Sender<PluginJob>>,
    finished: mpsc::Receiver<PluginFinished>,
    thread: Option<JoinHandle<()>>,
    descriptors: Vec<PluginDescriptor>,
    rejected: Vec<String>,
}

impl PluginWorker {
    pub fn new(directory: PathBuf) -> Result<Self, String> {
        let (command_sender, commands) = mpsc::channel::<PluginJob>();
        let (finished_sender, finished) = mpsc::channel();
        let (startup_sender, startup_receiver) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("wsd-plugin-worker".into())
            .spawn(move || {
                let manager = match PluginManager::discover(&directory) {
                    Ok(manager) => {
                        let descriptors = manager.descriptors();
                        let _ = startup_sender.send(Ok((descriptors, manager.rejected().to_vec())));
                        manager
                    }
                    Err(error) => {
                        let _ = startup_sender.send(Err(error));
                        return;
                    }
                };
                for job in commands {
                    let result = manager
                        .execute(&job.plugin_id, &job.action_id, &job.settings)
                        .map_err(|error| error.to_string());
                    let _ = finished_sender.send(PluginFinished {
                        request_id: job.request_id,
                        requester: job.requester,
                        plugin_id: job.plugin_id,
                        result,
                    });
                }
            })
            .map_err(|error| error.to_string())?;
        let (descriptors, rejected) = startup_receiver
            .recv()
            .map_err(|error| error.to_string())??;
        Ok(Self {
            commands: Some(command_sender),
            finished,
            thread: Some(thread),
            descriptors,
            rejected,
        })
    }

    pub fn execute(&self, job: PluginJob) -> Result<(), String> {
        self.commands
            .as_ref()
            .ok_or_else(|| "plugin worker stopped".to_owned())?
            .send(job)
            .map_err(|_| "plugin worker stopped".to_owned())
    }

    #[must_use]
    pub fn poll(&self) -> Vec<PluginFinished> {
        self.finished.try_iter().collect()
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
}

impl Drop for PluginWorker {
    fn drop(&mut self) {
        drop(self.commands.take());
        let _ = self.thread.take();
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
    let descriptor = descriptor(manifest);
    fs::create_dir_all(directory)
        .map_err(|error| format!("could not create {}: {error}", directory.display()))?;
    let token = uuid::Uuid::new_v4();
    let staging = directory.join(format!(".{}-install-{token}", descriptor.id));
    let backup = directory.join(format!(".{}-backup-{token}", descriptor.id));
    fs::create_dir_all(&staging).map_err(|error| format!("could not stage plugin: {error}"))?;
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
        load_plugin(engine, &staging)?;
        let destination = directory.join(&descriptor.id);
        let had_previous = destination.exists();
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
    Ok(descriptor)
}

fn validate_manifest(manifest: &PluginManifest, directory: &Path) -> Result<(), String> {
    wsd_plugin_format::validate_plugin_manifest(manifest).map_err(|error| {
        format!(
            "plugin manifest {} is invalid: {error}",
            directory.display()
        )
    })?;
    let unsupported = manifest
        .capabilities
        .iter()
        .filter(|capability| !matches!(capability.as_str(), "none"))
        .collect::<Vec<_>>();
    if !unsupported.is_empty() {
        return Err(format!(
            "plugin {} requests unsupported capabilities: {}",
            manifest.id,
            unsupported
                .iter()
                .map(|capability| capability.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(())
}

fn plugin_engine() -> Result<Engine, String> {
    let mut config = Config::new();
    config.wasm_component_model(true);
    config.consume_fuel(true);
    Engine::new(&config).map_err(|error| error.to_string())
}

fn load_plugin(engine: &Engine, directory: &Path) -> Result<InstalledPlugin, String> {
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
    Ok(InstalledPlugin {
        manifest,
        component,
    })
}

fn descriptor(manifest: &PluginManifest) -> PluginDescriptor {
    PluginDescriptor {
        id: manifest.id.clone(),
        name: manifest.name.clone(),
        version: manifest.version.clone(),
        capabilities: manifest.capabilities.clone(),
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
    fn oversized_manifests_are_rejected_before_parsing() {
        let temporary = tempfile::tempdir().unwrap();
        fs::write(
            temporary.path().join("plugin.toml"),
            "x".repeat(MAX_MANIFEST_BYTES as usize + 1),
        )
        .unwrap();
        let error = load_plugin(&plugin_engine().unwrap(), temporary.path())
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
        assert!(manager.rejected()[0].contains("unsupported capabilities"));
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
