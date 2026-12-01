use sha2::{Digest, Sha256};
use thiserror::Error;
use time::OffsetDateTime;
use wsd_core::{Acl, AclEntry, AclGrant, Action, DeviceId};
use wsd_net::ConfigChange;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionRisk {
    Normal,
    Sensitive,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PermissionStatus {
    Allowed(AclGrant),
    Required,
    Expired,
    Denied,
}

#[derive(Debug, Error)]
pub enum PermissionError {
    #[error("action scope could not be serialized: {0}")]
    Serialize(#[from] serde_json::Error),
    #[error("invalid action configuration: {0}")]
    InvalidAction(#[from] wsd_core::ActionValidationError),
}

pub fn action_risk(action: &Action) -> ActionRisk {
    if matches!(
        action,
        Action::Launch { .. } | Action::Shell { .. } | Action::Http { .. } | Action::Plugin { .. }
    ) || matches!(
        action,
        Action::System { command } if matches!(
            command,
            wsd_core::SystemCommand::Lock
                | wsd_core::SystemCommand::SignOut
                | wsd_core::SystemCommand::Sleep
                | wsd_core::SystemCommand::Restart
                | wsd_core::SystemCommand::Shutdown
        )
    ) || matches!(
        action,
        Action::Multi { steps } if steps.iter().any(|step| action_risk(&step.action) == ActionRisk::Sensitive)
    ) {
        ActionRisk::Sensitive
    } else {
        ActionRisk::Normal
    }
}

pub fn sensitive_scopes(action: &Action) -> Result<Vec<String>, PermissionError> {
    action.validate()?;
    match action {
        Action::Launch { .. } => Ok(vec![hash_scope("launch", action)?]),
        Action::Shell { .. } => Ok(vec![hash_scope("shell", action)?]),
        Action::Http { .. } => Ok(vec![hash_scope("http", action)?]),
        Action::Plugin { .. } => Ok(vec![hash_scope("plugin", action)?]),
        Action::System {
            command:
                wsd_core::SystemCommand::Lock
                | wsd_core::SystemCommand::SignOut
                | wsd_core::SystemCommand::Sleep
                | wsd_core::SystemCommand::Restart
                | wsd_core::SystemCommand::Shutdown,
        } => Ok(vec![hash_scope("system", action)?]),
        Action::Multi { steps } => {
            let mut scopes = Vec::new();
            for step in steps {
                scopes.extend(sensitive_scopes(&step.action)?);
            }
            scopes.sort();
            scopes.dedup();
            Ok(scopes)
        }
        _ => Ok(Vec::new()),
    }
}

pub fn change_scopes(change: &ConfigChange) -> Result<Vec<String>, PermissionError> {
    let mut scopes = match change {
        ConfigChange::Profile(profile) => {
            profile
                .pages
                .iter()
                .try_fold(Vec::new(), |mut scopes, page| {
                    scopes.extend(page_scopes(page)?);
                    Ok::<_, PermissionError>(scopes)
                })?
        }
        ConfigChange::Page { page, .. } => page_scopes(page)?,
        ConfigChange::Key { key, .. } => {
            let mut scopes = sensitive_scopes(&key.action)?;
            for state in &key.states {
                scopes.extend(sensitive_scopes(&state.action)?);
            }
            scopes
        }
        ConfigChange::Dial { dial, .. } => [
            dial.turn_left.as_ref(),
            dial.turn_right.as_ref(),
            dial.press.as_ref(),
        ]
        .into_iter()
        .flatten()
        .try_fold(Vec::new(), |mut scopes, action| {
            scopes.extend(sensitive_scopes(action)?);
            Ok::<_, PermissionError>(scopes)
        })?,
        ConfigChange::Touchstrip { touchstrip, .. } => {
            let mut scopes = [
                touchstrip.swipe_left.as_ref(),
                touchstrip.swipe_right.as_ref(),
            ]
            .into_iter()
            .flatten()
            .try_fold(Vec::new(), |mut scopes, action| {
                scopes.extend(sensitive_scopes(action)?);
                Ok::<_, PermissionError>(scopes)
            })?;
            for segment in &touchstrip.segments {
                if let Some(action) = segment.tap.as_ref() {
                    scopes.extend(sensitive_scopes(action)?);
                }
            }
            scopes
        }
    };
    scopes.sort();
    scopes.dedup();
    Ok(scopes)
}

pub fn permission_status(
    acl: &Acl,
    device: &DeviceId,
    scope: &str,
    now: OffsetDateTime,
) -> PermissionStatus {
    let mut expired = false;
    for entry in acl
        .entries
        .iter()
        .filter(|entry| &entry.device == device && scope_matches(&entry.scope, scope))
    {
        match entry.grant {
            AclGrant::Denied => return PermissionStatus::Denied,
            AclGrant::Once | AclGrant::Permanent => {
                return PermissionStatus::Allowed(entry.grant);
            }
            AclGrant::Timed if entry.expires_at.is_some_and(|expires_at| expires_at > now) => {
                return PermissionStatus::Allowed(AclGrant::Timed);
            }
            AclGrant::Timed => expired = true,
        }
    }
    if expired {
        PermissionStatus::Expired
    } else {
        PermissionStatus::Required
    }
}

pub fn consume_once(acl: &mut Acl, device: &DeviceId, scope: &str) -> Option<AclEntry> {
    let index = acl.entries.iter().position(|entry| {
        &entry.device == device
            && entry.grant == AclGrant::Once
            && scope_matches(&entry.scope, scope)
    })?;
    Some(acl.entries.remove(index))
}

pub fn remove_expired(acl: &mut Acl, now: OffsetDateTime) -> Vec<AclEntry> {
    let mut expired = Vec::new();
    acl.entries.retain(|entry| {
        let is_expired = entry.grant == AclGrant::Timed
            && entry.expires_at.is_none_or(|expires_at| expires_at <= now);
        if is_expired {
            expired.push(entry.clone());
            false
        } else {
            true
        }
    });
    expired
}

fn page_scopes(page: &wsd_core::Page) -> Result<Vec<String>, PermissionError> {
    let mut scopes = Vec::new();
    for key in page.keys.values() {
        scopes.extend(sensitive_scopes(&key.action)?);
        for state in &key.states {
            scopes.extend(sensitive_scopes(&state.action)?);
        }
    }
    for dial in page.dials.values() {
        for action in [
            dial.turn_left.as_ref(),
            dial.turn_right.as_ref(),
            dial.press.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            scopes.extend(sensitive_scopes(action)?);
        }
    }
    if let Some(touchstrip) = page.touchstrip.as_ref() {
        for action in [
            touchstrip.swipe_left.as_ref(),
            touchstrip.swipe_right.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            scopes.extend(sensitive_scopes(action)?);
        }
        for action in touchstrip
            .segments
            .iter()
            .filter_map(|segment| segment.tap.as_ref())
        {
            scopes.extend(sensitive_scopes(action)?);
        }
    }
    scopes.sort();
    scopes.dedup();
    Ok(scopes)
}

fn hash_scope(prefix: &str, action: &Action) -> Result<String, PermissionError> {
    let bytes = serde_json::to_vec(action)?;
    let digest = Sha256::digest(bytes);
    Ok(format!(
        "{prefix}:sha256:{}",
        digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    ))
}

fn scope_matches(granted: &str, required: &str) -> bool {
    granted == required
        || granted
            .strip_suffix('*')
            .is_some_and(|prefix| required.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use time::Duration;
    use wsd_core::{AclEntry, HttpMethod, IntegrationOperation, Shell};

    use super::*;

    fn device() -> DeviceId {
        DeviceId::from("client")
    }

    #[test]
    fn scopes_are_stable_and_change_with_sensitive_action_contents() {
        let first = Action::Shell {
            command: "echo one".into(),
            shell: Shell::PowerShell,
        };
        let second = Action::Shell {
            command: "echo two".into(),
            shell: Shell::PowerShell,
        };
        let first_scope = sensitive_scopes(&first).unwrap();
        assert_eq!(first_scope, sensitive_scopes(&first).unwrap());
        assert_ne!(first_scope, sensitive_scopes(&second).unwrap());
        assert!(first_scope[0].starts_with("shell:sha256:"));
        assert!(
            sensitive_scopes(&Action::Hotkey {
                keys: vec!["CTRL+C".into()],
                hold: false,
            })
            .unwrap()
            .is_empty()
        );
    }

    #[test]
    fn risk_classification_covers_every_sensitive_action_family() {
        for action in [
            Action::Launch {
                path: "script.exe".into(),
                arguments: Vec::new(),
                working_directory: None,
            },
            Action::Http {
                url: "https://example.test".into(),
                method: HttpMethod::Post,
                headers: BTreeMap::new(),
                body: String::new(),
            },
            Action::Plugin {
                plugin_id: "sample".into(),
                action_id: "run".into(),
                settings: serde_json::json!({}),
            },
            Action::Obs {
                operation: IntegrationOperation {
                    name: "scene".into(),
                    parameters: BTreeMap::new(),
                },
            },
        ] {
            assert_eq!(
                matches!(action, Action::Obs { .. }),
                action_risk(&action) == ActionRisk::Normal
            );
        }
    }

    #[test]
    fn permission_scopes_reject_deferred_multi_steps() {
        let action = Action::Multi {
            steps: vec![wsd_core::ActionStep {
                action: Action::Plugin {
                    plugin_id: "sample".into(),
                    action_id: "run".into(),
                    settings: serde_json::json!({}),
                },
                delay_after_ms: 0,
            }],
        };

        assert!(matches!(
            sensitive_scopes(&action),
            Err(PermissionError::InvalidAction(_))
        ));
    }

    #[test]
    fn timed_and_once_grants_expire_or_are_consumed() {
        let now = OffsetDateTime::UNIX_EPOCH + Duration::minutes(10);
        let scope = "shell:sha256:abc";
        let mut acl = Acl {
            entries: vec![AclEntry {
                device: device(),
                scope: scope.into(),
                grant: AclGrant::Timed,
                expires_at: Some(now + Duration::minutes(15)),
                granted_by: DeviceId::from("host"),
                signature: "signature".into(),
            }],
            ..Acl::default()
        };
        assert_eq!(
            permission_status(&acl, &device(), scope, now),
            PermissionStatus::Allowed(AclGrant::Timed)
        );
        assert_eq!(
            permission_status(&acl, &device(), scope, now + Duration::minutes(16)),
            PermissionStatus::Expired
        );
        acl.entries[0].grant = AclGrant::Once;
        acl.entries[0].expires_at = None;
        assert!(consume_once(&mut acl, &device(), scope).is_some());
        assert_eq!(
            permission_status(&acl, &device(), scope, now),
            PermissionStatus::Required
        );
    }

    #[test]
    fn config_changes_find_sensitive_nested_actions() {
        let change = ConfigChange::Key {
            profile_id: uuid::Uuid::new_v4(),
            page_id: uuid::Uuid::new_v4(),
            index: 0,
            key: wsd_core::Key {
                action: Action::Shell {
                    command: "whoami".into(),
                    shell: Shell::default(),
                },
                ..wsd_core::Key::default()
            },
        };
        let scopes = change_scopes(&change).unwrap();
        assert_eq!(scopes.len(), 1);
        assert!(scopes[0].starts_with("shell:sha256:"));
    }
}
