# Plan: Headless/Command-Line-Client für jede Distro (#3)

- Issue: [#3](https://github.com/moonyxk/WirelessStreamDeck/issues/3)
- Status: geplant (2026-11-30), Umsetzung offen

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
  ├─ Feature "tui": ratatui + crossterm
  └─ src/tui/
       ├─ mod.rs        Event-Loop (crossterm-Events + NetworkWorker::poll + Deck-Thread)
       ├─ theme.rs      Charm-Palette, Rahmen, Stile
       ├─ pairing.rs    Code-Eingabe (6 Ziffern), Fortschritt, Fehler
       ├─ deck.rs       Deck-Raster: Titel + Farbe pro Taste (Truecolor), Auswahl, Drücken
       ├─ hosts.rs      Host-Liste/Switch (ab #9)
       └─ log.rs        Log-Bereich (fastframe-log)
```
Aufruf: `wireless-stream-deck tui` (Unterbefehl). Schlanker Build: `wsd` = `wsd-app --no-default-features --features tui,hardware`.

## Schritte
1. **feature-split** – `wsd-app` in Features `gui` (default) und `tui` aufteilen; `main.rs` wählt Modus nach Feature/Unterbefehl. Desktop-Build bleibt unverändert (`cargo test`, `clippy`).
2. **hid-backend** – Linux-Build mit `hidapi`-Feature `linux-native` (hidraw ohne libudev), damit musl-Builds laufen (Vermutung: prüfen, ob `elgato-streamdeck` das durchreicht).
3. **tui-core** – Event-Loop, Theme, Statusleiste (Verbindung, Raum, Host-Name, Version).
4. **tui-pairing** – Formular für Pairing-Code, `--pair-code` weiter unterstützt, Warten auf Host-Freigabe.
5. **tui-deck** – Deck-Raster nach `DeviceLayout` des gewählten Modells; Tasten per Pfeiltasten+Enter, Ziffern und Maus; `KeyEvent` down/up; `ActionResult` ✓/✗; Seiten-/Profilwechsel über `RenderHint`. Physisches Deck läuft parallel wie im Headless-Modus.
6. **tui-hosts** – nach #9: Host-Liste, Wechsel, Online-Status.
7. **musl-builds** – CI-Targets `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`, `armv7-unknown-linux-musleabihf` (Cross), dazu Windows/macOS ohne GUI. Artefakte `wsd-<target>.tar.gz|zip`.
8. **npm** – Ordner `npm/wireless-stream-deck/` (Launcher-Skript, `bin: wsd`) + Plattformpakete `wireless-stream-deck-<os>-<arch>` als `optionalDependencies` (esbuild-Muster). Job in `release.yml` veröffentlicht mit `NPM_TOKEN` und `--provenance`. Version aus `version.txt` (`cargo xtask sync-version` erweitern).
9. **docs** – `docs/hardware.md` (TUI auf Pi), README, Wiki-Seite (#15).
10. **verify** – `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, Build `--no-default-features --features tui,hardware`, manuell: TUI-Client ↔ Desktop-Host, `npx wireless-stream-deck` auf Linux/Windows.

## Abnahme
- `npx wireless-stream-deck tui` startet auf einer frischen Distro ohne GTK.
- Pairing, Tastendruck und Seitenwechsel funktionieren gegen einen Desktop-Host.

## Risiken / Hinweise
- npm-Paketname `wireless-stream-deck` muss frei sein; sonst Scope `@moonyxk/…`.
- Host prüft `app_version` exakt → npm-Version und Desktop-Release müssen gleich sein.
- npm-Pipeline wird mit #6 (`wsd-plugin`) geteilt → einmal bauen, zweimal nutzen.

## Abhängigkeiten
- Profitiert von #9 (Multi-Host), #25 (Deck-Erkennung) und #4 (LAN-Modus); alle vorher umsetzen oder TUI später erweitern.
- npm-Pipeline gemeinsam mit #6.
