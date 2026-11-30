use std::time::{Duration, Instant};

use time::OffsetDateTime;
use wsd_deck::{DeckDevice, DeckEvent, DeckHotplugEvent, DeckRegistry, KeyMedia, Renderer};
use wsd_net::Message;

use super::client::Client;
use super::deck::{appearance_at, page_at};

const HOTPLUG_INTERVAL: Duration = Duration::from_secs(1);
const INPUT_INTERVAL: Duration = Duration::from_millis(5);

pub struct Hardware {
    registry: DeckRegistry,
    renderer: Renderer,
    next_refresh: Instant,
    rendered_generation: u64,
}

impl Hardware {
    pub fn new() -> Option<Self> {
        match Renderer::new() {
            Ok(renderer) => Some(Self {
                registry: DeckRegistry::new(),
                renderer,
                next_refresh: Instant::now(),
                rendered_generation: 0,
            }),
            Err(error) => {
                log::warn!("physical Stream Deck rendering is unavailable: {error}");
                None
            }
        }
    }

    pub fn poll(&mut self, client: &mut Client) -> Result<(), Box<dyn std::error::Error>> {
        let now = Instant::now();
        if now >= self.next_refresh {
            self.next_refresh = now + HOTPLUG_INTERVAL;
            for event in self.registry.refresh()? {
                log_hotplug(&event);
                self.rendered_generation = 0;
            }
        }
        for id in self.registry.ids() {
            let Some(deck) = self.registry.get_mut(&id) else {
                continue;
            };
            for event in deck.poll_events(INPUT_INTERVAL)? {
                if let Some(message) = client_message(
                    &id,
                    event,
                    deck.touchstrip_size().map(|size| size.0),
                    client,
                ) {
                    client.send_deck_message(message);
                }
            }
            deck.tick(now)?;
        }
        if self.rendered_generation != client.render_generation {
            self.render(client)?;
            self.rendered_generation = client.render_generation;
        }
        Ok(())
    }

    fn render(&mut self, client: &Client) -> Result<(), Box<dyn std::error::Error>> {
        for id in self.registry.ids() {
            let Some(deck) = self.registry.get_mut(&id) else {
                continue;
            };
            let layout = deck.layout().clone();
            let Some((width, height)) = layout.image_size else {
                continue;
            };
            for key in 0..layout.key_count {
                let Some(appearance) = appearance_at(&client.config, client.active_page, key)
                else {
                    deck.clear_key(key)?;
                    continue;
                };
                let bytes = appearance
                    .image
                    .as_ref()
                    .and_then(|asset| client.asset_bytes(asset));
                let media = bytes.as_deref().map(|bytes| {
                    if appearance
                        .image
                        .as_ref()
                        .and_then(|asset| asset.media_type.as_deref())
                        == Some("image/gif")
                    {
                        KeyMedia::Gif(bytes)
                    } else {
                        KeyMedia::Raster(bytes)
                    }
                });
                let animation = self.renderer.render(
                    u32::from(width),
                    u32::from(height),
                    appearance,
                    media,
                    appearance.live_status.as_deref(),
                )?;
                deck.set_key_animation(key, animation)?;
            }
            if let Some((touch_width, touch_height)) = deck.touchstrip_size() {
                let strip = page_at(&client.config, client.active_page)
                    .and_then(|page| page.touchstrip.as_ref());
                match strip.filter(|strip| !strip.segments.is_empty()) {
                    Some(strip) => {
                        let bytes = strip
                            .segments
                            .iter()
                            .map(|segment| {
                                segment
                                    .appearance
                                    .image
                                    .as_ref()
                                    .and_then(|asset| client.asset_bytes(asset))
                            })
                            .collect::<Vec<_>>();
                        let appearances = strip
                            .segments
                            .iter()
                            .zip(&bytes)
                            .map(|(segment, bytes)| {
                                let media = bytes.as_deref().map(|bytes| {
                                    if segment
                                        .appearance
                                        .image
                                        .as_ref()
                                        .and_then(|asset| asset.media_type.as_deref())
                                        == Some("image/gif")
                                    {
                                        KeyMedia::Gif(bytes)
                                    } else {
                                        KeyMedia::Raster(bytes)
                                    }
                                });
                                (&segment.appearance, media)
                            })
                            .collect::<Vec<_>>();
                        deck.set_touchstrip(self.renderer.render_touchstrip(
                            touch_width,
                            touch_height,
                            &appearances,
                        )?)?;
                    }
                    None => deck.clear_touchstrip()?,
                }
            }
        }
        Ok(())
    }
}

fn client_message(
    deck_id: &str,
    event: DeckEvent,
    touch_width: Option<u32>,
    client: &Client,
) -> Option<Message> {
    let timestamp_ms = (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64;
    let message = match event {
        DeckEvent::KeyDown(key) | DeckEvent::KeyUp(key) => Message::KeyEvent {
            deck_id: deck_id.into(),
            key,
            pressed: matches!(event, DeckEvent::KeyDown(_)),
            timestamp_ms,
        },
        DeckEvent::DialDown(dial) | DeckEvent::DialUp(dial) => Message::DialEvent {
            deck_id: deck_id.into(),
            dial,
            rotation: None,
            pressed: Some(matches!(event, DeckEvent::DialDown(_))),
            timestamp_ms,
        },
        DeckEvent::DialRotate { dial, delta } => Message::DialEvent {
            deck_id: deck_id.into(),
            dial,
            rotation: Some(delta),
            pressed: None,
            timestamp_ms,
        },
        DeckEvent::TouchPointDown(point) | DeckEvent::TouchPointUp(point) => Message::TouchEvent {
            deck_id: deck_id.into(),
            kind: if matches!(event, DeckEvent::TouchPointDown(_)) {
                "touch_point_down"
            } else {
                "touch_point_up"
            }
            .into(),
            x: u16::from(point),
            y: 0,
            end_x: None,
            end_y: None,
            timestamp_ms,
        },
        DeckEvent::TouchPress(position) | DeckEvent::TouchLongPress(position) => {
            let segments = touch_segments(client);
            let segment = touch_segment(position.x, touch_width.unwrap_or(1), segments);
            Message::TouchEvent {
                deck_id: deck_id.into(),
                kind: format!(
                    "{}:{segment}",
                    if matches!(event, DeckEvent::TouchPress(_)) {
                        "tap"
                    } else {
                        "long"
                    }
                ),
                x: position.x,
                y: position.y,
                end_x: None,
                end_y: None,
                timestamp_ms,
            }
        }
        DeckEvent::TouchSwipe { from, to } => Message::TouchEvent {
            deck_id: deck_id.into(),
            kind: "swipe".into(),
            x: from.x,
            y: from.y,
            end_x: Some(to.x),
            end_y: Some(to.y),
            timestamp_ms,
        },
    };
    Some(message)
}

fn touch_segments(client: &Client) -> usize {
    page_at(&client.config, client.active_page)
        .and_then(|page| page.touchstrip.as_ref())
        .map_or(1, |strip| strip.segments.len().max(1))
}

fn touch_segment(x: u16, width: u32, segments: usize) -> usize {
    ((u64::from(x) * segments as u64) / u64::from(width.max(1))).min((segments - 1) as u64) as usize
}

fn log_hotplug(event: &DeckHotplugEvent) {
    match event {
        DeckHotplugEvent::Added(deck) => {
            log::info!("TUI client attached {}", deck.name);
        }
        DeckHotplugEvent::Removed(id) => {
            log::info!("TUI client detached {id}");
        }
        DeckHotplugEvent::Unsupported { id, kind } => {
            log::warn!("unsupported Stream Deck {id}: {kind}");
        }
        DeckHotplugEvent::Failed { id, error } => {
            log::warn!("could not attach Stream Deck {id}: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::touch_segment;

    #[test]
    fn touch_input_maps_to_configured_segments() {
        assert_eq!(touch_segment(0, 800, 4), 0);
        assert_eq!(touch_segment(399, 800, 4), 1);
        assert_eq!(touch_segment(799, 800, 4), 3);
    }
}
