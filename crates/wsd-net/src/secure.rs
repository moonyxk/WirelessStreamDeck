use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};

use crate::crypto::{EncryptedPayload, RoomCrypto};
use crate::protocol::{Envelope, Message, PROTOCOL_VERSION};
use crate::{DeviceIdentity, NetError, NetResult};

pub struct SecureChannel {
    identity: DeviceIdentity,
    room_crypto: RoomCrypto,
    sequence: u64,
    last_seen: BTreeMap<String, u64>,
}

impl SecureChannel {
    #[must_use]
    pub fn new(identity: DeviceIdentity, room_crypto: RoomCrypto) -> Self {
        Self {
            identity,
            room_crypto,
            sequence: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
                .try_into()
                .unwrap_or(1),
            last_seen: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn device_id(&self) -> String {
        self.identity.device_id()
    }

    pub fn seal(&mut self, recipient: &str, message: &Message) -> NetResult<Envelope> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or_else(|| NetError::invalid("message sequence overflow"))?;
        let mut envelope = Envelope {
            v: PROTOCOL_VERSION,
            from: self.identity.device_id(),
            to: recipient.to_owned(),
            seq: self.sequence,
            nonce: String::new(),
            ct: String::new(),
            sig: String::new(),
        };
        let plaintext = serde_json::to_vec(message)?;
        let encrypted = self
            .room_crypto
            .encrypt(&plaintext, envelope.associated_data().as_bytes())?;
        envelope.nonce = BASE64.encode(encrypted.nonce);
        envelope.ct = BASE64.encode(&encrypted.ciphertext);
        envelope.sig = self
            .identity
            .signature_base64(envelope.signature_message().as_bytes());
        Ok(envelope)
    }

    pub fn open(&mut self, envelope: &Envelope, peer_public_key: &str) -> NetResult<Message> {
        if envelope.v != PROTOCOL_VERSION {
            return Err(NetError::invalid(format!(
                "unsupported protocol version {}",
                envelope.v
            )));
        }
        if envelope.to != "*" && envelope.to != self.device_id() {
            return Err(NetError::invalid("message was addressed to another device"));
        }
        if !DeviceIdentity::verify(
            peer_public_key,
            envelope.signature_message().as_bytes(),
            &envelope.sig,
        ) {
            return Err(NetError::Authentication);
        }
        if envelope.from != peer_public_key {
            return Err(NetError::invalid(
                "envelope from field does not match the signing key",
            ));
        }
        if envelope.seq == 0
            || self
                .last_seen
                .get(&envelope.from)
                .is_some_and(|seen| envelope.seq <= *seen)
        {
            return Err(NetError::invalid(
                "replayed or non-monotonic message sequence",
            ));
        }

        let encrypted = EncryptedPayload {
            nonce: BASE64
                .decode(&envelope.nonce)?
                .try_into()
                .map_err(|_| NetError::invalid("nonce must contain 24 bytes"))?,
            ciphertext: BASE64.decode(&envelope.ct)?,
        };
        let plaintext = self
            .room_crypto
            .decrypt(&encrypted, envelope.associated_data().as_bytes())?;
        let message = serde_json::from_slice(&plaintext)?;
        self.last_seen.insert(envelope.from.clone(), envelope.seq);
        Ok(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::RoomCrypto;
    use crate::protocol::Role;

    fn identity(byte: u8) -> DeviceIdentity {
        DeviceIdentity::from_bytes([byte; 32])
    }

    fn room_key() -> RoomCrypto {
        RoomCrypto::from_key([9_u8; 32])
    }

    #[test]
    fn signed_encrypted_messages_round_trip_and_reject_replay() {
        let host = identity(1);
        let client = identity(2);
        let host_id = host.device_id();
        let mut sender = SecureChannel::new(host, room_key());
        let mut receiver = SecureChannel::new(client, room_key());
        let envelope = sender
            .seal(
                &receiver.device_id(),
                &Message::Hello {
                    role: Role::Host,
                    device_name: "PC".into(),
                    deck_models: Vec::new(),
                    public_key: host_id.clone(),
                    app_version: "0.1.0".into(),
                },
            )
            .unwrap();

        assert!(matches!(
            receiver.open(&envelope, &host_id).unwrap(),
            Message::Hello {
                role: Role::Host,
                ..
            }
        ));
        assert!(matches!(
            receiver.open(&envelope, &host_id),
            Err(NetError::Invalid(_))
        ));
    }

    #[test]
    fn signed_encrypted_snapshot_accepts_populated_page() {
        let host = identity(5);
        let host_id = host.device_id();
        let mut sender = SecureChannel::new(host, room_key());
        let mut receiver = SecureChannel::new(identity(6), room_key());
        let mut config = wsd_core::Config::new("Studio", wsd_core::DeviceId::from("host"));
        let page = &mut config.active_profile_mut().unwrap().pages[0];
        page.keys.insert(0, wsd_core::Key::default());
        page.dials.insert(1, wsd_core::Dial::default());
        let message = Message::ConfigSnapshot {
            config,
            revision: 1,
        };
        let envelope = sender.seal(&receiver.device_id(), &message).unwrap();
        assert_eq!(receiver.open(&envelope, &host_id).unwrap(), message);
    }

    #[test]
    fn tampered_ciphertext_or_signature_is_rejected() {
        let sender_identity = identity(3);
        let sender_id = sender_identity.device_id();
        let mut sender = SecureChannel::new(sender_identity, room_key());
        let mut receiver = SecureChannel::new(identity(4), room_key());
        let mut envelope = sender
            .seal(
                &receiver.device_id(),
                &Message::Reject {
                    reason: "version".into(),
                },
            )
            .unwrap();
        envelope.ct.push('A');
        assert!(matches!(
            receiver.open(&envelope, &sender_id),
            Err(NetError::Authentication | NetError::Base64(_))
        ));
    }
}
