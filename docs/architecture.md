# Architektur

## Überblick
```
 ┌──────────────┐        Supabase Realtime (WSS, E2E-verschlüsselt)        ┌──────────────┐
 │  CLIENT      │◄────────────────────────────────────────────────────────►│  HOST        │
 │  (Pi + Deck) │       Kanal: room:<room_id>   Broadcast + Presence        │  (PC)        │
 │  rendert     │                                                           │  führt aus   │
 └──────────────┘                         ▲                                 └──────┬───────┘
                                          │                                        │ lokal: config.json
 ┌──────────────┐                         │                                        ▼
 │  USER/ADMIN  │◄────────────────────────┘                           Supabase-DB: room_configs
 │  (Editor)    │                                                    (verschlüsselter Blob)
 └──────────────┘
        ▲  HTTPS
        │
 ┌──────┴───────────────┐
 │ Vercel: Website,     │  /api/pair → Supabase (Service-Role, serverseitig)
 │ Downloads, /api/pair │
 └──────────────────────┘
```

- **Host** ist die *Quelle der Wahrheit* für Konfiguration, ACL und Aktionen.
- **Clients** und **User** bekommen den Konfigurations-Snapshot vom Host und danach Deltas.
- **Supabase** sieht nur verschlüsselte Nutzdaten (siehe [security.md](./security.md)).

## Transportstrategie: Cloud-Relay und direkter LAN-Modus

**Status: Architekturidee, noch keine Umsetzungsentscheidung.**

- Supabase Realtime bleibt der Cloud-Relay für Geräte über verschiedene Netzwerke. Vercel bleibt für Website, Downloads, Plugin-Galerie und Bootstrap-APIs zuständig; es führt keine Stream-Deck-Aktionen aus.
- Für Geräte im selben LAN soll es optional eine direkte Client-zu-Host-Verbindung geben: Host-Suche per mDNS, lokaler WebSocket und lokales Pairing. Die bestehende Ende-zu-Ende-Verschlüsselung und der Nachrichtenumschlag bleiben gleich. Damit kann der LAN-Betrieb ohne Supabase- oder Vercel-Verbindung funktionieren.
- „P2P“ bedeutet hier direkte Verbindung Client ↔ Host, kein Vollmesh: Der Host bleibt maßgeblich für Konfiguration, Rechte und Aktionsausführung.
- Ein vollständiger Ersatz des Cloud-Relays durch Internet-P2P ist zunächst nicht vorgesehen. NAT und Firewalls erschweren direkte Verbindungen; Signalisierung und ein TURN-/Relay-Fallback würden zusätzliche Infrastruktur und Komplexität erfordern.
- Der konkrete LAN-Modus ist in [04-lan-mode.md](./issue_plans/04-lan-mode.md) geplant. Die Idee ist, Cloud und LAN als explizite Transportmodi anzubieten und den vorhandenen Nachrichtenvertrag wiederzuverwenden.

## Repo-Struktur
```
version.txt                  # einzige Versionsquelle
Cargo.toml                   # Workspace; [workspace.package] version wird synchronisiert
rust-toolchain.toml
crates/
  wsd-core/                  # Datenmodell, Protokoll-Typen, Krypto, Rechte/ACL, LWW-Merge
  wsd-deck/                  # Hardware + virtuelles Deck, Rendering
  wsd-net/                   # Supabase Realtime/REST, Pairing, Presence, Sync
  wsd-actions/               # Aktions-Executor, Integrationen, Plugin-Host, App-Bridges
  wsd-app/                   # Binary `wireless-stream-deck`: GUI, Headless, TUI
  wsd-plugin-format/         # sicheres ZIP-/Signaturformat für .wsd
  wsd-plugin/                # Binary `wsd-plugin`: Build-/Paket-CLI
xtask/                       # cargo xtask sync-version | package <format>
npm/wireless-stream-deck/    # JS-Launcher + optionale native Plattformpakete
npm/wsd-plugin/              # JS-Launcher + optionale native Plattformpakete
web/                         # Vercel-Projekt (Landing, Downloads, /api/pair)
supabase/migrations/         # SQL-Migrationen
packaging/
  windows/                   # WiX (.wxs)
  linux/                     # .desktop, Icons, udev-Regeln, AppImage, Flatpak-Manifest, rpm
  macos/                     # Info.plist, dmg-Skript
  systemd/                   # wireless-stream-deck.service (headless)
assets/                      # App-Icon, Standard-Tastenbilder, Lucide-Subset
plugins/sample/              # reale WASM-Komponente für den Plugin-Host-Test
i18n/                        # de.po, en.po
docs/                        # diese Dokumentation
.github/workflows/           # build.yml, release.yml
```

## Crates im Detail
| Crate | Wichtige Abhängigkeiten | Verantwortung |
|---|---|---|
| `wsd-core` | serde, serde_json, uuid, time, chacha20poly1305, argon2, ed25519-dalek | Modell, Protokoll, Krypto, ACL, Merge – **ohne** I/O, voll testbar |
| `wsd-deck` | elgato-streamdeck, hidapi, image, gif, resvg (Lucide-SVG), ab_glyph | `DeckDevice`-Trait, Hotplug, Rendering |
| `wsd-net` | tokio, tokio-tungstenite, reqwest (rustls), serde_json | Realtime-Channel, REST, Pairing, Reconnect |
| `wsd-actions` | enigo (Eingaben), open, obws (OBS), reqwest, wasmtime, Windows-COM/`osascript` | Aktionen + Integrationen + Plugins |
| `wsd-app` | eframe/egui, ratatui/crossterm, fastframe-*, clap, reqwest, notify-rust | GUI, Headless-/TUI-Client, Update/Autostart, Verknüpfung aller Crates |
| `wsd-plugin-format` | zip, ed25519-dalek, sha2, serde/toml | ZIP-Leser/Schreiber, Hash- und Signaturprüfung für `.wsd` |
| `wsd-plugin` | clap, wsd-plugin-format | eigenständige Build-/Paket-/Signatur-CLI für Plugin-Autoren |

## Laufzeitmodell
- **Tokio-Runtime** im Hintergrund für Netzwerk, Deck-I/O und Aktionen. Die egui-UI läuft im Haupt-Thread.
- Kommunikation über Kanäle (`tokio::sync::mpsc`/`watch`): `AppCommand` (UI → Backend) und `AppEvent` (Backend → UI)
- `wsd-actions` kapselt den M5-Host-Worker, sichere Action-/Process-Schnittstellen
  und M4-Berechtigungsscopes. Ergebnisse laufen über `std::sync::mpsc` zurück
  in egui bzw. das Headless-Event-Modell.
- GUI- und Headless-Host erstellen zusammen mit `PluginWorker` einen
  `PluginHost`. Er hält den `BridgeHandle` der registrierten PowerPoint-Bridge
  bis zum Shutdown/Reload am Leben. Die Bridge läuft außerhalb des
  Wasmtime-Threads: Windows verwendet einen einzelnen COM-STA-Worker mit
  `IMessageFilter`, macOS feste zeitbegrenzte `osascript`-Prozesse. Client/User
  registrieren keine App-Bridges.
- **Headless** (`--headless` oder automatisch ohne Display): kein eframe, nur Backend + Deck-UI (Status/Pairing auf den Tasten).
- **TUI** (`tui`): Client-only ratatui-Event-Loop. Netzwerkzustand und
  Protokolltypen werden mit GUI/Headless geteilt; `gui` und `hardware` sind
  getrennte Cargo-Features. Der Release-Build enthält damit keine GTK-/Tray-
  Abhängigkeiten. Ein optionaler physischer `DeckRegistry`-Pfad läuft parallel
  zur virtuellen Terminaldarstellung.
- Vorhandene UI-Schicht: `settings.json`, lokale `config.json`, ein
  Rollen-Assistent, ein Profil/Seiten-Editor, ein virtuelles Deck und ein
  fastframe-Tray. Speichern wird über `fastframe-file::Writer` vom UI-Thread
  an einen eigenen Schreib-Thread gegeben; Fehler laufen über einen Kanal
  zurück in die Statusleiste.
- Plugin-Pakete werden vor dem Installationsdialog durch
  `wsd-plugin-format` geprüft und danach atomar von `wsd-actions` in das
  Plugin-Verzeichnis übernommen. Die Startargument-/Drag&Drop-Pfade laufen
  durch `fastframe-instance` bzw. egui zur selben Bestätigungsoberfläche.
- `Locale` und `ThemePreference` werden in `settings.json` gehalten.
  `fastframe-i18n` kompiliert DE/EN-PO-Kataloge in `build.rs`,
  `fastframe-theme` liefert die Palette. Tray, Einzellauf und Logs kommen
  ebenfalls aus den gleichnamigen fastframe-Crates.
- Anzeige-Aktionen führen ihren hostlokalen Laufzeitstand (`display.rs`) pro
  `ActionOrigin`; GUI und Headless aktualisieren Stoppuhr/Timer sekündlich und
  zeigen Zähler direkt auf der gebundenen Taste.

## Datenmodell (vereinfacht)
```rust
struct Config { schema: u32, profiles: Vec<Profile>, active_profile: ProfileId,
                devices: Vec<DeviceBinding>, acl: Acl }
struct Profile { id, name, pages: Vec<Page>, home: PageId, rev: Rev }
struct Page { id, name, keys: BTreeMap<KeyIndex, Key>, dials: BTreeMap<DialIndex, Dial>,
              touchstrip: Option<Touchstrip>, rev: Rev }
struct Key { action: Action, appearance: KeyAppearance, states: Vec<KeyState>, rev: Rev }
struct Rev { rev: u64, updated_at: OffsetDateTime /* RFC3339 */, updated_by: DeviceId }
enum Action { None, Hotkey{..}, Launch{..}, Url{..}, TypeText{..}, Media{..}, Multi{..},
              OpenPage{..}, SwitchProfile{..}, Shell{..}, Http{..}, Toggle, System{..},
              Obs{..}, Spotify{..}, Twitch{..}, Discord{..}, Plugin{..} }
```
Für jedes Deck-Modell gibt es ein `DeviceLayout` (Zeilen × Spalten, Bildgröße, Drehregler, Touchstrip). Eine Seite kann für mehrere Modelle genutzt werden: Tasten außerhalb des Rasters werden ausgeblendet.

Die aktuelle Config-Schema-Version ist `1`. `wsd-core` verarbeitet vor der
Deserialisierung Migrationen, weist bei v0 zum Beispiel ein älteres
Top-Level-`title` der Tasten-Darstellung zu und lehnt unbekannte
Schema-Versionen oder Action-Varianten ab, statt sie still zu überschreiben.

Der Merge läuft hierarchisch: Profile, Seiten, Tasten, Drehregler und Touchstrip
werden anhand ihres eigenen `Rev` getrennt zusammengeführt. Entscheidend ist
`(updated_at, updated_by, rev)`; ein neuer Kind-Datensatz kann deshalb auch dann
gewinnen, wenn die übergeordnete Seite einen älteren Zeitpunkt trägt. Fehlende
Einträge werden hinzugefügt; Lösch-Tombstones sind noch nicht Teil dieses Schemas.

## Konfiguration und Dateien
- Ort: `fastframe-dirs` mit den Projektangaben `io.github` / `moonyxk` /
  `WirelessStreamDeck`. Der konkrete Pfad folgt den Plattform-/XDG-Regeln;
  unter Windows entspricht er etwa
  `%APPDATA%\moonyxk\WirelessStreamDeck\config`.
- `ConfigStore` speichert die Host-Konfiguration atomar als
  `<fastframe-config-dir>\config.json`. `fastframe-file` schreibt ein temporäres
  Nachbarfile, synchronisiert es und ersetzt erst dann die bestehende Datei.
  Portable, installierte und zurückgefallene Verzeichnisse bleiben über
  `ConfigDirectoryMode` sichtbar, statt einen Fallback still zu verbergen.
- `settings.json` (Rolle, Endpunkte, Geräte-/UI-Einstellungen),
  `config.json` (maßgebliche Host-Kopie und lokale Client/User-Kopie),
  `assets/` (Bilder nach SHA-256), `identity.key` (Ed25519, private
  Dateirechte), `room.json` (Raum-Passwort/Salt/Host-Key, private
  Dateirechte) und `audit.log` (Host).
- `integrations.key` + `integrations.vault`: privater Host-Token-Speicher.
  Access-/Refresh-Token, OBS-Passwort, Discord-Secret und User-IDs erreichen
  keine synchronisierte Konfiguration.
- `plugins/`: vom Host installierte Komponenten plus `plugin.toml`.
- Der Update-Worker nutzt `fastframe-update` mit dem eigenen Reqwest-0.13-
  Transport. Vor dem CLI-Parsing werden Helper-, Receipt- und Rollback-Flags
  abgefangen; Downloads und die Prüfung eines später zu installierenden,
  gehaltenen Updates laufen außerhalb der UI.
- `fastframe-autostart` liest und setzt die plattformeigene Login-Registrierung
  ausschließlich in einem Hintergrundthread. `--start-hidden` wird für Tray-
  Starts verwendet; das macOS-Bundle enthält dafür einen LaunchAgent.
  Unter Windows ist das der Run-Wert `Wireless Stream Deck` unter
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`; das MSI schreibt
  denselben Wert (Property `AUTOSTART`, Standard `1`), sodass es keine
  doppelten Einträge gibt. Nach der Rollenwahl fragt die App einmal, ob sie mit
  dem System starten soll (`autostart_asked` in `settings.json`). Das MSI hat
  bewusst keine sichtbare Checkbox; Administratoren können denselben Wert beim
  Installieren mit `msiexec ... AUTOSTART=0` abschalten.
- Tray (`app/tray.rs`): Schließen (X) versteckt das Fenster, wenn ein Tray
  existiert und `close_to_tray` an ist (Standard); beim ersten Mal erklärt ein
  Dialog das (`tray_hint_shown`). Ohne Tray oder über „Beenden“ im Tray-Menü
  beendet sich die App. Das Menü zeigt eine deaktivierte Statuszeile (Rolle ·
  Geräte online) und bis zu acht Profile als flache Liste (aktives mit ✓), weil
  `fastframe-tray` nur feste `'static`-IDs ohne Untermenüs/Häkchen kennt.
  Neue Freigabe-Anfragen lösen per `notify-rust` (Hintergrundthread) eine
  System-Benachrichtigung aus, wenn ein Tray existiert, das Fenster nicht im
  Vordergrund ist und `permission_notifications` an ist (Standard).
  Bei einem MSI-Upgrade bleibt Autostart aus, wenn der Run-Wert fehlt
  (`RegistrySearch` + `SetProperty AUTOSTART=0`).
- Datei-Drops werden als PNG/JPEG/GIF geprüft, als SHA-256-Dateiname unter
  `assets/` gespeichert und als `AssetReference` an die gewählte Taste
  gebunden. Gleichartiges Bearbeiten ist für Host und User möglich; die
  Client-Rolle erhält nur Deck-Ansicht und Eingabeereignisse.
