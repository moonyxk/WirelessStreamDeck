use std::collections::BTreeMap;

use crate::{Config, Dial, Key, Page, Profile, Rev, Touchstrip};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MergeReport {
    pub added: usize,
    pub replaced: usize,
    pub unchanged: usize,
}

impl MergeReport {
    #[must_use]
    pub fn changed(&self) -> bool {
        self.added != 0 || self.replaced != 0
    }

    fn combine(&mut self, other: Self) {
        self.added += other.added;
        self.replaced += other.replaced;
        self.unchanged += other.unchanged;
    }
}

impl Config {
    #[must_use]
    pub fn merge_from(&mut self, incoming: &Self) -> MergeReport {
        let mut report = MergeReport::default();
        for incoming_profile in &incoming.profiles {
            match self
                .profiles
                .iter_mut()
                .find(|profile| profile.id == incoming_profile.id)
            {
                Some(local_profile) => {
                    report.combine(merge_profile(local_profile, incoming_profile))
                }
                None => {
                    self.profiles.push(incoming_profile.clone());
                    report.added += 1;
                }
            }
        }
        report
    }
}

fn merge_profile(local: &mut Profile, incoming: &Profile) -> MergeReport {
    let mut report = MergeReport::default();
    if incoming.rev.is_newer_than(&local.rev) {
        local.name.clone_from(&incoming.name);
        local.home = incoming.home;
        local.rev.clone_from(&incoming.rev);
        report.replaced += 1;
    } else {
        report.unchanged += 1;
    }

    for incoming_page in &incoming.pages {
        match local
            .pages
            .iter_mut()
            .find(|page| page.id == incoming_page.id)
        {
            Some(local_page) => report.combine(merge_page(local_page, incoming_page)),
            None => {
                local.pages.push(incoming_page.clone());
                report.added += 1;
            }
        }
    }
    report
}

fn merge_page(local: &mut Page, incoming: &Page) -> MergeReport {
    let mut report = MergeReport::default();
    if incoming.rev.is_newer_than(&local.rev) {
        local.name.clone_from(&incoming.name);
        local.rev.clone_from(&incoming.rev);
        report.replaced += 1;
    } else {
        report.unchanged += 1;
    }

    report.combine(merge_map(&mut local.keys, &incoming.keys, |key: &Key| {
        &key.rev
    }));
    report.combine(merge_map(
        &mut local.dials,
        &incoming.dials,
        |dial: &Dial| &dial.rev,
    ));
    report.combine(merge_touchstrip(
        &mut local.touchstrip,
        incoming.touchstrip.as_ref(),
    ));
    report
}

fn merge_map<T: Clone>(
    local: &mut BTreeMap<u8, T>,
    incoming: &BTreeMap<u8, T>,
    revision: impl Fn(&T) -> &Rev,
) -> MergeReport {
    let mut report = MergeReport::default();
    for (index, incoming_value) in incoming {
        match local.get_mut(index) {
            Some(local_value) => {
                if revision(incoming_value).is_newer_than(revision(local_value)) {
                    incoming_value.clone_into(local_value);
                    report.replaced += 1;
                } else {
                    report.unchanged += 1;
                }
            }
            None => {
                local.insert(*index, incoming_value.clone());
                report.added += 1;
            }
        }
    }
    report
}

fn merge_touchstrip(local: &mut Option<Touchstrip>, incoming: Option<&Touchstrip>) -> MergeReport {
    let Some(incoming) = incoming else {
        return MergeReport {
            unchanged: 1,
            ..MergeReport::default()
        };
    };

    match local {
        Some(local) => {
            if incoming.rev.is_newer_than(&local.rev) {
                incoming.clone_into(local);
                MergeReport {
                    replaced: 1,
                    ..MergeReport::default()
                }
            } else {
                MergeReport {
                    unchanged: 1,
                    ..MergeReport::default()
                }
            }
        }
        None => {
            *local = Some(incoming.clone());
            MergeReport {
                added: 1,
                ..MergeReport::default()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use time::{Duration, OffsetDateTime};

    use super::*;
    use crate::{Action, DeviceId, KeyAppearance};

    fn revision(seconds: i64, counter: u64, device: &str) -> Rev {
        Rev::new(
            counter,
            OffsetDateTime::UNIX_EPOCH + Duration::seconds(seconds),
            DeviceId::from(device),
        )
    }

    fn config_with_key(rev: Rev, title: &str) -> Config {
        let creator = rev.updated_by.clone();
        let mut config = Config::new("Profile", creator);
        let page = config
            .active_profile_mut()
            .unwrap()
            .pages
            .first_mut()
            .unwrap();
        page.keys.insert(
            0,
            Key {
                action: Action::Url {
                    url: format!("https://{title}.example"),
                    browser: None,
                },
                appearance: KeyAppearance {
                    title: title.into(),
                    ..KeyAppearance::default()
                },
                states: Vec::new(),
                rev,
            },
        );
        config
    }

    #[test]
    fn newer_key_timestamp_replaces_the_whole_key() {
        let mut local = config_with_key(revision(10, 1, "a"), "old");
        let mut incoming = config_with_key(revision(11, 1, "a"), "new");
        incoming.active_profile = local.active_profile;
        incoming.profiles[0].id = local.profiles[0].id;
        incoming.profiles[0].home = local.profiles[0].home;
        incoming.profiles[0].pages[0].id = local.profiles[0].pages[0].id;

        let report = local.merge_from(&incoming);

        assert!(report.changed());
        assert_eq!(
            local.active_profile().unwrap().pages[0].keys[&0]
                .appearance
                .title,
            "new"
        );
    }

    #[test]
    fn lww_tie_breaks_by_device_then_revision() {
        let mut local = config_with_key(revision(10, 99, "a"), "local");
        let mut incoming = local.clone();
        let incoming_key = &mut incoming.active_profile_mut().unwrap().pages[0]
            .keys
            .get_mut(&0)
            .unwrap();
        incoming_key.rev = revision(10, 1, "b");
        incoming_key.appearance.title = "device-b".into();

        let report = local.merge_from(&incoming);
        assert!(report.changed());
        assert_eq!(
            local.active_profile().unwrap().pages[0].keys[&0]
                .appearance
                .title,
            "device-b"
        );

        let mut same_device_new_rev = incoming.clone();
        let key = same_device_new_rev.active_profile_mut().unwrap().pages[0]
            .keys
            .get_mut(&0)
            .unwrap();
        key.rev = revision(10, 2, "b");
        key.appearance.title = "newer-rev".into();

        let report = local.merge_from(&same_device_new_rev);
        assert!(report.changed());
        assert_eq!(
            local.active_profile().unwrap().pages[0].keys[&0]
                .appearance
                .title,
            "newer-rev"
        );
    }

    #[test]
    fn keeps_parent_revisions_independent_from_child_keys() {
        let mut local = config_with_key(revision(10, 1, "a"), "old");
        let mut incoming = local.clone();
        incoming.active_profile_mut().unwrap().rev = revision(9, 50, "z");
        let key = incoming.active_profile_mut().unwrap().pages[0]
            .keys
            .get_mut(&0)
            .unwrap();
        key.rev = revision(11, 1, "a");
        key.appearance.title = "new-child".into();
        incoming.active_profile_mut().unwrap().name = "stale-parent".into();

        let report = local.merge_from(&incoming);
        assert!(report.changed());

        assert_eq!(local.active_profile().unwrap().name, "Profile");
        assert_eq!(
            local.active_profile().unwrap().pages[0].keys[&0]
                .appearance
                .title,
            "new-child"
        );
    }
}
