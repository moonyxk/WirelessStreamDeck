mod app;
mod debug;
mod display;
mod headless;
mod i18n;
mod icons;
mod network;
mod settings;
#[allow(
    dead_code,
    reason = "remaining primitives are adopted by phases 4 and 5"
)]
mod theme;
mod update;
#[allow(
    dead_code,
    reason = "remaining primitives are adopted by phases 4 and 5"
)]
mod widgets;

use std::ffi::OsString;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use clap::Parser;
use eframe::egui;
use fastframe_instance::{Claim, Slot};
use fastframe_tray::{Config as TrayConfig, MenuItem, Tray};
use wsd_core::{DeckModel, KeyAppearance};
use wsd_deck::{DeckDevice, DeckRegistry, Renderer};

use crate::app::{AppSignal, AppStartup, WirelessStreamDeckApp};
use crate::i18n::text;
use crate::settings::{AppPaths, AppSettings};

#[derive(Debug, Parser)]
#[command(
    name = "wireless-stream-deck",
    version,
    about = "Control an Elgato Stream Deck over the internet"
)]
struct Cli {
    #[arg(long, help = "Run without opening a graphical window")]
    headless: bool,
    #[arg(long, help = "Start in the tray without opening the graphical window")]
    start_hidden: bool,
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
    #[arg(
        long,
        value_parser = clap::value_parser!(String),
        help = "Resolve a six-digit pairing code in headless mode"
    )]
    pair_code: Option<String>,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let launch = fastframe_update::intercept(&update::CONFIG);
    let cli = Cli::parse_from(&launch.arguments);
    let relaunch_arguments = update_relaunch_arguments(&launch.arguments);
    let update_receipt = launch.receipt;
    let update_error = launch.error;
    let update_failure = launch.failure;
    let paths = AppPaths::discover()?;
    // The app's own targets pass the filter at every level so the debug mode
    // can raise verbosity at runtime with `log::set_max_level`.
    fastframe_log::Logging::new("wireless-stream-deck", env!("CARGO_PKG_VERSION"))
        .filter("warn,wireless_stream_deck=trace,wsd_deck=trace")
        .file(paths.log_file())
        .panic_log(paths.panic_file())
        .init()?;
    debug::logs::set_level(debug::logs::DEFAULT_LEVEL);
    log::info!("directory mode: {}", paths.mode);
    if let Some(failure) = update_failure {
        log::error!("update rollback: {failure}");
    }

    if cli.deck_test {
        return run_deck_test(Duration::from_secs(cli.deck_test_seconds));
    }

    let (settings, mut startup_warning) = match paths.load_settings() {
        Ok(Some(settings)) => (settings, None),
        Ok(None) => (AppSettings::default(), None),
        Err(error) => {
            log::warn!("could not load settings: {error}");
            (AppSettings::default(), Some(error.to_string()))
        }
    };
    if let Some(error) = update_error {
        if error == fastframe_update::Launch::RESTART_TO_FINISH {
            log::info!("update is installed and Windows needs a restart to finish it");
        } else {
            log::warn!("update reported a recoverable startup notice: {error}");
        }
        startup_warning = Some(match startup_warning {
            Some(warning) => format!("{warning}; {error}"),
            None => error,
        });
    }
    if settings.automatic_updates && update_receipt.is_none() {
        match update::install_kept(relaunch_arguments) {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(error) => {
                log::warn!("could not install a kept update: {error:#}");
                startup_warning = Some(match startup_warning {
                    Some(warning) => format!("{warning}; {error:#}"),
                    None => format!("{error:#}"),
                });
            }
        }
    }

    let (signals, receiver) = mpsc::channel();
    let repaint: Arc<Mutex<Option<egui::Context>>> = Arc::new(Mutex::new(None));
    let claim_signals = signals.clone();
    let claim_repaint = Arc::clone(&repaint);
    let instance =
        match Slot::new("io.github.moonyxk.WirelessStreamDeck").claim("show", move |request| {
            if request != "show" {
                return None;
            }
            let _ = claim_signals.send(AppSignal::Show);
            if let Some(context) = claim_repaint
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_ref()
            {
                context.request_repaint();
            }
            Some("ok".to_owned())
        }) {
            Claim::First(guard) => guard,
            Claim::Running(reply) => {
                log::info!("a running Wireless Stream Deck instance accepted launch: {reply}");
                return Ok(());
            }
            Claim::Declined => {
                log::warn!("a running Wireless Stream Deck instance declined launch");
                return Ok(());
            }
            Claim::Unanswered => {
                log::warn!("a running Wireless Stream Deck instance did not answer");
                return Ok(());
            }
        };

    if cli.headless || should_start_headless() {
        let result = headless::run_headless(
            &paths,
            settings,
            headless::HeadlessOptions {
                pair_code: cli.pair_code,
            },
            update_receipt,
        );
        drop(instance);
        return result;
    }

    fn should_start_headless() -> bool {
        cfg!(target_os = "linux")
            && std::env::var_os("DISPLAY").is_none()
            && std::env::var_os("WAYLAND_DISPLAY").is_none()
    }

    let tray_signals = signals;
    let tray_repaint = Arc::clone(&repaint);
    let tray = Tray::spawn(
        TrayConfig {
            id: "wireless-stream-deck",
            title: text(settings.locale, "Wireless Stream Deck"),
            icon: tray_icon_rgba,
            template_icon: Some(tray_template_rgba),
            themed_icon: false,
            menu: vec![
                MenuItem::action("show", text(settings.locale, "Show window")),
                MenuItem::action("save", text(settings.locale, "Save")),
                MenuItem::Separator,
                MenuItem::action("quit", text(settings.locale, "Quit")),
            ],
        },
        move || {
            let _ = tray_signals.send(AppSignal::Wake);
            if let Some(context) = tray_repaint
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_ref()
            {
                context.request_repaint();
            }
        },
    );

    let has_tray = tray.is_some();
    let startup_repaint = Arc::clone(&repaint);
    let start_visible =
        !cli.start_hidden || !has_tray || update_receipt.is_some() || startup_warning.is_some();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("io.github.moonyxk.WirelessStreamDeck")
            .with_inner_size(egui::vec2(1180.0, 760.0))
            .with_min_inner_size(egui::vec2(760.0, 520.0))
            .with_visible(start_visible),
        ..eframe::NativeOptions::default()
    };
    eframe::run_native(
        "Wireless Stream Deck",
        options,
        Box::new(move |creation| {
            *startup_repaint
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(creation.egui_ctx.clone());
            theme::install_fonts(&creation.egui_ctx);
            let app = WirelessStreamDeckApp::new(AppStartup {
                paths,
                settings,
                startup_warning,
                tray,
                signals: receiver,
                repaint: Arc::clone(&startup_repaint),
                system_dark: matches!(
                    creation
                        .egui_ctx
                        .system_theme()
                        .unwrap_or_else(|| creation.egui_ctx.theme()),
                    egui::Theme::Dark
                ),
                update_receipt,
            })?;
            Ok(Box::new(app))
        }),
    )?;
    drop(instance);
    Ok(())
}

fn update_relaunch_arguments(arguments: &[OsString]) -> Vec<String> {
    arguments
        .iter()
        .skip(1)
        .filter(|argument| argument.as_os_str() != "--start-hidden")
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect()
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

fn tray_icon_rgba(size: usize) -> Vec<u8> {
    let mut pixels = vec![0_u8; size.saturating_mul(size).saturating_mul(4)];
    let scale = size as f32 / 32.0;
    let dark = [17, 24, 39, 255];
    let accent = [96, 165, 250, 255];
    for y in 0..size {
        for x in 0..size {
            let offset = (y * size + x) * 4;
            let ux = x as f32 / scale;
            let uy = y as f32 / scale;
            if (4.0..28.0).contains(&ux) && (4.0..28.0).contains(&uy) {
                pixels[offset..offset + 4].copy_from_slice(&dark);
            }
        }
    }
    for (column, row) in [
        (8.0, 9.0),
        (14.0, 9.0),
        (20.0, 9.0),
        (8.0, 16.0),
        (14.0, 16.0),
        (20.0, 16.0),
    ] {
        let left = column * scale;
        let top = row * scale;
        for y in (top.floor() as usize)..((top + 4.0 * scale).ceil() as usize) {
            for x in (left.floor() as usize)..((left + 4.0 * scale).ceil() as usize) {
                if x < size && y < size {
                    let offset = (y * size + x) * 4;
                    pixels[offset..offset + 4].copy_from_slice(&accent);
                }
            }
        }
    }
    pixels
}

fn tray_template_rgba(size: usize) -> Vec<u8> {
    let mut pixels = tray_icon_rgba(size);
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = pixel[3];
        pixel.copy_from_slice(&[0, 0, 0, alpha]);
    }
    pixels
}
