use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::{
    PointerMode, PowerPointBackend, PowerPointRequest, PowerPointState, ScreenMode, success,
};

const AUTOMATION_TIMEOUT: Duration = Duration::from_secs(9);
const APPLE_ERROR_NO_SHOW: u16 = 1701;
const APPLE_ERROR_SLIDE_RANGE: u16 = 1702;
const APPLE_ERROR_NAVIGATION: u16 = 1703;
const APPLE_ERROR_PRESENTATION: u16 = 1704;

const STATE_SCRIPT: &str = r#"
if application "Microsoft PowerPoint" is not running then
    error "PowerPoint is not running" number -600
end if
tell application "Microsoft PowerPoint"
    if (count of slide show windows) is 0 then
        return "false" & linefeed & "0" & linefeed & "0"
    end if
    set showWindow to slide show window 1
    set currentView to slideshow view of showWindow
    set currentSlide to current show position of currentView
    set slideTotal to count of slides of presentation of showWindow
    return "true" & linefeed & (currentSlide as text) & linefeed & (slideTotal as text)
end tell
"#;

const START_SCRIPT: &str = r#"
on run argv
    if application "Microsoft PowerPoint" is not running then
        error "PowerPoint is not running" number -600
    end if
    tell application "Microsoft PowerPoint"
        if (count of presentations) is 0 then
            error "No active presentation" number 1704
        end if
        set targetSlide to 0
        if (count of argv) is greater than 0 then
            set targetSlide to (item 1 of argv) as integer
        end if
        if (count of slide show windows) is 0 then
            if targetSlide is not 0 then
                set presentationTotal to count of slides of active presentation
                if targetSlide is less than 1 or targetSlide is greater than presentationTotal then
                    error "Slide is out of range" number 1702
                end if
            end if
            run slide show of slide show settings of active presentation
        end if
        if (count of slide show windows) is 0 then
            error "No slide show is running" number 1701
        end if
        if (count of argv) is 0 then
            return
        end if
        set showWindow to slide show window 1
        set currentView to slideshow view of showWindow
        set slideTotal to count of slides of presentation of showWindow
        if targetSlide is less than 1 or targetSlide is greater than slideTotal then
            error "Slide is out of range" number 1702
        end if
        set currentSlide to current show position of currentView
        repeat with stepNumber from 1 to (slideTotal + 1)
            if currentSlide is targetSlide then
                exit repeat
            end if
            if currentSlide is less than targetSlide then
                go to next slide of currentView
            else
                go to previous slide of currentView
            end if
            set nextSlide to current show position of currentView
            if nextSlide is currentSlide then
                error "Slide navigation did not advance" number 1703
            end if
            set currentSlide to nextSlide
        end repeat
        if (current show position of currentView) is not targetSlide then
            error "Slide navigation did not reach its target" number 1703
        end if
    end tell
end run
"#;

const GOTO_SCRIPT: &str = r#"
on run argv
    if application "Microsoft PowerPoint" is not running then
        error "PowerPoint is not running" number -600
    end if
    tell application "Microsoft PowerPoint"
        if (count of slide show windows) is 0 then
            error "No slide show is running" number 1701
        end if
        set targetSlide to (item 1 of argv) as integer
        set showWindow to slide show window 1
        set currentView to slideshow view of showWindow
        set slideTotal to count of slides of presentation of showWindow
        if targetSlide is less than 1 or targetSlide is greater than slideTotal then
            error "Slide is out of range" number 1702
        end if
        set currentSlide to current show position of currentView
        repeat with stepNumber from 1 to (slideTotal + 1)
            if currentSlide is targetSlide then
                exit repeat
            end if
            if currentSlide is less than targetSlide then
                go to next slide of currentView
            else
                go to previous slide of currentView
            end if
            set nextSlide to current show position of currentView
            if nextSlide is currentSlide then
                error "Slide navigation did not advance" number 1703
            end if
            set currentSlide to nextSlide
        end repeat
        if (current show position of currentView) is not targetSlide then
            error "Slide navigation did not reach its target" number 1703
        end if
    end tell
end run
"#;

const END_SCRIPT: &str = r#"
if application "Microsoft PowerPoint" is not running then
    error "PowerPoint is not running" number -600
end if
tell application "Microsoft PowerPoint"
    if (count of slide show windows) is 0 then
        error "No slide show is running" number 1701
    end if
    exit slide show of slideshow view of slide show window 1
end tell
"#;

const NEXT_SCRIPT: &str = r#"
if application "Microsoft PowerPoint" is not running then
    error "PowerPoint is not running" number -600
end if
tell application "Microsoft PowerPoint"
    if (count of slide show windows) is 0 then
        error "No slide show is running" number 1701
    end if
    go to next slide of slideshow view of slide show window 1
end tell
"#;

const PREVIOUS_SCRIPT: &str = r#"
if application "Microsoft PowerPoint" is not running then
    error "PowerPoint is not running" number -600
end if
tell application "Microsoft PowerPoint"
    if (count of slide show windows) is 0 then
        error "No slide show is running" number 1701
    end if
    go to previous slide of slideshow view of slide show window 1
end tell
"#;

const SCREEN_NORMAL_SCRIPT: &str = r#"
if application "Microsoft PowerPoint" is not running then
    error "PowerPoint is not running" number -600
end if
tell application "Microsoft PowerPoint"
    if (count of slide show windows) is 0 then
        error "No slide show is running" number 1701
    end if
    set slide state of slideshow view of slide show window 1 to slide show running
end tell
"#;

const SCREEN_BLACK_SCRIPT: &str = r#"
if application "Microsoft PowerPoint" is not running then
    error "PowerPoint is not running" number -600
end if
tell application "Microsoft PowerPoint"
    if (count of slide show windows) is 0 then
        error "No slide show is running" number 1701
    end if
    set slide state of slideshow view of slide show window 1 to black screen
end tell
"#;

const SCREEN_WHITE_SCRIPT: &str = r#"
if application "Microsoft PowerPoint" is not running then
    error "PowerPoint is not running" number -600
end if
tell application "Microsoft PowerPoint"
    if (count of slide show windows) is 0 then
        error "No slide show is running" number 1701
    end if
    set slide state of slideshow view of slide show window 1 to white screen
end tell
"#;

const POINTER_ARROW_SCRIPT: &str = r#"
if application "Microsoft PowerPoint" is not running then
    error "PowerPoint is not running" number -600
end if
tell application "Microsoft PowerPoint"
    if (count of slide show windows) is 0 then
        error "No slide show is running" number 1701
    end if
    set pointer type of slideshow view of slide show window 1 to arrow
end tell
"#;

const POINTER_PEN_SCRIPT: &str = r#"
if application "Microsoft PowerPoint" is not running then
    error "PowerPoint is not running" number -600
end if
tell application "Microsoft PowerPoint"
    if (count of slide show windows) is 0 then
        error "No slide show is running" number 1701
    end if
    set pointer type of slideshow view of slide show window 1 to pen
end tell
"#;

pub(super) struct MacosBackend;

impl PowerPointBackend for MacosBackend {
    fn call(&mut self, request: PowerPointRequest) -> Result<String, String> {
        match request {
            PowerPointRequest::State => {
                let output = run_osascript(STATE_SCRIPT, &[])?;
                parse_state_output(&output).and_then(PowerPointState::json)
            }
            PowerPointRequest::Start { from } => {
                let arguments = from.map(|slide| [slide.to_string()]);
                let arguments = arguments
                    .as_ref()
                    .map_or(&[][..], |values| values.as_slice());
                run_osascript(START_SCRIPT, arguments)?;
                success()
            }
            PowerPointRequest::End => {
                run_osascript(END_SCRIPT, &[])?;
                success()
            }
            PowerPointRequest::Next => {
                run_osascript(NEXT_SCRIPT, &[])?;
                success()
            }
            PowerPointRequest::Previous => {
                run_osascript(PREVIOUS_SCRIPT, &[])?;
                success()
            }
            PowerPointRequest::Goto { slide } => {
                run_osascript(GOTO_SCRIPT, &[slide.to_string()])?;
                success()
            }
            PowerPointRequest::Screen(mode) => {
                let script = match mode {
                    ScreenMode::Normal => SCREEN_NORMAL_SCRIPT,
                    ScreenMode::Black => SCREEN_BLACK_SCRIPT,
                    ScreenMode::White => SCREEN_WHITE_SCRIPT,
                };
                run_osascript(script, &[])?;
                success()
            }
            PowerPointRequest::Pointer(PointerMode::Laser) => {
                Err("laser pointer control is not scriptable on macOS".into())
            }
            PowerPointRequest::Pointer(mode) => {
                let script = match mode {
                    PointerMode::Arrow => POINTER_ARROW_SCRIPT,
                    PointerMode::Pen => POINTER_PEN_SCRIPT,
                    PointerMode::Laser => unreachable!("laser is handled above"),
                };
                run_osascript(script, &[])?;
                success()
            }
        }
    }
}

fn run_osascript(script: &str, arguments: &[String]) -> Result<String, String> {
    let mut command = Command::new("/usr/bin/osascript");
    command
        .arg("-e")
        .arg(script)
        .arg("--")
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command.process_group(0);

    let child = command
        .spawn()
        .map_err(|error| automation_spawn_error(error))?;
    let process_id = child.id() as libc::pid_t;
    let (finished_sender, finished_receiver) = mpsc::channel();
    let watchdog = thread::Builder::new()
        .name("wsd-powerpoint-timeout".into())
        .spawn(move || {
            if finished_receiver.recv_timeout(AUTOMATION_TIMEOUT).is_err() {
                unsafe {
                    libc::kill(-process_id, libc::SIGKILL);
                }
                true
            } else {
                false
            }
        })
        .map_err(|error| {
            kill_process_group(process_id);
            format!("could not start PowerPoint automation timeout: {error}")
        })?;

    let output = child
        .wait_with_output()
        .map_err(|_| "could not wait for PowerPoint automation".to_owned())?;
    let _ = finished_sender.send(());
    let timed_out = watchdog.join().unwrap_or(false);
    if timed_out {
        return Err("PowerPoint automation timed out".into());
    }
    if !output.status.success() {
        return Err(map_automation_error(&output.stderr));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn automation_spawn_error(error: io::Error) -> String {
    if error.kind() == io::ErrorKind::NotFound {
        "AppleScript automation is unavailable".into()
    } else {
        "could not start PowerPoint automation".into()
    }
}

fn kill_process_group(process_id: libc::pid_t) {
    unsafe {
        libc::kill(-process_id, libc::SIGKILL);
    }
}

fn map_automation_error(stderr: &[u8]) -> String {
    let error = String::from_utf8_lossy(stderr);
    if error.contains("-1743") {
        return "PowerPoint automation was denied; allow Wireless Stream Deck to automate Microsoft PowerPoint in System Settings > Privacy & Security > Automation".into();
    }
    if error.contains("-1712") {
        return "Microsoft PowerPoint is busy; try again".into();
    }
    if error.contains("-600") {
        return "Microsoft PowerPoint is not running".into();
    }
    if contains_error_number(&error, APPLE_ERROR_NO_SHOW) {
        return "no PowerPoint slide show is running".into();
    }
    if contains_error_number(&error, APPLE_ERROR_SLIDE_RANGE) {
        return "slide number is out of range for the active presentation".into();
    }
    if contains_error_number(&error, APPLE_ERROR_NAVIGATION) {
        return "PowerPoint could not reach the requested slide".into();
    }
    if contains_error_number(&error, APPLE_ERROR_PRESENTATION) {
        return "no active presentation is open in Microsoft PowerPoint".into();
    }
    "PowerPoint automation failed".into()
}

fn contains_error_number(error: &str, number: u16) -> bool {
    error.contains(&format!("({number})"))
}

fn parse_state_output(output: &str) -> Result<PowerPointState, String> {
    let fields = output.lines().collect::<Vec<_>>();
    if fields.len() != 3 {
        return Err("PowerPoint returned an invalid slide state".into());
    }
    let running = match fields[0] {
        "true" => true,
        "false" => false,
        _ => return Err("PowerPoint returned an invalid slide state".into()),
    };
    let slide = fields[1]
        .parse::<u32>()
        .map_err(|_| "PowerPoint returned an invalid slide state".to_owned())?;
    let total = fields[2]
        .parse::<u32>()
        .map_err(|_| "PowerPoint returned an invalid slide state".to_owned())?;
    if (!running && (slide != 0 || total != 0)) || (running && (slide == 0 || total < slide)) {
        return Err("PowerPoint returned an invalid slide state".into());
    }
    Ok(PowerPointState {
        running,
        slide,
        total,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        GOTO_SCRIPT, POINTER_ARROW_SCRIPT, SCREEN_BLACK_SCRIPT, contains_error_number,
        map_automation_error, parse_state_output,
    };
    use crate::bridges::powerpoint::PowerPointState;

    #[test]
    fn apple_scripts_use_fixed_commands_and_validated_arguments() {
        assert!(GOTO_SCRIPT.contains("item 1 of argv"));
        assert!(GOTO_SCRIPT.contains("slideTotal + 1"));
        assert!(SCREEN_BLACK_SCRIPT.contains("slide state"));
        assert!(POINTER_ARROW_SCRIPT.contains("pointer type"));
        assert!(!GOTO_SCRIPT.contains("osascript"));
    }

    #[test]
    fn parses_only_consistent_slide_state() {
        assert_eq!(
            parse_state_output("true\n3\n12"),
            Ok(PowerPointState {
                running: true,
                slide: 3,
                total: 12,
            })
        );
        assert_eq!(
            parse_state_output("false\n0\n0"),
            Ok(PowerPointState::stopped())
        );
        assert!(parse_state_output("true\n0\n12").is_err());
        assert!(parse_state_output("true\n13\n12").is_err());
        assert!(parse_state_output("false\n1\n12").is_err());
    }

    #[test]
    fn maps_known_automation_failures_without_echoing_output() {
        assert!(map_automation_error(b"Permission error (-1743)").contains("System Settings"));
        assert!(map_automation_error(b"busy (-1712)").contains("busy"));
        assert!(map_automation_error(b"missing (-600)").contains("not running"));
        assert!(map_automation_error(b"no show (1701)").contains("not running"));
        assert_eq!(
            map_automation_error(b"unexpected details"),
            "PowerPoint automation failed"
        );
        assert!(contains_error_number("x (1702)", 1702));
    }
}
