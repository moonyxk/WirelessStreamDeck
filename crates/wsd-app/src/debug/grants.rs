//! The local System-Admin rights the debug login unlocks. They live in memory
//! only: closing the debug window ends them unless the admin chose to keep some.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Unlock {
    /// Every screen and settings category, whatever the role.
    AllScreens,
    /// Role changes and blocks without a confirmation dialog.
    SkipConfirmations,
    /// The log level chosen in the debug window.
    VerboseLogging,
}

impl Unlock {
    pub const ALL: [Self; 3] = [
        Self::AllScreens,
        Self::SkipConfirmations,
        Self::VerboseLogging,
    ];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::AllScreens => "All screens regardless of role",
            Self::SkipConfirmations => "Role changes and blocks without confirmation",
            Self::VerboseLogging => "Chosen log level",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// Ends with the debug window.
    UntilClose,
    OneHour,
    /// Ends when the app quits.
    UntilRestart,
}

impl Keep {
    pub const ALL: [Self; 3] = [Self::UntilClose, Self::OneHour, Self::UntilRestart];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::UntilClose => "Until the debug window closes",
            Self::OneHour => "For 1 hour",
            Self::UntilRestart => "Until the app restarts",
        }
    }
}

#[derive(Debug, Default)]
pub struct Grants {
    /// The debug window is open with a verified login: everything is unlocked.
    session: bool,
    /// Unlocks that outlive the window, with their end (`None` = until restart).
    kept: BTreeMap<Unlock, Option<Instant>>,
}

impl Grants {
    pub fn start_session(&mut self) {
        self.session = true;
    }

    /// Ends the window's session; kept unlocks stay.
    pub fn end_session(&mut self) {
        self.session = false;
    }

    #[must_use]
    pub fn session(&self) -> bool {
        self.session
    }

    #[must_use]
    pub fn active(&self, unlock: Unlock, now: Instant) -> bool {
        self.session
            || self
                .kept
                .get(&unlock)
                .is_some_and(|until| until.is_none_or(|until| now < until))
    }

    #[must_use]
    pub fn any_active(&self, now: Instant) -> bool {
        Unlock::ALL.iter().any(|unlock| self.active(*unlock, now))
    }

    /// Replaces the kept unlocks with `unlocks` for `keep`.
    pub fn keep(&mut self, unlocks: &[Unlock], keep: Keep, now: Instant) {
        self.kept.clear();
        let until = match keep {
            Keep::UntilClose => return,
            Keep::OneHour => Some(now + Duration::from_secs(60 * 60)),
            Keep::UntilRestart => None,
        };
        for unlock in unlocks {
            self.kept.insert(*unlock, until);
        }
    }

    #[must_use]
    pub fn kept(&self) -> &BTreeMap<Unlock, Option<Instant>> {
        &self.kept
    }

    pub fn revoke_all(&mut self) {
        self.session = false;
        self.kept.clear();
    }

    /// Drops kept unlocks that ran out and returns them.
    pub fn expire(&mut self, now: Instant) -> Vec<Unlock> {
        let expired = self
            .kept
            .iter()
            .filter(|(_, until)| until.is_some_and(|until| now >= until))
            .map(|(unlock, _)| *unlock)
            .collect::<Vec<_>>();
        for unlock in &expired {
            self.kept.remove(unlock);
        }
        expired
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_unlocks_everything_until_the_window_closes() {
        let now = Instant::now();
        let mut grants = Grants::default();
        assert!(!grants.any_active(now));
        grants.start_session();
        assert!(Unlock::ALL.iter().all(|unlock| grants.active(*unlock, now)));
        grants.end_session();
        assert!(!grants.any_active(now));
    }

    #[test]
    fn kept_unlocks_expire_on_their_own() {
        let now = Instant::now();
        let mut grants = Grants::default();
        grants.start_session();
        grants.keep(&[Unlock::AllScreens], Keep::OneHour, now);
        grants.end_session();
        assert!(grants.active(Unlock::AllScreens, now));
        assert!(!grants.active(Unlock::SkipConfirmations, now));

        let later = now + Duration::from_secs(60 * 60);
        assert!(!grants.active(Unlock::AllScreens, later));
        assert_eq!(grants.expire(later), [Unlock::AllScreens]);
        assert!(grants.kept().is_empty());

        grants.keep(&[Unlock::VerboseLogging], Keep::UntilRestart, now);
        assert!(grants.active(Unlock::VerboseLogging, later + Duration::from_secs(86_400)));
        assert!(grants.expire(later).is_empty());

        grants.keep(&[Unlock::VerboseLogging], Keep::UntilClose, now);
        assert!(grants.kept().is_empty());
    }
}
