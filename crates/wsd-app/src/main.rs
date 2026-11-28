use clap::Parser;
use eframe::egui;

#[derive(Debug, Parser)]
#[command(
    name = "wireless-stream-deck",
    version,
    about = "Control an Elgato Stream Deck over the internet"
)]
struct Cli {
    #[arg(long, help = "Run without opening a graphical window")]
    headless: bool,
}

fn main() -> Result<(), eframe::Error> {
    let cli = Cli::parse();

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
    )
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
