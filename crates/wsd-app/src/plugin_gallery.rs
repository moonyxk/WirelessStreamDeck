use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::VerifyingKey;
use reqwest::Url;
use reqwest::blocking::{Client, Response};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wsd_actions::{PluginManager, SignatureStatus};
use wsd_plugin_format::MAX_ARCHIVE_BYTES;

const API_PATH: &str = "/api/plugins";
const INDEX_LIMIT: u64 = 1024 * 1024;
const OFFICIAL_REPOSITORY_HOST: &str = "github.com";
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct GalleryPlugin {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub capabilities: Vec<String>,
    pub size: u64,
    pub sha256: String,
    pub signature_key: String,
    pub download_url: String,
    pub icon_url: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PluginAvailability {
    Available,
    Installed,
    Update,
}

pub(crate) fn availability(
    plugin: &GalleryPlugin,
    installed_version: Option<&str>,
) -> PluginAvailability {
    let Some(installed_version) = installed_version else {
        return PluginAvailability::Available;
    };
    let Ok(available) = Version::parse(&plugin.version) else {
        return PluginAvailability::Installed;
    };
    let Ok(installed) = Version::parse(installed_version) else {
        return PluginAvailability::Installed;
    };
    if available > installed {
        PluginAvailability::Update
    } else {
        PluginAvailability::Installed
    }
}

pub(crate) fn fetch(base_url: &str) -> Result<Vec<GalleryPlugin>> {
    fetch_with_policy(base_url, DownloadPolicy::Official).map_err(anyhow::Error::msg)
}

pub(crate) fn download(
    plugin: &GalleryPlugin,
    directory: &Path,
    trusted_public_keys: &[VerifyingKey],
) -> Result<PathBuf> {
    download_with_policy(
        plugin,
        directory,
        trusted_public_keys,
        DownloadPolicy::Official,
    )
}

pub(crate) fn embedded_public_keys() -> Result<Vec<VerifyingKey>> {
    let Some(encoded) = option_env!("WSD_PLUGIN_PUBKEY").filter(|value| !value.trim().is_empty())
    else {
        bail!("the official plugin publisher key is not configured for this app build");
    };
    let keys = wsd_plugin_format::parse_public_keys(encoded)
        .context("the embedded official plugin publisher keys are invalid")?;
    if keys.is_empty() {
        bail!("the official plugin publisher key is not configured");
    }
    Ok(keys)
}

fn fetch_with_policy(
    base_url: &str,
    policy: DownloadPolicy,
) -> std::result::Result<Vec<GalleryPlugin>, String> {
    let url = api_url(base_url).map_err(|error| error.to_string())?;
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(DOWNLOAD_TIMEOUT)
        .build()
        .map_err(|error| format!("could not create the plugin gallery client: {error}"))?;
    let response = client
        .get(url)
        .header("Accept", "application/json")
        .header("User-Agent", "WirelessStreamDeck-Desktop")
        .send()
        .map_err(|error| format!("plugin gallery is unavailable: {error}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("plugin gallery answered HTTP {status}"));
    }
    let bytes =
        read_limited(response, INDEX_LIMIT, "plugin index").map_err(|error| error.to_string())?;
    let plugins: Vec<GalleryPlugin> = serde_json::from_slice(&bytes)
        .map_err(|error| format!("plugin index is invalid: {error}"))?;
    if plugins.len() > 500 {
        return Err("plugin index contains too many entries".into());
    }
    let mut identities = BTreeSet::new();
    for plugin in &plugins {
        plugin.validate(policy)?;
        if !identities.insert(plugin.id.clone()) {
            return Err(format!("plugin index contains duplicate ID {}", plugin.id));
        }
    }
    Ok(plugins)
}

fn download_with_policy(
    plugin: &GalleryPlugin,
    directory: &Path,
    trusted_public_keys: &[VerifyingKey],
    policy: DownloadPolicy,
) -> Result<PathBuf> {
    plugin.validate(policy).map_err(anyhow::Error::msg)?;
    if trusted_public_keys.is_empty() {
        bail!("the official plugin publisher key is not configured for this app build");
    }
    fs::create_dir_all(directory)
        .with_context(|| format!("could not create {}", directory.display()))?;
    let path = directory.join(format!(
        "{}-{}-{}.wsd",
        plugin.id,
        plugin.version,
        uuid::Uuid::new_v4()
    ));
    let result = download_and_verify(plugin, &path, trusted_public_keys, policy);
    if let Err(error) = result.as_ref() {
        if let Err(cleanup) = fs::remove_file(&path)
            && cleanup.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove rejected plugin download: {cleanup}");
        }
        log::warn!("gallery plugin download rejected: {error:#}");
    }
    result
}

fn download_and_verify(
    plugin: &GalleryPlugin,
    path: &Path,
    trusted_public_keys: &[VerifyingKey],
    policy: DownloadPolicy,
) -> Result<PathBuf> {
    let url = Url::parse(&plugin.download_url).context("plugin download URL is invalid")?;
    let client = Client::builder()
        .redirect(redirect_policy(policy))
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(DOWNLOAD_TIMEOUT)
        .build()
        .context("could not create the plugin download client")?;
    let response = client
        .get(url)
        .header("User-Agent", "WirelessStreamDeck-Desktop")
        .send()
        .context("plugin download failed")?;
    if !response.status().is_success() {
        bail!("plugin download answered HTTP {}", response.status());
    }
    if policy == DownloadPolicy::Official && !official_download_response(response.url()) {
        bail!("plugin download redirected to an untrusted host");
    }
    let declared = response.content_length();
    if declared.is_some_and(|length| length > MAX_ARCHIVE_BYTES) {
        bail!("plugin download exceeds the 20 MiB limit");
    }
    if declared.is_some_and(|length| length != plugin.size) {
        bail!("plugin download size does not match the index");
    }
    let mut source = response;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("could not create {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut received = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = source
            .read(&mut buffer)
            .context("could not read the plugin download")?;
        if read == 0 {
            break;
        }
        received = received.saturating_add(read as u64);
        if received > MAX_ARCHIVE_BYTES || received > plugin.size {
            bail!("plugin download exceeds its declared size");
        }
        file.write_all(&buffer[..read])
            .context("could not stage the plugin download")?;
        hasher.update(&buffer[..read]);
    }
    file.sync_all()
        .context("could not finish the staged plugin download")?;
    drop(file);
    if received != plugin.size {
        bail!("plugin download is incomplete");
    }
    let archive_hash = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    if archive_hash != plugin.sha256 {
        bail!("plugin download SHA-256 does not match the index");
    }

    let info = PluginManager::inspect_package_with_keys(path, trusted_public_keys)
        .map_err(anyhow::Error::msg)?;
    if info.id != plugin.id
        || info.name != plugin.name
        || info.version != plugin.version
        || info.capabilities != plugin.capabilities
        || info.archive_sha256 != plugin.sha256
    {
        bail!("plugin package metadata does not match the gallery index");
    }
    if info.signature != SignatureStatus::Official {
        bail!("plugin package is not signed by an official publisher key");
    }
    let signature = wsd_plugin_format::verify_package(path, &[])
        .map_err(|error| anyhow::Error::msg(error.to_string()))?;
    match signature.info.signature {
        wsd_plugin_format::SignatureStatus::Foreign { public_key }
            if public_key == plugin.signature_key => {}
        wsd_plugin_format::SignatureStatus::Foreign { .. } => {
            bail!("plugin signature key does not match the gallery index")
        }
        _ => bail!("plugin package signature could not be identified"),
    }
    Ok(path.to_path_buf())
}

impl GalleryPlugin {
    fn validate(&self, policy: DownloadPolicy) -> std::result::Result<(), String> {
        if self.id.len() > 100
            || self.id.is_empty()
            || self
                .id
                .as_bytes()
                .first()
                .is_some_and(|byte| !byte.is_ascii_lowercase() && !byte.is_ascii_digit())
            || !self.id.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
            })
        {
            return Err("gallery plugin ID is invalid".into());
        }
        if self.name.trim().is_empty() || self.name.len() > 160 {
            return Err("gallery plugin name is invalid".into());
        }
        Version::parse(&self.version).map_err(|_| "gallery plugin version is invalid")?;
        if self.version.len() > 100 || self.description.len() > 4000 {
            return Err("gallery plugin metadata is too long".into());
        }
        wsd_plugin_format::parse_capabilities(&self.capabilities)
            .map_err(|error| format!("gallery capabilities are invalid: {error}"))?;
        if !(1..=MAX_ARCHIVE_BYTES).contains(&self.size) {
            return Err("gallery plugin size is invalid".into());
        }
        if !valid_sha256(&self.sha256) {
            return Err("gallery plugin SHA-256 is invalid".into());
        }
        let key = STANDARD
            .decode(&self.signature_key)
            .map_err(|_| "gallery signature key is invalid".to_owned())?;
        if key.len() != 32 || STANDARD.encode(key) != self.signature_key {
            return Err("gallery signature key is invalid".into());
        }
        if self.icon_url.as_ref().is_some_and(|url| {
            !url.is_empty() && policy == DownloadPolicy::Official && !official_icon_url(url, self)
        }) {
            return Err("gallery icon URL is not trusted".into());
        }
        let download = Url::parse(&self.download_url)
            .map_err(|_| "gallery plugin URL is invalid".to_owned())?;
        let valid = match policy {
            DownloadPolicy::Official => official_package_url(&download, self),
            #[cfg(test)]
            DownloadPolicy::LoopbackTest => is_loopback_http(&download),
        };
        if !valid {
            return Err("gallery plugin URL is not trusted".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DownloadPolicy {
    Official,
    #[cfg(test)]
    LoopbackTest,
}

fn redirect_policy(policy: DownloadPolicy) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("too many plugin download redirects");
        }
        let allowed = match policy {
            DownloadPolicy::Official => official_download_response(attempt.url()),
            #[cfg(test)]
            DownloadPolicy::LoopbackTest => is_loopback_http(attempt.url()),
        };
        if allowed {
            attempt.follow()
        } else {
            attempt.error("plugin download redirect is not trusted")
        }
    })
}

fn official_package_url(url: &Url, plugin: &GalleryPlugin) -> bool {
    let tag = percent_encode(&format!("{}-v{}", plugin.id, plugin.version));
    let filename = percent_encode(&format!("{}-{}.wsd", plugin.id, plugin.version));
    let path_parts = url
        .path()
        .strip_prefix('/')
        .map(|path| path.split('/').collect::<Vec<_>>());
    url.scheme() == "https"
        && url.host_str() == Some(OFFICIAL_REPOSITORY_HOST)
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && path_parts.as_ref().is_some_and(|parts| {
            parts.len() == 6
                && valid_repository_segment(parts[0])
                && valid_repository_segment(parts[1])
                && parts[2] == "releases"
                && parts[3] == "download"
                && parts[4] == tag
                && parts[5] == filename
        })
        && url.query().is_none()
        && url.fragment().is_none()
}

fn official_download_response(url: &Url) -> bool {
    let allowed_host = matches!(
        url.host_str(),
        Some("github.com")
            | Some("release-assets.githubusercontent.com")
            | Some("objects.githubusercontent.com")
    );
    url.scheme() == "https"
        && allowed_host
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

fn official_icon_url(value: &str, plugin: &GalleryPlugin) -> bool {
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    let tag = percent_encode(&format!("{}-v{}", plugin.id, plugin.version));
    let filename = percent_encode(&format!("{}-{}.png", plugin.id, plugin.version));
    let path_parts = url
        .path()
        .strip_prefix('/')
        .map(|path| path.split('/').collect::<Vec<_>>());
    url.scheme() == "https"
        && url.host_str() == Some(OFFICIAL_REPOSITORY_HOST)
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && path_parts.as_ref().is_some_and(|parts| {
            parts.len() == 6
                && valid_repository_segment(parts[0])
                && valid_repository_segment(parts[1])
                && parts[2] == "releases"
                && parts[3] == "download"
                && parts[4] == tag
                && parts[5] == filename
        })
        && url.query().is_none()
        && url.fragment().is_none()
}

fn valid_repository_segment(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 100
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

#[cfg(test)]
fn is_loopback_http(url: &Url) -> bool {
    url.scheme() == "http"
        && url
            .host_str()
            .is_some_and(|host| matches!(host, "127.0.0.1" | "localhost" | "[::1]"))
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
}

fn api_url(base_url: &str) -> Result<Url> {
    let base_url = base_url.trim();
    if base_url.is_empty() {
        bail!("no plugin gallery API base URL is configured");
    }
    let mut url = Url::parse(base_url).context("plugin gallery API base URL is invalid")?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        bail!("plugin gallery API base URL is not safe");
    }
    url.set_path(API_PATH);
    Ok(url)
}

fn read_limited(mut response: Response, limit: u64, label: &str) -> Result<Vec<u8>> {
    if response
        .content_length()
        .is_some_and(|length| length > limit)
    {
        bail!("{label} exceeds {limit} bytes");
    }
    let mut bytes = Vec::new();
    response
        .by_ref()
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .with_context(|| format!("could not read {label}"))?;
    if bytes.len() as u64 > limit {
        bail!("{label} exceeds {limit} bytes");
    }
    Ok(bytes)
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

fn percent_encode(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.') {
            output.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(output, "%{byte:02X}");
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::thread;

    use ed25519_dalek::SigningKey;

    use super::*;

    #[test]
    fn gallery_uses_strict_semver_updates_and_local_http_fixture() {
        let temp = tempfile::tempdir().unwrap();
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join("plugins")
            .join("sample");
        let package = temp.path().join("sample-0.1.0.wsd");
        let key = SigningKey::from_bytes(&[21; 32]);
        let info = wsd_plugin_format::package_directory(&source, &package, Some(&key)).unwrap();
        let bytes = fs::read(&package).unwrap();
        let entry = GalleryPlugin {
            id: info.id,
            name: info.name,
            version: info.version,
            description: "Local fixture.".into(),
            capabilities: info.capabilities,
            size: bytes.len() as u64,
            sha256: info.archive_sha256,
            signature_key: STANDARD.encode(key.verifying_key().to_bytes()),
            download_url: String::new(),
            icon_url: None,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let mut download_entry = entry.clone();
        download_entry.download_url = format!("http://{address}/plugin.wsd");
        let index = serde_json::to_vec(&[&download_entry]).unwrap();
        let server_bytes = bytes.clone();
        let server = thread::spawn(move || {
            for (request_number, expected) in
                ["/api/plugins", "/plugin.wsd"].into_iter().enumerate()
            {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0_u8; 4096];
                let length = stream.read(&mut request).unwrap();
                let text = String::from_utf8_lossy(&request[..length]);
                assert!(text.starts_with(&format!("GET {expected} HTTP/1.1")));
                let body = if request_number == 0 {
                    &index
                } else {
                    &server_bytes
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(body).unwrap();
            }
        });

        let loaded =
            fetch_with_policy(&format!("http://{address}"), DownloadPolicy::LoopbackTest).unwrap();
        assert_eq!(loaded, vec![download_entry.clone()]);
        let downloaded = download_with_policy(
            &loaded[0],
            temp.path(),
            &[key.verifying_key()],
            DownloadPolicy::LoopbackTest,
        )
        .unwrap();
        assert_eq!(fs::read(downloaded).unwrap(), bytes);
        server.join().unwrap();
        assert_eq!(
            availability(&download_entry, Some("0.0.1")),
            PluginAvailability::Update
        );
        assert_eq!(
            availability(&download_entry, Some(&download_entry.version)),
            PluginAvailability::Installed
        );
    }

    #[test]
    fn rejects_index_url_that_is_not_the_official_repository() {
        let mut entry = GalleryPlugin {
            id: "sample".into(),
            name: "Sample".into(),
            version: "1.0.0".into(),
            description: String::new(),
            capabilities: vec![],
            size: 1,
            sha256: "0".repeat(64),
            signature_key: STANDARD.encode([1; 32]),
            download_url: "https://example.com/sample.wsd".into(),
            icon_url: None,
        };
        assert!(entry.validate(DownloadPolicy::Official).is_err());
        entry.download_url =
            "https://github.com/other/wsd-plugins/releases/download/sample-v1.0.0/sample-1.0.0.wsd"
                .into();
        assert!(entry.validate(DownloadPolicy::Official).is_ok());
    }

    #[test]
    fn rejects_download_hash_or_signature_and_removes_staged_file() {
        let temp = tempfile::tempdir().unwrap();
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join("plugins")
            .join("sample");
        let package = temp.path().join("signed.wsd");
        let key = SigningKey::from_bytes(&[31; 32]);
        let info = wsd_plugin_format::package_directory(&source, &package, Some(&key)).unwrap();
        let bytes = fs::read(&package).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let entry = GalleryPlugin {
            id: info.id,
            name: info.name,
            version: info.version,
            description: String::new(),
            capabilities: info.capabilities,
            size: bytes.len() as u64,
            sha256: "0".repeat(64),
            signature_key: STANDARD.encode(key.verifying_key().to_bytes()),
            download_url: format!("http://{address}/plugin.wsd"),
            icon_url: None,
        };
        let server_bytes = bytes.clone();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 4096];
            let _ = stream.read(&mut request).unwrap();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                server_bytes.len()
            )
            .unwrap();
            stream.write_all(&server_bytes).unwrap();
        });
        let download_dir = temp.path().join("downloads");
        let error = download_with_policy(
            &entry,
            &download_dir,
            &[key.verifying_key()],
            DownloadPolicy::LoopbackTest,
        )
        .unwrap_err();
        assert!(error.to_string().contains("SHA-256"));
        assert_eq!(fs::read_dir(&download_dir).unwrap().count(), 0);
        server.join().unwrap();

        let wrong_trusted = SigningKey::from_bytes(&[32; 32]);
        let mut correct_hash = entry;
        correct_hash.sha256 = info.archive_sha256;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        correct_hash.download_url = format!("http://{address}/plugin.wsd");
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 4096];
            let _ = stream.read(&mut request).unwrap();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )
            .unwrap();
            stream.write_all(&bytes).unwrap();
        });
        let error = download_with_policy(
            &correct_hash,
            &download_dir,
            &[wrong_trusted.verifying_key()],
            DownloadPolicy::LoopbackTest,
        )
        .unwrap_err();
        assert!(error.to_string().contains("official publisher"));
        assert_eq!(fs::read_dir(&download_dir).unwrap().count(), 0);
        server.join().unwrap();
    }
}
