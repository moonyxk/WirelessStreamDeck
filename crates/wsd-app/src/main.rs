use clap::Parser;
use eframe::egui;
use std::time::{Duration, Instant};
use wsd_core::{DeckModel, KeyAppearance};
use wsd_deck::{DeckDevice, DeckRegistry, Renderer};

#[derive(Debug, Parser)]
#[command(
    name = "wireless-stream-deck",
    version,
    about = "Control an Elgato Stream Deck over the internet"
)]
struct Cli {
    #[arg(long, help = "Run without opening a graphical window")]
    headless: bool,
    #[arg(
        long,
        help = "Render a test page and log inputs from attached Stream Decks"
    )]
    deck_test: bool,
    #[arg(
        long,
        default_value_t = 10,
        requires = "deck_test",
        help = "Number of seconds to read Stream Deck input during --deck-test"
    )]
    deck_test_seconds: u64,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();

    if cli.deck_test {
        return run_deck_test(Duration::from_secs(cli.deck_test_seconds));
    }

    if cli.headless {
        println!(
            "Wireless Stream Deck {} is running in headless mode.",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }

    let options = eframe::NativeOptions::default();
    eframe::run_native(
        "Wireless Stream Deck",
        options,
        Box::new(|_| Ok(Box::new(WirelessStreamDeckApp))),
    )?;
    Ok(())
}

fn run_deck_test(duration: Duration) -> Result<(), Box<dyn std::error::Error>> {
    let mut registry = DeckRegistry::new();
    for event in registry.refresh()? {
        println!("Deck discovery: {event:?}");
    }
    let ids = registry.ids();
    if ids.is_empty() {
        println!("No supported physical Stream Decks found.");
        return Ok(());
    }

    let renderer = Renderer::new()?;
    for id in &ids {
        let deck = registry
            .get_mut(id)
            .ok_or_else(|| format!("deck {id} disappeared after discovery"))?;
        deck.set_brightness(40)?;
        let layout = deck.layout().clone();
        let (width, height) = layout
            .image_size
            .ok_or_else(|| format!("deck {id} ({:?}) has no driver image size", layout.model))?;
        for key in 0..layout.key_count {
            let appearance = KeyAppearance {
                title: (key + 1).to_string(),
                icon: Some(if layout.model == DeckModel::Plus {
                    "plus".into()
                } else {
                    "play".into()
                }),
                ..KeyAppearance::default()
            };
            let animation =
                renderer.render(u32::from(width), u32::from(height), &appearance, None, None)?;
            deck.set_key_animation(key, animation)?;
        }
        println!("Rendered test page on {}: {}", deck.id(), deck.name());
    }

    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        for id in &ids {
            let deck = registry
                .get_mut(id)
                .ok_or_else(|| format!("deck {id} disappeared during the test"))?;
            for event in deck.poll_events(Duration::from_millis(50))? {
                println!("Deck {id}: {event:?}");
            }
            deck.tick(Instant::now())?;
        }
    }

    for id in &ids {
        let deck = registry
            .get_mut(id)
            .ok_or_else(|| format!("deck {id} disappeared during cleanup"))?;
        for key in 0..deck.layout().key_count {
            deck.clear_key(key)?;
        }
    }
    Ok(())
}

#[derive(Default)]
struct WirelessStreamDeckApp;

impl eframe::App for WirelessStreamDeckApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Wireless Stream Deck");
            ui.label("The workspace is ready.");
        });
    }
}
