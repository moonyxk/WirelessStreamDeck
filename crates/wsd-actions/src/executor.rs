use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use thiserror::Error;
use wsd_core::IntegrationOperation;
use wsd_core::{
    Action, DisplayCommand, HttpMethod, MediaCommand, PageId, ProfileId, Shell, SystemCommand,
};

use crate::platform::{PlatformBackend, platform_key};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Press,
    Release,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActionOutcome {
    Completed(String),
    OpenPage(PageId),
    SwitchProfile(ProfileId),
    Toggle,
    Display {
        command: DisplayCommand,
    },
    SetDeckBrightness(u8),
    Integration {
        provider: IntegrationProvider,
        operation: IntegrationOperation,
    },
    Plugin {
        plugin_id: String,
        action_id: String,
        settings: serde_json::Value,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum IntegrationProvider {
    Obs,
    Spotify,
    Twitch,
    Discord,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionReport {
    pub outcomes: Vec<ActionOutcome>,
}

impl ActionReport {
    #[must_use]
    pub fn completed(message: impl Into<String>) -> Self {
        Self {
            outcomes: vec![ActionOutcome::Completed(message.into())],
        }
    }

    #[must_use]
    pub fn outcome(outcome: ActionOutcome) -> Self {
        Self {
            outcomes: vec![outcome],
        }
    }

    #[must_use]
    pub fn message(&self) -> String {
        self.outcomes
            .iter()
            .filter_map(|outcome| match outcome {
                ActionOutcome::Completed(message) => Some(message.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("; ")
    }
}

#[derive(Debug, Error)]
pub enum ActionError {
    #[error("invalid action configuration: {0}")]
    Invalid(String),
    #[error("host action failed: {0}")]
    Host(String),
    #[error("action cancelled")]
    Cancelled,
}

pub trait ActionBackend {
    fn hotkey(&mut self, keys: &[String], hold: bool) -> Result<String, ActionError>;
    fn hotkey_cancellable(
        &mut self,
        keys: &[String],
        hold: bool,
        _cancelled: &AtomicBool,
    ) -> Result<String, ActionError> {
        self.hotkey(keys, hold)
    }
    fn release_hotkey(&mut self, keys: &[String]) -> Result<String, ActionError>;
    fn type_text(
        &mut self,
        text: &str,
        delay_ms: u16,
        press_enter: bool,
    ) -> Result<String, ActionError>;
    fn type_text_cancellable(
        &mut self,
        text: &str,
        delay_ms: u16,
        press_enter: bool,
        _cancelled: &AtomicBool,
    ) -> Result<String, ActionError> {
        self.type_text(text, delay_ms, press_enter)
    }
    fn open_url(&mut self, url: &str, browser: Option<&str>) -> Result<String, ActionError>;
    fn launch(
        &mut self,
        path: &str,
        arguments: &[String],
        working_directory: Option<&str>,
    ) -> Result<String, ActionError>;
    fn shell(&mut self, command: &str, shell: Shell) -> Result<String, ActionError>;
    fn http(
        &mut self,
        method: HttpMethod,
        url: &str,
        headers: &std::collections::BTreeMap<String, String>,
        body: &str,
    ) -> Result<String, ActionError>;
    fn media(&mut self, command: MediaCommand) -> Result<String, ActionError>;
    fn system(&mut self, command: &SystemCommand) -> Result<String, ActionError>;
}

pub struct ActionExecutor<B> {
    backend: B,
}

impl<B> ActionExecutor<B>
where
    B: ActionBackend,
{
    #[must_use]
    pub fn new(backend: B) -> Self {
        Self { backend }
    }

    pub fn execute(&mut self, action: &Action) -> Result<ActionReport, ActionError> {
        self.execute_cancellable(action, &AtomicBool::new(false))
    }

    pub fn execute_cancellable(
        &mut self,
        action: &Action,
        cancelled: &AtomicBool,
    ) -> Result<ActionReport, ActionError> {
        action
            .validate()
            .map_err(|error| ActionError::Invalid(error.to_string()))?;
        if cancelled.load(Ordering::Relaxed) {
            return Err(ActionError::Cancelled);
        }
        match action {
            Action::None => Ok(ActionReport::completed("no action configured")),
            Action::Hotkey { keys, hold } => self
                .backend
                .hotkey_cancellable(keys, *hold, cancelled)
                .map(ActionReport::completed),
            Action::Launch {
                path,
                arguments,
                working_directory,
            } => self
                .backend
                .launch(path, arguments, working_directory.as_deref())
                .map(ActionReport::completed),
            Action::Url { url, browser } => self
                .backend
                .open_url(url, browser.as_deref())
                .map(ActionReport::completed),
            Action::TypeText {
                text,
                character_delay_ms,
                press_enter,
            } => self
                .backend
                .type_text_cancellable(text, *character_delay_ms, *press_enter, cancelled)
                .map(ActionReport::completed),
            Action::Media { command } => self.backend.media(*command).map(ActionReport::completed),
            Action::Multi { steps } => {
                let mut outcomes = Vec::new();
                for step in steps {
                    outcomes.extend(self.execute_cancellable(&step.action, cancelled)?.outcomes);
                    let mut remaining = u64::from(step.delay_after_ms);
                    while remaining > 0 {
                        if cancelled.load(Ordering::Relaxed) {
                            return Err(ActionError::Cancelled);
                        }
                        let slice = remaining.min(25);
                        thread::sleep(Duration::from_millis(slice));
                        remaining -= slice;
                    }
                }
                Ok(ActionReport { outcomes })
            }
            Action::OpenPage { page } => Ok(ActionReport::outcome(ActionOutcome::OpenPage(*page))),
            Action::SwitchProfile { profile } => Ok(ActionReport::outcome(
                ActionOutcome::SwitchProfile(*profile),
            )),
            Action::Shell { command, shell } => self
                .backend
                .shell(command, *shell)
                .map(ActionReport::completed),
            Action::Http {
                url,
                method,
                headers,
                body,
            } => self
                .backend
                .http(*method, url, headers, body)
                .map(ActionReport::completed),
            Action::Toggle => Ok(ActionReport::outcome(ActionOutcome::Toggle)),
            Action::Display { command } => Ok(ActionReport::outcome(ActionOutcome::Display {
                command: command.clone(),
            })),
            Action::System {
                command: SystemCommand::SetDeckBrightness { brightness_percent },
            } => Ok(ActionReport::outcome(ActionOutcome::SetDeckBrightness(
                *brightness_percent,
            ))),
            Action::System { command } => self.backend.system(command).map(ActionReport::completed),
            Action::Obs { operation } => Ok(ActionReport::outcome(ActionOutcome::Integration {
                provider: IntegrationProvider::Obs,
                operation: operation.clone(),
            })),
            Action::Spotify { operation } => {
                Ok(ActionReport::outcome(ActionOutcome::Integration {
                    provider: IntegrationProvider::Spotify,
                    operation: operation.clone(),
                }))
            }
            Action::Twitch { operation } => Ok(ActionReport::outcome(ActionOutcome::Integration {
                provider: IntegrationProvider::Twitch,
                operation: operation.clone(),
            })),
            Action::Discord { operation } => {
                Ok(ActionReport::outcome(ActionOutcome::Integration {
                    provider: IntegrationProvider::Discord,
                    operation: operation.clone(),
                }))
            }
            Action::Plugin {
                plugin_id,
                action_id,
                settings,
            } => Ok(ActionReport::outcome(ActionOutcome::Plugin {
                plugin_id: plugin_id.clone(),
                action_id: action_id.clone(),
                settings: settings.clone(),
            })),
        }
    }

    pub fn release(&mut self, action: &Action) -> Result<ActionReport, ActionError> {
        match action {
            Action::Hotkey { keys, hold: true } => self
                .backend
                .release_hotkey(keys)
                .map(ActionReport::completed),
            _ => Ok(ActionReport::completed("release ignored")),
        }
    }
}

impl ActionExecutor<PlatformBackend> {
    pub fn platform() -> Result<Self, ActionError> {
        Ok(Self::new(PlatformBackend::new()?))
    }
}

pub fn shared_cancellation() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

pub fn validate_hotkey(keys: &[String]) -> Result<Vec<enigo::Key>, ActionError> {
    if keys.is_empty() {
        return Err(ActionError::Invalid("hotkey has no keys".into()));
    }
    keys.iter().map(|key| platform_key(key)).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use wsd_core::IntegrationOperation;

    #[derive(Default)]
    struct Recorder {
        calls: Vec<String>,
    }

    impl ActionBackend for Recorder {
        fn hotkey(&mut self, keys: &[String], hold: bool) -> Result<String, ActionError> {
            self.calls.push(format!("hotkey:{}:{hold}", keys.join("+")));
            Ok("hotkey".into())
        }

        fn release_hotkey(&mut self, keys: &[String]) -> Result<String, ActionError> {
            self.calls.push(format!("release:{}", keys.join("+")));
            Ok("released".into())
        }

        fn type_text(
            &mut self,
            text: &str,
            delay_ms: u16,
            press_enter: bool,
        ) -> Result<String, ActionError> {
            self.calls
                .push(format!("text:{text}:{delay_ms}:{press_enter}"));
            Ok("typed".into())
        }

        fn open_url(&mut self, url: &str, browser: Option<&str>) -> Result<String, ActionError> {
            self.calls
                .push(format!("url:{url}:{}", browser.unwrap_or("default")));
            Ok("opened".into())
        }

        fn launch(
            &mut self,
            path: &str,
            arguments: &[String],
            working_directory: Option<&str>,
        ) -> Result<String, ActionError> {
            self.calls.push(format!(
                "launch:{path}:{:?}:{}",
                arguments,
                working_directory.unwrap_or("")
            ));
            Ok("launched".into())
        }

        fn shell(&mut self, command: &str, shell: Shell) -> Result<String, ActionError> {
            self.calls.push(format!("shell:{shell:?}:{command}"));
            Ok("shell".into())
        }

        fn http(
            &mut self,
            method: HttpMethod,
            url: &str,
            headers: &BTreeMap<String, String>,
            body: &str,
        ) -> Result<String, ActionError> {
            self.calls
                .push(format!("http:{method:?}:{url}:{headers:?}:{body}"));
            Ok("200".into())
        }

        fn media(&mut self, command: MediaCommand) -> Result<String, ActionError> {
            self.calls.push(format!("media:{command:?}"));
            Ok("media".into())
        }

        fn system(&mut self, command: &SystemCommand) -> Result<String, ActionError> {
            self.calls.push(format!("system:{command:?}"));
            Ok("system".into())
        }
    }

    #[test]
    fn executes_every_host_backend_action_family() {
        let mut executor = ActionExecutor::new(Recorder::default());
        let actions = [
            Action::Hotkey {
                keys: vec!["CTRL".into(), "C".into()],
                hold: false,
            },
            Action::Launch {
                path: "program".into(),
                arguments: vec!["--flag".into()],
                working_directory: Some("directory".into()),
            },
            Action::Url {
                url: "https://example.test".into(),
                browser: None,
            },
            Action::TypeText {
                text: "hello".into(),
                character_delay_ms: 2,
                press_enter: true,
            },
            Action::Media {
                command: MediaCommand::PlayPause,
            },
            Action::Shell {
                command: "whoami".into(),
                shell: Shell::default(),
            },
            Action::Http {
                url: "https://example.test/hook".into(),
                method: HttpMethod::Post,
                headers: BTreeMap::new(),
                body: "{}".into(),
            },
            Action::System {
                command: SystemCommand::Lock,
            },
        ];
        for action in actions {
            executor.execute(&action).unwrap();
        }
        assert_eq!(executor.backend.calls.len(), 8);
    }

    #[test]
    fn navigation_toggle_and_brightness_return_host_effects() {
        let mut executor = ActionExecutor::new(Recorder::default());
        let page = uuid::Uuid::new_v4();
        let profile = uuid::Uuid::new_v4();
        assert_eq!(
            executor
                .execute(&Action::OpenPage { page })
                .unwrap()
                .outcomes,
            vec![ActionOutcome::OpenPage(page)]
        );
        assert_eq!(
            executor
                .execute(&Action::SwitchProfile { profile })
                .unwrap()
                .outcomes,
            vec![ActionOutcome::SwitchProfile(profile)]
        );
        assert_eq!(
            executor.execute(&Action::Toggle).unwrap().outcomes,
            vec![ActionOutcome::Toggle]
        );
        assert_eq!(
            executor
                .execute(&Action::Display {
                    command: DisplayCommand::AdjustCounter { delta: 1 },
                })
                .unwrap()
                .outcomes,
            vec![ActionOutcome::Display {
                command: DisplayCommand::AdjustCounter { delta: 1 }
            }]
        );
        assert_eq!(
            executor
                .execute(&Action::System {
                    command: SystemCommand::SetDeckBrightness {
                        brightness_percent: 70,
                    }
                })
                .unwrap()
                .outcomes,
            vec![ActionOutcome::SetDeckBrightness(70)]
        );
    }

    #[test]
    fn multi_actions_preserve_host_and_navigation_outcomes() {
        let mut executor = ActionExecutor::new(Recorder::default());
        let page = uuid::Uuid::new_v4();
        let report = executor
            .execute(&Action::Multi {
                steps: vec![
                    wsd_core::ActionStep {
                        action: Action::Url {
                            url: "https://example.test".into(),
                            browser: None,
                        },
                        delay_after_ms: 0,
                    },
                    wsd_core::ActionStep {
                        action: Action::OpenPage { page },
                        delay_after_ms: 0,
                    },
                ],
            })
            .unwrap();
        assert_eq!(report.outcomes.len(), 2);
        assert!(matches!(
            executor
                .execute(&Action::Obs {
                    operation: IntegrationOperation {
                        name: "scene".into(),
                        parameters: BTreeMap::new(),
                    },
                })
                .unwrap()
                .outcomes[0],
            ActionOutcome::Integration {
                provider: IntegrationProvider::Obs,
                ..
            }
        ));
    }

    #[test]
    fn multi_rejects_deferred_actions_before_running_any_host_step() {
        let deferred = [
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
            Action::Spotify {
                operation: IntegrationOperation {
                    name: "play_pause".into(),
                    parameters: BTreeMap::new(),
                },
            },
            Action::Twitch {
                operation: IntegrationOperation {
                    name: "marker".into(),
                    parameters: BTreeMap::new(),
                },
            },
            Action::Discord {
                operation: IntegrationOperation {
                    name: "toggle_mute".into(),
                    parameters: BTreeMap::new(),
                },
            },
        ];
        for action in deferred {
            let mut executor = ActionExecutor::new(Recorder::default());
            let error = executor
                .execute(&Action::Multi {
                    steps: vec![
                        wsd_core::ActionStep {
                            action,
                            delay_after_ms: 0,
                        },
                        wsd_core::ActionStep {
                            action: Action::Hotkey {
                                keys: vec!["CTRL".into(), "S".into()],
                                hold: false,
                            },
                            delay_after_ms: 0,
                        },
                    ],
                })
                .unwrap_err();
            assert!(matches!(error, ActionError::Invalid(_)));
            assert!(executor.backend.calls.is_empty());
        }
    }

    #[test]
    fn multi_validates_nested_deferred_actions_before_earlier_steps() {
        let mut executor = ActionExecutor::new(Recorder::default());
        let error = executor
            .execute(&Action::Multi {
                steps: vec![
                    wsd_core::ActionStep {
                        action: Action::Hotkey {
                            keys: vec!["CTRL".into(), "A".into()],
                            hold: false,
                        },
                        delay_after_ms: 0,
                    },
                    wsd_core::ActionStep {
                        action: Action::Multi {
                            steps: vec![wsd_core::ActionStep {
                                action: Action::Plugin {
                                    plugin_id: "sample".into(),
                                    action_id: "run".into(),
                                    settings: serde_json::json!({}),
                                },
                                delay_after_ms: 0,
                            }],
                        },
                        delay_after_ms: 0,
                    },
                ],
            })
            .unwrap_err();
        assert!(matches!(error, ActionError::Invalid(_)));
        assert!(executor.backend.calls.is_empty());
    }

    #[test]
    fn top_level_deferred_actions_remain_valid() {
        let mut executor = ActionExecutor::new(Recorder::default());
        assert!(matches!(
            executor
                .execute(&Action::Plugin {
                    plugin_id: "sample".into(),
                    action_id: "run".into(),
                    settings: serde_json::json!({}),
                })
                .unwrap()
                .outcomes[0],
            ActionOutcome::Plugin { .. }
        ));
        assert!(matches!(
            executor
                .execute(&Action::Discord {
                    operation: IntegrationOperation {
                        name: "toggle_mute".into(),
                        parameters: BTreeMap::new(),
                    },
                })
                .unwrap()
                .outcomes[0],
            ActionOutcome::Integration {
                provider: IntegrationProvider::Discord,
                ..
            }
        ));
    }

    #[test]
    fn held_hotkeys_are_released_only_on_release_events() {
        let mut executor = ActionExecutor::new(Recorder::default());
        let action = Action::Hotkey {
            keys: vec!["CTRL".into(), "S".into()],
            hold: true,
        };
        executor.execute(&action).unwrap();
        executor.release(&action).unwrap();
        assert_eq!(
            executor.backend.calls,
            ["hotkey:CTRL+S:true", "release:CTRL+S"]
        );
    }

    #[test]
    fn cancellation_stops_a_multi_action_before_the_next_step() {
        let mut executor = ActionExecutor::new(Recorder::default());
        let cancelled = AtomicBool::new(true);
        assert!(matches!(
            executor.execute_cancellable(&Action::Multi { steps: Vec::new() }, &cancelled),
            Err(ActionError::Cancelled)
        ));
    }
}
