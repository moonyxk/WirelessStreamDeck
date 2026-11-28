use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

use image::RgbaImage;
use wsd_core::{DeckModel, DeviceLayout};

use crate::device::{
    DeckDevice, DeckEvent, DeckResult, canonical_kind, layout_for_kind, touchstrip_size_for_kind,
};
use crate::{AnimationPlayback, DeckError, RenderedAnimation, RenderedFrame};

#[derive(Debug)]
pub struct VirtualDeck {
    id: String,
    name: String,
    model: DeckModel,
    layout: DeviceLayout,
    touchstrip_size: Option<(u32, u32)>,
    brightness: u8,
    key_frames: BTreeMap<u8, RgbaImage>,
    animations: BTreeMap<u8, AnimationPlayback>,
    touchstrip: Option<RgbaImage>,
    events: VecDeque<DeckEvent>,
}

impl VirtualDeck {
    #[must_use]
    pub fn new(id: impl Into<String>, model: DeckModel) -> Self {
        let kind = canonical_kind(model.clone());
        Self {
            id: id.into(),
            name: format!("{model:?} virtual deck"),
            layout: layout_for_kind(model.clone(), kind),
            touchstrip_size: touchstrip_size_for_kind(kind),
            model,
            brightness: 80,
            key_frames: BTreeMap::new(),
            animations: BTreeMap::new(),
            touchstrip: None,
            events: VecDeque::new(),
        }
    }

    #[must_use]
    pub fn brightness(&self) -> u8 {
        self.brightness
    }

    #[must_use]
    pub fn key_frame(&self, key: u8) -> Option<&RgbaImage> {
        self.key_frames.get(&key)
    }

    #[must_use]
    pub fn touchstrip_frame(&self) -> Option<&RgbaImage> {
        self.touchstrip.as_ref()
    }

    pub fn push_event(&mut self, event: DeckEvent) -> DeckResult<()> {
        self.validate_event(event)?;
        self.events.push_back(event);
        Ok(())
    }

    fn validate_event(&self, event: DeckEvent) -> DeckResult<()> {
        match event {
            DeckEvent::KeyDown(key) | DeckEvent::KeyUp(key) => validate_key(&self.layout, key),
            DeckEvent::DialDown(dial)
            | DeckEvent::DialUp(dial)
            | DeckEvent::DialRotate { dial, .. } => validate_dial(&self.layout, dial),
            DeckEvent::TouchPointDown(point) | DeckEvent::TouchPointUp(point) => {
                validate_touch_point(&self.layout, point)
            }
            DeckEvent::TouchPress(_)
            | DeckEvent::TouchLongPress(_)
            | DeckEvent::TouchSwipe { .. } => {
                if self.touchstrip_size.is_some() {
                    Ok(())
                } else {
                    Err(DeckError::TouchstripUnavailable)
                }
            }
        }
    }
}

impl DeckDevice for VirtualDeck {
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

    fn is_physical(&self) -> bool {
        false
    }

    fn set_brightness(&mut self, percent: u8) -> DeckResult<()> {
        if percent > 100 {
            return Err(DeckError::InvalidBrightness(percent));
        }
        self.brightness = percent;
        Ok(())
    }

    fn set_key_animation(&mut self, key: u8, animation: RenderedAnimation) -> DeckResult<()> {
        validate_key(&self.layout, key)?;
        validate_key_frame(&self.layout, &animation.first().image)?;
        let playback = AnimationPlayback::new(animation, Instant::now());
        self.key_frames
            .insert(key, playback.current().image.clone());
        self.animations.insert(key, playback);
        Ok(())
    }

    fn clear_key(&mut self, key: u8) -> DeckResult<()> {
        validate_key(&self.layout, key)?;
        self.animations.remove(&key);
        self.key_frames.remove(&key);
        Ok(())
    }

    fn set_touchstrip(&mut self, frame: RenderedFrame) -> DeckResult<()> {
        let expected = self
            .touchstrip_size
            .ok_or(DeckError::TouchstripUnavailable)?;
        if frame.image.dimensions() != expected {
            return Err(DeckError::InvalidImageSize {
                expected,
                actual: frame.image.dimensions(),
            });
        }
        self.touchstrip = Some(frame.image);
        Ok(())
    }

    fn clear_touchstrip(&mut self) -> DeckResult<()> {
        if self.touchstrip_size.is_none() {
            return Err(DeckError::TouchstripUnavailable);
        }
        self.touchstrip = None;
        Ok(())
    }

    fn poll_events(&mut self, _timeout: Duration) -> DeckResult<Vec<DeckEvent>> {
        Ok(self.events.drain(..).collect())
    }

    fn tick(&mut self, now: Instant) -> DeckResult<Vec<u8>> {
        let mut changed = Vec::new();
        for (key, playback) in &mut self.animations {
            if playback.advance(now) {
                self.key_frames
                    .insert(*key, playback.current().image.clone());
                changed.push(*key);
            }
        }
        Ok(changed)
    }
}

pub(crate) fn validate_key(layout: &DeviceLayout, key: u8) -> DeckResult<()> {
    if key < layout.key_count {
        Ok(())
    } else {
        Err(DeckError::InvalidKey {
            key,
            count: layout.key_count,
        })
    }
}

fn validate_dial(layout: &DeviceLayout, dial: u8) -> DeckResult<()> {
    if dial < layout.dial_count {
        Ok(())
    } else {
        Err(DeckError::InvalidDial {
            dial,
            count: layout.dial_count,
        })
    }
}

fn validate_touch_point(layout: &DeviceLayout, point: u8) -> DeckResult<()> {
    if point < layout.touch_button_count {
        Ok(())
    } else {
        Err(DeckError::InvalidTouchPoint {
            point,
            count: layout.touch_button_count,
        })
    }
}

pub(crate) fn validate_key_frame(layout: &DeviceLayout, frame: &RgbaImage) -> DeckResult<()> {
    let expected = layout
        .image_size
        .map(|(width, height)| (u32::from(width), u32::from(height)))
        .ok_or(DeckError::ImageLayoutUnavailable)?;
    let actual = frame.dimensions();
    if expected == actual {
        return Ok(());
    }
    Err(DeckError::InvalidImageSize { expected, actual })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AnimationLoop;

    fn animation_for(deck: &VirtualDeck) -> RenderedAnimation {
        let size = deck.layout.image_size.unwrap();
        RenderedAnimation::frames(
            vec![RenderedFrame::new(
                RgbaImage::new(u32::from(size.0), u32::from(size.1)),
                Duration::from_millis(20),
            )],
            AnimationLoop::Infinite,
        )
        .unwrap()
    }

    #[test]
    fn virtual_deck_exposes_driver_geometry_without_hardware() {
        let deck = VirtualDeck::new("virtual-plus", DeckModel::Plus);

        assert_eq!(deck.layout.key_count, 8);
        assert_eq!(deck.layout.dial_count, 4);
        assert!(deck.touchstrip_size().is_some());
        assert!(deck.layout.image_size.is_some());
        assert!(!deck.is_physical());
    }

    #[test]
    fn virtual_deck_accepts_valid_events_and_rejects_invalid_keys() {
        let mut deck = VirtualDeck::new("virtual-mini", DeckModel::Mini);

        deck.push_event(DeckEvent::KeyDown(5)).unwrap();
        assert!(matches!(
            deck.poll_events(Duration::ZERO).unwrap().as_slice(),
            [DeckEvent::KeyDown(5)]
        ));
        assert!(matches!(
            deck.push_event(DeckEvent::KeyDown(6)),
            Err(DeckError::InvalidKey { key: 6, count: 6 })
        ));
    }

    #[test]
    fn virtual_deck_stores_rendered_frames_and_brightness() {
        let mut deck = VirtualDeck::new("virtual-mk2", DeckModel::Mk2);
        let animation = animation_for(&deck);

        deck.set_key_animation(0, animation).unwrap();
        deck.set_brightness(43).unwrap();

        assert!(deck.key_frame(0).is_some());
        assert_eq!(deck.brightness(), 43);
    }
}
