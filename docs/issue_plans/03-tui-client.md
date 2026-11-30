# Plan: Headless/Command-Line-Client für jede Distro (#3)

- Issue: [#3](https://github.com/moonyxk/WirelessStreamDeck/issues/3)
- Status: umgesetzt (2026-11-30), manuelle Zwei-Geräte-Abnahme ausstehend

## Ziel
Terminal-Oberfläche (TUI) für die Rolle **Client**, die auf jeder Linux-Distro ohne GUI-Bibliotheken läuft
(auch Windows/macOS). Optik im Stil von Charmbracelet (Bubble Tea/Lip Gloss), umgesetzt in Rust.
Verteilung zusätzlich über npm.

## Entscheidungen (mit Nutzer geklärt)
- **Rust + ratatui** im bestehenden Workspace, keine Go-Neuimplementierung. Charm-Optik wird nachgebaut
  (abgerundete Rahmen, Pink/Violett-Palette, Spinner, Listen, Formulare im Stil von `huh`).
- Rolle: nur **Client**.
- **npm-Veröffentlichung** als Paket `wireless-stream-deck` (Token als Secret `NPM_TOKEN`).

## Fakten aus der Analyse
- CLI: `clap` in `crates/wsd-app/src/main.rs:36-65` (`--headless`, `--start-hidden`, `--deck-test`, `--pair-code`).
- Headless-Modus existiert (`crates/wsd-app/src/headless.rs`), aber ohne Terminal-Interaktion: Status/Pairing laufen über die Deck-Tasten.
- GUI-Abhängigkeiten (eframe, fastframe-tray, GTK/AppIndicator unter Linux) hängen fest am Binary → für „jede Distro“ braucht es einen Build ohne sie.
- Netzwerk: `NetworkWorker` (`crates/wsd-app/src/network.rs`) kann für die TUI wiederverwendet werden.

## Architektur
```
wsd-app
  ├─ Feature "gui" (default): eframe, tray, autostart, update-UI
  ├─ Feature "hardware": physisches Deck
  ├─ Feature "tui": ratatui + crossterm
  └─ src/tui/
       ├─ mod.rs        Event-Loop (crossterm-Events + NetworkWorker::poll + Deck-Thread)
       ├─ theme.rs      Charm-Palette, Rahmen, Stile
       ├─ pairing.rs    Code-Eingabe (6 Ziffern), Fortschritt, Fehler
       ├─ deck.rs       Deck-Raster: Titel + Farbe pro Taste (Truecolor), Auswahl, Drücken
       ├─ client.rs     Client-Zustand, Pairing, Config/Assets, Netzwerkereignisse
       ├─ hardware.rs   physische Deck-Eingabe und Ausgabe
       └─ log.rs        Log-Bereich (fastframe-log)
```
Aufruf: `wireless-stream-deck tui` (Unterbefehl). Schlanker Build: `wsd` = `wsd-app --no-default-features --features tui,hardware`.

## Schritte
1. **feature-split** – umgesetzt mit optionalen `gui`, `tui`- und `hardware`-Abhängigkeiten; der TUI-Build enthält weder eframe noch Tray/GTK.
2. **hid-backend** – Hardware bleibt über das optionale Feature verfügbar. Die portablen musl-Binaries werden ohne HID gebaut, weil `elgato-streamdeck`/`hidapi` selbst für hidraw target-libudev benötigt; lokale Linux-Builds mit libudev sowie Windows/macOS nutzen `tui,hardware`.
3. **tui-core** – umgesetzt: Event-Loop, Pink/Violett-Theme, Spinner, Statusleiste, Log-Umschaltung.
4. **tui-pairing** – umgesetzt, inklusive `--pair-code`, Fehlerstatus und Warten auf den Host.
5. **tui-deck** – umgesetzt für Terminal und physisches Deck, inklusive Tastatur/Maus, KeyDown/KeyUp, ActionResult und RenderHint.
6. **tui-hosts** – offen und bewusst nach #9 verschoben; derzeit genau ein Raum wie im bestehenden Client.
7. **musl-builds** – umgesetzt als reine Terminal-Binaries für die drei musl-Ziele; Windows/macOS erhalten zusätzlich das Hardware-Feature.
8. **npm** – umgesetzt als `wireless-stream-deck` plus sieben optionale Plattformpakete; Version und Provenance-Release synchronisiert.
9. **docs** – README, `docs/hardware.md`, `docs/build-and-release.md` und Entscheidungslog aktualisiert. Die Wiki-Seite bleibt Teil von #15.
10. **verify** – Rust-Tests/Clippy, TUI-Feature-Build, npm-Tests und lokales Windows-Release-Paket. CI-Cross-Matrix inklusive musl grün (Run `46522250143`). Die externe TUI↔Desktop-Host- und veröffentlichte-`npx`-Abnahme steht noch aus.

## Abnahme
- `npx wireless-stream-deck tui` startet auf einer frischen Distro ohne GTK.
- Pairing, Tastendruck und Seitenwechsel funktionieren gegen einen Desktop-Host.

## Risiken / Hinweise
- npm-Haupt- und Plattformnamen waren am 2026-11-30 frei.
- Host prüft `app_version` exakt → npm-Version und Desktop-Release müssen gleich sein.
- npm-Pipeline wird mit #6 (`wsd-plugin`) geteilt → einmal bauen, zweimal nutzen.

## Abhängigkeiten
- Profitiert von #9 (Multi-Host), #25 (Deck-Erkennung) und #4 (LAN-Modus); alle vorher umsetzen oder TUI später erweitern.
- npm-Pipeline gemeinsam mit #6.
