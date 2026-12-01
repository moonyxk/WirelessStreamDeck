use std::collections::BTreeMap;

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use sha2::{Digest, Sha256};
use wsd_core::{Config, Dial, Key, MergeReport, Page, Profile, Rev};

use crate::api::StoreConfigRequest;
use crate::protocol::{
    AssetChunk, ConfigChange, Message, PluginCatalogChunk, RemotePluginDescriptor, SnapshotChunk,
};
use crate::{NetError, NetResult, RoomSecrets};

pub const ASSET_CHUNK_BYTES: usize = 24 * 1024;
pub const MAX_TRANSFER_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_TRANSFER_CHUNKS: u32 = 4096;
const MAX_ACTIVE_TRANSFERS: usize = 16;
const INLINE_MESSAGE_BYTES: usize = 24 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodedMessage {
    Message(Message),
    Asset { sha256: String, bytes: Vec<u8> },
}

#[derive(Default)]
pub struct MessageAssembler {
    snapshots: BTreeMap<(String, u64), Transfer>,
    plugin_catalogs: BTreeMap<(String, u64), Transfer>,
    assets: BTreeMap<String, Transfer>,
}

impl MessageAssembler {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, message: Message) -> NetResult<Option<DecodedMessage>> {
        match message {
            Message::ConfigSnapshotChunk(chunk) => {
                let key = (chunk.sha256.clone(), chunk.revision);
                if !self.snapshots.contains_key(&key)
                    && self.snapshots.len() >= MAX_ACTIVE_TRANSFERS
                {
                    return Err(NetError::invalid("too many concurrent snapshot transfers"));
                }
                let transfer = self
                    .snapshots
                    .entry(key.clone())
                    .or_insert_with(|| Transfer::new(chunk.sha256.clone(), chunk.total));
                transfer.push(chunk.total, chunk.index, &chunk.data)?;
                if !transfer.complete() {
                    return Ok(None);
                }
                let transfer = self
                    .snapshots
                    .remove(&key)
                    .ok_or_else(|| NetError::invalid("completed snapshot disappeared"))?;
                let bytes = transfer.finish()?;
                let config = serde_json::from_slice(&bytes)?;
                Ok(Some(DecodedMessage::Message(Message::ConfigSnapshot {
                    config,
                    revision: chunk.revision,
                })))
            }
            Message::AssetChunk(chunk) => {
                if !self.assets.contains_key(&chunk.sha256)
                    && self.assets.len() >= MAX_ACTIVE_TRANSFERS
                {
                    return Err(NetError::invalid("too many concurrent asset transfers"));
                }
                let transfer = self
                    .assets
                    .entry(chunk.sha256.clone())
                    .or_insert_with(|| Transfer::new(chunk.sha256.clone(), chunk.total));
                transfer.push(chunk.total, chunk.index, &chunk.data)?;
                if !transfer.complete() {
                    return Ok(None);
                }
                let transfer = self
                    .assets
                    .remove(&chunk.sha256)
                    .ok_or_else(|| NetError::invalid("completed asset disappeared"))?;
                let bytes = transfer.finish()?;
                Ok(Some(DecodedMessage::Asset {
                    sha256: chunk.sha256,
                    bytes,
                }))
            }
            Message::PluginCatalogChunk(chunk) => {
                let key = (chunk.sha256.clone(), chunk.revision);
                if !self.plugin_catalogs.contains_key(&key)
                    && self.plugin_catalogs.len() >= MAX_ACTIVE_TRANSFERS
                {
                    return Err(NetError::invalid(
                        "too many concurrent plugin catalog transfers",
                    ));
                }
                let transfer = self
                    .plugin_catalogs
                    .entry(key.clone())
                    .or_insert_with(|| Transfer::new(chunk.sha256.clone(), chunk.total));
                transfer.push(chunk.total, chunk.index, &chunk.data)?;
                if !transfer.complete() {
                    return Ok(None);
                }
                let transfer = self
                    .plugin_catalogs
                    .remove(&key)
                    .ok_or_else(|| NetError::invalid("completed plugin catalog disappeared"))?;
                let bytes = transfer.finish()?;
                let plugins = serde_json::from_slice(&bytes)?;
                Ok(Some(DecodedMessage::Message(Message::PluginCatalog {
                    revision: chunk.revision,
                    plugins,
                })))
            }
            message => Ok(Some(DecodedMessage::Message(message))),
        }
    }
}

#[derive(Debug)]
struct Transfer {
    expected_sha256: String,
    total: u32,
    chunks: BTreeMap<u32, Vec<u8>>,
    received_bytes: usize,
}

impl Transfer {
    fn new(expected_sha256: String, total: u32) -> Self {
        Self {
            expected_sha256,
            total,
            chunks: BTreeMap::new(),
            received_bytes: 0,
        }
    }

    fn push(&mut self, total: u32, index: u32, data: &str) -> NetResult<()> {
        if total != self.total
            || total == 0
            || total > MAX_TRANSFER_CHUNKS
            || self.chunks.len() as u32 > total
        {
            return Err(NetError::invalid("transfer has an invalid chunk count"));
        }
        if index >= self.total {
            return Err(NetError::invalid("transfer chunk index is out of range"));
        }
        let bytes = BASE64.decode(data)?;
        if bytes.len() > ASSET_CHUNK_BYTES {
            return Err(NetError::invalid("transfer chunk exceeds 24 KiB"));
        }
        if self.received_bytes.saturating_add(bytes.len()) > MAX_TRANSFER_BYTES {
            return Err(NetError::invalid("transfer exceeds the maximum size"));
        }
        if let Some(existing) = self.chunks.get(&index) {
            if existing == &bytes {
                return Ok(());
            }
            return Err(NetError::invalid(
                "transfer reused a chunk index with different data",
            ));
        }
        self.received_bytes += bytes.len();
        self.chunks.insert(index, bytes);
        Ok(())
    }

    fn complete(&self) -> bool {
        self.chunks.len() as u32 == self.total
    }

    fn finish(self) -> NetResult<Vec<u8>> {
        if !self.complete() {
            return Err(NetError::invalid("transfer is incomplete"));
        }
        let mut bytes = Vec::with_capacity(self.received_bytes);
        for index in 0..self.total {
            let chunk = self
                .chunks
                .get(&index)
                .ok_or_else(|| NetError::invalid("transfer has a missing chunk"))?;
            bytes.extend_from_slice(chunk);
        }
        let actual = sha256_hex(&bytes);
        if actual != self.expected_sha256 {
            return Err(NetError::invalid("transfer SHA-256 does not match"));
        }
        Ok(bytes)
    }
}

pub fn asset_messages(sha256: &str, bytes: &[u8]) -> NetResult<Vec<Message>> {
    validate_transfer_size(bytes)?;
    if sha256_hex(bytes) != sha256 {
        return Err(NetError::invalid(
            "asset SHA-256 does not match its contents",
        ));
    }
    let chunks = split_chunks(bytes);
    Ok(chunks
        .into_iter()
        .enumerate()
        .map(|(index, data)| {
            Message::AssetChunk(AssetChunk {
                sha256: sha256.to_owned(),
                index: index as u32,
                total: chunk_count(bytes) as u32,
                data: BASE64.encode(data),
            })
        })
        .collect())
}

pub fn config_snapshot_messages(config: &Config, revision: u64) -> NetResult<Vec<Message>> {
    let encoded = serde_json::to_vec(&Message::ConfigSnapshot {
        config: config.clone(),
        revision,
    })?;
    if encoded.len() <= INLINE_MESSAGE_BYTES {
        return Ok(vec![Message::ConfigSnapshot {
            config: config.clone(),
            revision,
        }]);
    }

    let bytes = serde_json::to_vec(config)?;
    validate_transfer_size(&bytes)?;
    let sha256 = sha256_hex(&bytes);
    let total = chunk_count(&bytes) as u32;
    Ok(split_chunks(&bytes)
        .into_iter()
        .enumerate()
        .map(|(index, data)| {
            Message::ConfigSnapshotChunk(SnapshotChunk {
                sha256: sha256.clone(),
                revision,
                index: index as u32,
                total,
                data: BASE64.encode(data),
            })
        })
        .collect())
}

pub fn plugin_catalog_messages(
    plugins: Vec<RemotePluginDescriptor>,
    revision: u64,
) -> NetResult<Vec<Message>> {
    let direct = Message::PluginCatalog {
        revision,
        plugins: plugins.clone(),
    };
    if serde_json::to_vec(&direct)?.len() <= INLINE_MESSAGE_BYTES {
        return Ok(vec![direct]);
    }

    let bytes = serde_json::to_vec(&plugins)?;
    validate_transfer_size(&bytes)?;
    let sha256 = sha256_hex(&bytes);
    let total = chunk_count(&bytes) as u32;
    Ok(split_chunks(&bytes)
        .into_iter()
        .enumerate()
        .map(|(index, data)| {
            Message::PluginCatalogChunk(PluginCatalogChunk {
                sha256: sha256.clone(),
                revision,
                index: index as u32,
                total,
                data: BASE64.encode(data),
            })
        })
        .collect())
}

pub fn config_store_request(
    secrets: &RoomSecrets,
    config: &Config,
    revision: u64,
) -> NetResult<StoreConfigRequest> {
    let plaintext = config
        .to_json()
        .map_err(|error| NetError::invalid(error.to_string()))?;
    let room_id = secrets.room_id().to_string();
    let associated_data = format!("wsd-config-v1|{room_id}|{revision}");
    let encrypted = secrets
        .crypto()
        .encrypt(&plaintext, associated_data.as_bytes())?;
    Ok(StoreConfigRequest {
        room_id,
        revision,
        nonce: encrypted.nonce_base64(),
        ciphertext: encrypted.ciphertext_base64(),
    })
}

pub fn config_changes(previous: &Config, current: &Config) -> Vec<ConfigChange> {
    let mut changes = Vec::new();
    for profile in &current.profiles {
        let Some(old_profile) = previous
            .profiles
            .iter()
            .find(|candidate| candidate.id == profile.id)
        else {
            changes.push(ConfigChange::Profile(profile.clone()));
            continue;
        };
        if profile.name != old_profile.name
            || profile.home != old_profile.home
            || profile.rev != old_profile.rev
        {
            changes.push(ConfigChange::Profile(profile.clone()));
            continue;
        }
        for page in &profile.pages {
            let Some(old_page) = old_profile
                .pages
                .iter()
                .find(|candidate| candidate.id == page.id)
            else {
                changes.push(ConfigChange::Page {
                    profile_id: profile.id,
                    page: page.clone(),
                });
                continue;
            };
            if page.name != old_page.name || page.rev != old_page.rev {
                changes.push(ConfigChange::Page {
                    profile_id: profile.id,
                    page: page.clone(),
                });
                continue;
            }
            for (index, key) in &page.keys {
                if old_page.keys.get(index) != Some(key) {
                    changes.push(ConfigChange::Key {
                        profile_id: profile.id,
                        page_id: page.id,
                        index: *index,
                        key: key.clone(),
                    });
                }
            }
            for (index, dial) in &page.dials {
                if old_page.dials.get(index) != Some(dial) {
                    changes.push(ConfigChange::Dial {
                        profile_id: profile.id,
                        page_id: page.id,
                        index: *index,
                        dial: dial.clone(),
                    });
                }
            }
            if old_page.touchstrip != page.touchstrip
                && let Some(touchstrip) = page.touchstrip.as_ref()
            {
                changes.push(ConfigChange::Touchstrip {
                    profile_id: profile.id,
                    page_id: page.id,
                    touchstrip: touchstrip.clone(),
                });
            }
        }
    }
    changes
}

pub fn apply_config_changes(
    config: &mut Config,
    changes: impl IntoIterator<Item = ConfigChange>,
) -> NetResult<MergeReport> {
    let changes = changes.into_iter().collect::<Vec<_>>();
    for change in &changes {
        validate_config_change(change)?;
    }
    let mut report = MergeReport::default();
    for change in changes {
        match change {
            ConfigChange::Profile(incoming) => {
                match config
                    .profiles
                    .iter_mut()
                    .find(|profile| profile.id == incoming.id)
                {
                    Some(profile) => merge_profile(profile, &incoming, &mut report),
                    None => {
                        config.profiles.push(incoming);
                        report.added += 1;
                    }
                }
            }
            ConfigChange::Page { profile_id, page } => {
                let profile = config
                    .profiles
                    .iter_mut()
                    .find(|profile| profile.id == profile_id)
                    .ok_or_else(|| {
                        NetError::invalid("config patch references an unknown profile")
                    })?;
                merge_page_entry(profile, page, &mut report);
            }
            ConfigChange::Key {
                profile_id,
                page_id,
                index,
                key,
            } => {
                let page = config_page_mut(config, profile_id, page_id)?;
                merge_map_entry(&mut page.keys, index, key, &mut report, |value: &Key| {
                    &value.rev
                });
            }
            ConfigChange::Dial {
                profile_id,
                page_id,
                index,
                dial,
            } => {
                let page = config_page_mut(config, profile_id, page_id)?;
                merge_map_entry(&mut page.dials, index, dial, &mut report, |value: &Dial| {
                    &value.rev
                });
            }
            ConfigChange::Touchstrip {
                profile_id,
                page_id,
                touchstrip,
            } => {
                let page = config_page_mut(config, profile_id, page_id)?;
                match page.touchstrip.as_mut() {
                    Some(local) => merge_value(local, &touchstrip, &mut report, |value| &value.rev),
                    None => {
                        page.touchstrip = Some(touchstrip);
                        report.added += 1;
                    }
                }
            }
        }
    }
    Ok(report)
}

fn validate_config_change(change: &ConfigChange) -> NetResult<()> {
    let result = match change {
        ConfigChange::Profile(profile) => profile.validate_actions(),
        ConfigChange::Page { page, .. } => page.validate_actions(),
        ConfigChange::Key { key, .. } => key.validate_actions(),
        ConfigChange::Dial { dial, .. } => dial.validate_actions(),
        ConfigChange::Touchstrip { touchstrip, .. } => touchstrip.validate_actions(),
    };
    result.map_err(|error| NetError::invalid(error.to_string()))
}

fn merge_profile(local: &mut Profile, incoming: &Profile, report: &mut MergeReport) {
    if incoming.rev.is_newer_than(&local.rev) {
        local.name.clone_from(&incoming.name);
        local.home = incoming.home;
        local.rev.clone_from(&incoming.rev);
        report.replaced += 1;
    } else {
        report.unchanged += 1;
    }
    for page in incoming.pages.clone() {
        merge_page_entry(local, page, report);
    }
}

fn merge_page_entry(profile: &mut Profile, incoming: Page, report: &mut MergeReport) {
    let Some(local) = profile.pages.iter_mut().find(|page| page.id == incoming.id) else {
        profile.pages.push(incoming);
        report.added += 1;
        return;
    };
    if incoming.rev.is_newer_than(&local.rev) {
        local.name.clone_from(&incoming.name);
        local.rev.clone_from(&incoming.rev);
        report.replaced += 1;
    } else {
        report.unchanged += 1;
    }
    for (index, key) in incoming.keys {
        merge_map_entry(&mut local.keys, index, key, report, |value: &Key| {
            &value.rev
        });
    }
    for (index, dial) in incoming.dials {
        merge_map_entry(&mut local.dials, index, dial, report, |value: &Dial| {
            &value.rev
        });
    }
    if let Some(touchstrip) = incoming.touchstrip {
        match local.touchstrip.as_mut() {
            Some(current) => merge_value(current, &touchstrip, report, |value| &value.rev),
            None => {
                local.touchstrip = Some(touchstrip);
                report.added += 1;
            }
        }
    }
}

fn config_page_mut(
    config: &mut Config,
    profile_id: uuid::Uuid,
    page_id: uuid::Uuid,
) -> NetResult<&mut Page> {
    let profile = config
        .profiles
        .iter_mut()
        .find(|profile| profile.id == profile_id)
        .ok_or_else(|| NetError::invalid("config patch references an unknown profile"))?;
    profile
        .pages
        .iter_mut()
        .find(|page| page.id == page_id)
        .ok_or_else(|| NetError::invalid("config patch references an unknown page"))
}

fn merge_map_entry<T: Clone>(
    values: &mut BTreeMap<u8, T>,
    index: u8,
    incoming: T,
    report: &mut MergeReport,
    revision: impl Fn(&T) -> &Rev,
) {
    match values.get_mut(&index) {
        Some(local) => merge_value(local, &incoming, report, revision),
        None => {
            values.insert(index, incoming);
            report.added += 1;
        }
    }
}

fn merge_value<T: Clone>(
    local: &mut T,
    incoming: &T,
    report: &mut MergeReport,
    revision: impl Fn(&T) -> &Rev,
) {
    if revision(incoming).is_newer_than(revision(local)) {
        incoming.clone_into(local);
        report.replaced += 1;
    } else {
        report.unchanged += 1;
    }
}

fn split_chunks(bytes: &[u8]) -> Vec<&[u8]> {
    if bytes.is_empty() {
        vec![bytes]
    } else {
        bytes.chunks(ASSET_CHUNK_BYTES).collect()
    }
}

fn chunk_count(bytes: &[u8]) -> usize {
    bytes.len().div_ceil(ASSET_CHUNK_BYTES).max(1)
}

fn validate_transfer_size(bytes: &[u8]) -> NetResult<()> {
    if bytes.len() > MAX_TRANSFER_BYTES || chunk_count(bytes) as u32 > MAX_TRANSFER_CHUNKS {
        return Err(NetError::invalid("transfer exceeds the maximum size"));
    }
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    let mut output = String::with_capacity(64);
    for byte in digest {
        output.push(HEX[usize::from(byte >> 4)] as char);
        output.push(HEX[usize::from(byte & 15)] as char);
    }
    output
}

#[cfg(test)]
mod tests {
    use time::{Duration, OffsetDateTime};
    use wsd_core::{DeviceId, KeyAppearance, PageId};

    use super::*;

    fn revision(seconds: i64, count: u64, device: &str) -> Rev {
        Rev::new(
            count,
            OffsetDateTime::UNIX_EPOCH + Duration::seconds(seconds),
            DeviceId::from(device),
        )
    }

    fn key(title: &str, rev: Rev) -> Key {
        Key {
            appearance: KeyAppearance {
                title: title.into(),
                ..KeyAppearance::default()
            },
            rev,
            ..Key::default()
        }
    }

    #[test]
    fn config_patches_apply_changes_and_reject_stale_revisions() {
        let mut config = Config::new("Studio", DeviceId::from("host"));
        let profile_id = config.active_profile;
        let page_id = config.active_profile().unwrap().home;
        let newer = key("New", revision(20, 2, "user"));
        let stale = key("Stale", revision(10, 99, "z"));

        apply_config_changes(
            &mut config,
            [ConfigChange::Key {
                profile_id,
                page_id,
                index: 0,
                key: newer.clone(),
            }],
        )
        .unwrap();
        apply_config_changes(
            &mut config,
            [ConfigChange::Key {
                profile_id,
                page_id,
                index: 0,
                key: stale,
            }],
        )
        .unwrap();

        assert_eq!(config.active_profile().unwrap().pages[0].keys[&0], newer);
    }

    #[test]
    fn config_patches_reject_deferred_multi_steps_atomically() {
        let mut config = Config::new("Studio", DeviceId::from("host"));
        let original = config.clone();
        let profile_id = config.active_profile;
        let page_id = config.active_profile().unwrap().home;
        let mut invalid = key("Invalid", revision(20, 2, "user"));
        invalid.action = wsd_core::Action::Multi {
            steps: vec![wsd_core::ActionStep {
                action: wsd_core::Action::Plugin {
                    plugin_id: "sample".into(),
                    action_id: "run".into(),
                    settings: serde_json::json!({}),
                },
                delay_after_ms: 0,
            }],
        };

        let error = apply_config_changes(
            &mut config,
            [
                ConfigChange::Key {
                    profile_id,
                    page_id,
                    index: 0,
                    key: key("Valid", revision(20, 1, "user")),
                },
                ConfigChange::Key {
                    profile_id,
                    page_id,
                    index: 1,
                    key: invalid,
                },
            ],
        )
        .unwrap_err();

        assert!(error.to_string().contains("multi-action"));
        assert_eq!(config, original);
    }

    #[test]
    fn config_diff_targets_only_changed_keys() {
        let previous = Config::new("Studio", DeviceId::from("host"));
        let mut current = previous.clone();
        let profile_id = current.active_profile;
        let page_id = current.active_profile().unwrap().home;
        current.active_profile_mut().unwrap().pages[0]
            .keys
            .insert(2, key("Changed", revision(30, 1, "user")));

        let changes = config_changes(&previous, &current);
        assert_eq!(changes.len(), 1);
        assert!(matches!(
            changes[0],
            ConfigChange::Key {
                profile_id: p,
                page_id: q,
                index: 2,
                ..
            } if p == profile_id && q == page_id
        ));
    }

    #[test]
    fn asset_chunks_reassemble_and_detect_tampering() {
        let bytes = vec![37_u8; ASSET_CHUNK_BYTES + 13];
        let sha256 = sha256_hex(&bytes);
        let messages = asset_messages(&sha256, &bytes).unwrap();
        let mut assembler = MessageAssembler::new();
        let decoded = assembler
            .push(messages[0].clone())
            .unwrap()
            .map_or_else(
                || {
                    messages
                        .into_iter()
                        .skip(1)
                        .find_map(|message| assembler.push(message).unwrap())
                },
                Some,
            )
            .unwrap();
        assert_eq!(decoded, DecodedMessage::Asset { sha256, bytes });

        let mut assembler = MessageAssembler::new();
        let mut bad = AssetChunk {
            sha256: "a".repeat(64),
            index: 0,
            total: 1,
            data: BASE64.encode(b"not the digest"),
        };
        assert!(assembler.push(Message::AssetChunk(bad.clone())).is_err());
        bad.index = 1;
        assert!(
            MessageAssembler::new()
                .push(Message::AssetChunk(bad))
                .is_err()
        );
    }

    #[test]
    fn large_snapshots_are_chunked_and_round_trip() {
        let mut config = Config::new("Large", DeviceId::from("host"));
        for index in 0..500 {
            config.active_profile_mut().unwrap().pages[0].keys.insert(
                index as u8,
                key(
                    &format!("Key {index}: {}", "x".repeat(80)),
                    revision(5, 1, "host"),
                ),
            );
        }

        let messages = config_snapshot_messages(&config, 7).unwrap();
        assert!(messages.len() > 1);
        let mut assembler = MessageAssembler::new();
        let decoded = messages
            .into_iter()
            .filter_map(|message| assembler.push(message).unwrap())
            .next()
            .unwrap();
        assert_eq!(
            decoded,
            DecodedMessage::Message(Message::ConfigSnapshot {
                config,
                revision: 7
            })
        );
    }

    #[test]
    fn large_plugin_catalogs_are_chunked_and_round_trip() {
        let plugins = vec![RemotePluginDescriptor {
            id: "sample".into(),
            name: "Sample".into(),
            version: "1.0.0".into(),
            capabilities: Vec::new(),
            actions: vec![crate::RemotePluginActionDescriptor {
                id: "run".into(),
                name: "Run".into(),
                description: "Large schema".into(),
                settings_schema: serde_json::json!({
                    "type": "object",
                    "description": "x".repeat(INLINE_MESSAGE_BYTES)
                }),
            }],
        }];
        let messages = plugin_catalog_messages(plugins.clone(), 11).unwrap();
        assert!(messages.len() > 1);
        let mut assembler = MessageAssembler::new();
        let decoded = messages
            .into_iter()
            .filter_map(|message| assembler.push(message).unwrap())
            .next()
            .unwrap();
        assert_eq!(
            decoded,
            DecodedMessage::Message(Message::PluginCatalog {
                revision: 11,
                plugins
            })
        );
    }

    #[test]
    fn encrypted_config_requests_bind_room_and_revision() {
        let config = Config::new("Studio", DeviceId::from("host"));
        let secrets = RoomSecrets::from_parts(
            uuid::Uuid::new_v4(),
            [7_u8; crate::crypto::ROOM_PASSWORD_BYTES],
            [8_u8; crate::crypto::ROOM_SALT_BYTES],
        )
        .unwrap();
        let request = config_store_request(&secrets, &config, 9).unwrap();
        assert_eq!(request.room_id, secrets.room_id().to_string());
        assert_eq!(request.revision, 9);
        assert_eq!(BASE64.decode(&request.nonce).unwrap().len(), 24);
        assert!(request.signature_message().starts_with(&request.room_id));

        let encrypted = crate::crypto::EncryptedPayload {
            nonce: BASE64.decode(&request.nonce).unwrap().try_into().unwrap(),
            ciphertext: BASE64.decode(&request.ciphertext).unwrap(),
        };
        let associated_data = format!("wsd-config-v1|{}|9", secrets.room_id());
        let plaintext = secrets
            .crypto()
            .decrypt(&encrypted, associated_data.as_bytes())
            .unwrap();
        assert_eq!(Config::from_json(&plaintext).unwrap(), config);
    }

    #[test]
    fn rejects_patches_for_missing_parents() {
        let mut config = Config::default();
        assert!(
            apply_config_changes(
                &mut config,
                [ConfigChange::Page {
                    profile_id: uuid::Uuid::new_v4(),
                    page: Page {
                        id: PageId::new_v4(),
                        ..Page::default()
                    },
                }],
            )
            .is_err()
        );
    }
}
