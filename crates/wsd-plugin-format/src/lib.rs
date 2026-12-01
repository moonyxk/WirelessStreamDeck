//! Reader, writer and signature verifier for `.wsd` plugin packages.

use std::collections::BTreeSet;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use thiserror::Error;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub const PACKAGE_EXTENSION: &str = "wsd";
pub const PACKAGE_FORMAT_VERSION: u8 = 1;
pub const MAX_ARCHIVE_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_COMPONENT_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

const PACKAGE_MANIFEST: &str = "wsd-package.toml";
const PLUGIN_MANIFEST: &str = "plugin.toml";
const COMPONENT: &str = "plugin.wasm";
const ICON: &str = "icon.png";
const SIGNATURE: &str = "signature.json";
const MAX_SIGNATURE_BYTES: u64 = 64 * 1024;
const MAX_ICON_BYTES: u64 = 4 * 1024 * 1024;
const MAX_TOTAL_UNCOMPRESSED_BYTES: u64 = MAX_ARCHIVE_BYTES;

#[derive(Debug, Error)]
pub enum PackageError {
    #[error("could not read {path}: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not write {path}: {source}")]
    Write {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("ZIP operation failed: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("JSON is invalid: {0}")]
    Json(#[from] serde_json::Error),
    #[error("TOML is invalid: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("could not serialize TOML: {0}")]
    TomlSerialize(#[from] toml::ser::Error),
    #[error("archive exceeds the 20 MiB limit ({size} bytes)")]
    ArchiveTooLarge { size: u64 },
    #[error("archive entry {name:?} is too large ({size} bytes)")]
    EntryTooLarge { name: String, size: u64 },
    #[error("archive expands beyond 20 MiB")]
    ExpandedArchiveTooLarge,
    #[error("archive contains unsafe entry {0:?}")]
    UnsafeEntry(String),
    #[error("archive contains unexpected entry {0:?}")]
    UnexpectedEntry(String),
    #[error("archive contains duplicate entry {0:?}")]
    DuplicateEntry(String),
    #[error("archive is missing required entry {0:?}")]
    MissingEntry(&'static str),
    #[error("invalid package manifest: {0}")]
    InvalidPackageManifest(String),
    #[error("invalid plugin manifest: {0}")]
    InvalidPluginManifest(String),
    #[error("hash mismatch for {0}")]
    HashMismatch(&'static str),
    #[error("invalid Ed25519 public key: {0}")]
    PublicKey(String),
    #[error("invalid Ed25519 private key: {0}")]
    PrivateKey(String),
    #[error("signature.json is invalid: {0}")]
    InvalidSignature(String),
    #[error("Ed25519 signature does not match wsd-package.toml")]
    SignatureMismatch,
    #[error("icon.png must be a 256 x 256 PNG")]
    InvalidIcon,
    #[error("path does not end in .wsd")]
    InvalidExtension,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PackageManifest {
    pub format: u8,
    pub id: String,
    pub version: String,
    pub files: PackageFiles,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PackageFiles {
    #[serde(rename = "plugin.toml")]
    pub plugin_toml: String,
    #[serde(rename = "plugin.wasm")]
    pub plugin_wasm: String,
    #[serde(rename = "icon.png", skip_serializing_if = "Option::is_none")]
    pub icon_png: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub component: String,
    pub capabilities: Vec<String>,
    pub status_interval_ms: Option<u64>,
    pub actions: Vec<PluginAction>,
}

impl Default for PluginManifest {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            version: "0.0.0".into(),
            component: COMPONENT.into(),
            capabilities: Vec::new(),
            status_interval_ms: None,
            actions: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PluginCapability {
    Input,
    Storage,
    Network { host: String },
    AppBridge { name: String },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PluginAction {
    pub id: String,
    pub name: String,
    pub description: String,
    pub settings_schema: Value,
}

impl Default for PluginAction {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            description: String::new(),
            settings_schema: Value::Object(serde_json::Map::new()),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SignatureFile {
    key: String,
    sig: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignatureStatus {
    Official,
    Foreign { public_key: String },
    Unsigned,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub capabilities: Vec<String>,
    pub capability_hash: String,
    pub status_interval_ms: Option<u64>,
    pub signature: SignatureStatus,
    pub has_icon: bool,
    pub archive_sha256: String,
}

#[derive(Clone, Debug)]
pub struct VerifiedPackage {
    pub info: PackageInfo,
    pub package_toml: Vec<u8>,
    pub plugin_toml: Vec<u8>,
    pub component: Vec<u8>,
    pub icon: Option<Vec<u8>>,
    pub manifest: PluginManifest,
}

/// Reads and verifies a `.wsd` file. A trusted-key list may contain multiple
/// keys to support publisher key rotation.
pub fn verify_package(
    path: &Path,
    trusted_public_keys: &[VerifyingKey],
) -> Result<VerifiedPackage, PackageError> {
    validate_extension(path)?;
    let file = fs::File::open(path).map_err(|source| PackageError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    let metadata = file.metadata().map_err(|source| PackageError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    if metadata.len() > MAX_ARCHIVE_BYTES {
        return Err(PackageError::ArchiveTooLarge {
            size: metadata.len(),
        });
    }
    let mut bytes = Vec::with_capacity(metadata.len().min(MAX_ARCHIVE_BYTES) as usize);
    file.take(MAX_ARCHIVE_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|source| PackageError::Read {
            path: path.to_path_buf(),
            source,
        })?;
    if bytes.len() as u64 > MAX_ARCHIVE_BYTES {
        return Err(PackageError::ArchiveTooLarge {
            size: bytes.len() as u64,
        });
    }
    verify_bytes(&bytes, trusted_public_keys)
}

/// Verifies an in-memory `.wsd` archive.
pub fn verify_bytes(
    bytes: &[u8],
    trusted_public_keys: &[VerifyingKey],
) -> Result<VerifiedPackage, PackageError> {
    if bytes.len() as u64 > MAX_ARCHIVE_BYTES {
        return Err(PackageError::ArchiveTooLarge {
            size: bytes.len() as u64,
        });
    }

    let mut archive = ZipArchive::new(Cursor::new(bytes))?;
    let mut seen = BTreeSet::new();
    let mut package_toml = None;
    let mut plugin_toml = None;
    let mut component = None;
    let mut icon = None;
    let mut signature = None;
    let mut total_uncompressed = 0_u64;

    for index in 0..archive.len() {
        let mut file = archive.by_index(index)?;
        let name = file.name()?.into_owned();
        if file.enclosed_name().is_none() || name.contains('\\') || is_zip_symlink(file.unix_mode())
        {
            return Err(PackageError::UnsafeEntry(name));
        }
        if !matches!(
            name.as_str(),
            PACKAGE_MANIFEST | PLUGIN_MANIFEST | COMPONENT | ICON | SIGNATURE
        ) {
            return Err(PackageError::UnexpectedEntry(name));
        }
        if !seen.insert(name.clone()) {
            return Err(PackageError::DuplicateEntry(name));
        }
        if file.is_dir() {
            return Err(PackageError::UnsafeEntry(name));
        }

        let limit = match name.as_str() {
            PACKAGE_MANIFEST | PLUGIN_MANIFEST => MAX_MANIFEST_BYTES,
            COMPONENT => MAX_COMPONENT_BYTES,
            ICON => MAX_ICON_BYTES,
            SIGNATURE => MAX_SIGNATURE_BYTES,
            _ => unreachable!("entry name was checked above"),
        };
        if file.size() > limit {
            return Err(PackageError::EntryTooLarge {
                name,
                size: file.size(),
            });
        }
        total_uncompressed = total_uncompressed.saturating_add(file.size());
        if total_uncompressed > MAX_TOTAL_UNCOMPRESSED_BYTES {
            return Err(PackageError::ExpandedArchiveTooLarge);
        }
        let mut contents = Vec::with_capacity(file.size().min(limit) as usize);
        file.by_ref()
            .take(limit.saturating_add(1))
            .read_to_end(&mut contents)
            .map_err(|error| PackageError::Read {
                path: PathBuf::from(&name),
                source: error,
            })?;
        if contents.len() as u64 > limit {
            return Err(PackageError::EntryTooLarge {
                name,
                size: contents.len() as u64,
            });
        }
        match name.as_str() {
            PACKAGE_MANIFEST => package_toml = Some(contents),
            PLUGIN_MANIFEST => plugin_toml = Some(contents),
            COMPONENT => component = Some(contents),
            ICON => icon = Some(contents),
            SIGNATURE => signature = Some(contents),
            _ => unreachable!("entry name was checked above"),
        }
    }

    let package_toml = package_toml.ok_or(PackageError::MissingEntry(PACKAGE_MANIFEST))?;
    let plugin_toml = plugin_toml.ok_or(PackageError::MissingEntry(PLUGIN_MANIFEST))?;
    let component = component.ok_or(PackageError::MissingEntry(COMPONENT))?;
    let package_manifest: PackageManifest = toml::from_slice(&package_toml)
        .map_err(|error| PackageError::InvalidPackageManifest(error.to_string()))?;
    let manifest: PluginManifest = toml::from_str(
        std::str::from_utf8(&plugin_toml)
            .map_err(|error| PackageError::InvalidPluginManifest(error.to_string()))?,
    )
    .map_err(|error| PackageError::InvalidPluginManifest(error.to_string()))?;

    validate_package_manifest(&package_manifest)?;
    validate_plugin_manifest(&manifest).map_err(PackageError::InvalidPluginManifest)?;
    if package_manifest.id != manifest.id
        || package_manifest.version != manifest.version
        || manifest.component != COMPONENT
    {
        return Err(PackageError::InvalidPackageManifest(
            "wsd-package.toml and plugin.toml identity do not match".into(),
        ));
    }
    verify_hash(
        PLUGIN_MANIFEST,
        &plugin_toml,
        &package_manifest.files.plugin_toml,
    )?;
    verify_hash(COMPONENT, &component, &package_manifest.files.plugin_wasm)?;
    match (&icon, &package_manifest.files.icon_png) {
        (Some(icon_bytes), Some(expected)) => {
            verify_hash(ICON, icon_bytes, expected)?;
            validate_icon(icon_bytes)?;
        }
        (None, None) => {}
        (Some(_), None) => {
            return Err(PackageError::InvalidPackageManifest(
                "icon.png has no recorded hash".into(),
            ));
        }
        (None, Some(_)) => {
            return Err(PackageError::MissingEntry(ICON));
        }
    }

    let signature = match signature {
        Some(bytes) => verify_signature(&package_toml, &bytes, trusted_public_keys)?,
        None => SignatureStatus::Unsigned,
    };
    Ok(VerifiedPackage {
        info: PackageInfo {
            id: manifest.id.clone(),
            name: manifest.name.clone(),
            version: manifest.version.clone(),
            capabilities: manifest.capabilities.clone(),
            capability_hash: capability_hash(&manifest.capabilities)
                .map_err(PackageError::InvalidPluginManifest)?,
            status_interval_ms: manifest.status_interval_ms,
            signature,
            has_icon: icon.is_some(),
            archive_sha256: sha256_hex(bytes),
        },
        package_toml,
        plugin_toml,
        component,
        icon,
        manifest,
    })
}

/// Builds an unsigned or signed `.wsd` from a plugin project directory.
pub fn package_directory(
    source: &Path,
    output: &Path,
    signing_key: Option<&SigningKey>,
) -> Result<PackageInfo, PackageError> {
    validate_extension(output)?;
    let plugin_toml = read_limited(
        &source.join(PLUGIN_MANIFEST),
        MAX_MANIFEST_BYTES,
        "plugin.toml",
    )?;
    let manifest: PluginManifest = toml::from_str(
        std::str::from_utf8(&plugin_toml)
            .map_err(|error| PackageError::InvalidPluginManifest(error.to_string()))?,
    )
    .map_err(|error| PackageError::InvalidPluginManifest(error.to_string()))?;
    validate_plugin_manifest(&manifest).map_err(PackageError::InvalidPluginManifest)?;
    if manifest.component != COMPONENT {
        return Err(PackageError::InvalidPluginManifest(format!(
            "component must be {COMPONENT}"
        )));
    }
    let component = read_limited(&source.join(COMPONENT), MAX_COMPONENT_BYTES, COMPONENT)?;
    let icon_path = source.join(ICON);
    let icon = match fs::symlink_metadata(&icon_path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(PackageError::UnsafeEntry(ICON.into()));
        }
        Ok(_) => Some(read_limited(&icon_path, MAX_ICON_BYTES, ICON)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(PackageError::Read {
                path: icon_path,
                source: error,
            });
        }
    };
    if let Some(icon) = icon.as_deref() {
        validate_icon(icon)?;
    }

    let package_manifest = PackageManifest {
        format: PACKAGE_FORMAT_VERSION,
        id: manifest.id.clone(),
        version: manifest.version.clone(),
        files: PackageFiles {
            plugin_toml: sha256_hex(&plugin_toml),
            plugin_wasm: sha256_hex(&component),
            icon_png: icon.as_deref().map(sha256_hex),
        },
    };
    validate_package_manifest(&package_manifest)?;
    let package_toml = toml::to_string_pretty(&package_manifest)?;
    let signature = signing_key.map(|key| signature_file(key, package_toml.as_bytes()));
    let bytes = write_archive(
        package_toml.as_bytes(),
        &plugin_toml,
        &component,
        icon.as_deref(),
        signature.as_deref(),
    )?;
    fs::write(output, &bytes).map_err(|source| PackageError::Write {
        path: output.to_path_buf(),
        source,
    })?;
    verify_bytes(
        &bytes,
        signing_key
            .map(|key| vec![key.verifying_key()])
            .as_deref()
            .unwrap_or(&[]),
    )
    .map(|package| package.info)
}

/// Adds a signature to an existing package. When `output` is `None`, the
/// package is replaced in place.
pub fn sign_package(
    input: &Path,
    output: Option<&Path>,
    signing_key: &SigningKey,
) -> Result<PackageInfo, PackageError> {
    let output = output.unwrap_or(input);
    validate_extension(output)?;
    let package = verify_package(input, &[])?;
    let signature = signature_file(signing_key, &package.package_toml);
    let bytes = write_archive(
        &package.package_toml,
        &package.plugin_toml,
        &package.component,
        package.icon.as_deref(),
        Some(&signature),
    )?;
    fs::write(output, &bytes).map_err(|source| PackageError::Write {
        path: output.to_path_buf(),
        source,
    })?;
    verify_bytes(&bytes, &[signing_key.verifying_key()]).map(|package| package.info)
}

pub fn validate_plugin_manifest(manifest: &PluginManifest) -> Result<(), String> {
    if manifest.id.is_empty() || manifest.name.trim().is_empty() || !valid_identifier(&manifest.id)
    {
        return Err("plugin ID or name is invalid".into());
    }
    semver::Version::parse(&manifest.version)
        .map_err(|error| format!("version is not valid SemVer: {error}"))?;
    if manifest.component != COMPONENT {
        return Err(format!("component must be {COMPONENT}"));
    }
    parse_capabilities(&manifest.capabilities)?;
    if manifest
        .status_interval_ms
        .is_some_and(|interval| interval < 500)
    {
        return Err("status_interval_ms must be at least 500".into());
    }
    let mut action_ids = BTreeSet::new();
    for action in &manifest.actions {
        if action.name.trim().is_empty()
            || !valid_identifier(&action.id)
            || !action_ids.insert(action.id.as_str())
        {
            return Err(format!(
                "plugin action {:?} is invalid or duplicated",
                action.id
            ));
        }
    }
    Ok(())
}

/// Parses the supported capability syntax. `"none"` is accepted only on its
/// own and is canonicalized to the same empty set as `capabilities = []`.
pub fn parse_capabilities(capabilities: &[String]) -> Result<BTreeSet<PluginCapability>, String> {
    if capabilities.iter().any(|capability| capability == "none") {
        if capabilities.len() != 1 {
            return Err("\"none\" cannot be combined with other capabilities".into());
        }
        return Ok(BTreeSet::new());
    }
    let mut parsed = BTreeSet::new();
    for capability in capabilities {
        let value = match capability.as_str() {
            "input" => PluginCapability::Input,
            "storage" => PluginCapability::Storage,
            value if value.starts_with("net:") => PluginCapability::Network {
                host: parse_network_host(
                    value
                        .strip_prefix("net:")
                        .expect("the prefix was checked above"),
                )?,
            },
            value if value.starts_with("app-bridge:") => PluginCapability::AppBridge {
                name: parse_bridge_name(
                    value
                        .strip_prefix("app-bridge:")
                        .expect("the prefix was checked above"),
                )?,
            },
            _ => return Err(format!("unsupported capability {capability:?}")),
        };
        if !parsed.insert(value) {
            return Err(format!("duplicated capability {capability:?}"));
        }
    }
    Ok(parsed)
}

/// Stable digest of the canonical capability set used for installation grants.
pub fn capability_hash(capabilities: &[String]) -> Result<String, String> {
    let parsed = parse_capabilities(capabilities)?;
    let canonical = parsed
        .into_iter()
        .map(|capability| match capability {
            PluginCapability::Input => "input".to_owned(),
            PluginCapability::Storage => "storage".to_owned(),
            PluginCapability::Network { host } => format!("net:{host}"),
            PluginCapability::AppBridge { name } => format!("app-bridge:{name}"),
        })
        .collect::<Vec<_>>()
        .join("\0");
    Ok(sha256_hex(canonical.as_bytes()))
}

fn parse_network_host(host: &str) -> Result<String, String> {
    if host.is_empty()
        || host == "*"
        || host.contains('*')
        || host.contains(':')
        || host.contains('/')
        || host.contains('\\')
        || host.contains('@')
        || host.contains('?')
        || host.contains('#')
        || host.trim() != host
        || host != host.to_ascii_lowercase()
        || host.ends_with('.')
    {
        return Err(format!(
            "net capability {host:?} must be one lowercase host without a scheme, port, path or wildcard"
        ));
    }
    let parsed =
        url::Host::parse(host).map_err(|_| format!("net capability host {host:?} is invalid"))?;
    match parsed {
        url::Host::Domain(domain) if !valid_domain(&domain) => {
            return Err(format!("net capability host {host:?} is invalid"));
        }
        url::Host::Ipv6(_) => {
            return Err(format!("net capability host {host:?} is invalid"));
        }
        _ => {}
    }
    Ok(host.to_owned())
}

fn parse_bridge_name(name: &str) -> Result<String, String> {
    if !valid_identifier(name)
        || name != name.to_ascii_lowercase()
        || name
            .as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_digit())
    {
        return Err(format!(
            "app bridge name {name:?} must be a lowercase identifier"
        ));
    }
    Ok(name.to_owned())
}

fn valid_domain(domain: &str) -> bool {
    domain.len() <= 253
        && !domain.is_empty()
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        })
}

pub fn validate_package_id(id: &str) -> bool {
    valid_identifier(id)
}

/// Decodes one or more publisher keys from whitespace, comma or semicolon
/// separated base64 (or raw 32-byte hex) values.
pub fn parse_public_keys(input: &str) -> Result<Vec<VerifyingKey>, PackageError> {
    let mut keys = Vec::new();
    for token in input
        .split(|character: char| character.is_whitespace() || matches!(character, ',' | ';'))
        .filter(|token| !token.is_empty())
    {
        let bytes = decode_key_bytes(token).map_err(PackageError::PublicKey)?;
        let public = VerifyingKey::from_bytes(
            &bytes
                .try_into()
                .map_err(|_| PackageError::PublicKey("expected 32 bytes".into()))?,
        )
        .map_err(|error| PackageError::PublicKey(error.to_string()))?;
        if !keys.contains(&public) {
            keys.push(public);
        }
    }
    Ok(keys)
}

pub fn encode_public_key(key: VerifyingKey) -> String {
    STANDARD.encode(key.to_bytes())
}

pub fn encode_private_key(key: &SigningKey) -> String {
    STANDARD.encode(key.to_bytes())
}

pub fn parse_signing_key(input: &str) -> Result<SigningKey, PackageError> {
    let bytes = decode_key_bytes(input.trim()).map_err(PackageError::PrivateKey)?;
    let bytes: [u8; 32] = bytes
        .try_into()
        .map_err(|_| PackageError::PrivateKey("expected 32 bytes".into()))?;
    Ok(SigningKey::from_bytes(&bytes))
}

fn decode_key_bytes(input: &str) -> Result<Vec<u8>, String> {
    if input.len() == 64 && input.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return (0..input.len())
            .step_by(2)
            .map(|index| {
                u8::from_str_radix(&input[index..index + 2], 16).map_err(|error| error.to_string())
            })
            .collect();
    }
    STANDARD.decode(input).map_err(|error| error.to_string())
}

fn validate_package_manifest(manifest: &PackageManifest) -> Result<(), PackageError> {
    if manifest.format != PACKAGE_FORMAT_VERSION {
        return Err(PackageError::InvalidPackageManifest(format!(
            "unsupported format {}",
            manifest.format
        )));
    }
    if !valid_identifier(&manifest.id) {
        return Err(PackageError::InvalidPackageManifest(
            "plugin ID is invalid".into(),
        ));
    }
    semver::Version::parse(&manifest.version)
        .map_err(|error| PackageError::InvalidPackageManifest(error.to_string()))?;
    validate_hash(&manifest.files.plugin_toml)?;
    validate_hash(&manifest.files.plugin_wasm)?;
    if let Some(icon) = manifest.files.icon_png.as_deref() {
        validate_hash(icon)?;
    }
    Ok(())
}

fn validate_hash(hash: &str) -> Result<(), PackageError> {
    if hash.len() != 64
        || !hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(PackageError::InvalidPackageManifest(
            "SHA-256 hashes must be 64 lowercase hex characters".into(),
        ));
    }
    Ok(())
}

fn verify_hash(name: &'static str, contents: &[u8], expected: &str) -> Result<(), PackageError> {
    validate_hash(expected)?;
    if sha256_hex(contents) != expected {
        return Err(PackageError::HashMismatch(name));
    }
    Ok(())
}

fn verify_signature(
    package_toml: &[u8],
    signature_json: &[u8],
    trusted_public_keys: &[VerifyingKey],
) -> Result<SignatureStatus, PackageError> {
    let signature: SignatureFile = serde_json::from_slice(signature_json)
        .map_err(|error| PackageError::InvalidSignature(error.to_string()))?;
    let public_bytes = STANDARD
        .decode(signature.key.as_bytes())
        .map_err(|error| PackageError::InvalidSignature(error.to_string()))?;
    let public_bytes: [u8; 32] = public_bytes
        .try_into()
        .map_err(|_| PackageError::InvalidSignature("public key must be 32 bytes".into()))?;
    let public = VerifyingKey::from_bytes(&public_bytes)
        .map_err(|error| PackageError::InvalidSignature(error.to_string()))?;
    let signature_bytes = STANDARD
        .decode(signature.sig.as_bytes())
        .map_err(|error| PackageError::InvalidSignature(error.to_string()))?;
    let signature = Signature::try_from(signature_bytes.as_slice())
        .map_err(|_| PackageError::InvalidSignature("signature must be 64 bytes".into()))?;
    public
        .verify(package_toml, &signature)
        .map_err(|_| PackageError::SignatureMismatch)?;
    if trusted_public_keys.contains(&public) {
        Ok(SignatureStatus::Official)
    } else {
        Ok(SignatureStatus::Foreign {
            public_key: encode_public_key(public),
        })
    }
}

fn signature_file(key: &SigningKey, package_toml: &[u8]) -> Vec<u8> {
    let signature: Signature = key.sign(package_toml);
    serde_json::to_vec_pretty(&SignatureFile {
        key: encode_public_key(key.verifying_key()),
        sig: STANDARD.encode(signature.to_bytes()),
    })
    .expect("serializing the signature structure cannot fail")
}

fn write_archive(
    package_toml: &[u8],
    plugin_toml: &[u8],
    component: &[u8],
    icon: Option<&[u8]>,
    signature: Option<&[u8]>,
) -> Result<Vec<u8>, PackageError> {
    let cursor = Cursor::new(Vec::new());
    let mut writer = ZipWriter::new(cursor);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, contents) in [
        (PACKAGE_MANIFEST, package_toml),
        (PLUGIN_MANIFEST, plugin_toml),
        (COMPONENT, component),
    ] {
        writer.start_file(name, options)?;
        writer
            .write_all(contents)
            .map_err(|source| PackageError::Write {
                path: PathBuf::from(name),
                source,
            })?;
    }
    if let Some(icon) = icon {
        writer.start_file(ICON, options)?;
        writer
            .write_all(icon)
            .map_err(|source| PackageError::Write {
                path: PathBuf::from(ICON),
                source,
            })?;
    }
    if let Some(signature) = signature {
        writer.start_file(SIGNATURE, options)?;
        writer
            .write_all(signature)
            .map_err(|source| PackageError::Write {
                path: PathBuf::from(SIGNATURE),
                source,
            })?;
    }
    let bytes = writer.finish()?.into_inner();
    if bytes.len() as u64 > MAX_ARCHIVE_BYTES {
        return Err(PackageError::ArchiveTooLarge {
            size: bytes.len() as u64,
        });
    }
    Ok(bytes)
}

fn read_limited(path: &Path, limit: u64, name: &'static str) -> Result<Vec<u8>, PackageError> {
    let metadata = fs::symlink_metadata(path).map_err(|source| PackageError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(PackageError::UnsafeEntry(name.into()));
    }
    if metadata.len() > limit {
        return Err(PackageError::EntryTooLarge {
            name: name.into(),
            size: metadata.len(),
        });
    }
    let file = fs::File::open(path).map_err(|source| PackageError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    let mut bytes = Vec::with_capacity(metadata.len().min(limit) as usize);
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|source| PackageError::Read {
            path: path.to_path_buf(),
            source,
        })?;
    if bytes.len() as u64 > limit {
        return Err(PackageError::EntryTooLarge {
            name: name.into(),
            size: bytes.len() as u64,
        });
    }
    Ok(bytes)
}

fn validate_icon(icon: &[u8]) -> Result<(), PackageError> {
    const PNG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if icon.len() < 24
        || &icon[..8] != PNG
        || &icon[12..16] != b"IHDR"
        || u32::from_be_bytes(icon[16..20].try_into().expect("length is checked")) != 256
        || u32::from_be_bytes(icon[20..24].try_into().expect("length is checked")) != 256
    {
        return Err(PackageError::InvalidIcon);
    }
    Ok(())
}

fn is_zip_symlink(unix_mode: Option<u32>) -> bool {
    unix_mode.is_some_and(|mode| mode & 0o170_000 == 0o120_000)
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn sha256_hex(contents: &[u8]) -> String {
    Sha256::digest(contents)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn validate_extension(path: &Path) -> Result<(), PackageError> {
    if path
        .extension()
        .is_none_or(|extension| !extension.eq_ignore_ascii_case(PACKAGE_EXTENSION))
    {
        return Err(PackageError::InvalidExtension);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_files() -> (Vec<u8>, Vec<u8>, PluginManifest) {
        let manifest = PluginManifest {
            id: "sample".into(),
            name: "Sample".into(),
            version: "1.2.3".into(),
            capabilities: Vec::new(),
            ..PluginManifest::default()
        };
        (
            toml::to_string(&manifest).unwrap().into_bytes(),
            b"wasm-component-fixture".to_vec(),
            manifest,
        )
    }

    fn raw_package(
        package_toml: &[u8],
        plugin_toml: &[u8],
        component: &[u8],
        extras: &[(&str, &[u8])],
    ) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, bytes) in [
            (PACKAGE_MANIFEST, package_toml),
            (PLUGIN_MANIFEST, plugin_toml),
            (COMPONENT, component),
        ]
        .into_iter()
        .chain(extras.iter().copied())
        {
            writer.start_file(name, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn package_manifest(plugin_toml: &[u8], component: &[u8]) -> Vec<u8> {
        toml::to_string(&PackageManifest {
            format: PACKAGE_FORMAT_VERSION,
            id: "sample".into(),
            version: "1.2.3".into(),
            files: PackageFiles {
                plugin_toml: sha256_hex(plugin_toml),
                plugin_wasm: sha256_hex(component),
                icon_png: None,
            },
        })
        .unwrap()
        .into_bytes()
    }

    fn mark_entry_symlink(bytes: &mut [u8], entry_name: &str) {
        let signature = 0x0201_4b50_u32.to_le_bytes();
        let mut cursor = 0;
        while let Some(relative) = bytes[cursor..]
            .windows(4)
            .position(|value| value == signature)
        {
            let header = cursor + relative;
            let name_len =
                u16::from_le_bytes(bytes[header + 28..header + 30].try_into().unwrap()) as usize;
            let name = &bytes[header + 46..header + 46 + name_len];
            if name == entry_name.as_bytes() {
                bytes[header + 4..header + 6].copy_from_slice(&0x0314_u16.to_le_bytes());
                bytes[header + 38..header + 42]
                    .copy_from_slice(&(0o120_777_u32 << 16).to_le_bytes());
                return;
            }
            cursor = header + 4;
        }
        panic!("central directory entry {entry_name} not found");
    }

    #[test]
    fn builds_and_verifies_valid_packages_and_rotated_keys() {
        let (plugin_toml, component, _) = fixture_files();
        let first = SigningKey::from_bytes(&[7; 32]);
        let second = SigningKey::from_bytes(&[8; 32]);
        let package_toml = package_manifest(&plugin_toml, &component);
        let old = raw_package(
            &package_toml,
            &plugin_toml,
            &component,
            &[(SIGNATURE, &signature_file(&first, &package_toml))],
        );
        assert_eq!(
            verify_bytes(&old, &[second.verifying_key(), first.verifying_key()])
                .unwrap()
                .info
                .signature,
            SignatureStatus::Official
        );
        assert!(matches!(
            verify_bytes(&old, &[second.verifying_key()])
                .unwrap()
                .info
                .signature,
            SignatureStatus::Foreign { .. }
        ));
    }

    #[test]
    fn rejects_manipulated_hashes_and_wrong_signatures() {
        let (plugin_toml, component, _) = fixture_files();
        let bad_package_manifest = package_manifest(&plugin_toml, &component);
        let package = raw_package(
            &bad_package_manifest,
            &plugin_toml,
            b"changed-component",
            &[],
        );
        assert!(matches!(
            verify_bytes(&package, &[]),
            Err(PackageError::HashMismatch(COMPONENT))
        ));

        let key = SigningKey::from_bytes(&[9; 32]);
        let package_toml = package_manifest(&plugin_toml, &component);
        let mut wrong_signature: SignatureFile =
            serde_json::from_slice(&signature_file(&key, &package_toml)).unwrap();
        let mut signature_bytes = STANDARD.decode(&wrong_signature.sig).unwrap();
        signature_bytes[0] ^= 1;
        wrong_signature.sig = STANDARD.encode(signature_bytes);
        let wrong_signature = serde_json::to_vec(&wrong_signature).unwrap();
        let archive = raw_package(
            &package_toml,
            &plugin_toml,
            &component,
            &[(SIGNATURE, &wrong_signature)],
        );
        let error = verify_bytes(&archive, &[key.verifying_key()]).unwrap_err();
        assert!(matches!(error, PackageError::SignatureMismatch));
    }

    #[test]
    fn rejects_zip_slip_and_symlinks() {
        let (plugin_toml, component, _) = fixture_files();
        let package_toml = package_manifest(&plugin_toml, &component);
        let zip_slip = raw_package(
            &package_toml,
            &plugin_toml,
            &component,
            &[("../outside", b"bad")],
        );
        assert!(matches!(
            verify_bytes(&zip_slip, &[]),
            Err(PackageError::UnsafeEntry(_))
        ));

        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, bytes) in [
            (PACKAGE_MANIFEST, package_toml.as_slice()),
            (PLUGIN_MANIFEST, plugin_toml.as_slice()),
            (COMPONENT, component.as_slice()),
        ] {
            writer.start_file(name, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer
            .start_file(ICON, options.unix_permissions(0o120_777))
            .unwrap();
        writer.write_all(b"../outside").unwrap();
        let mut symlink_archive = writer.finish().unwrap().into_inner();
        mark_entry_symlink(&mut symlink_archive, ICON);
        let error = verify_bytes(&symlink_archive, &[]).unwrap_err();
        assert!(
            matches!(error, PackageError::UnsafeEntry(_)),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn rejects_oversized_archives_before_parsing() {
        let bytes = vec![0; MAX_ARCHIVE_BYTES as usize + 1];
        assert!(matches!(
            verify_bytes(&bytes, &[]),
            Err(PackageError::ArchiveTooLarge { .. })
        ));
    }

    #[test]
    fn package_directory_writes_a_fixture_for_installation() {
        let temporary = tempfile::tempdir().unwrap();
        let source = temporary.path().join("source");
        fs::create_dir(&source).unwrap();
        let (plugin_toml, component, _) = fixture_files();
        fs::write(source.join(PLUGIN_MANIFEST), plugin_toml).unwrap();
        fs::write(source.join(COMPONENT), component).unwrap();
        let output = temporary.path().join("sample-1.2.3.wsd");

        let info = package_directory(&source, &output, None).unwrap();

        assert_eq!(info.id, "sample");
        assert_eq!(info.signature, SignatureStatus::Unsigned);
        assert_eq!(verify_package(&output, &[]).unwrap().info, info);
    }

    #[test]
    fn parses_multiple_key_encodings_for_rotation() {
        let base64_key = SigningKey::from_bytes(&[12; 32]).verifying_key();
        let hex = SigningKey::from_bytes(&[13; 32])
            .verifying_key()
            .to_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let keys = parse_public_keys(&format!(
            "{}; {},\n{hex}",
            encode_public_key(base64_key),
            encode_public_key(base64_key)
        ))
        .unwrap();
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0], base64_key);
    }

    #[test]
    fn validates_explicit_capabilities_and_rejects_wildcards_and_ports() {
        let accepted = [
            "input".to_owned(),
            "storage".to_owned(),
            "net:api.example.com".to_owned(),
            "app-bridge:powerpoint".to_owned(),
        ];
        assert_eq!(parse_capabilities(&accepted).unwrap().len(), 4);

        for rejected in [
            "process",
            "fs-read",
            "net",
            "net:*",
            "net:*.example.com",
            "net:https://example.com",
            "net:example.com:443",
            "app-bridge:PowerPoint",
            "unknown",
            "",
        ] {
            assert!(
                parse_capabilities(&[rejected.into()]).is_err(),
                "accepted {rejected:?}"
            );
        }
        assert!(parse_capabilities(&["none".into(), "input".into()]).is_err());
    }

    #[test]
    fn capability_hash_is_order_independent_and_status_interval_is_bounded() {
        let first = vec!["input".into(), "net:api.example.com".into()];
        let second = vec!["net:api.example.com".into(), "input".into()];
        assert_eq!(
            capability_hash(&first).unwrap(),
            capability_hash(&second).unwrap()
        );

        let manifest = PluginManifest {
            status_interval_ms: Some(499),
            ..PluginManifest::default()
        };
        assert!(validate_plugin_manifest(&manifest).is_err());
    }
}
