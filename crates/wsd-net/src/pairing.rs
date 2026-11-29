use std::fs;
use std::path::Path;

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::crypto::{
    EncryptedPayload, PAIR_SALT_BYTES, ROOM_PASSWORD_BYTES, ROOM_SALT_BYTES, RoomCrypto,
    random_bytes,
};
use crate::{DeviceIdentity, NetError, NetResult};

const PAIR_AAD: &[u8] = b"wsd-pair-v1";
const BASE32_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

#[derive(Serialize, Deserialize)]
struct PairingPackage {
    room_id: Uuid,
    password: String,
    room_salt: String,
    host_public_key: String,
}

pub struct RoomSecrets {
    room_id: Uuid,
    password: [u8; ROOM_PASSWORD_BYTES],
    salt: [u8; ROOM_SALT_BYTES],
    crypto: RoomCrypto,
}

impl RoomSecrets {
    pub fn create(room_id: Uuid) -> NetResult<Self> {
        Self::from_parts(room_id, random_bytes()?, random_bytes()?)
    }

    pub fn from_parts(
        room_id: Uuid,
        password: [u8; ROOM_PASSWORD_BYTES],
        salt: [u8; ROOM_SALT_BYTES],
    ) -> NetResult<Self> {
        let crypto = RoomCrypto::derive(&password, &salt)?;
        Ok(Self {
            room_id,
            password,
            salt,
            crypto,
        })
    }

    #[must_use]
    pub fn room_id(&self) -> Uuid {
        self.room_id
    }

    #[must_use]
    pub fn display_password(&self) -> String {
        base32(&self.password)
    }

    #[must_use]
    pub fn salt_base64(&self) -> String {
        BASE64.encode(self.salt)
    }

    pub fn verifier_base64(&self) -> NetResult<String> {
        Ok(BASE64.encode(self.crypto.verifier()?))
    }

    #[must_use]
    pub fn crypto(&self) -> &RoomCrypto {
        &self.crypto
    }

    #[must_use]
    pub fn into_crypto(self) -> RoomCrypto {
        self.crypto
    }

    #[must_use]
    pub fn password_base64(&self) -> String {
        BASE64.encode(self.password)
    }

    pub fn set_room_id(&mut self, room_id: Uuid) {
        self.room_id = room_id;
    }

    pub fn room_request(&self, identity: &DeviceIdentity) -> NetResult<RoomCreateRequest> {
        Ok(RoomCreateRequest {
            salt: self.salt_base64(),
            host_pubkey: identity.public_key_base64(),
            verifier: self.verifier_base64()?,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RoomCreateRequest {
    pub salt: String,
    pub host_pubkey: String,
    pub verifier: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingRequest {
    pub room_id: String,
    pub code_hash: String,
    pub salt_code: String,
    pub payload: String,
    pub ttl_seconds: u16,
    pub signature: String,
}

impl PairingRequest {
    #[must_use]
    pub fn signature_message(&self) -> String {
        [
            "wsd-pair-v1",
            &self.room_id,
            &self.code_hash,
            &self.salt_code,
            &self.payload,
            &self.ttl_seconds.to_string(),
        ]
        .join("\n")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairingCode {
    pub code: String,
    pub request: PairingRequest,
}

impl PairingCode {
    pub fn create(
        identity: &DeviceIdentity,
        secrets: &RoomSecrets,
        ttl_seconds: u16,
    ) -> NetResult<Self> {
        let code = random_pairing_code()?;
        Self::for_code(identity, secrets, &code, ttl_seconds, true)
    }

    fn for_code(
        identity: &DeviceIdentity,
        secrets: &RoomSecrets,
        code: &str,
        ttl_seconds: u16,
        production_kdf: bool,
    ) -> NetResult<Self> {
        validate_code(code)?;
        if ttl_seconds == 0 || ttl_seconds > 600 {
            return Err(NetError::invalid("pairing TTL must be 1..=600 seconds"));
        }
        let pair_salt = random_bytes::<PAIR_SALT_BYTES>()?;
        let pair_crypto = if production_kdf {
            RoomCrypto::derive(code.as_bytes(), &pair_salt)?
        } else {
            RoomCrypto::derive_with_params(code.as_bytes(), &pair_salt, 256, 1, 1)?
        };
        let package = PairingPackage {
            room_id: secrets.room_id,
            password: BASE64.encode(secrets.password),
            room_salt: BASE64.encode(secrets.salt),
            host_public_key: identity.public_key_base64(),
        };
        let encrypted = pair_crypto.encrypt(&serde_json::to_vec(&package)?, PAIR_AAD)?;
        let mut request = PairingRequest {
            room_id: secrets.room_id.to_string(),
            code_hash: pair_code_hash(code),
            salt_code: BASE64.encode(pair_salt),
            payload: encrypted.pack_base64(),
            ttl_seconds,
            signature: String::new(),
        };
        request.signature = identity.signature_base64(request.signature_message().as_bytes());
        Ok(Self {
            code: code.to_owned(),
            request,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingResolveResponse {
    pub salt_code: String,
    pub payload: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DeletePairRequest {
    pub room_id: String,
    pub code_hash: String,
    pub signature: String,
}

impl DeletePairRequest {
    pub fn new(identity: &DeviceIdentity, room_id: Uuid, code_hash: impl Into<String>) -> Self {
        let mut request = Self {
            room_id: room_id.to_string(),
            code_hash: code_hash.into(),
            signature: String::new(),
        };
        request.signature = identity.signature_base64(request.signature_message().as_bytes());
        request
    }

    #[must_use]
    pub fn signature_message(&self) -> String {
        ["wsd-pair-delete-v1", &self.room_id, &self.code_hash].join("\n")
    }
}

pub struct ResolvedRoom {
    pub secrets: RoomSecrets,
    pub host_public_key: String,
}

impl ResolvedRoom {
    pub fn resolve(code: &str, response: PairingResolveResponse) -> NetResult<Self> {
        Self::resolve_with_kdf(code, response, true)
    }

    fn resolve_with_kdf(
        code: &str,
        response: PairingResolveResponse,
        production_kdf: bool,
    ) -> NetResult<Self> {
        validate_code(code)?;
        let salt = BASE64.decode(response.salt_code)?;
        let salt: [u8; PAIR_SALT_BYTES] = salt
            .try_into()
            .map_err(|_| NetError::invalid("pair salt must contain 16 bytes"))?;
        let pair_crypto = if production_kdf {
            RoomCrypto::derive(code.as_bytes(), &salt)?
        } else {
            RoomCrypto::derive_with_params(code.as_bytes(), &salt, 256, 1, 1)?
        };
        let encrypted = EncryptedPayload::unpack_base64(&response.payload)?;
        let plaintext = pair_crypto.decrypt(&encrypted, PAIR_AAD)?;
        let package: PairingPackage = serde_json::from_slice(&plaintext)?;
        let password = BASE64.decode(package.password)?;
        let password: [u8; ROOM_PASSWORD_BYTES] = password
            .try_into()
            .map_err(|_| NetError::invalid("room password must contain 16 bytes"))?;
        let room_salt = BASE64.decode(package.room_salt)?;
        let room_salt: [u8; ROOM_SALT_BYTES] = room_salt
            .try_into()
            .map_err(|_| NetError::invalid("room salt must contain 16 bytes"))?;
        let host_bytes = BASE64.decode(&package.host_public_key)?;
        if host_bytes.len() != 32 {
            return Err(NetError::invalid("host public key must contain 32 bytes"));
        }
        let secrets = if production_kdf {
            RoomSecrets::from_parts(package.room_id, password, room_salt)?
        } else {
            let crypto = RoomCrypto::derive_with_params(&password, &room_salt, 256, 1, 1)?;
            RoomSecrets {
                room_id: package.room_id,
                password,
                salt: room_salt,
                crypto,
            }
        };
        Ok(Self {
            secrets,
            host_public_key: package.host_public_key,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomMaterial {
    pub room_id: Uuid,
    pub password: String,
    pub room_salt: String,
    pub host_public_key: String,
}

impl RoomMaterial {
    #[must_use]
    pub fn for_host(identity: &DeviceIdentity, secrets: &RoomSecrets) -> Self {
        Self {
            room_id: secrets.room_id(),
            password: secrets.password_base64(),
            room_salt: secrets.salt_base64(),
            host_public_key: identity.public_key_base64(),
        }
    }

    #[must_use]
    pub fn from_resolved(room: &ResolvedRoom) -> Self {
        Self {
            room_id: room.secrets.room_id(),
            password: room.secrets.password_base64(),
            room_salt: room.secrets.salt_base64(),
            host_public_key: room.host_public_key.clone(),
        }
    }

    pub fn secrets(&self) -> NetResult<RoomSecrets> {
        let password = BASE64.decode(&self.password)?;
        let password: [u8; ROOM_PASSWORD_BYTES] = password
            .try_into()
            .map_err(|_| NetError::invalid("stored room password must contain 16 bytes"))?;
        let salt = BASE64.decode(&self.room_salt)?;
        let salt: [u8; ROOM_SALT_BYTES] = salt
            .try_into()
            .map_err(|_| NetError::invalid("stored room salt must contain 16 bytes"))?;
        RoomSecrets::from_parts(self.room_id, password, salt)
    }

    pub fn load(path: &Path) -> NetResult<Self> {
        let bytes = fs::read(path)?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    pub fn save_private(&self, path: &Path) -> NetResult<()> {
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        fastframe_file::write_private(path, &bytes).map_err(NetError::from)
    }
}

pub fn pair_code_hash(code: &str) -> String {
    Sha256::digest(code.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn validate_code(code: &str) -> NetResult<()> {
    if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(NetError::invalid("pairing code must contain six digits"));
    }
    Ok(())
}

pub fn validate_pairing_code(code: &str) -> NetResult<()> {
    validate_code(code)
}

fn random_pairing_code() -> NetResult<String> {
    const LIMIT: u32 = 4_000_000_000;
    loop {
        let bytes = random_bytes::<4>()?;
        let value = u32::from_le_bytes(bytes);
        if value < LIMIT {
            return Ok(format!("{:06}", value % 1_000_000));
        }
    }
}

fn base32(bytes: &[u8]) -> String {
    let mut value = 0_u32;
    let mut bits = 0;
    let mut output = String::new();
    for byte in bytes {
        value = (value << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            output.push(BASE32_ALPHABET[((value >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        output.push(BASE32_ALPHABET[((value << (5 - bits)) & 31) as usize] as char);
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DeviceIdentity;

    #[test]
    fn pairing_code_encrypts_room_material_and_signs_the_api_request() {
        let identity = DeviceIdentity::from_bytes([1_u8; 32]);
        let secrets = RoomSecrets::from_parts(
            Uuid::from_u128(1),
            [3_u8; ROOM_PASSWORD_BYTES],
            [4_u8; ROOM_SALT_BYTES],
        )
        .unwrap();
        let pairing = PairingCode::for_code(&identity, &secrets, "123456", 600, false).unwrap();

        assert!(DeviceIdentity::verify(
            &identity.device_id(),
            pairing.request.signature_message().as_bytes(),
            &pairing.request.signature
        ));
        assert_eq!(pairing.request.code_hash, pair_code_hash("123456"));

        let resolved = ResolvedRoom::resolve_with_kdf(
            "123456",
            PairingResolveResponse {
                salt_code: pairing.request.salt_code,
                payload: pairing.request.payload,
            },
            false,
        )
        .unwrap();
        assert_eq!(resolved.secrets.room_id(), secrets.room_id());
        assert_eq!(resolved.secrets.salt, secrets.salt);
        assert_eq!(resolved.host_public_key, identity.device_id());
    }

    #[test]
    fn tampered_pairing_payload_and_wrong_code_are_rejected() {
        let identity = DeviceIdentity::from_bytes([2_u8; 32]);
        let secrets = RoomSecrets::from_parts(
            Uuid::from_u128(2),
            [5_u8; ROOM_PASSWORD_BYTES],
            [6_u8; ROOM_SALT_BYTES],
        )
        .unwrap();
        let pairing = PairingCode::for_code(&identity, &secrets, "654321", 600, false).unwrap();
        let response = PairingResolveResponse {
            salt_code: pairing.request.salt_code,
            payload: pairing.request.payload,
        };
        assert!(ResolvedRoom::resolve_with_kdf("111111", response.clone(), false).is_err());
        let mut bytes = BASE64.decode(response.payload).unwrap();
        bytes[30] ^= 1;
        let tampered = PairingResolveResponse {
            payload: BASE64.encode(bytes),
            ..response
        };
        assert!(ResolvedRoom::resolve_with_kdf("654321", tampered, false).is_err());
    }

    #[test]
    fn random_room_password_is_a_128_bit_base32_value() {
        let secrets = RoomSecrets::from_parts(
            Uuid::from_u128(3),
            [0_u8; ROOM_PASSWORD_BYTES],
            [8_u8; ROOM_SALT_BYTES],
        )
        .unwrap();
        let password = secrets.display_password();
        assert_eq!(password.len(), 26);
        assert!(password.bytes().all(|byte| BASE32_ALPHABET.contains(&byte)));
    }

    #[test]
    fn room_material_round_trips_through_private_storage() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("room.json");
        let identity = DeviceIdentity::from_bytes([1_u8; 32]);
        let secrets = RoomSecrets::from_parts(
            Uuid::new_v4(),
            [2_u8; ROOM_PASSWORD_BYTES],
            [3_u8; ROOM_SALT_BYTES],
        )
        .unwrap();
        let material = RoomMaterial::for_host(&identity, &secrets);

        material.save_private(&path).unwrap();
        let loaded = RoomMaterial::load(&path).unwrap();

        assert_eq!(loaded, material);
        assert_eq!(loaded.secrets().unwrap().room_id(), secrets.room_id());
    }
}
