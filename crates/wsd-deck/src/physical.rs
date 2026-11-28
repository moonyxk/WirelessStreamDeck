use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use elgato_streamdeck::images::convert_image_with_format;
use elgato_streamdeck::info::Kind;
use elgato_streamdeck::{StreamDeck, StreamDeckInput};
use hidapi::HidApi;
use image::{DynamicImage, RgbaImage};
use wsd_core::{DeckModel, DeviceLayout};

use crate::device::{
    DeckDevice, DeckEvent, DeckResult, TouchCoordinates, layout_for_kind, model_for_kind,
    touchstrip_size_for_kind,
};
use crate::virtual_deck::validate_key;
use crate::{AnimationPlayback, DeckError, RenderError, RenderedAnimation, RenderedFrame};

pub struct PhysicalDeck {
    id: String,
    name: String,
    kind: Kind,
    model: DeckModel,
    layout: DeviceLayout,
    touchstrip_size: Option<(u32, u32)>,
    device: StreamDeck,
    button_states: Vec<bool>,
    dial_states: Vec<bool>,
    animations: BTreeMap<u8, AnimationPlayback>,
}

impl PhysicalDeck {
    pub fn connect(hid: &HidApi, kind: Kind, serial: impl Into<String>) -> DeckResult<Self> {
        let serial = serial.into();
        let model = model_for_kind(kind)
            .ok_or_else(|| DeckError::UnsupportedDeviceKind(format!("{kind:?}")))?;
        let device = StreamDeck::connect(hid, kind, &serial)?;
        let name = device.product()?;
        Ok(Self {
            id: serial,
            name,
            kind,
            layout: layout_for_kind(model.clone(), kind),
            touchstrip_size: touchstrip_size_for_kind(kind),
            model,
            device,
            button_states: Vec::new(),
            dial_states: Vec::new(),
            animations: BTreeMap::new(),
        })
    }

    #[must_use]
    pub fn kind(&self) -> Kind {
        self.kind
    }

    pub fn firmware_version(&self) -> DeckResult<String> {
        self.device.firmware_version().map_err(DeckError::from)
    }

    fn stage_key_frame(&self, key: u8, image: &RgbaImage) -> DeckResult<()> {
        self.device
            .set_button_image(key, DynamicImage::ImageRgba8(image.clone()))?;
        Ok(())
    }

    fn write_touchstrip(&self, image: RgbaImage) -> DeckResult<()> {
        let expected = self
            .touchstrip_size
            .ok_or(DeckError::TouchstripUnavailable)?;
        if image.dimensions() != expected {
            return Err(DeckError::InvalidImageSize {
                expected,
                actual: image.dimensions(),
            });
        }
        let format = self
            .kind
            .lcd_image_format()
            .ok_or(DeckError::TouchstripUnavailable)?;
        let bytes = convert_image_with_format(format, DynamicImage::ImageRgba8(image))
            .map_err(RenderError::from)?;
        self.device.write_lcd_fill(&bytes)?;
        Ok(())
    }
}

impl DeckDevice for PhysicalDeck {
    fn id(&self) -> &str {
        &self.id
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn model(&self) -> DeckModel {
        self.model.clone()
    }

    fn layout(&self) -> &DeviceLayout {
        &self.layout
    }

    fn touchstrip_size(&self) -> Option<(u32, u32)> {
        self.touchstrip_size
    }

    fn set_brightness(&mut self, percent: u8) -> DeckResult<()> {
        if percent > 100 {
            return Err(DeckError::InvalidBrightness(percent));
        }
        self.device.set_brightness(percent)?;
        Ok(())
    }

    fn set_key_animation(&mut self, key: u8, animation: RenderedAnimation) -> DeckResult<()> {
        validate_key(&self.layout, key)?;
        validate_physical_key_frame(&self.layout, &animation.first().image)?;
        let playback = AnimationPlayback::new(animation, Instant::now());
        self.stage_key_frame(key, &playback.current().image)?;
        self.device.flush()?;
        self.animations.insert(key, playback);
        Ok(())
    }

    fn clear_key(&mut self, key: u8) -> DeckResult<()> {
        validate_key(&self.layout, key)?;
        self.animations.remove(&key);
        self.device.clear_button_image(key)?;
        self.device.flush()?;
        Ok(())
    }

    fn set_touchstrip(&mut self, frame: RenderedFrame) -> DeckResult<()> {
        self.write_touchstrip(frame.image)
    }

    fn clear_touchstrip(&mut self) -> DeckResult<()> {
        let size = self
            .touchstrip_size
            .ok_or(DeckError::TouchstripUnavailable)?;
        self.write_touchstrip(RgbaImage::new(size.0, size.1))
    }

    fn poll_events(&mut self, timeout: Duration) -> DeckResult<Vec<DeckEvent>> {
        let input = self.device.read_input(Some(timeout))?;
        Ok(self.map_input(input))
    }

    fn tick(&mut self, now: Instant) -> DeckResult<Vec<u8>> {
        let mut frames = Vec::new();
        for (key, playback) in &mut self.animations {
            if playback.advance(now) {
                frames.push((*key, playback.current().image.clone()));
            }
        }
        for (key, frame) in &frames {
            self.stage_key_frame(*key, frame)?;
        }
        if !frames.is_empty() {
            self.device.flush()?;
        }
        Ok(frames.into_iter().map(|(key, _)| key).collect())
    }
}

impl PhysicalDeck {
    fn map_input(&mut self, input: StreamDeckInput) -> Vec<DeckEvent> {
        match input {
            StreamDeckInput::NoData => Vec::new(),
            StreamDeckInput::ButtonStateChange(states) => {
                button_state_changes(&mut self.button_states, states, self.layout.key_count)
            }
            StreamDeckInput::EncoderStateChange(states) => state_changes(
                &mut self.dial_states,
                states,
                DeckEvent::DialDown,
                DeckEvent::DialUp,
            ),
            StreamDeckInput::EncoderTwist(deltas) => deltas
                .into_iter()
                .enumerate()
                .filter(|(_, delta)| *delta != 0)
                .map(|(dial, delta)| DeckEvent::DialRotate {
                    dial: dial as u8,
                    delta,
                })
                .collect(),
            StreamDeckInput::TouchScreenPress(x, y) => {
                vec![DeckEvent::TouchPress(TouchCoordinates { x, y })]
            }
            StreamDeckInput::TouchScreenLongPress(x, y) => {
                vec![DeckEvent::TouchLongPress(TouchCoordinates { x, y })]
            }
            StreamDeckInput::TouchScreenSwipe(from, to) => vec![DeckEvent::TouchSwipe {
                from: TouchCoordinates {
                    x: from.0,
                    y: from.1,
                },
                to: TouchCoordinates { x: to.0, y: to.1 },
            }],
        }
    }
}

fn button_state_changes(
    previous: &mut Vec<bool>,
    current: Vec<bool>,
    key_count: u8,
) -> Vec<DeckEvent> {
    let mut events = Vec::new();
    for (index, pressed) in current.iter().copied().enumerate() {
        let was_pressed = previous.get(index).copied().unwrap_or(false);
        if pressed == was_pressed {
            continue;
        }
        if index < usize::from(key_count) {
            let key = index as u8;
            events.push(if pressed {
                DeckEvent::KeyDown(key)
            } else {
                DeckEvent::KeyUp(key)
            });
        } else {
            let point = index as u8 - key_count;
            events.push(if pressed {
                DeckEvent::TouchPointDown(point)
            } else {
                DeckEvent::TouchPointUp(point)
            });
        }
    }
    for (index, was_pressed) in previous.iter().copied().enumerate().skip(current.len()) {
        if was_pressed {
            if index < usize::from(key_count) {
                events.push(DeckEvent::KeyUp(index as u8));
            } else {
                events.push(DeckEvent::TouchPointUp(index as u8 - key_count));
            }
        }
    }
    *previous = current;
    events
}

fn state_changes(
    previous: &mut Vec<bool>,
    current: Vec<bool>,
    down: impl Fn(u8) -> DeckEvent,
    up: impl Fn(u8) -> DeckEvent,
) -> Vec<DeckEvent> {
    let mut events = Vec::new();
    for (index, pressed) in current.iter().copied().enumerate() {
        let was_pressed = previous.get(index).copied().unwrap_or(false);
        if pressed != was_pressed {
            let index = index as u8;
            events.push(if pressed { down(index) } else { up(index) });
        }
    }
    for (index, was_pressed) in previous.iter().copied().enumerate().skip(current.len()) {
        if was_pressed {
            events.push(up(index as u8));
        }
    }
    *previous = current;
    events
}

fn validate_physical_key_frame(layout: &DeviceLayout, frame: &RgbaImage) -> DeckResult<()> {
    let expected = layout
        .image_size
        .map(|(width, height)| (u32::from(width), u32::from(height)))
        .ok_or(DeckError::ImageLayoutUnavailable)?;
    if frame.dimensions() == expected {
        Ok(())
    } else {
        Err(DeckError::InvalidImageSize {
            expected,
            actual: frame.dimensions(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_full_states_to_button_edges() {
        let mut previous = Vec::new();
        assert_eq!(
            button_state_changes(&mut previous, vec![false, true], 2),
            vec![DeckEvent::KeyDown(1)]
        );
        assert_eq!(
            button_state_changes(&mut previous, vec![true, false], 2),
            vec![DeckEvent::KeyDown(0), DeckEvent::KeyUp(1)]
        );
        assert_eq!(
            button_state_changes(&mut Vec::new(), vec![false, false, true], 2),
            vec![DeckEvent::TouchPointDown(0)]
        );
    }

    #[test]
    fn maps_supported_driver_kinds_and_rejects_non_deck_models() {
        assert_eq!(model_for_kind(Kind::Original), Some(DeckModel::Original));
        assert_eq!(model_for_kind(Kind::Mk2Module), Some(DeckModel::Mk2));
        assert_eq!(model_for_kind(Kind::MiniDiscord), Some(DeckModel::Mini));
        assert_eq!(model_for_kind(Kind::XlV2Module), Some(DeckModel::Xl));
        assert_eq!(model_for_kind(Kind::Neo), Some(DeckModel::Neo));
        assert_eq!(model_for_kind(Kind::Plus), Some(DeckModel::Plus));
        assert_eq!(model_for_kind(Kind::Pedal), None);
        assert_eq!(model_for_kind(Kind::PlusXl), None);
    }
}
