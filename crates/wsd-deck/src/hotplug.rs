use std::collections::{BTreeMap, BTreeSet};

use elgato_streamdeck::{list_devices, new_hidapi, refresh_device_list};

use crate::device::{DeckDeviceDescriptor, model_for_kind};
use crate::{DeckDevice, DeckError, PhysicalDeck};

#[derive(Clone, Debug)]
pub enum DeckHotplugEvent {
    Added(DeckDeviceDescriptor),
    Removed(String),
    Unsupported { id: String, kind: String },
    Failed { id: String, error: String },
}

#[derive(Default)]
pub struct DeckRegistry {
    devices: BTreeMap<String, PhysicalDeck>,
    last_seen: BTreeSet<String>,
}

impl DeckRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn refresh(&mut self) -> Result<Vec<DeckHotplugEvent>, DeckError> {
        let mut hid = new_hidapi()?;
        refresh_device_list(&mut hid)?;
        let discovered = list_devices(&hid);
        let current = discovered
            .iter()
            .map(|(_, serial)| serial.clone())
            .collect::<BTreeSet<_>>();
        let mut events = Vec::new();

        for id in self.last_seen.difference(&current) {
            if self.devices.remove(id).is_some() {
                events.push(DeckHotplugEvent::Removed(id.clone()));
            }
        }

        for (kind, serial) in discovered {
            if self.devices.contains_key(&serial) {
                continue;
            }
            let announce = !self.last_seen.contains(&serial);
            if model_for_kind(kind).is_none() {
                if announce {
                    events.push(DeckHotplugEvent::Unsupported {
                        id: serial,
                        kind: format!("{kind:?}"),
                    });
                }
                continue;
            }

            match PhysicalDeck::connect(&hid, kind, &serial) {
                Ok(device) => {
                    events.push(DeckHotplugEvent::Added(device.descriptor()));
                    self.devices.insert(serial, device);
                }
                Err(error) if announce => {
                    events.push(DeckHotplugEvent::Failed {
                        id: serial,
                        error: error.to_string(),
                    });
                }
                Err(_) => {}
            }
        }

        self.last_seen = current;
        Ok(events)
    }

    #[must_use]
    pub fn descriptors(&self) -> Vec<DeckDeviceDescriptor> {
        self.devices.values().map(DeckDevice::descriptor).collect()
    }

    #[must_use]
    pub fn get_mut(&mut self, id: &str) -> Option<&mut PhysicalDeck> {
        self.devices.get_mut(id)
    }

    #[must_use]
    pub fn ids(&self) -> Vec<String> {
        self.devices.keys().cloned().collect()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.devices.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.devices.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_registry_has_no_devices() {
        let registry = DeckRegistry::new();
        assert!(registry.is_empty());
        assert!(registry.descriptors().is_empty());
    }
}
