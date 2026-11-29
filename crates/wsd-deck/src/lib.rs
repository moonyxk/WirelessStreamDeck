pub mod animation;
pub mod device;
pub mod error;
pub mod hotplug;
pub mod physical;
pub mod render;
pub mod virtual_deck;

pub use animation::{AnimationLoop, AnimationPlayback};
pub use device::{DeckDevice, DeckDeviceDescriptor, DeckEvent, DeckResult, TouchCoordinates};
pub use error::DeckError;
pub use hotplug::{DeckHotplugEvent, DeckRegistry};
pub use physical::PhysicalDeck;
pub use render::resolve_live_status;
pub use render::{KeyMedia, RenderError, RenderedAnimation, RenderedFrame, Renderer};
pub use virtual_deck::VirtualDeck;

pub const VERSION: &str = wsd_core::VERSION;
