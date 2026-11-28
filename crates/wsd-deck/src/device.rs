use std::time::{Duration, Instant};

use elgato_streamdeck::info::Kind;
use wsd_core::{DeckModel, DeviceLayout};

use crate::{DeckError, RenderedAnimation, RenderedFrame};

pub type DeckResult<T> = Result<T, DeckError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TouchCoordinates {
    pub x: u16,
    pub y: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeckEvent {
    KeyDown(u8),
    KeyUp(u8),
    DialDown(u8),
    DialUp(u8),
    DialRotate {
        dial: u8,
        delta: i8,
    },
    TouchPointDown(u8),
    TouchPointUp(u8),
    TouchPress(TouchCoordinates),
    TouchLongPress(TouchCoordinates),
    TouchSwipe {
        from: TouchCoordinates,
        to: TouchCoordinates,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeckDeviceDescriptor {
    pub id: String,
    pub name: String,
    pub model: DeckModel,
    pub layout: DeviceLayout,
    pub physical: bool,
    pub touchstrip_size: Option<(u32, u32)>,
}

pub trait DeckDevice {
    #[must_use]
    fn id(&self) -> &str;

    #[must_use]
    fn name(&self) -> &str;

    #[must_use]
    fn model(&self) -> DeckModel;

    #[must_use]
    fn layout(&self) -> &DeviceLayout;

    #[must_use]
    fn touchstrip_size(&self) -> Option<(u32, u32)>;

    #[must_use]
    fn is_physical(&self) -> bool {
        true
    }

    #[must_use]
    fn descriptor(&self) -> DeckDeviceDescriptor {
        DeckDeviceDescriptor {
            id: self.id().to_owned(),
            name: self.name().to_owned(),
            model: self.model(),
            layout: self.layout().clone(),
            physical: self.is_physical(),
            touchstrip_size: self.touchstrip_size(),
        }
    }

    fn set_brightness(&mut self, percent: u8) -> DeckResult<()>;

    fn set_key_animation(&mut self, key: u8, animation: RenderedAnimation) -> DeckResult<()>;

    fn clear_key(&mut self, key: u8) -> DeckResult<()>;

    fn set_touchstrip(&mut self, frame: RenderedFrame) -> DeckResult<()>;

    fn clear_touchstrip(&mut self) -> DeckResult<()>;

    fn poll_events(&mut self, timeout: Duration) -> DeckResult<Vec<DeckEvent>>;

    fn tick(&mut self, now: Instant) -> DeckResult<Vec<u8>>;
}

pub(crate) fn canonical_kind(model: DeckModel) -> Kind {
    match model {
        DeckModel::Original => Kind::Original,
        DeckModel::Mk2 => Kind::Mk2,
        DeckModel::Mini => Kind::Mini,
        DeckModel::Xl => Kind::Xl,
        DeckModel::Neo => Kind::Neo,
        DeckModel::Plus => Kind::Plus,
    }
}

#[must_use]
pub fn model_for_kind(kind: Kind) -> Option<DeckModel> {
    match kind {
        Kind::Original | Kind::OriginalV2 => Some(DeckModel::Original),
        Kind::Mk2 | Kind::Mk2Scissor | Kind::Mk2Module | Kind::Mk2ModuleScissor => {
            Some(DeckModel::Mk2)
        }
        Kind::Mini | Kind::MiniMk2 | Kind::MiniDiscord | Kind::MiniMk2Module => {
            Some(DeckModel::Mini)
        }
        Kind::Xl | Kind::XlV2 | Kind::XlV2Module => Some(DeckModel::Xl),
        Kind::Neo => Some(DeckModel::Neo),
        Kind::Plus => Some(DeckModel::Plus),
        Kind::Pedal | Kind::PlusXl => None,
    }
}

pub(crate) fn layout_for_kind(model: DeckModel, kind: Kind) -> DeviceLayout {
    let format = kind.key_image_format();
    let mut layout = DeviceLayout::for_model(model.clone());
    layout.columns = kind.column_count();
    layout.rows = kind.row_count();
    layout.key_count = kind.key_count();
    layout.dial_count = kind.encoder_count();
    layout.touch_button_count = kind.touchpoint_count();
    layout.has_touchstrip = kind.lcd_strip_size().is_some();
    layout.image_size = Some((format.size.0 as u16, format.size.1 as u16));
    layout.model = model;
    layout
}

pub(crate) fn touchstrip_size_for_kind(kind: Kind) -> Option<(u32, u32)> {
    kind.lcd_strip_size()
        .map(|(width, height)| (width as u32, height as u32))
}
