use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize, de};

use super::{AppBridge, BridgeHandle, BridgeRegistry};

#[cfg(target_os = "macos")]
mod macos;
pub mod mock;
#[cfg(target_os = "windows")]
mod windows;

const MAX_ARGS_BYTES: usize = 8 * 1024;
const MAX_SLIDE_NUMBER: u32 = 100_000;
const BRIDGE_CALL_TIMEOUT: Duration = Duration::from_secs(10);
const BRIDGE_QUEUE_CAPACITY: usize = 8;
const BRIDGE_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(11);

pub fn powerpoint_bridge_registry() -> Result<(BridgeRegistry, BridgeHandle), String> {
    let registry = BridgeRegistry::default();
    let handle = registry.register("powerpoint", PowerPointBridge::new()?);
    Ok((registry, handle))
}

pub struct PowerPointBridge {
    sender: Mutex<Option<SyncSender<WorkerMessage>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl PowerPointBridge {
    pub fn new() -> Result<Self, String> {
        let (sender, receiver) = mpsc::sync_channel(BRIDGE_QUEUE_CAPACITY);
        let thread = thread::Builder::new()
            .name("wsd-powerpoint-bridge".into())
            .spawn(move || run_worker(receiver))
            .map_err(|error| format!("could not start PowerPoint bridge: {error}"))?;
        Ok(Self {
            sender: Mutex::new(Some(sender)),
            thread: Mutex::new(Some(thread)),
        })
    }
}

impl AppBridge for PowerPointBridge {
    fn call(&self, method: &str, args_json: &str) -> Result<String, String> {
        let request = parse_call(method, args_json)?;
        let (reply_sender, reply_receiver) = mpsc::sync_channel(1);
        let sender = self
            .sender
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .cloned()
            .ok_or_else(|| "PowerPoint bridge is stopped".to_owned())?;
        sender
            .try_send(WorkerMessage::Call {
                request,
                reply: reply_sender,
            })
            .map_err(|_| "PowerPoint bridge is busy or stopped".to_owned())?;
        match reply_receiver.recv_timeout(BRIDGE_CALL_TIMEOUT) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => Err("PowerPoint bridge timed out".into()),
            Err(RecvTimeoutError::Disconnected) => Err("PowerPoint bridge stopped".into()),
        }
    }
}

impl Drop for PowerPointBridge {
    fn drop(&mut self) {
        self.sender
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let Ok(mut thread_slot) = self.thread.lock() else {
            return;
        };
        let Some(worker_thread) = thread_slot.as_ref() else {
            return;
        };
        let deadline = std::time::Instant::now() + BRIDGE_SHUTDOWN_TIMEOUT;
        while !worker_thread.is_finished() && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        if worker_thread.is_finished()
            && let Some(thread) = thread_slot.take()
        {
            let _ = thread.join();
        }
    }
}

enum WorkerMessage {
    Call {
        request: PowerPointRequest,
        reply: mpsc::SyncSender<Result<String, String>>,
    },
}

fn run_worker(receiver: Receiver<WorkerMessage>) {
    let mut backend = create_backend();
    while let Ok(message) = receiver.recv() {
        match message {
            WorkerMessage::Call { request, reply } => {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    backend.call(request)
                }))
                .unwrap_or_else(|_| Err("PowerPoint bridge request failed".into()));
                let _ = reply.send(result);
            }
        }
    }
}

trait PowerPointBackend {
    fn call(&mut self, request: PowerPointRequest) -> Result<String, String>;
}

#[cfg(target_os = "windows")]
fn create_backend() -> Box<dyn PowerPointBackend> {
    Box::new(windows::WindowsBackend::new())
}

#[cfg(target_os = "macos")]
fn create_backend() -> Box<dyn PowerPointBackend> {
    Box::new(macos::MacosBackend)
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn create_backend() -> Box<dyn PowerPointBackend> {
    Box::new(UnsupportedBackend)
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
struct UnsupportedBackend;

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
impl PowerPointBackend for UnsupportedBackend {
    fn call(&mut self, _request: PowerPointRequest) -> Result<String, String> {
        Err("Microsoft PowerPoint bridge is unsupported on this platform".into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PowerPointRequest {
    State,
    Start { from: Option<u32> },
    End,
    Next,
    Previous,
    Goto { slide: u32 },
    Screen(ScreenMode),
    Pointer(PointerMode),
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ScreenMode {
    Normal,
    Black,
    White,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PointerMode {
    Arrow,
    Pen,
    Laser,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub(crate) struct PowerPointState {
    pub(crate) running: bool,
    pub(crate) slide: u32,
    pub(crate) total: u32,
}

impl PowerPointState {
    pub(crate) fn stopped() -> Self {
        Self {
            running: false,
            slide: 0,
            total: 0,
        }
    }

    pub(crate) fn json(self) -> Result<String, String> {
        serde_json::to_string(&self).map_err(|_| "could not encode PowerPoint state".into())
    }
}

pub(crate) fn success() -> Result<String, String> {
    Ok(r#"{"ok":true}"#.into())
}

fn parse_call(method: &str, args_json: &str) -> Result<PowerPointRequest, String> {
    if args_json.len() > MAX_ARGS_BYTES {
        return Err("PowerPoint bridge arguments exceed 8 KiB".into());
    }

    let invalid = || format!("invalid arguments for PowerPoint method {method:?}");
    if !matches!(
        method,
        "state" | "start" | "end" | "next" | "previous" | "goto" | "screen" | "pointer"
    ) {
        return Err("unknown PowerPoint bridge method".into());
    }
    if !serde_json::from_str::<serde_json::Value>(args_json).is_ok_and(|value| value.is_object()) {
        return Err(invalid());
    }
    match method {
        "state" => parse_no_args(args_json).map_err(|_| invalid())?,
        "end" => parse_no_args(args_json).map_err(|_| invalid())?,
        "next" => parse_no_args(args_json).map_err(|_| invalid())?,
        "previous" => parse_no_args(args_json).map_err(|_| invalid())?,
        "start" => {
            let args: StartArgs = serde_json::from_str(args_json).map_err(|_| invalid())?;
            return Ok(PowerPointRequest::Start { from: args.from });
        }
        "goto" => {
            let args: GotoArgs = serde_json::from_str(args_json).map_err(|_| invalid())?;
            return Ok(PowerPointRequest::Goto { slide: args.n });
        }
        "screen" => {
            let args: ScreenArgs = serde_json::from_str(args_json).map_err(|_| invalid())?;
            return Ok(PowerPointRequest::Screen(args.mode));
        }
        "pointer" => {
            let args: PointerArgs = serde_json::from_str(args_json).map_err(|_| invalid())?;
            return Ok(PowerPointRequest::Pointer(args.mode));
        }
        _ => unreachable!("validated PowerPoint method"),
    }

    match method {
        "state" => Ok(PowerPointRequest::State),
        "end" => Ok(PowerPointRequest::End),
        "next" => Ok(PowerPointRequest::Next),
        "previous" => Ok(PowerPointRequest::Previous),
        _ => unreachable!("handled PowerPoint method"),
    }
}

fn parse_no_args(args_json: &str) -> Result<(), ()> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct NoArgs {}

    serde_json::from_str::<NoArgs>(args_json)
        .map(|_| ())
        .map_err(|_| ())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartArgs {
    #[serde(default, deserialize_with = "deserialize_optional_slide")]
    from: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GotoArgs {
    #[serde(deserialize_with = "deserialize_slide")]
    n: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScreenArgs {
    mode: ScreenMode,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PointerArgs {
    mode: PointerMode,
}

fn deserialize_optional_slide<'de, D>(deserializer: D) -> Result<Option<u32>, D::Error>
where
    D: Deserializer<'de>,
{
    deserialize_slide(deserializer).map(Some)
}

fn deserialize_slide<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: Deserializer<'de>,
{
    let slide = u32::deserialize(deserializer)?;
    if slide == 0 || slide > MAX_SLIDE_NUMBER {
        return Err(de::Error::custom("slide number is out of range"));
    }
    Ok(slide)
}

#[cfg(test)]
mod tests {
    use super::{
        PointerMode, PowerPointRequest, ScreenMode, mock::MockPowerPointBridge, parse_call,
        powerpoint_bridge_registry,
    };
    use crate::AppBridge;

    #[test]
    fn parses_strict_powerpoint_calls() {
        assert_eq!(parse_call("state", "{}"), Ok(PowerPointRequest::State));
        assert_eq!(
            parse_call("start", r#"{"from":5}"#),
            Ok(PowerPointRequest::Start { from: Some(5) })
        );
        assert_eq!(
            parse_call("start", "{}"),
            Ok(PowerPointRequest::Start { from: None })
        );
        assert_eq!(
            parse_call("goto", r#"{"n":12}"#),
            Ok(PowerPointRequest::Goto { slide: 12 })
        );
        assert_eq!(
            parse_call("screen", r#"{"mode":"black"}"#),
            Ok(PowerPointRequest::Screen(ScreenMode::Black))
        );
        assert_eq!(
            parse_call("pointer", r#"{"mode":"laser"}"#),
            Ok(PowerPointRequest::Pointer(PointerMode::Laser))
        );
    }

    #[test]
    fn rejects_invalid_powerpoint_arguments() {
        for (method, args) in [
            ("state", ""),
            ("state", "null"),
            ("state", "[]"),
            ("state", r#"{"extra":true}"#),
            ("start", "[]"),
            ("start", r#"{"from":null}"#),
            ("start", r#"{"from":"2"}"#),
            ("start", r#"{"from":1.5}"#),
            ("start", r#"{"from":0}"#),
            ("start", r#"{"from":100001}"#),
            ("start", r#"{"extra":1}"#),
            ("goto", "{}"),
            ("goto", "[]"),
            ("goto", r#"{"n":-1}"#),
            ("screen", r#"{"mode":"gray"}"#),
            ("pointer", r#"{"mode":"laser","extra":true}"#),
            ("unknown", "{}"),
        ] {
            assert!(
                parse_call(method, args).is_err(),
                "{method} accepted {args}"
            );
        }
    }

    #[test]
    fn registered_powerpoint_bridge_lives_with_its_handle() {
        let (registry, handle) = powerpoint_bridge_registry().unwrap();
        assert_eq!(
            registry.call("powerpoint", "missing", "{}"),
            Err("unknown PowerPoint bridge method".into())
        );
        drop(handle);
        assert!(
            registry
                .call("powerpoint", "state", "{}")
                .unwrap_err()
                .contains("unsupported")
        );
    }

    #[test]
    fn mock_covers_show_navigation_screen_and_pointer_controls() {
        let bridge = MockPowerPointBridge::new(5);
        assert_eq!(
            bridge.call("state", "{}"),
            Ok(r#"{"running":false,"slide":0,"total":0}"#.into())
        );
        assert_eq!(bridge.call("start", "{}"), Ok(r#"{"ok":true}"#.into()));
        assert_eq!(
            bridge.call("state", "{}"),
            Ok(r#"{"running":true,"slide":1,"total":5}"#.into())
        );
        bridge.call("next", "{}").unwrap();
        bridge.call("goto", r#"{"n":5}"#).unwrap();
        bridge.call("screen", r#"{"mode":"black"}"#).unwrap();
        bridge.call("screen", r#"{"mode":"white"}"#).unwrap();
        bridge.call("screen", r#"{"mode":"normal"}"#).unwrap();
        bridge.call("pointer", r#"{"mode":"pen"}"#).unwrap();
        bridge.call("pointer", r#"{"mode":"laser"}"#).unwrap();
        bridge.call("pointer", r#"{"mode":"arrow"}"#).unwrap();
        bridge.call("next", "{}").unwrap();
        assert_eq!(
            bridge.call("state", "{}"),
            Ok(r#"{"running":false,"slide":0,"total":0}"#.into())
        );
    }

    #[test]
    fn mock_rejects_missing_show_and_out_of_range_slides() {
        let bridge = MockPowerPointBridge::new(3);
        for method in ["end", "next", "previous"] {
            assert!(bridge.call(method, "{}").is_err());
        }
        assert!(bridge.call("goto", r#"{"n":1}"#).is_err());
        assert!(bridge.call("screen", r#"{"mode":"black"}"#).is_err());
        assert!(bridge.call("pointer", r#"{"mode":"arrow"}"#).is_err());

        assert!(bridge.call("start", r#"{"from":4}"#).is_err());
        bridge.call("start", "{}").unwrap();
        assert!(bridge.call("goto", r#"{"n":4}"#).is_err());
        assert_eq!(
            bridge.call("state", "{}"),
            Ok(r#"{"running":true,"slide":1,"total":3}"#.into())
        );
    }

    #[test]
    fn mock_start_is_idempotent_and_has_no_elapsed_timer() {
        let bridge = MockPowerPointBridge::new(4);
        bridge.call("start", r#"{"from":3}"#).unwrap();
        bridge.call("start", "{}").unwrap();
        let before = bridge.call("state", "{}").unwrap();
        std::thread::sleep(Duration::from_millis(5));
        let after = bridge.call("state", "{}").unwrap();
        assert_eq!(before, after);
        bridge.call("start", r#"{"from":2}"#).unwrap();
        assert_eq!(
            bridge.call("state", "{}"),
            Ok(r#"{"running":true,"slide":2,"total":4}"#.into())
        );
    }

    use std::time::Duration;
}
