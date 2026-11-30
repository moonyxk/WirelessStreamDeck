# Status: TUI-Client / Issue #3

Stand: 2026-11-30. Die Umsetzung liegt in den Commits
`a61b6b0` (TUI-Implementierung), `721f454` (Release/npm-Pipeline) und
`ca29349` (Doku). Alle drei sind gepusht; die GitHub-Cross-Matrix ist grün
(siehe „CI-Nachweis“).

## Umgesetzt
- Cargo-Features `gui`, `tui` und optional `hardware`.
- TUI-only Client mit ratatui/crossterm:
  Pairing, Status, Deck-Raster, Tastatur/Maus, ActionResult, RenderHint, lokales
  Log sowie physisches Deck bei Builds mit `hardware`.
- `--pair-code` funktioniert im TUI- und bestehenden Headless-Pfad.
- Host-`Reject` und `Kick` entfernen den gespeicherten Raum und ermöglichen
  erneutes Pairing.
- Asset-Dateinamen werden gemeinsam für GUI, Headless und TUI auf einzelne
  Dateien unter `assets/` begrenzt; Chunk-SHA-256 bleibt bestehen.
- Physische Long-Press-Touch-Ereignisse werden vom Host für das richtige Segment
  ausgewertet.
- npm-Launcher `wireless-stream-deck` plus sieben optionale Plattformpakete.
- `cargo xtask sync-version` synchronisiert Launcher- und Plattformversionen.
- Release-Matrix:
  - Linux musl x64/ARM64/ARMv7: TUI ohne HID, damit kein libudev nötig ist.
  - Windows/macOS x64/ARM64: TUI mit physischem Hardware-Pfad.
- npm wird erst nach erfolgreichem GitHub-Release publiziert.
- npm- und TUI-Artefakte enthalten Projekt-/Drittanbieter-Lizenzdateien.
- README, Architektur-, Hardware-, Build/Release-, Sicherheits- und
  Entscheidungsdoku sind angepasst; Plan #3 ist als umgesetzt mit offener
  manueller Zwei-Geräte-Abnahme markiert.

## Lokal bereits geprüft
- `cargo fmt --all`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace` (nach den Sicherheitsfixes)
- TUI-Clippy und fokussierte TUI-Tests mit `tui,hardware`
- reiner `tui`-Clippy-Build ohne Hardware
- Asset-Pfad-Traversal-Test
- `npm test --prefix npm/wireless-stream-deck`
- npm-Dry-Runs für Launcher und ein Plattformpaket
- `cargo xtask sync-version --check`
- Windows-Release-Binary über den npm-Launcher mit `--help`
- Workflow-YAML parsebar
- Review-Funde wurden bearbeitet

Die letzte kombinierte Vollprüfung ist abgeschlossen:
Format/Clippy, Workspace-Tests, beide TUI-Feature-Varianten, npm-Tests,
Versionsabgleich und `git diff --check` liefen erfolgreich.

## CI-Nachweis
- `build.yml` per `workflow_dispatch` mit `build_tui=true` auf `ca29349`:
  Run [46522250143](https://github.com/moonyxk/WirelessStreamDeck/actions/runs/46522250143),
  alle 16 Jobs erfolgreich.
- Alle sieben TUI-Ziele gebaut, inklusive der drei musl-`cross`-Builds
  (x64, ARM64, ARMv7); je ein `wireless-stream-deck-tui-*`- und
  `tui-npm-*`-Artefakt.
- Windows-x64-Artefakt geprüft: ZIP enthält Binary und Lizenzdateien,
  `wireless-stream-deck.exe --help` zeigt den `tui`-Befehl.

## Noch offen
1. Manuelle Zwei-Geräte-Abnahme: veröffentlichter Desktop-Host ↔ TUI, Pairing,
   Tastendruck und Seitenwechsel.
2. Erst danach Issue #3 mit Commit-/CI-Verweisen schließen.
3. `NPM_TOKEN` ist noch nicht als GitHub-Secret gesetzt (Stand 2026-11-30);
   ohne ihn schlägt der npm-Publish im Release fehl.

## Betroffene Hauptbereiche
- `crates/wsd-app/src/tui/`
- `crates/wsd-app/src/{main,network,app,headless,assets}.rs`
- `crates/wsd-app/Cargo.toml`
- `Cargo.toml`, `Cargo.lock`
- `npm/`
- `.github/workflows/{build,release}.yml`
- `xtask/src/main.rs`
- README und `docs/`
