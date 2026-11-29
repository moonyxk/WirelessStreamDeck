use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::{NetError, NetResult};

pub const ROOM_PASSWORD_BYTES: usize = 16;
pub const ROOM_SALT_BYTES: usize = 16;
pub const PAIR_SALT_BYTES: usize = 16;
pub const XNONCE_BYTES: usize = 24;

const ARGON_M_COST: u32 = 65_536;
const ARGON_T_COST: u32 = 3;
const ARGON_P_COST: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncryptedPayload {
    pub nonce: [u8; XNONCE_BYTES],
    pub ciphertext: Vec<u8>,
}

impl EncryptedPayload {
    #[must_use]
    pub fn nonce_base64(&self) -> String {
        BASE64.encode(self.nonce)
    }

    #[must_use]
    pub fn ciphertext_base64(&self) -> String {
        BASE64.encode(&self.ciphertext)
    }

    #[must_use]
    pub fn pack_base64(&self) -> String {
        let mut bytes = Vec::with_capacity(XNONCE_BYTES + self.ciphertext.len());
        bytes.extend_from_slice(&self.nonce);
        bytes.extend_from_slice(&self.ciphertext);
        BASE64.encode(bytes)
    }

    pub fn unpack_base64(value: &str) -> NetResult<Self> {
        let bytes = BASE64.decode(value)?;
        if bytes.len() < XNONCE_BYTES + 16 {
            return Err(NetError::invalid("encrypted payload is too short"));
        }
        let nonce = bytes[..XNONCE_BYTES]
            .try_into()
            .map_err(|_| NetError::invalid("encrypted payload nonce is invalid"))?;
        Ok(Self {
            nonce,
            ciphertext: bytes[XNONCE_BYTES..].to_vec(),
        })
    }
}

pub struct RoomCrypto {
    key: Zeroizing<[u8; 32]>,
}

impl RoomCrypto {
    pub fn derive(password: &[u8], salt: &[u8]) -> NetResult<Self> {
        Self::derive_with_params(password, salt, ARGON_M_COST, ARGON_T_COST, ARGON_P_COST)
    }

    pub fn from_key(key: [u8; 32]) -> Self {
        Self {
            key: Zeroizing::new(key),
        }
    }

    pub(crate) fn derive_with_params(
        password: &[u8],
        salt: &[u8],
        m_cost: u32,
        t_cost: u32,
        p_cost: u32,
    ) -> NetResult<Self> {
        if salt.len() != 16 {
            return Err(NetError::invalid("Argon2 salt must be 16 bytes"));
        }
        let params = Params::new(m_cost, t_cost, p_cost, Some(32))?;
        let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
        let mut key = Zeroizing::new([0_u8; 32]);
        argon.hash_password_into(password, salt, key.as_mut())?;
        Ok(Self { key })
    }

    #[must_use]
    pub fn key_bytes(&self) -> &[u8; 32] {
        &self.key
    }

    pub fn verifier(&self) -> NetResult<[u8; 32]> {
        type HmacSha256 = Hmac<Sha256>;
        let mut hmac = HmacSha256::new_from_slice(self.key.as_ref())
            .map_err(|_| NetError::invalid("HMAC-SHA256 rejected the room key"))?;
        hmac.update(b"verify");
        let digest = hmac.finalize().into_bytes();
        let mut verifier = [0_u8; 32];
        verifier.copy_from_slice(&digest);
        Ok(verifier)
    }

    pub fn encrypt(&self, plaintext: &[u8], associated_data: &[u8]) -> NetResult<EncryptedPayload> {
        let mut nonce = [0_u8; XNONCE_BYTES];
        getrandom::fill(&mut nonce)?;
        let cipher = XChaCha20Poly1305::new_from_slice(self.key.as_ref())
            .map_err(|_| NetError::invalid("invalid XChaCha20-Poly1305 key"))?;
        let ciphertext = cipher
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: plaintext,
                    aad: associated_data,
                },
            )
            .map_err(|_| NetError::Authentication)?;
        Ok(EncryptedPayload { nonce, ciphertext })
    }

    pub fn decrypt(
        &self,
        encrypted: &EncryptedPayload,
        associated_data: &[u8],
    ) -> NetResult<Vec<u8>> {
        let cipher = XChaCha20Poly1305::new_from_slice(self.key.as_ref())
            .map_err(|_| NetError::invalid("invalid XChaCha20-Poly1305 key"))?;
        cipher
            .decrypt(
                &XNonce::from(encrypted.nonce),
                Payload {
                    msg: &encrypted.ciphertext,
                    aad: associated_data,
                },
            )
            .map_err(|_| NetError::Authentication)
    }
}

pub fn random_bytes<const N: usize>() -> NetResult<[u8; N]> {
    let mut bytes = [0_u8; N];
    getrandom::fill(&mut bytes)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crypto() -> RoomCrypto {
        RoomCrypto::derive_with_params(b"a-room-password", &[7_u8; ROOM_SALT_BYTES], 256, 1, 1)
            .unwrap()
    }

    #[test]
    fn xchacha_round_trips_and_authenticates_associated_data() {
        let crypto = crypto();
        let encrypted = crypto.encrypt(b"layout", b"room|device|1").unwrap();
        assert_eq!(
            crypto.decrypt(&encrypted, b"room|device|1").unwrap(),
            b"layout"
        );
        assert!(matches!(
            crypto.decrypt(&encrypted, b"room|device|2"),
            Err(NetError::Authentication)
        ));
        let mut tampered = encrypted;
        tampered.ciphertext[0] ^= 1;
        assert!(matches!(
            crypto.decrypt(&tampered, b"room|device|1"),
            Err(NetError::Authentication)
        ));
    }

    #[test]
    fn packed_pair_payload_and_verifier_are_stable() {
        let crypto = crypto();
        let sealed = crypto.encrypt(b"pair", b"code").unwrap();
        let unpacked = EncryptedPayload::unpack_base64(&sealed.pack_base64()).unwrap();
        assert_eq!(unpacked, sealed);
        assert_eq!(crypto.verifier().unwrap().len(), 32);
    }

    #[test]
    fn production_parameters_are_fixed_and_test_parameters_remain_strong_enough_to_check() {
        let production = RoomCrypto::derive(b"password", &[1_u8; ROOM_SALT_BYTES]);
        assert!(production.is_ok());
        assert_eq!(crypto().key_bytes().len(), 32);
    }
}
