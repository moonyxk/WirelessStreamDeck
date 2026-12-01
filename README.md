# Wireless Stream Deck

Steuere ein Elgato Stream Deck über das Internet: Das Deck hängt an einem Gerät (z. B. einem Raspberry Pi), die Aktionen laufen auf einem anderen (z. B. deinem PC), und das Layout kann remote bearbeitet werden.

Geschrieben in Rust mit [egui](https://www.egui.rs/), [ratatui](https://ratatui.rs/) und [fastframe](https://fastframe.dev/), läuft auf Windows, Linux, macOS und dem Raspberry Pi.

📚 Die Dokumentation liegt in [`docs/`](./docs/README.md). Plan: [docs/plan.md](./docs/plan.md), Meilensteine: [docs/milestones.md](./docs/milestones.md).
Hilfe für Nutzer: das [Wiki](https://github.com/moonyxk/WirelessStreamDeck/wiki) (Quelle: [`docs/wiki/`](./docs/wiki/)).

## Terminal-Client

```bash
npx wireless-stream-deck tui
```

Der TUI-Client läuft ausschließlich in der Rolle **Client** und benötigt kein
GTK, Wayland oder X11. Den 6-stelligen Code erzeugt der Desktop-Host; alternativ
startet `npx wireless-stream-deck tui --pair-code 123456` den Kopplungsversuch
direkt. Pfeiltasten wählen eine Taste, Enter/Leertaste drücken sie, `1`–`9`/`0`
drücken direkt, Maus-Klicks werden ebenfalls angenommen und `l` zeigt das lokale Log.

## Plugins

Der Desktop-Host installiert signierte oder unsignierte Plugins als sichere
`.wsd`-Pakete. Doppelklick, Drag&Drop oder **Einstellungen → Plugins** zeigen
Name, Version, Signatur und verständlich beschriebene Capabilities vor der
Installation. WIT 0.2 ermöglicht freigabepflichtige Eingabe-, Speicher-,
Netzwerk- und App-Bridge-Zugriffe sowie dynamische Optionen und Live-Status;
WIT-0.1-Komponenten bleiben kompatibel. Das Entwickler-Werkzeug und
`wsd-plugin-sdk` liefern dafür ein direkt baubares Rust-Template:

```powershell
npx wsd-plugin new demo
cd demo
npx wsd-plugin build
npx wsd-plugin pack
npx wsd-plugin verify demo-0.1.0.wsd
```

Format, Schlüsselablage und Sandbox-Grenzen stehen in
[`docs/plugin/plugin-api.md`](./docs/plugin/plugin-api.md).

## Fehler melden

In der App unten in der Seitenleiste **Hilfe → Fehler melden** wählen (oder auf der
Website im Footer). Das öffnet das [Bug-Formular](https://github.com/moonyxk/WirelessStreamDeck/issues/new?template=bug_report.yml)
mit Version, Betriebssystem und Rolle. Bug-Issues von Collaborators übernimmt
automatisch der Copilot Coding Agent (siehe [docs/ai-workflow.md](./docs/ai-workflow.md)).

## Entwicklung

```powershell
cargo build
cargo test
cargo run -p wsd-app
cargo run -p wsd-app -- --headless
cargo run -p wsd-app --no-default-features --features tui,hardware -- tui
cargo xtask sync-version --check
```

Die Version wird ausschließlich in `version.txt` gepflegt und mit `cargo xtask sync-version`
synchronisiert.

Lizenz: MIT OR Apache-2.0