use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use wsd_core::{Action, PageId, ProfileId};

use crate::executor::{ActionExecutor, ActionReport, shared_cancellation};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ActionOrigin {
    None,
    Key {
        profile: ProfileId,
        page: PageId,
        index: u8,
    },
    Dial {
        profile: ProfileId,
        page: PageId,
        index: u8,
    },
    Touch {
        profile: ProfileId,
        page: PageId,
    },
}

#[derive(Clone, Debug)]
pub struct ActionJob {
    pub request_id: String,
    pub requester: String,
    pub action: Action,
    pub origin: ActionOrigin,
}

#[derive(Clone, Debug)]
pub struct ActionFinished {
    pub request_id: String,
    pub requester: String,
    pub origin: ActionOrigin,
    pub result: Result<ActionReport, String>,
}

pub struct ActionWorker {
    commands: Option<mpsc::Sender<ActionCommand>>,
    completed: mpsc::Receiver<ActionFinished>,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    running: std::sync::Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ActionWorker {
    pub fn new() -> Result<Self, String> {
        let (command_sender, command_receiver) = mpsc::channel();
        let (completed_sender, completed) = mpsc::channel();
        let (startup_sender, startup_receiver) = mpsc::sync_channel(1);
        let cancelled = shared_cancellation();
        let worker_cancelled = cancelled.clone();
        let running = std::sync::Arc::new(AtomicBool::new(false));
        let worker_running = running.clone();
        let thread = thread::Builder::new()
            .name("wsd-action-worker".into())
            .spawn(move || {
                let mut executor = match ActionExecutor::platform() {
                    Ok(executor) => {
                        let _ = startup_sender.send(Ok(()));
                        executor
                    }
                    Err(error) => {
                        let _ = startup_sender.send(Err(error.to_string()));
                        return;
                    }
                };
                for command in command_receiver {
                    match command {
                        ActionCommand::Execute(job) => {
                            worker_running.store(true, Ordering::Relaxed);
                            let result = executor
                                .execute_cancellable(&job.action, &worker_cancelled)
                                .map_err(|error| error.to_string());
                            worker_running.store(false, Ordering::Relaxed);
                            worker_cancelled.store(false, Ordering::Relaxed);
                            let _ = completed_sender.send(ActionFinished {
                                request_id: job.request_id,
                                requester: job.requester,
                                origin: job.origin,
                                result,
                            });
                        }
                        ActionCommand::Release(job) => {
                            worker_running.store(true, Ordering::Relaxed);
                            let result = executor
                                .release(&job.action)
                                .map_err(|error| error.to_string());
                            worker_running.store(false, Ordering::Relaxed);
                            worker_cancelled.store(false, Ordering::Relaxed);
                            let _ = completed_sender.send(ActionFinished {
                                request_id: job.request_id,
                                requester: job.requester,
                                origin: job.origin,
                                result,
                            });
                        }
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        startup_receiver
            .recv()
            .map_err(|error| error.to_string())??;
        Ok(Self {
            commands: Some(command_sender),
            completed,
            cancelled,
            running,
            thread: Some(thread),
        })
    }

    pub fn execute(&self, job: ActionJob) -> Result<(), String> {
        self.command(ActionCommand::Execute(job))
    }

    pub fn release(&self, job: ActionJob) -> Result<(), String> {
        self.command(ActionCommand::Release(job))
    }

    #[must_use]
    pub fn poll(&self) -> Vec<ActionFinished> {
        self.completed.try_iter().collect()
    }

    pub fn cancel_current(&self) {
        if self.running.load(Ordering::Relaxed) {
            self.cancelled.store(true, Ordering::Relaxed);
        }
    }

    /// Whether an action is executing right now and can be cancelled.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    fn command(&self, command: ActionCommand) -> Result<(), String> {
        self.commands
            .as_ref()
            .ok_or_else(|| "action worker has stopped".to_owned())?
            .send(command)
            .map_err(|_| "action worker has stopped".to_owned())
    }
}

impl Drop for ActionWorker {
    fn drop(&mut self) {
        drop(self.commands.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

enum ActionCommand {
    Execute(ActionJob),
    Release(ActionJob),
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use uuid::Uuid;

    use super::*;

    #[test]
    fn action_jobs_preserve_origin_metadata() {
        let origin = ActionOrigin::Key {
            profile: Uuid::new_v4(),
            page: Uuid::new_v4(),
            index: 3,
        };
        let finished = ActionFinished {
            request_id: "request".into(),
            requester: "device".into(),
            origin: origin.clone(),
            result: Ok(ActionReport::completed("done")),
        };
        assert_eq!(finished.origin, origin);
        assert_eq!(finished.requester, "device");
    }

    #[test]
    fn worker_executes_safe_navigation_actions_on_its_own_thread() {
        let worker = ActionWorker::new().unwrap();
        let page = Uuid::new_v4();
        worker
            .execute(ActionJob {
                request_id: "request".into(),
                requester: "device".into(),
                action: Action::OpenPage { page },
                origin: ActionOrigin::None,
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(result) = worker.poll().into_iter().next() {
                assert_eq!(
                    result.result.unwrap().outcomes,
                    vec![crate::ActionOutcome::OpenPage(page)]
                );
                break;
            }
            assert!(Instant::now() < deadline, "action worker did not complete");
            std::thread::yield_now();
        }
    }

    #[test]
    fn worker_cancels_a_multi_action_during_its_delay() {
        let worker = ActionWorker::new().unwrap();
        worker
            .execute(ActionJob {
                request_id: "cancel".into(),
                requester: "host".into(),
                action: Action::Multi {
                    steps: vec![wsd_core::ActionStep {
                        action: Action::None,
                        delay_after_ms: 500,
                    }],
                },
                origin: ActionOrigin::None,
            })
            .unwrap();
        while !worker.running.load(Ordering::Relaxed) {
            std::thread::yield_now();
        }
        worker.cancel_current();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(finished) = worker.poll().into_iter().next() {
                assert!(finished.result.unwrap_err().contains("cancelled"));
                break;
            }
            assert!(Instant::now() < deadline, "cancelled action did not finish");
            std::thread::yield_now();
        }
    }
}
