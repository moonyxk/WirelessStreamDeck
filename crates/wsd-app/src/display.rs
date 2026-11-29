use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use wsd_actions::ActionOrigin;
use wsd_core::DisplayCommand;

#[derive(Clone, Debug)]
pub enum RuntimeDisplay {
    Stopwatch {
        elapsed: Duration,
        running_since: Option<Instant>,
    },
    Timer {
        duration: Duration,
        remaining: Duration,
        running_since: Option<Instant>,
    },
    Counter(i64),
}

impl RuntimeDisplay {
    #[must_use]
    pub fn text(&self, now: Instant) -> String {
        match self {
            Self::Stopwatch {
                elapsed,
                running_since,
            } => format_duration(elapsed.saturating_add(
                running_since.map_or(Duration::ZERO, |started| {
                    now.saturating_duration_since(started)
                }),
            )),
            Self::Timer {
                remaining,
                running_since,
                ..
            } => format_remaining(remaining.saturating_sub(
                running_since.map_or(Duration::ZERO, |started| {
                    now.saturating_duration_since(started)
                }),
            )),
            Self::Counter(value) => value.to_string(),
        }
    }

    #[must_use]
    pub fn is_running(&self, now: Instant) -> bool {
        match self {
            Self::Stopwatch { running_since, .. } => running_since.is_some(),
            Self::Timer {
                remaining,
                running_since,
                ..
            } => running_since.is_some_and(|started| {
                !remaining
                    .saturating_sub(now.saturating_duration_since(started))
                    .is_zero()
            }),
            Self::Counter(_) => false,
        }
    }
}

pub type DisplayStates = BTreeMap<ActionOrigin, RuntimeDisplay>;

pub fn finish_expired(states: &mut DisplayStates, now: Instant) -> bool {
    let mut changed = false;
    for state in states.values_mut() {
        let RuntimeDisplay::Timer {
            remaining,
            running_since,
            ..
        } = state
        else {
            continue;
        };
        if running_since.is_some_and(|started| now.saturating_duration_since(started) >= *remaining)
        {
            *remaining = Duration::ZERO;
            *running_since = None;
            changed = true;
        }
    }
    changed
}

pub fn apply(
    states: &mut DisplayStates,
    origin: ActionOrigin,
    command: DisplayCommand,
    now: Instant,
) -> String {
    match command {
        DisplayCommand::ToggleStopwatch => {
            if let Some(state) = states.get_mut(&origin) {
                match state {
                    RuntimeDisplay::Stopwatch {
                        elapsed,
                        running_since,
                    } => {
                        if let Some(started) = running_since.take() {
                            *elapsed =
                                elapsed.saturating_add(now.saturating_duration_since(started));
                            "stopwatch paused".into()
                        } else {
                            *running_since = Some(now);
                            "stopwatch running".into()
                        }
                    }
                    _ => {
                        *state = RuntimeDisplay::Stopwatch {
                            elapsed: Duration::ZERO,
                            running_since: Some(now),
                        };
                        "stopwatch running".into()
                    }
                }
            } else {
                states.insert(
                    origin,
                    RuntimeDisplay::Stopwatch {
                        elapsed: Duration::ZERO,
                        running_since: Some(now),
                    },
                );
                "stopwatch running".into()
            }
        }
        DisplayCommand::ResetStopwatch => {
            states.insert(
                origin,
                RuntimeDisplay::Stopwatch {
                    elapsed: Duration::ZERO,
                    running_since: None,
                },
            );
            "stopwatch reset".into()
        }
        DisplayCommand::StartTimer { seconds } => {
            let duration = Duration::from_secs(u64::from(seconds));
            states.insert(
                origin,
                RuntimeDisplay::Timer {
                    duration,
                    remaining: duration,
                    running_since: Some(now),
                },
            );
            "timer started".into()
        }
        DisplayCommand::ToggleTimer => {
            let Some(state) = states.get_mut(&origin) else {
                return "no timer configured".into();
            };
            let RuntimeDisplay::Timer {
                remaining,
                running_since,
                ..
            } = state
            else {
                return "no timer configured".into();
            };
            if let Some(started) = running_since.take() {
                *remaining = remaining.saturating_sub(now.saturating_duration_since(started));
                "timer paused".into()
            } else if !remaining.is_zero() {
                *running_since = Some(now);
                "timer running".into()
            } else {
                "timer finished".into()
            }
        }
        DisplayCommand::ResetTimer => {
            let Some(RuntimeDisplay::Timer {
                duration,
                remaining,
                running_since,
            }) = states.get_mut(&origin)
            else {
                return "no timer configured".into();
            };
            *remaining = *duration;
            *running_since = None;
            "timer reset".into()
        }
        DisplayCommand::AdjustCounter { delta } => {
            let counter = states
                .entry(origin)
                .and_modify(|state| {
                    if !matches!(state, RuntimeDisplay::Counter(_)) {
                        *state = RuntimeDisplay::Counter(0);
                    }
                })
                .or_insert(RuntimeDisplay::Counter(0));
            let RuntimeDisplay::Counter(value) = counter else {
                unreachable!()
            };
            *value = value.saturating_add(i64::from(delta));
            format!("counter {}", *value)
        }
        DisplayCommand::ResetCounter => {
            states.insert(origin, RuntimeDisplay::Counter(0));
            "counter reset".into()
        }
    }
}

fn format_duration(duration: Duration) -> String {
    format_seconds(duration.as_secs())
}

fn format_remaining(duration: Duration) -> String {
    format_seconds(duration.as_secs() + u64::from(duration.subsec_nanos() != 0))
}

fn format_seconds(seconds: u64) -> String {
    let hours = seconds / 3_600;
    let minutes = (seconds % 3_600) / 60;
    let seconds = seconds % 60;
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_timers_and_stopwatches_are_runtime_scoped() {
        let now = Instant::now();
        let origin = ActionOrigin::Key {
            profile: wsd_core::ProfileId::new_v4(),
            page: wsd_core::PageId::new_v4(),
            index: 3,
        };
        let mut states = DisplayStates::new();
        apply(
            &mut states,
            origin.clone(),
            DisplayCommand::AdjustCounter { delta: 2 },
            now,
        );
        assert_eq!(states[&origin].text(now), "2");
        apply(
            &mut states,
            origin.clone(),
            DisplayCommand::ToggleStopwatch,
            now,
        );
        assert!(states[&origin].is_running(now));
        apply(
            &mut states,
            origin.clone(),
            DisplayCommand::ToggleStopwatch,
            now,
        );
        assert!(!states[&origin].is_running(now));
        apply(
            &mut states,
            origin.clone(),
            DisplayCommand::StartTimer { seconds: 60 },
            now,
        );
        assert_eq!(states[&origin].text(now), "01:00");
        assert!(states[&origin].is_running(now));
        apply(
            &mut states,
            origin.clone(),
            DisplayCommand::ToggleTimer,
            now,
        );
        assert!(!states[&origin].is_running(now));
        apply(
            &mut states,
            origin.clone(),
            DisplayCommand::ResetStopwatch,
            now,
        );
        assert_eq!(states[&origin].text(now), "00:00");
        apply(
            &mut states,
            origin.clone(),
            DisplayCommand::StartTimer { seconds: 1 },
            now,
        );
        assert!(finish_expired(&mut states, now + Duration::from_secs(2)));
        assert_eq!(states[&origin].text(now + Duration::from_secs(2)), "00:00");
        assert!(!states[&origin].is_running(now + Duration::from_secs(2)));
    }
}
