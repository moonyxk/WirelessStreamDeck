use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::{Context, Result};
use fastframe_update::{
    MacConfig, MacTarget, Prepared, Release, Request, Response, Transport, Updater,
};
use reqwest::header::{ACCEPT, LOCATION, USER_AGENT};

pub const CONFIG: fastframe_update::UpdateConfig = fastframe_update::UpdateConfig {
    macos: MacConfig {
        bundle_ids: &["io.github.moonyxk.WirelessStreamDeck"],
        executable_names: &[],
        legacy_bundle_names: &[],
    },
    publisher_key: option_env!("WSD_UPDATE_PUBLIC_KEY_EFFECTIVE"),
    mac_target: MacTarget::Arm64Only,
    appimage_name: Some("wireless-stream-deck"),
    ..fastframe_update::UpdateConfig::new(
        "moonyxk/WirelessStreamDeck",
        "Wireless Stream Deck",
        "wireless-stream-deck",
        env!("CARGO_PKG_VERSION"),
    )
};

struct HttpTransport(reqwest::blocking::Client);

impl HttpTransport {
    fn new() -> Result<Self> {
        let client = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(15 * 60))
            .build()
            .context("could not create the update HTTP client")?;
        Ok(Self(client))
    }
}

impl Transport for HttpTransport {
    fn get(&self, request: &Request<'_>) -> Result<Response> {
        let response = self
            .0
            .get(request.url)
            .header(ACCEPT, request.accept)
            .header(USER_AGENT, request.user_agent)
            .send()
            .with_context(|| format!("could not request {}", request.url))?;
        Ok(Response {
            status: response.status().as_u16(),
            location: response
                .headers()
                .get(LOCATION)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned),
            body: Box::new(response),
        })
    }
}

fn updater() -> Result<Updater> {
    Ok(Updater::new(CONFIG, HttpTransport::new()?))
}

#[derive(Clone, Debug)]
pub struct AvailableUpdate {
    pub release: Release,
    pub installable: bool,
    pub reason: Option<String>,
    pub managed_command: Option<String>,
}

pub enum UpdateCommand {
    Check,
    Download(Release),
    Install(Prepared, Vec<String>),
}

pub enum UpdateEvent {
    Checked(Result<Option<AvailableUpdate>>),
    Progress { received: u64, total: u64 },
    Downloaded(Result<Prepared>),
    InstallStarted(Result<()>),
}

pub struct UpdateWorker {
    commands: Option<mpsc::Sender<UpdateCommand>>,
    events: mpsc::Receiver<UpdateEvent>,
    thread: Option<JoinHandle<()>>,
}

impl UpdateWorker {
    pub fn new() -> Result<Self> {
        let updater = updater()?;
        let (command_sender, commands) = mpsc::channel();
        let (event_sender, events) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("wsd-update-worker".into())
            .spawn(move || {
                for command in commands {
                    match command {
                        UpdateCommand::Check => {
                            let event = check(&updater);
                            let _ = event_sender.send(UpdateEvent::Checked(event));
                        }
                        UpdateCommand::Download(release) => {
                            let progress_sender = event_sender.clone();
                            let event = updater.download(&release, |received, total| {
                                let _ =
                                    progress_sender.send(UpdateEvent::Progress { received, total });
                            });
                            let _ = event_sender.send(UpdateEvent::Downloaded(event));
                        }
                        UpdateCommand::Install(prepared, arguments) => {
                            let event = updater.handoff(prepared, arguments);
                            let _ = event_sender.send(UpdateEvent::InstallStarted(event));
                        }
                    }
                }
            })
            .context("could not start the update worker")?;
        Ok(Self {
            commands: Some(command_sender),
            events,
            thread: Some(thread),
        })
    }

    pub fn check(&self) -> Result<()> {
        self.send(UpdateCommand::Check)
    }

    pub fn download(&self, release: Release) -> Result<()> {
        self.send(UpdateCommand::Download(release))
    }

    pub fn install(&self, prepared: Prepared, arguments: Vec<String>) -> Result<()> {
        self.send(UpdateCommand::Install(prepared, arguments))
    }

    #[must_use]
    pub fn poll(&self) -> Vec<UpdateEvent> {
        self.events.try_iter().collect()
    }

    fn send(&self, command: UpdateCommand) -> Result<()> {
        self.commands
            .as_ref()
            .context("update worker stopped")?
            .send(command)
            .context("update worker stopped")
    }
}

impl Drop for UpdateWorker {
    fn drop(&mut self) {
        drop(self.commands.take());
        let _ = self.thread.take();
    }
}

fn check(updater: &Updater) -> Result<Option<AvailableUpdate>> {
    let Some(release) = updater.check()? else {
        return Ok(None);
    };
    let installable = if updater.config().publisher_key.is_some() {
        let verified = updater
            .verify(&release)
            .context("the update release signature or assets are invalid")?;
        updater.installable(&verified)
    } else {
        updater.installation()
    };
    let managed_command = updater.managed_update().and_then(|update| update.command);
    Ok(Some(AvailableUpdate {
        reason: installable.as_ref().err().map(ToString::to_string),
        installable: installable.is_ok(),
        managed_command,
        release,
    }))
}

pub fn install_kept(arguments: Vec<String>) -> Result<bool> {
    let updater = updater()?;
    if updater.installation().is_err() {
        return Ok(false);
    }
    let Some(prepared) = updater.kept()? else {
        return Ok(false);
    };
    updater.handoff(prepared, arguments)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::io::Cursor;
    use std::sync::Arc;

    use ed25519_dalek::{Signer, SigningKey};

    use super::*;

    #[derive(Clone, Default)]
    struct FakeTransport(Arc<std::sync::Mutex<BTreeMap<String, Vec<u8>>>>);

    impl FakeTransport {
        fn serve(self, url: impl Into<String>, body: impl Into<Vec<u8>>) -> Self {
            self.0.lock().unwrap().insert(url.into(), body.into());
            self
        }
    }

    impl Transport for FakeTransport {
        fn get(&self, request: &Request<'_>) -> Result<Response> {
            let body = self
                .0
                .lock()
                .unwrap()
                .get(request.url)
                .cloned()
                .with_context(|| format!("no fake response for {}", request.url))?;
            Ok(Response {
                status: 200,
                location: None,
                body: Box::new(Cursor::new(body)),
            })
        }
    }

    fn target() -> &'static str {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows", "x86_64") => "x86_64-pc-windows-msvc",
            ("windows", "aarch64") => "aarch64-pc-windows-msvc",
            ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
            ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
            ("macos", "aarch64") => "macos-arm64",
            _ => panic!("test host has no supported updater target"),
        }
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn update_config_is_valid() {
        CONFIG.validate().unwrap();
    }

    #[test]
    fn checks_and_verifies_an_n_plus_one_local_release() {
        let signing = SigningKey::from_bytes(&[7; 32]);
        let public = hex(signing.verifying_key().as_bytes());
        let public: &'static str = Box::leak(public.into_boxed_str());
        let config = fastframe_update::UpdateConfig {
            publisher_key: Some(public),
            ..CONFIG
        };
        let base = "http://127.0.0.1:43871";
        let version = "0.1.1";
        let extension = if cfg!(windows) { "zip" } else { "tar.gz" };
        let asset = if cfg!(target_os = "macos") {
            format!("wireless-stream-deck-v{version}-macos-arm64.dmg")
        } else {
            format!("wireless-stream-deck-v{version}-{}.{}", target(), extension)
        };
        let checksums = format!("{}  {asset}\n", "0".repeat(64));
        let signature = signing.sign(checksums.as_bytes());
        let asset_url = |name: &str| format!("{base}/{name}");
        let metadata = serde_json::json!({
            "tag_name": format!("v{version}"),
            "html_url": format!("{base}/release"),
            "assets": [
                {
                    "name": &asset,
                    "size": 1,
                    "browser_download_url": asset_url(&asset)
                },
                {
                    "name": "checksums.txt",
                    "size": checksums.len(),
                    "browser_download_url": asset_url("checksums.txt")
                },
                {
                    "name": "checksums.txt.sig",
                    "size": 64,
                    "browser_download_url": asset_url("checksums.txt.sig")
                }
            ]
        })
        .to_string();
        let transport = FakeTransport::default()
            .serve(format!("{base}/latest.json"), metadata)
            .serve(asset_url("checksums.txt"), checksums)
            .serve(
                asset_url("checksums.txt.sig"),
                signature.to_bytes().to_vec(),
            );
        let updater = Updater::new(config, transport)
            .with_source(fastframe_update::Source::local(base).unwrap());

        let release = updater.check().unwrap().unwrap();
        assert_eq!(release.version, version);
        let verified = updater.verify(&release).unwrap();
        assert!(verified.lists(&asset));
    }

    #[test]
    fn signed_feed_covers_every_update_asset_contract_and_rejects_tampering() {
        let signing = SigningKey::from_bytes(&[11; 32]);
        let public: &'static str =
            Box::leak(hex(signing.verifying_key().as_bytes()).into_boxed_str());
        let config = fastframe_update::UpdateConfig {
            publisher_key: Some(public),
            ..CONFIG
        };
        let base = "http://127.0.0.1:43872";
        let version = "0.1.1";
        let expected = [
            format!("wireless-stream-deck-v{version}-x86_64-pc-windows-msvc.zip"),
            format!("wireless-stream-deck-v{version}-aarch64-pc-windows-msvc.zip"),
            format!("wireless-stream-deck-v{version}-x86_64-pc-windows-msvc.msi"),
            format!("wireless-stream-deck-v{version}-aarch64-pc-windows-msvc.msi"),
            format!("wireless-stream-deck-v{version}-x86_64-unknown-linux-gnu.tar.gz"),
            format!("wireless-stream-deck-v{version}-aarch64-unknown-linux-gnu.tar.gz"),
            format!("wireless-stream-deck-{version}-x86_64.AppImage"),
            format!("wireless-stream-deck-v{version}-macos-arm64.dmg"),
        ];
        let checksums = expected
            .iter()
            .map(|name| format!("{}  {name}\n", "0".repeat(64)))
            .collect::<String>();
        let signature = signing.sign(checksums.as_bytes());
        let asset_url = |name: &str| format!("{base}/{name}");
        let assets = expected
            .iter()
            .map(|name| {
                serde_json::json!({
                    "name": name,
                    "size": 1,
                    "browser_download_url": asset_url(name)
                })
            })
            .chain([
                serde_json::json!({
                    "name": "checksums.txt",
                    "size": checksums.len(),
                    "browser_download_url": asset_url("checksums.txt")
                }),
                serde_json::json!({
                    "name": "checksums.txt.sig",
                    "size": 64,
                    "browser_download_url": asset_url("checksums.txt.sig")
                }),
            ])
            .collect::<Vec<_>>();
        let metadata = serde_json::json!({
            "tag_name": format!("v{version}"),
            "html_url": format!("{base}/release"),
            "assets": assets
        })
        .to_string();
        let valid = FakeTransport::default()
            .serve(format!("{base}/latest.json"), metadata.clone())
            .serve(asset_url("checksums.txt"), checksums.clone())
            .serve(
                asset_url("checksums.txt.sig"),
                signature.to_bytes().to_vec(),
            );
        let updater =
            Updater::new(config, valid).with_source(fastframe_update::Source::local(base).unwrap());
        let release = updater.check().unwrap().unwrap();
        let verified = updater.verify(&release).unwrap();
        for name in expected {
            assert!(verified.lists(&name), "missing signed asset {name}");
        }

        let mut tampered = signature.to_bytes();
        tampered[0] ^= 1;
        let invalid = FakeTransport::default()
            .serve(format!("{base}/latest.json"), metadata)
            .serve(asset_url("checksums.txt"), checksums)
            .serve(asset_url("checksums.txt.sig"), tampered.to_vec());
        let invalid_updater = Updater::new(config, invalid)
            .with_source(fastframe_update::Source::local(base).unwrap());
        let invalid_release = invalid_updater.check().unwrap().unwrap();
        assert!(invalid_updater.verify(&invalid_release).is_err());
    }
}
