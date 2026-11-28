use std::error::Error;
use std::fmt;

use crate::RenderError;

#[derive(Debug)]
pub enum DeckError {
    Hid(hidapi::HidError),
    Hardware(elgato_streamdeck::StreamDeckError),
    Render(RenderError),
    InvalidKey {
        key: u8,
        count: u8,
    },
    InvalidDial {
        dial: u8,
        count: u8,
    },
    InvalidTouchPoint {
        point: u8,
        count: u8,
    },
    InvalidBrightness(u8),
    InvalidImageSize {
        expected: (u32, u32),
        actual: (u32, u32),
    },
    ImageLayoutUnavailable,
    UnsupportedDeviceKind(String),
    TouchstripUnavailable,
    DeviceDisconnected(String),
}

impl fmt::Display for DeckError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Hid(error) => write!(formatter, "HID discovery failed: {error}"),
            Self::Hardware(error) => write!(formatter, "Stream Deck operation failed: {error}"),
            Self::Render(error) => write!(formatter, "Stream Deck render failed: {error}"),
            Self::InvalidKey { key, count } => {
                write!(formatter, "key {key} is outside this deck's {count} keys")
            }
            Self::InvalidDial { dial, count } => {
                write!(
                    formatter,
                    "dial {dial} is outside this deck's {count} dials"
                )
            }
            Self::InvalidTouchPoint { point, count } => write!(
                formatter,
                "touch point {point} is outside this deck's {count} touch points"
            ),
            Self::InvalidBrightness(value) => {
                write!(formatter, "brightness {value} is outside the 0..=100 range")
            }
            Self::InvalidImageSize { expected, actual } => write!(
                formatter,
                "image is {}x{}, but the device expects {}x{}",
                actual.0, actual.1, expected.0, expected.1
            ),
            Self::ImageLayoutUnavailable => {
                formatter.write_str("the deck model did not provide a key image layout")
            }
            Self::UnsupportedDeviceKind(kind) => {
                write!(formatter, "unsupported Elgato device kind: {kind}")
            }
            Self::TouchstripUnavailable => {
                formatter.write_str("this deck model has no touchstrip or display")
            }
            Self::DeviceDisconnected(id) => write!(formatter, "deck {id} disconnected"),
        }
    }
}

impl Error for DeckError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Hid(error) => Some(error),
            Self::Hardware(error) => Some(error),
            Self::Render(error) => Some(error),
            _ => None,
        }
    }
}

impl From<hidapi::HidError> for DeckError {
    fn from(error: hidapi::HidError) -> Self {
        Self::Hid(error)
    }
}

impl From<elgato_streamdeck::StreamDeckError> for DeckError {
    fn from(error: elgato_streamdeck::StreamDeckError) -> Self {
        Self::Hardware(error)
    }
}

impl From<RenderError> for DeckError {
    fn from(error: RenderError) -> Self {
        Self::Render(error)
    }
}
