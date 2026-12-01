use std::collections::BTreeMap;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use enigo::{Direction, Enigo, Key, Keyboard, Settings};
use reqwest::blocking::Client;
use wsd_core::{HttpMethod, MediaCommand, Shell, SystemCommand};

use crate::executor::{ActionBackend, ActionError};

static KEYBOARD_LOCK: Mutex<()> = Mutex::new(());

pub struct PlatformBackend {
    enigo: Option<Enigo>,
    client: Client,
}

impl PlatformBackend {
    pub fn new() -> Result<Self, ActionError> {
        let client = Client::builder()
            .user_agent(format!("wireless-stream-deck/{}", wsd_core::VERSION))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|error| ActionError::Host(error.to_string()))?;
        Ok(Self {
            enigo: None,
            client,
        })
    }

    fn keyboard(&mut self) -> Result<&mut Enigo, ActionError> {
        if self.enigo.is_none() {
            self.enigo = Some(
                Enigo::new(&Settings::default())
                    .map_err(|error| ActionError::Host(error.to_string()))?,
            );
        }
        self.enigo
            .as_mut()
            .ok_or_else(|| ActionError::Host("keyboard backend was not initialized".into()))
    }
}

fn keyboard_lock(cancelled: &AtomicBool) -> Result<MutexGuard<'static, ()>, ActionError> {
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Err(ActionError::Cancelled);
        }
        match KEYBOARD_LOCK.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                return Ok(poisoned.into_inner());
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

impl ActionBackend for PlatformBackend {
    fn hotkey(&mut self, keys: &[String], hold: bool) -> Result<String, ActionError> {
        self.hotkey_cancellable(keys, hold, &AtomicBool::new(false))
    }

    fn hotkey_cancellable(
        &mut self,
        keys: &[String],
        hold: bool,
        cancelled: &AtomicBool,
    ) -> Result<String, ActionError> {
        let keys = crate::executor::validate_hotkey(keys)?;
        let _keyboard_guard = keyboard_lock(cancelled)?;
        let (final_key, modifiers) = keys
            .split_last()
            .ok_or_else(|| ActionError::Invalid("hotkey has no keys".into()))?;
        let keyboard = self.keyboard()?;
        for key in modifiers {
            keyboard
                .key(*key, Direction::Press)
                .map_err(|error| ActionError::Host(error.to_string()))?;
        }
        keyboard
            .key(
                *final_key,
                if hold {
                    Direction::Press
                } else {
                    Direction::Click
                },
            )
            .map_err(|error| ActionError::Host(error.to_string()))?;
        if !hold {
            for key in modifiers.iter().rev() {
                keyboard
                    .key(*key, Direction::Release)
                    .map_err(|error| ActionError::Host(error.to_string()))?;
            }
        }
        Ok(if hold {
            "hotkey held".into()
        } else {
            "hotkey sent".into()
        })
    }

    fn release_hotkey(&mut self, keys: &[String]) -> Result<String, ActionError> {
        let keys = crate::executor::validate_hotkey(keys)?;
        let _keyboard_guard = keyboard_lock(&AtomicBool::new(false))?;
        let keyboard = self.keyboard()?;
        for key in keys.iter().rev() {
            keyboard
                .key(*key, Direction::Release)
                .map_err(|error| ActionError::Host(error.to_string()))?;
        }
        Ok("hotkey released".into())
    }

    fn type_text(
        &mut self,
        text: &str,
        delay_ms: u16,
        press_enter: bool,
    ) -> Result<String, ActionError> {
        self.type_text_cancellable(text, delay_ms, press_enter, &AtomicBool::new(false))
    }

    fn type_text_cancellable(
        &mut self,
        text: &str,
        delay_ms: u16,
        press_enter: bool,
        cancelled: &AtomicBool,
    ) -> Result<String, ActionError> {
        let delay = Duration::from_millis(u64::from(delay_ms));
        let _keyboard_guard = keyboard_lock(cancelled)?;
        let keyboard = self.keyboard()?;
        for character in text.chars() {
            if cancelled.load(Ordering::Acquire) {
                return Err(ActionError::Cancelled);
            }
            let character = character.to_string();
            keyboard
                .text(&character)
                .map_err(|error| ActionError::Host(error.to_string()))?;
            let mut remaining = delay;
            while !remaining.is_zero() {
                if cancelled.load(Ordering::Acquire) {
                    return Err(ActionError::Cancelled);
                }
                let slice = remaining.min(Duration::from_millis(25));
                thread::sleep(slice);
                remaining -= slice;
            }
        }
        if cancelled.load(Ordering::Acquire) {
            return Err(ActionError::Cancelled);
        }
        if press_enter {
            keyboard
                .key(Key::Return, Direction::Click)
                .map_err(|error| ActionError::Host(error.to_string()))?;
        }
        Ok(format!("typed {} characters", text.chars().count()))
    }

    fn open_url(&mut self, url: &str, browser: Option<&str>) -> Result<String, ActionError> {
        if url.trim().is_empty() {
            return Err(ActionError::Invalid("URL is empty".into()));
        }
        let result = if let Some(browser) = browser {
            open::with(url, browser)
        } else {
            open::that(url)
        };
        result.map_err(|error| ActionError::Host(error.to_string()))?;
        Ok("URL opened".into())
    }

    fn launch(
        &mut self,
        path: &str,
        arguments: &[String],
        working_directory: Option<&str>,
    ) -> Result<String, ActionError> {
        if path.trim().is_empty() {
            return Err(ActionError::Invalid("program path is empty".into()));
        }
        let mut command = Command::new(path);
        command.args(arguments);
        if let Some(directory) = working_directory {
            command.current_dir(directory);
        }
        let child = command
            .spawn()
            .map_err(|error| ActionError::Host(error.to_string()))?;
        Ok(format!("launched process {}", child.id()))
    }

    fn shell(&mut self, command: &str, shell: Shell) -> Result<String, ActionError> {
        if command.trim().is_empty() {
            return Err(ActionError::Invalid("shell command is empty".into()));
        }
        let mut process = match shell {
            Shell::Cmd => {
                let mut process = Command::new("cmd.exe");
                process.args(["/D", "/S", "/C", command]);
                process
            }
            Shell::PowerShell => {
                let mut process = Command::new(if cfg!(windows) {
                    "powershell.exe"
                } else {
                    "pwsh"
                });
                process.args([
                    "-NoLogo",
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    command,
                ]);
                process
            }
            Shell::Sh => {
                let mut process = Command::new("sh");
                process.args(["-c", command]);
                process
            }
            Shell::Bash => {
                let mut process = Command::new("bash");
                process.args(["-c", command]);
                process
            }
        };
        let output = command_output(&mut process)?;
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if !output.status.success() {
            return Err(ActionError::Host(format!(
                "shell exited {}: {}",
                output.status,
                if stderr.is_empty() { stdout } else { stderr }
            )));
        }
        Ok(bounded_output(if stderr.is_empty() {
            stdout
        } else {
            format!("{stdout}\n{stderr}")
        }))
    }

    fn http(
        &mut self,
        method: HttpMethod,
        url: &str,
        headers: &BTreeMap<String, String>,
        body: &str,
    ) -> Result<String, ActionError> {
        if url.trim().is_empty() {
            return Err(ActionError::Invalid("HTTP URL is empty".into()));
        }
        let mut request = self.client.request(http_method(method), url);
        for (name, value) in headers {
            request = request.header(name, value);
        }
        if !body.is_empty() {
            request = request.body(body.to_owned());
        }
        let response = request
            .send()
            .map_err(|error| ActionError::Host(error.to_string()))?;
        let status = response.status();
        let mut body = response
            .text()
            .map_err(|error| ActionError::Host(error.to_string()))?;
        body = bounded_output(body);
        if !status.is_success() {
            return Err(ActionError::Host(format!("HTTP {status}: {body}")));
        }
        Ok(format!("HTTP {status}: {body}"))
    }

    fn media(&mut self, command: MediaCommand) -> Result<String, ActionError> {
        let key = media_key(command)?;
        self.keyboard()?
            .key(key, Direction::Click)
            .map_err(|error| ActionError::Host(error.to_string()))?;
        Ok(format!("media command {command:?} sent"))
    }

    fn system(&mut self, command: &SystemCommand) -> Result<String, ActionError> {
        let mut process = system_command(command)?;
        let output = command_output(&mut process)?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(ActionError::Host(format!(
                "system command exited {}: {}",
                output.status,
                stderr.trim()
            )));
        }
        Ok(format!("system command {command:?} completed"))
    }
}

fn media_key(command: MediaCommand) -> Result<Key, ActionError> {
    match command {
        MediaCommand::PlayPause => Ok(Key::MediaPlayPause),
        MediaCommand::Next => Ok(Key::MediaNextTrack),
        MediaCommand::Previous => Ok(Key::MediaPrevTrack),
        MediaCommand::Stop => {
            #[cfg(not(target_os = "macos"))]
            {
                Ok(Key::MediaStop)
            }
            #[cfg(target_os = "macos")]
            {
                let _ = command;
                Err(ActionError::Host(
                    "the macOS virtual media Stop key is unsupported by enigo".into(),
                ))
            }
        }
        MediaCommand::VolumeUp => Ok(Key::VolumeUp),
        MediaCommand::VolumeDown => Ok(Key::VolumeDown),
        MediaCommand::Mute => Ok(Key::VolumeMute),
    }
}

pub(crate) fn platform_key(value: &str) -> Result<Key, ActionError> {
    let normalized = value.trim().to_ascii_uppercase();
    if normalized.len() == 1 {
        return normalized
            .chars()
            .next()
            .map(|character| Key::Unicode(character.to_ascii_lowercase()))
            .ok_or_else(|| ActionError::Invalid("hotkey contains an empty key".into()));
    }
    let key = match normalized.as_str() {
        "CTRL" | "CONTROL" => Key::Control,
        "ALT" | "OPTION" => Key::Alt,
        "SHIFT" => Key::Shift,
        "META" | "CMD" | "COMMAND" | "SUPER" | "WIN" | "WINDOWS" => Key::Meta,
        "ENTER" | "RETURN" => Key::Return,
        "ESC" | "ESCAPE" => Key::Escape,
        "TAB" => Key::Tab,
        "SPACE" => Key::Space,
        "BACKSPACE" => Key::Backspace,
        "DELETE" | "DEL" => Key::Delete,
        "HOME" => Key::Home,
        "END" => Key::End,
        "PAGEUP" | "PGUP" => Key::PageUp,
        "PAGEDOWN" | "PGDN" => Key::PageDown,
        "LEFT" => Key::LeftArrow,
        "RIGHT" => Key::RightArrow,
        "UP" => Key::UpArrow,
        "DOWN" => Key::DownArrow,
        "F1" => Key::F1,
        "F2" => Key::F2,
        "F3" => Key::F3,
        "F4" => Key::F4,
        "F5" => Key::F5,
        "F6" => Key::F6,
        "F7" => Key::F7,
        "F8" => Key::F8,
        "F9" => Key::F9,
        "F10" => Key::F10,
        "F11" => Key::F11,
        "F12" => Key::F12,
        "PLAYPAUSE" => Key::MediaPlayPause,
        "NEXT" => Key::MediaNextTrack,
        "PREVIOUS" | "PREV" => Key::MediaPrevTrack,
        "VOLUMEUP" => Key::VolumeUp,
        "VOLUMEDOWN" => Key::VolumeDown,
        "MUTE" => Key::VolumeMute,
        _ => return Err(ActionError::Invalid(format!("unknown hotkey key {value}"))),
    };
    Ok(key)
}

fn http_method(method: HttpMethod) -> reqwest::Method {
    match method {
        HttpMethod::Get => reqwest::Method::GET,
        HttpMethod::Post => reqwest::Method::POST,
        HttpMethod::Put => reqwest::Method::PUT,
        HttpMethod::Patch => reqwest::Method::PATCH,
        HttpMethod::Delete => reqwest::Method::DELETE,
    }
}

fn bounded_output(mut output: String) -> String {
    if output.len() > 8_192 {
        output.truncate(8_192);
        output.push_str("...");
    }
    output
}

fn command_output(command: &mut Command) -> Result<Output, ActionError> {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| ActionError::Host(error.to_string()))?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                return child
                    .wait_with_output()
                    .map_err(|error| ActionError::Host(error.to_string()));
            }
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ActionError::Host(
                    "command exceeded the 30 second timeout".into(),
                ));
            }
            Ok(None) => thread::sleep(Duration::from_millis(25)),
            Err(error) => return Err(ActionError::Host(error.to_string())),
        }
    }
}

fn system_command(command: &SystemCommand) -> Result<Command, ActionError> {
    #[cfg(target_os = "windows")]
    {
        let process = match command {
            SystemCommand::Lock => {
                let mut process = Command::new("rundll32.exe");
                process.args(["user32.dll,LockWorkStation"]);
                process
            }
            SystemCommand::SignOut => command_with_args("shutdown.exe", ["/l"]),
            SystemCommand::Sleep => {
                command_with_args("rundll32.exe", ["powrprof.dll,SetSuspendState", "0,1,0"])
            }
            SystemCommand::Restart => command_with_args("shutdown.exe", ["/r", "/t", "0"]),
            SystemCommand::Shutdown => command_with_args("shutdown.exe", ["/s", "/t", "0"]),
            SystemCommand::SetAudioDevice { device } => {
                powershell("Set-AudioDevice -ID $args[0]", &[device])
            }
            SystemCommand::SetApplicationVolume {
                application,
                volume_percent,
            } => powershell(
                "Set-ApplicationVolume -Name $args[0] -Level ([double]$args[1]/100)",
                &[application, &volume_percent.to_string()],
            ),
            SystemCommand::MuteMicrophone => powershell(
                "Set-MicrophoneMute -Muted ([bool](-not (Get-MicrophoneMute)))",
                &[],
            ),
            SystemCommand::FocusWindow { title } => powershell(
                "(New-Object -ComObject WScript.Shell).AppActivate($args[0]) | Out-Null",
                &[title],
            ),
            SystemCommand::MinimizeWindow { title } => powershell(
                "if ((New-Object -ComObject WScript.Shell).AppActivate($args[0])) { [System.Windows.Forms.SendKeys]::SendWait('% n') }",
                &[title],
            ),
            SystemCommand::SetDeckBrightness { .. } => {
                return Err(ActionError::Invalid(
                    "deck brightness is an application effect".into(),
                ));
            }
        };
        return Ok(process);
    }

    #[cfg(target_os = "macos")]
    {
        let script: String = match command {
            SystemCommand::Lock => {
                return Ok(command_with_args("pmset", ["displaysleepnow"]));
            }
            SystemCommand::SignOut => "tell application \"System Events\" to log out".into(),
            SystemCommand::Sleep => return Ok(command_with_args("pmset", ["sleepnow"])),
            SystemCommand::Restart => {
                return Ok(command_with_args(
                    "osascript",
                    ["-e", "tell application \"System Events\" to restart"],
                ));
            }
            SystemCommand::Shutdown => {
                return Ok(command_with_args(
                    "osascript",
                    ["-e", "tell application \"System Events\" to shut down"],
                ));
            }
            SystemCommand::SetAudioDevice { device } => {
                return Ok(command_with_args(
                    "SwitchAudioSource",
                    ["-t", "output", "-s", device],
                ));
            }
            SystemCommand::SetApplicationVolume {
                application,
                volume_percent,
            } => format!(
                "set volume output volume {volume_percent}; tell application \"{application}\" to activate"
            ),
            SystemCommand::MuteMicrophone => {
                return Ok(command_with_args("osascript", ["-e", "input volume 0"]));
            }
            SystemCommand::FocusWindow { title } => {
                format!("tell application \"{title}\" to activate")
            }
            SystemCommand::MinimizeWindow { title } => {
                format!("tell application \"{title}\" to set miniaturized of front window to true")
            }
            SystemCommand::SetDeckBrightness { .. } => {
                return Err(ActionError::Invalid(
                    "deck brightness is an application effect".into(),
                ));
            }
        };
        return Ok(command_with_args("osascript", ["-e", script.as_str()]));
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let result = match command {
            SystemCommand::Lock => command_with_args("loginctl", ["lock-session"]),
            SystemCommand::SignOut => command_with_args(
                "loginctl",
                [
                    "terminate-user",
                    std::env::var("USER").unwrap_or_default().as_str(),
                ],
            ),
            SystemCommand::Sleep => command_with_args("systemctl", ["suspend"]),
            SystemCommand::Restart => command_with_args("systemctl", ["reboot"]),
            SystemCommand::Shutdown => command_with_args("systemctl", ["poweroff"]),
            SystemCommand::SetAudioDevice { device } => {
                command_with_args("wpctl", ["set-default", device])
            }
            SystemCommand::SetApplicationVolume {
                application,
                volume_percent,
            } => command_with_args(
                "pactl",
                [
                    "set-sink-input-volume",
                    application,
                    &format!("{volume_percent}%"),
                ],
            ),
            SystemCommand::MuteMicrophone => {
                command_with_args("wpctl", ["set-mute", "@DEFAULT_AUDIO_SOURCE@", "toggle"])
            }
            SystemCommand::FocusWindow { title } => command_with_args("wmctrl", ["-a", title]),
            SystemCommand::MinimizeWindow { title } => {
                command_with_args("xdotool", ["search", "--name", title, "windowminimize"])
            }
            SystemCommand::SetDeckBrightness { .. } => {
                return Err(ActionError::Invalid(
                    "deck brightness is an application effect".into(),
                ));
            }
        };
        return Ok(result);
    }

    #[allow(unreachable_code)]
    Err(ActionError::Host(
        "system commands are unsupported on this platform".into(),
    ))
}

fn command_with_args(
    program: &'static str,
    arguments: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>,
) -> Command {
    let mut command = Command::new(program);
    command.args(arguments);
    command
}

#[cfg(target_os = "windows")]
fn powershell(script: &str, arguments: &[&str]) -> Command {
    let mut command = Command::new("powershell.exe");
    command.args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        script,
    ]);
    command.args(arguments);
    command
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    use super::*;

    #[test]
    fn parses_standard_hotkey_names_and_rejects_unknown_keys() {
        assert_eq!(platform_key("ctrl").unwrap(), Key::Control);
        assert_eq!(platform_key("ENTER").unwrap(), Key::Return);
        assert!(matches!(
            platform_key("not-a-key"),
            Err(ActionError::Invalid(_))
        ));
    }

    #[test]
    fn keyboard_sequences_are_serialized_process_wide() {
        let active = Arc::new(AtomicUsize::new(0));
        let maximum = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(std::sync::Barrier::new(3));
        let threads = (0..2)
            .map(|_| {
                let active = active.clone();
                let maximum = maximum.clone();
                let barrier = barrier.clone();
                thread::spawn(move || {
                    barrier.wait();
                    let _guard = keyboard_lock(&AtomicBool::new(false)).unwrap();
                    let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                    maximum.fetch_max(current, Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(30));
                    active.fetch_sub(1, Ordering::SeqCst);
                })
            })
            .collect::<Vec<_>>();
        barrier.wait();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(maximum.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn http_methods_map_to_reqwest() {
        assert_eq!(http_method(HttpMethod::Get), reqwest::Method::GET);
        assert_eq!(http_method(HttpMethod::Patch), reqwest::Method::PATCH);
    }

    #[test]
    fn platform_http_backend_sends_headers_and_body() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut received = [0_u8; 4096];
            let bytes = stream.read(&mut received).unwrap();
            let request = String::from_utf8_lossy(&received[..bytes]);
            assert!(request.starts_with("POST /hook HTTP/1.1"));
            assert!(request.to_ascii_lowercase().contains("x-wsd: test"));
            assert!(request.ends_with("{}"));
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .unwrap();
        });
        let mut backend = PlatformBackend::new().unwrap();
        let result = backend
            .http(
                HttpMethod::Post,
                &format!("http://{address}/hook"),
                &BTreeMap::from([("X-WSD".into(), "test".into())]),
                "{}",
            )
            .unwrap();
        assert!(result.contains("200") && result.contains("ok"));
        server.join().unwrap();
    }
}
