use std::sync::Mutex;

use crate::AppBridge;

use super::{PointerMode, PowerPointRequest, PowerPointState, ScreenMode, parse_call, success};

pub struct MockPowerPointBridge {
    state: Mutex<MockState>,
}

impl MockPowerPointBridge {
    #[must_use]
    pub fn new(total: u32) -> Self {
        Self {
            state: Mutex::new(MockState {
                running: false,
                slide: 0,
                total,
                _screen: ScreenMode::Normal,
                _pointer: PointerMode::Arrow,
            }),
        }
    }
}

impl AppBridge for MockPowerPointBridge {
    fn call(&self, method: &str, args_json: &str) -> Result<String, String> {
        let request = parse_call(method, args_json)?;
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match request {
            PowerPointRequest::State => state.presentation_state().json(),
            PowerPointRequest::Start { from } => {
                state.ensure_slide(from.unwrap_or(1))?;
                if state.running {
                    if let Some(slide) = from {
                        state.slide = slide;
                    }
                } else {
                    state.running = true;
                    state.slide = from.unwrap_or(1);
                    state._screen = ScreenMode::Normal;
                    state._pointer = PointerMode::Arrow;
                }
                success()
            }
            PowerPointRequest::End => {
                state.require_running()?;
                state.stop();
                success()
            }
            PowerPointRequest::Next => {
                state.require_running()?;
                if state.slide >= state.total {
                    state.stop();
                } else {
                    state.slide += 1;
                }
                success()
            }
            PowerPointRequest::Previous => {
                state.require_running()?;
                state.slide = state.slide.saturating_sub(1).max(1);
                success()
            }
            PowerPointRequest::Goto { slide } => {
                state.require_running()?;
                state.ensure_slide(slide)?;
                state.slide = slide;
                success()
            }
            PowerPointRequest::Screen(mode) => {
                state.require_running()?;
                state._screen = mode;
                success()
            }
            PowerPointRequest::Pointer(mode) => {
                state.require_running()?;
                state._pointer = mode;
                success()
            }
        }
    }
}

struct MockState {
    running: bool,
    slide: u32,
    total: u32,
    _screen: ScreenMode,
    _pointer: PointerMode,
}

impl MockState {
    fn presentation_state(&self) -> PowerPointState {
        if self.running {
            PowerPointState {
                running: true,
                slide: self.slide,
                total: self.total,
            }
        } else {
            PowerPointState::stopped()
        }
    }

    fn require_running(&self) -> Result<(), String> {
        if self.running {
            Ok(())
        } else {
            Err("no PowerPoint slide show is running".into())
        }
    }

    fn ensure_slide(&self, slide: u32) -> Result<(), String> {
        if self.total == 0 {
            return Err("no active presentation is open in Microsoft PowerPoint".into());
        }
        if slide > self.total {
            return Err(format!(
                "slide number is out of range; presentation has {} slides",
                self.total
            ));
        }
        Ok(())
    }

    fn stop(&mut self) {
        self.running = false;
        self.slide = 0;
        self._screen = ScreenMode::Normal;
        self._pointer = PointerMode::Arrow;
    }
}

#[cfg(test)]
mod tests {
    use super::MockPowerPointBridge;
    use crate::AppBridge;
    use crate::bridges::powerpoint::{PointerMode, ScreenMode};

    #[test]
    fn tracks_screen_and_pointer_modes() {
        let bridge = MockPowerPointBridge::new(2);
        bridge.call("start", "{}").unwrap();
        bridge
            .call("screen", r#"{"mode":"black"}"#)
            .expect("screen mode");
        bridge
            .call("pointer", r#"{"mode":"pen"}"#)
            .expect("pointer mode");

        let state = bridge.state.lock().unwrap();
        assert_eq!(state._screen, ScreenMode::Black);
        assert_eq!(state._pointer, PointerMode::Pen);
    }
}
