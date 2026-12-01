# Plan: Plugins als `.wsd` paketieren und per Doppelklick installieren (#6)

- Issue: [#6](https://github.com/moonyxk/WirelessStreamDeck/issues/6)
- Status: umgesetzt (2026-12-01)

## Ziel
Plugins werden zu einer `.wsd`-Datei gebaut. Ein Doppelklick öffnet Wireless Stream Deck und installiert das Plugin.
Ein eigenes kleines Programm `wsd-plugin` steht jedem Plugin-Entwickler zur Verfügung.

## Entscheidungen (mit Nutzer geklärt)
- `.wsd` = **ZIP** mit `plugin.toml`, `plugin.wasm`, `icon.png` und **Ed25519-Signatur**. Signatur des offiziellen
  Schlüssels = „offiziell“; fehlende oder fremde Signatur → Warnung, Installation trotzdem möglich.
- Eigenes Programm **`wsd-plugin`** (headless CLI): `new`, `build`, `pack`, `sign`, `verify`, `keygen`.
- Verteilung: **eigenes Crate/Binary**, **Release-Asset für alle Plattformen**, **npm**.
- Der Host installiert danach **nur noch `.wsd`**, die Ordner-Installation entfällt.

## Fakten aus der Analyse
- Install heute: `PluginManager::install(source: &Path, directory: &Path)` aus einem Ordner (`crates/wsd-actions/src/plugins.rs:192`), Manifest-Prüfung in `validate_manifest` (`:403`).
- Grenzen: `plugin.toml` 1 MiB, Komponente 16 MiB (`docs/plugin/plugin-api.md`).
- Einzelinstanz über `fastframe-instance` (`crates/wsd-app/src/main.rs:27`) → Dateipfad kann an laufende Instanz weitergereicht werden.
- Build-Variablen-Muster: `WSD_ADMIN_PUBKEY` via `build.rs` aus `.env` (`crates/wsd-app/build.rs`).

## Format
```
<id>-<version>.wsd (ZIP, deflate)
├─ wsd-package.toml   format = 1, id, version, sha256 von plugin.toml/plugin.wasm/icon.png
├─ plugin.toml
├─ plugin.wasm        WASI-P2-Komponente
├─ icon.png           256×256, optional
└─ signature.json     { "key": "<ed25519 pubkey b64>", "sig": "<sig über wsd-package.toml>" }
```
Prüfreihenfolge: ZIP-Größe ≤ 20 MiB → keine Pfade außerhalb/Symlinks → Hashes → Signatur → `validate_manifest`.

## Architektur
- `crates/wsd-plugin-format` (lib): Lesen/Schreiben/Prüfen von `.wsd`, Signatur. Genutzt von `wsd-actions` und `wsd-plugin`.
- `crates/wsd-plugin` (bin): CLI mit `clap`; `build` ruft `cargo build --release --target wasm32-wasip2` auf.
- App: `wireless-stream-deck <datei.wsd>` → an laufende Instanz weiterreichen → Installationsdialog (Name, Version, Herkunft offiziell/unbekannt, Capabilities aus #11) → Installation nur in der Rolle Host/Lokal (#7), sonst Hinweis.

## Schritte
1. **format-crate** – `wsd-plugin-format` mit Tests (gültig, manipulierter Hash, falsche Signatur, Zip-Slip, zu groß).
2. **cli** – `wsd-plugin new <id>` (Vorlage aus `plugins/sample`), `build`, `pack`, `keygen`, `sign --key`, `verify`.
3. **official-key** – `WSD_PLUGIN_PUBKEY` über `build.rs` einbetten (gleiches Muster wie `WSD_ADMIN_PUBKEY`); privater Schlüssel nur als Secret `WSD_PLUGIN_SIGNING_KEY` (im Repo `moonyxk/wsd-plugins`, siehe #11).
4. **host-install** – `PluginManager::install_package(path)`; Ordner-Installation aus der UI entfernen. Bereits installierte Plugins bleiben lauffähig. Entwickler-Ausnahme (Vorschlag): Ordner-Install nur im Debug-Fenster (F8, System-Admin).
5. **open-file** – CLI-Argument Dateipfad, Weiterleitung über `fastframe-instance`, Dialog in `admin.rs`, Drag&Drop einer `.wsd` aufs Fenster.
6. **file-association** – Windows: WiX `ProgId` + `Extension wsd` (`packaging/windows/main.wxs`); Linux: MIME-Typ `application/x-wireless-stream-deck-plugin` (shared-mime-info XML) + `MimeType=` in der `.desktop`; macOS: `CFBundleDocumentTypes` + `UTExportedTypeDeclarations` in `Info.plist`; Flatpak-Manifest anpassen.
7. **release** – `wsd-plugin` in die Build-Matrix aufnehmen, Assets `wsd-plugin-<target>`; npm-Paket `wsd-plugin` mit Plattformpaketen (gemeinsame Pipeline mit #3).
8. **sample** – `plugins/sample` per `wsd-plugin pack` bauen; Tests installieren die `.wsd` statt des Ordners.
9. **docs** – `docs/plugin/plugin-api.md` (Format, CLI, Signatur), `docs/decisions.md` (Ordner-Install entfällt), Wiki (#15).
10. **verify** – `cargo test --workspace`, Clippy, manuell: Doppelklick auf `.wsd` unter Windows/Linux/macOS, offizielles vs. unsigniertes Paket.

## Abnahme
- `wsd-plugin new demo && wsd-plugin build && wsd-plugin pack` erzeugt `demo-0.1.0.wsd`.
- Doppelklick installiert es nach Bestätigung; manipulierte Pakete werden abgelehnt.

## Risiken / Hinweise
- Endung `.wsd` wird evtl. von anderer Software genutzt (Vermutung) → eindeutigen MIME-Typ/UTI verwenden.
- Signaturschlüssel-Verlust = alle offiziellen Plugins neu signieren → Schlüsselrotation (mehrere eingebettete Keys) vorsehen.

## Abhängigkeiten
- Grundlage für #13 (Galerie) und #11/#12 (offizielle Plugins).
- Capability-Anzeige im Installationsdialog kommt mit #11.

## Umsetzung 2026-12-01
- `wsd-plugin-format` prüft die 20-MiB-Grenze, flache Einträge, Symlinks,
  Zip Slip, Hashes, Manifest, WASI-Komponente, Ed25519-Signatur und
  Schlüsselrotation.
- `wsd-plugin` stellt `new`, `build`, `pack`, `sign`, `verify` und `keygen`
  bereit; `new` enthält das Template aus `plugins/sample`.
- Die App leitet `.wsd` über die bestehende Einzelinstanz weiter, zeigt den
  Dialog in `admin.rs`, unterstützt Drag&Drop und installiert atomar nur nach
  erneuter Prüfung. Das normale UI bietet keine Ordnerinstallation mehr.
- Die Rollenprüfung erlaubt jetzt ausschließlich Host. Die spätere Rolle Lokal
  aus #7 erhält dieselbe Erweiterungsstelle; WIT/Capabilities 0.2 aus #11 sind
  nicht enthalten.
- Windows/Linux/macOS- und Flatpak-Zuordnungen sowie Release-/npm-Pakete sind
  ergänzt. Lokale Tests brauchen kein `NPM_TOKEN`.
- Es wird kein offizielles Testpaket und kein privater Schlüssel erzeugt oder
  committed. **Owner-Aufgaben:** `WSD_PLUGIN_PUBKEY` als GitHub-Variable
  (mehrere Public Keys zur Rotation erlaubt) setzen, privaten
  `WSD_PLUGIN_SIGNING_KEY` ausschließlich in `moonyxk/wsd-plugins` ablegen und
  `NPM_TOKEN` für einen echten npm-Release setzen.
