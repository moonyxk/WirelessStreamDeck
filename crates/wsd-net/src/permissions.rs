use time::format_description::well_known::Rfc3339;
use wsd_core::{AclEntry, AclGrant, DeviceId};

use crate::{DeviceIdentity, NetError, NetResult};

pub fn sign_acl_entry(identity: &DeviceIdentity, entry: &mut AclEntry) -> NetResult<()> {
    if entry.grant == AclGrant::Denied {
        return Err(NetError::invalid("denied ACL entries are not signed"));
    }
    entry.granted_by = DeviceId::from(identity.device_id());
    entry.signature = identity.signature_base64(acl_signature_message(entry)?.as_bytes());
    Ok(())
}

pub fn verify_acl_entry(host_public_key: &str, entry: &AclEntry) -> NetResult<bool> {
    if entry.grant == AclGrant::Denied || entry.granted_by.as_str() != host_public_key {
        return Ok(false);
    }
    Ok(DeviceIdentity::verify(
        host_public_key,
        acl_signature_message(entry)?.as_bytes(),
        &entry.signature,
    ))
}

pub fn acl_signature_message(entry: &AclEntry) -> NetResult<String> {
    let grant = match entry.grant {
        AclGrant::Denied => "denied",
        AclGrant::Once => "once",
        AclGrant::Timed => "timed",
        AclGrant::Permanent => "permanent",
    };
    let expires_at = entry
        .expires_at
        .map(|expires_at| expires_at.format(&Rfc3339))
        .transpose()
        .map_err(|error| NetError::invalid(error.to_string()))?
        .unwrap_or_default();
    Ok([
        "wsd-acl-v1",
        entry.device.as_str(),
        &entry.scope,
        grant,
        &expires_at,
        entry.granted_by.as_str(),
    ]
    .join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::{Duration, OffsetDateTime};

    #[test]
    fn host_signed_acl_entries_verify_and_detect_tampering() {
        let identity = DeviceIdentity::from_bytes([7_u8; 32]);
        let mut entry = AclEntry {
            device: DeviceId::from("client"),
            scope: "shell:sha256:abc".into(),
            grant: AclGrant::Timed,
            expires_at: Some(OffsetDateTime::UNIX_EPOCH + Duration::minutes(30)),
            granted_by: DeviceId::default(),
            signature: String::new(),
        };
        sign_acl_entry(&identity, &mut entry).unwrap();
        assert!(verify_acl_entry(&identity.device_id(), &entry).unwrap());

        entry.scope.push_str("changed");
        assert!(!verify_acl_entry(&identity.device_id(), &entry).unwrap());
    }

    #[test]
    fn acl_signing_rejects_untrusted_grant_source_and_denials() {
        let identity = DeviceIdentity::from_bytes([8_u8; 32]);
        let mut denied = AclEntry {
            device: DeviceId::from("client"),
            scope: "shell:*".into(),
            grant: AclGrant::Denied,
            ..AclEntry::default()
        };
        assert!(sign_acl_entry(&identity, &mut denied).is_err());
        denied.grant = AclGrant::Permanent;
        sign_acl_entry(&identity, &mut denied).unwrap();
        denied.granted_by = DeviceId::from("admin");
        assert!(!verify_acl_entry(&identity.device_id(), &denied).unwrap());
    }
}
