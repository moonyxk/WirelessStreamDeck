# Meilensteine

Jeder Meilenstein endet mit grüner CI (`build.yml`) und aktualisierten Docs. Innerhalb eines Meilensteins wird in **kleinen, gezielten Commits** gearbeitet (siehe [ai-workflow.md](./ai-workflow.md)).

## Status
| # | Meilenstein | Status |
|---|---|---|
| M1a | Grundgerüst | ✅ fertig |
| M1b | CI und Release | ✅ fertig |
| M2a | Datenmodell | ✅ fertig |
| M2b | Deck | ✅ fertig |
| M2c | Editor (GUI) | ✅ fertig |
| M3a | Backend (Supabase + Vercel) | ✅ fertig |
| M3b | Netzwerk | ✅ fertig |
| M4 | Rechte-System | ✅ fertig |
| M5 | Basis-Aktionen | ✅ fertig |
| M6 | Integrationen | ✅ fertig |
| M7 | Plugins, Auto-Update, Autostart | ✅ fertig |
| M8 | UI-Redesign „Modern Control Center“ | ✅ fertig |
| M9 | TUI-Client + npm-Distribution | ✅ umgesetzt |
| M10 | Plugin-Pakete `.wsd` + `wsd-plugin` | ✅ umgesetzt |
| M11 | Offizielle Plugin-Galerie + Admin-Upload | ✅ umgesetzt |

## Abhängigkeiten
```
M1a Grundgerüst ──► M1b CI
      │
      ▼
M2a Datenmodell ──► M2b Deck ──► M2c Editor
      │
      ▼
M3a Backend ──► M3b Netzwerk ──► M4 Rechte ──► M5 Basis-Aktionen ──┬──► M6 Integrationen
                                                                   └──► M7 Plugins + Update
```
(M3b braucht M2a und M3a.)

---

## M1a – Grundgerüst
**Aufgaben**
- Cargo-Workspace mit den Crates `wsd-core`, `wsd-deck`, `wsd-net`, `wsd-actions`, `wsd-app` und `xtask` (siehe [architecture.md](./architecture.md))
- `version.txt` (Startwert `0.1.0`) und `cargo xtask sync-version` (+ `--check` für die CI)
- `LICENSE-MIT`, `LICENSE-APACHE`, `README.md` (kurz, verlinkt `/docs`)
- `.gitignore`, `rustfmt.toml`, `rust-toolchain.toml`
- `wsd-app` startet ein leeres eframe-Fenster bzw. mit `--headless` eine Log-Ausgabe

**Abnahme:** `cargo build`, `cargo test`, `cargo xtask sync-version --check` laufen lokal durch.

## M1b – CI und Release
**Aufgaben**
- `.github/workflows/build.yml`: fmt, clippy (`-D warnings`), Tests, Build-Matrix aller Targets, Pakete als Artefakte
- `.github/workflows/release.yml`: Trigger bei Änderung von `version.txt` auf `main` → Version prüfen → Pakete bauen → Tag `v<version>` → GitHub-Release mit allen Dateien
- `packaging/` mit WiX (msi), cargo-deb, cargo-generate-rpm, AppImage, Flatpak-Manifest, dmg-Skript, systemd-Unit und udev-Regeln

**Abnahme:** Ein Push baut alle Targets grün. Ein Test-Bump von `version.txt` (z. B. `0.1.1`) erzeugt ein Release mit allen Anhängen.

## M2a – Datenmodell
**Aufgaben**
- `wsd-core`: `Config` → `Profile` → `Page` → `Key`/`Dial`/`Touchstrip`, `Action` (enum, erweiterbar), `KeyAppearance`, `DeviceLayout`
- Jede Taste bekommt `rev` + `updated_at` + `updated_by` für Last-Write-Wins
- serde (JSON) mit Schema-Version und Migrationen
- Lokale Speicherung über `fastframe-dirs` + `fastframe-file` (atomar)

**Abnahme:** Unit-Tests für Serialisierung, Migration und LWW-Merge.

## M2b – Deck
**Aufgaben**
- `wsd-deck`: Geräteerkennung + Hotplug (`elgato-streamdeck`, `hidapi`) für Original/MK.2, Mini, XL, Neo und +
- Trait `DeckDevice` (physisch + virtuell), Events: Taste runter/hoch, Drehregler drehen/drücken, Touch/Swipe
- Renderer: Bild, GIF-Animation, Lucide-Icon, Text, Hintergrundfarbe, Live-Status-Overlay
- udev-Regeln für Linux

**Abnahme:** Ein angeschlossenes Deck zeigt eine Testseite an, Eingaben erscheinen im Log. Das virtuelle Deck funktioniert ohne Hardware.

## M2c – Editor (GUI)
**Aufgaben**
- Start-Assistent: Rolle wählen (Host/Client/User)
- Editor: Deck-Raster passend zum Modell, Drag&Drop, Aktionsauswahl, Icon-/Bildauswahl, Profile/Seiten verwalten
- Virtuelles Deck als Panel
- i18n DE/EN (`fastframe-i18n`), Theme hell/dunkel (`fastframe-theme`), Tray (`fastframe-tray`), Einzelinstanz (`fastframe-instance`), Logs (`fastframe-log`)

**Abnahme:** Lokal (ohne Netz) lässt sich ein Layout bearbeiten und speichern, und es erscheint auf dem Deck.

## M3a – Backend (Supabase + Vercel)
**Aufgaben**
- `supabase/migrations/0001_init.sql`: Tabellen, RLS, Funktionen (siehe [supabase.md](./supabase.md))
- `web/` (Vercel): Landingpage, Download-Seite (GitHub Releases API), `/api/pair` + `/api/rooms` mit Rate-Limit (siehe [vercel.md](./vercel.md))
- Anleitung zum Einrichten von Secrets und Umgebungsvariablen

**Abnahme:** Nachdem der Projektinhaber die Migration ausgeführt hat, kann per `curl` ein Raum angelegt und ein Code aufgelöst werden.

## M3b – Netzwerk
**Aufgaben**
- `wsd-net`: Supabase-Realtime-Client (Phoenix-Protokoll über `tokio-tungstenite`), Reconnect, Heartbeat
- E2E-Krypto und Geräteidentität (siehe [security.md](./security.md))
- Pairing-Ablauf, Presence (wer ist online, welche Rolle)
- Protokoll-Nachrichten (siehe [protocol.md](./protocol.md)), Live-Sync mit LWW, Asset-Übertragung in Chunks
- Headless-Client: Deck erkennen → Pairing und Status auf den Tasten, Bedienung über das Deck (siehe [hardware.md](./hardware.md))
- systemd-Dienst für den Pi

**Abnahme:** Host auf PC A und Client auf PC/Pi B koppeln sich per Code. Ein Tastendruck auf B wird auf A geloggt. Eine Layout-Änderung von User C erscheint sofort bei A und B.

Die Implementierung ist lokal mit einem Phoenix-v1-Mock-WebSocket,
Ende-zu-Ende-Krypto, Chunk-/SHA-256-, LWW-, App- und Headless-Tests
abgedeckt. Die Drei-Geräte-Abnahme mit echtem Supabase/Vercel bleibt nach dem
Deployment und die physische HID-Abnahme nach Anschluss eines Stream Decks
eine Projektinhaber-Prüfung.

## M4 – Rechte-System
**Aufgaben**
- Aktionen nach Risiko einstufen (siehe [roles-and-permissions.md](./roles-and-permissions.md))
- Anfrage-Dialog bei Host und Admins, Freigabe einmalig, befristet (15/30/60 min, frei wählbar) oder dauerhaft, Ablehnen, Widerrufen
- Vom Host signierte ACL, Ablauf und erneute Anfrage
- Admin-Stufe vergeben und entziehen, Geräte kicken bzw. sperren
- Audit-Log beim Host

**Abnahme:** Eine Shell-Taste eines Users wird erst nach Freigabe ausgeführt und nach Ablauf wieder gesperrt.

Unit- und App-Tests prüfen Scope-Tampering, Admin-Authentifizierung,
Shell-Blockierung, Einmal-Verbrauch, Config-Patch-Freigabe, Headless-Fallback
ohne Admin und Ablauf. Die physische Ausführung des Shell-Befehls wird in M5
mit dem Action-Executor verbunden; M4 stellt den vollständig getesteten
Host-Gate davor bereit.

## M5 – Basis-Aktionen
**Aufgaben** (Details in [actions.md](./actions.md))
- Hotkey, Programm/Datei/Skript, URL, Text tippen, Medien, Multi-Action mit Delays, Ordner/Seiten, Profilwechsel, Shell, HTTP/Webhook, Toggle, System (Sperren, Sleep, Audiogerät, App-Lautstärke, Fenster …), Live-Status (Uhrzeit, Toggle)
- Stream Deck +: Drehregler-Aktionen + Touchstrip-Anzeige

**Abnahme:** Jede Aktion hat einen Test bzw. eine dokumentierte manuelle Prüfung auf Windows, Linux und macOS.

Automatisierte Tests decken Job-/Ergebnisrouting, M4-Gate, Held-Keys,
Multi-Cancel, HTTP, Touchstrip, Navigation/Toggle/Brightness und Live-Status.
Desktopseitige Hotkey-, Media-, Fenster-, Audio- und Systemeffekte bleiben wie
in [actions.md](./actions.md) als plattformspezifische Checkliste dokumentiert.

Der Prompt-Abschluss-Audit hat zusätzlich die bisher nur im Modell vorhandenen
Navigation-/System-/Toggle-/Anzeige-Aktionen, editierbare Multi-Schritte und
HTTP-Header, Toggle-Zustände sowie Drehregler-/Touchstrip-Bindings in die GUI
gebracht. Stoppuhr, Timer und Zähler besitzen eigene hostlokale Laufzeitstände.

## M6 – Integrationen
**Aufgaben**
- OBS (obs-websocket v5): Szene, Quelle ein/aus, Aufnahme/Stream starten/stoppen, Mute, Status-Feedback auf der Taste
- Spotify (Web API, OAuth PKCE), Twitch (Helix + EventSub: Marker, Clip, Chat, Werbung …), Discord (RPC: Mute/Deafen, Voice)
- Speicherung der Tokens nur beim Host (verschlüsselt)

**Abnahme:** Jede Integration lässt sich in der GUI verbinden, und die Aktionen funktionieren mit Status-Feedback.

Lokale Tests prüfen Vault-Geheimhaltung, PKCE-/Refresh-Formen, OBS-Befehle,
Spotify-/Twitch-Requests, EventSub-Frames, Discord-RPC-Frames, Worker-Ergebnisse
und RenderHint-Status. Live-Verbindungen zu echten Konten/Clients bleiben eine
Projektinhaber-Abnahme mit den erforderlichen App-IDs.

## M7 – Plugins, Auto-Update, Autostart
**Aufgaben**
- Plugin-System auf WASM-Basis (`wasmtime`, sandboxed, Capabilities). Plugin-Aktionen gelten automatisch als „sensibel“.
- Auto-Update über `fastframe-update` (GitHub Releases)
- Autostart über `fastframe-autostart`
- Plugin-API in `docs/plugin-api.md`

**Umsetzung:** Der Wasmtime-Host validiert Manifest, Pfad, Component-Größe,
WIT-Version, Capabilities, Speicher und Fuel. `plugins/sample` wird real gebaut,
installiert und innerhalb der Tests ausgeführt. GUI und Headless senden
Plugin-Ergebnisse, dynamische Optionen und sichtbare Live-Statuswerte erst nach
dem Gastaufruf. Das Editor-Modell liest Plugin-Aktionen und JSON-Schemata aus
den installierten Deskriptoren. WIT 0.1 bleibt separat lauffähig.

`fastframe-update` 0.18.0 prüft GitHub-Releases, lädt über einen eigenen
Reqwest-Transport herunter, hält verifizierte Pakete bereit und übergibt sie
an den Rollback-fähigen Helper. `fastframe-autostart` setzt die native
Windows-/Linux-/macOS-Registrierung; `--start-hidden` startet im Tray, und das
macOS-Bundle liefert den LaunchAgent.

**Abnahme:** Ein Beispiel-Plugin funktioniert. Die App aktualisiert sich von Version N auf N+1.
Die N→N+1-Lösung wird mit einem signierten lokalen Fixture-Feed sowie
standardisierten, updater-kompatiblen Paketnamen automatisiert geprüft; die
echte GitHub-/Installer-Übergabe wird beim ersten Release-Dry-Run bzw. durch
den Projektinhaber manuell bestätigt.

Lokaler Volltest, Web-Build und `build.yml` sind grün; die Matrix baut Windows
x64/ARM64, Linux x64/ARM64/ARMv7 und macOS ARM64 erfolgreich.

Der Abschluss-Audit bestätigte außerdem den aktuellen Fastframe-/egui-Vertrag,
alle Action-Editor-Varianten und die vollständige sechs-Target-Matrix auf dem
gepushten Audit-Commit.

## M8 – UI-Redesign „Modern Control Center“
**Aufgaben** (Plan: [DESIGN-PLAN.md](./DESIGN-PLAN.md))
- Capture-Harness und Baseline, freigegebenes Zielbild für den Editor
- Design-Tokens (Farben, Abstände, Radien, Typo), Icons und gemeinsame Widgets
- Shell aus App-Rail, Kontextleiste und Aktivitätsleiste
- Editor mit Seitenspalte, Deck-Plate und einklappbarem Inspector
- Verwaltungsseiten: Einstellungen in Kategorien, Verbindungen, Integrationen, Plugins, Berechtigungen
- Politur: Kontrast, Tastaturbedienung, Zustände, Headless-Deck-Status

**Umsetzung:** Rollen, Berechtigungen, Netzwerk-Sicherheit, Datenverträge und
Aktionen bleiben unverändert. Entscheidungen und Abweichungen vom Plan stehen in
[decisions.md](./decisions.md); Baseline, Zielbild und Endstand liegen unter
`docs/design/` ([baseline.md](./design/baseline.md), [target.md](./design/target.md),
[final.md](./design/final.md)).

**Abnahme:** Echte Captures aller Bereiche in Dark/Light bei 1440 × 900 und
1180 × 760; Loading/Empty/Error/Connected/Dirty/Disabled/Selected/Permission-Required
sind je mindestens einmal abgebildet. Verbleibende Abweichungen vom Zielbild sind
in `final.md` konkret benannt. `cargo fmt`, Clippy mit `-D warnings`,
`cargo test --workspace` und `cargo xtask sync-version --check` sind grün.

## M9 – TUI-Client + npm-Distribution
**Umsetzung**
- `wsd-app` bietet `gui`, `tui` und optionales `hardware`; der schlanke
  TUI-Build enthält weder eframe noch Tray/GTK.
- ratatui/crossterm-TUI mit Pairing, Deck-Raster, Tastatur/Maus, Netzwerkstatus,
  ActionResult, RenderHint, physischem Deck und lokalem Log.
- Release-Matrix für Linux-musl, Windows und macOS sowie npm-Launcher und
  optionale Plattformpakete.

**Abnahme:** `cargo clippy`/Tests für den TUI-Feature-Build, Desktop-Suite,
npm-Launcher-Tests und versionssynchronisierte Plattformpakete sind grün.
Die externe Zwei-Geräte-Abnahme gegen einen bereitgestellten Desktop-Host bleibt
als Betriebsprüfung dokumentiert.

## M10 – Plugin-Pakete `.wsd` + `wsd-plugin`
**Umsetzung**
- Sicheres ZIP-Format mit Manifest, SHA-256, optionaler Ed25519-Signatur und
  rotierbaren Publisher-Keys (`wsd-plugin-format`).
- Eigenständige CLI `wsd-plugin` zum Erstellen, Bauen, Packen, Signieren,
  Prüfen und Erzeugen von Schlüsseln.
- Host-Bestätigungsdialog für Doppelklick und Drag&Drop; normale Installation
  akzeptiert ausschließlich `.wsd`, während bestehende Verzeichnisse weiter
  ladbar bleiben.
- Dateizuordnungen, sieben Plattform-Builds und npm-Plattformpakete.

**Abnahme:** Fixture-Tests prüfen ein gültiges Paket, geänderte Hashes,
falsche Signatur, Zip Slip, Symlink und die 20-MiB-Grenze. #11 ergänzt WIT
0.2, Capability-Freigaben, persistente Grants, Host-Imports, Optionen,
Status-Polling sowie SDK/CLI-Skelett. Ein konkretes offizielles Plugin (#12)
und die privaten Signing-Secrets bleiben Owner-Aufgaben.

## M11 – Offizielle Plugin-Galerie + Admin-Upload
**Umsetzung**
- Next.js-Galerie, Plugin-Details, Release-Verlauf und Admin-Upload aus dem
  öffentlichen `moonyxk/wsd-plugins`-Index bzw. dessen Releases.
- Strikte GitHub-Metadatenprüfung und eigenständiger Node.js-`.wsd`-Verifier
  für den auf 4 MiB begrenzten Vercel-Upload.
- Desktop-Galerie mit SemVer-Updatehinweis, 20-MiB-Downloadgrenze und erneuter
  Prüfung von Hash, Archiv, Komponentenformat und offizieller Signatur.
- Leerer Index ist ein erfolgreicher Zustand; kein PowerPoint-Platzhalter.

**Abnahme:** Web-Typecheck, Vitest, Web-Build, Rust-Fmt/Clippy und
App-/Format-Tests sind grün. App- und Vercel-Konfiguration von
`WSD_PLUGIN_PUBKEY` sowie `GITHUB_PLUGINS_TOKEN` bleiben Owner-Aufgaben.
#12 kann das erste Plugin veröffentlichen, ohne die Galerie zu ändern.
