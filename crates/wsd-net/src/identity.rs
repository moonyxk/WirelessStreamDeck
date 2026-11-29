use std::fs;
use std::io;
use std::path::Path;

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use zeroize::Zeroizing;

use crate::{NetError, NetResult};

pub struct DeviceIdentity {
    signing: SigningKey,
}

impl DeviceIdentity {
    pub fn load(path: &Path) -> NetResult<Self> {
        let bytes = fs::read(path)?;
        Self::from_storage(&bytes)
    }

    pub fn load_or_create(path: &Path) -> NetResult<Self> {
        match fs::read(path) {
            Ok(bytes) => Self::from_storage(&bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let mut secret = Zeroizing::new([0_u8; 32]);
                getrandom::fill(secret.as_mut())?;
                fastframe_file::write_private(path, secret.as_ref()).map_err(NetError::from)?;
                Ok(Self {
                    signing: SigningKey::from_bytes(&secret),
                })
            }
            Err(error) => Err(error.into()),
        }
    }

    fn from_storage(bytes: &[u8]) -> NetResult<Self> {
        let secret: [u8; 32] = bytes
            .try_into()
            .map_err(|_| NetError::invalid("identity.key must contain 32 bytes"))?;
        Ok(Self {
            signing: SigningKey::from_bytes(&secret),
        })
    }

    pub fn from_bytes(secret: [u8; 32]) -> Self {
        Self {
            signing: SigningKey::from_bytes(&secret),
        }
    }

    #[must_use]
    pub fn public_key_bytes(&self) -> [u8; 32] {
        self.signing.verifying_key().to_bytes()
    }

    #[must_use]
    pub fn public_key_base64(&self) -> String {
        BASE64.encode(self.public_key_bytes())
    }

    #[must_use]
    pub fn device_id(&self) -> String {
        self.public_key_base64()
    }

    #[must_use]
    pub fn sign(&self, message: &[u8]) -> Signature {
        self.signing.sign(message)
    }

    #[must_use]
    pub fn signature_base64(&self, message: &[u8]) -> String {
        BASE64.encode(self.sign(message).to_bytes())
    }

    #[must_use]
    pub fn verify(public_key_base64: &str, message: &[u8], signature_base64: &str) -> bool {
        let Ok(public_bytes) = BASE64.decode(public_key_base64) else {
            return false;
        };
        let Ok(public_bytes) = public_bytes.try_into() else {
            return false;
        };
        let Ok(signature_bytes) = BASE64.decode(signature_base64) else {
            return false;
        };
        let Ok(signature_bytes) = signature_bytes.try_into() else {
            return false;
        };
        let public_key = match VerifyingKey::from_bytes(&public_bytes) {
            Ok(public_key) => public_key,
            Err(_) => return false,
        };
        let signature = Signature::from_bytes(&signature_bytes);
        ed25519_dalek::Verifier::verify(&public_key, message, &signature).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_one_private_identity_and_verifies_signatures() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("identity.key");
        let identity = DeviceIdentity::load_or_create(&path).unwrap();
        let reloaded = DeviceIdentity::load_or_create(&path).unwrap();

        assert_eq!(identity.device_id(), reloaded.device_id());
        let signature = identity.signature_base64(b"hello");
        assert!(DeviceIdentity::verify(
            &identity.device_id(),
            b"hello",
            &signature
        ));
        assert!(!DeviceIdentity::verify(
            &identity.device_id(),
            b"tampered",
            &signature
        ));
    }
}
