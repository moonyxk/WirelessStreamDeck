# Aktionen

Ziel ist eine **möglichst große Auswahl** an Tastenbelegungen. Alle Aktionen laufen auf dem **Host**. 🔒 = sensibel, braucht eine Freigabe für Remote-Geräte (siehe [roles-and-permissions.md](./roles-and-permissions.md)).

## Basis (M5)
| Aktion | Optionen | Umsetzung |
|---|---|---|
| Hotkey | Tastenkombination, Halten bei gedrückter Taste | `enigo` |
| Text tippen | Text, Verzögerung pro Zeichen, Enter danach | `enigo` |
| URL öffnen | URL, Browser | `open` |
| Programm/Datei/Skript 🔒 | Pfad, Argumente, Arbeitsverzeichnis | `std::process` |
| Shell-Befehl 🔒 | Befehl, Shell (cmd/pwsh/sh/bash), Ausgabe anzeigen | `std::process` |
| HTTP/Webhook 🔒 | Methode, URL, Header, Body, Ergebnis anzeigen | `reqwest` |
| Medien | Play/Pause, Weiter, Zurück, Stopp, Lautstärke ±, Mute | globale `enigo`-Media-Keys; kein eigener Player |
| Multi-Action | Liste von Aktionen + Delays, abbrechbar, im Editor je Schritt bearbeitbar | intern |
| Ordner/Seite | Seite öffnen, Zurück, Startseite | intern |
| Profil wechseln | Zielprofil (pro Deck) | intern |
| Toggle | 2 Zustände, je eigene Aktion und eigenes Aussehen | intern |
| System 🔒 | Sperren, Abmelden, Sleep, Neustart, Herunterfahren | plattformspezifisch |
| System | Audio-Ausgabegerät wechseln, App-Lautstärke, Mikro-Mute, Fenster fokussieren/minimieren, Deck-Helligkeit | plattformspezifisch |
| Anzeige | Uhrzeit/Datum, Stoppuhr, Timer und Zähler | intern (Live-Status, hostlokaler Laufzeitstand) |

Plugin- und Integrationsaktionen werden in separaten Workern als verzögerte
Schritte ausgeführt. Deshalb sind sie nicht innerhalb einer Multi-Action
erlaubt, auch nicht verschachtelt. UI, Konfigurationsprüfung und Executor lehnen
eine solche Multi-Action vor dem ersten Schritt ab. Die Aktionen bleiben als
eigenständige Top-Level-Aktionen gültig und müssen dafür getrennt ausgelöst
werden.

## Integrationen (M6)
| Integration | Aktionen | Status auf der Taste |
|---|---|---|
| **OBS** (obs-websocket v5, `obws`) | Szene wechseln, Quelle ein/aus, Mute, Lautstärke (Drehregler), Stream/Aufnahme/Replay-Buffer start/stopp, Replay speichern, Studio-Modus, Screenshot | aktive Szene, Live/REC-Anzeige, Mute |
| **Spotify** (Web API, OAuth PKCE) | Play/Pause, Weiter/Zurück, Like, Lautstärke, Playlist starten, Shuffle/Repeat | Cover + Titel |
| **Twitch** (Helix + EventSub) | Marker, Clip, Werbung, Chat-Nachricht, Titel/Kategorie ändern, Slow/Emote/Sub-only-Modus | Live-Status, Zuschauerzahl |
| **Discord** (lokale RPC) | Mute, Deafen, Voice-Kanal betreten/verlassen, Push-to-Talk | Mute/Deafen-Status |

Developer-App-IDs (Spotify, Twitch, Discord) kommen aus Build-Variablen bzw. lassen sich in den Einstellungen eintragen. Die Tokens werden nur beim Host gespeichert.

## Plugin-System (M7)
- Plugins sind **WASM-Komponenten** (`wasmtime`, WIT-Schnittstelle
  `wsd:plugin`) mit `plugin.toml`, Aktionen und einem JSON-Schema pro Aktion.
- M7 akzeptiert aus Sicherheitsgründen keine Host-Capabilities. Netzwerk-,
  Prozess-, Dateisystem- und Eingabezugriffe werden im Manifest und durch den
  leeren WASI-Kontext verweigert.
- Die GUI validiert und installiert ein Plugin-Verzeichnis atomar; danach
  erscheinen seine Aktionen und Schemata im Editor. Der eigentliche
  JSON-Editor bleibt bewusst direkt und prüft gültiges JSON.
- Installation und Ausführung sind nur beim Host möglich. Plugin-Aktionen sind
  immer 🔒.
- Freigegebene User erhalten vom Host nur ein serialisierbares Katalog-DTO mit
  Plugin-/Aktionsnamen, Version, Capabilities und Settings-Schema. Dadurch
  funktionieren Plugin-Auswahl und schemabasierte Felder auch in einem
  Remote-Editor, ohne Manifest-, Storage- oder Grant-Interna zu übertragen.
  Der dynamische Options-Cache bindet Ergebnisse an Ziel, Schema und aktuelle
  Einstellungen; alte Antworten werden nach Zielwechsel oder Plugin-Reload
  verworfen.
- Vollständige API, Grenzen und das ausführbare Beispiel stehen in
  [plugin-api.md](./plugin-api.md).

## Umsetzung M6

Integrations-Aktionen werden vom Host nach dem normalen Action-/M4-Gate in den
separaten `IntegrationWorker` geschickt. Ein `ActionResult` wird erst nach dem
Provider-Ergebnis gesendet; Statusänderungen gehen als `RenderHint` an alle
Clients.

`IntegrationOperation.name` verwendet folgende feste Werte:

| Integration | Operationen |
|---|---|
| OBS | `set_scene`, `source_enabled`, `mute`, `volume_db`, `toggle_stream`, `toggle_recording`, `toggle_replay`, `save_replay`, `toggle_studio`, `screenshot`, `status` |
| Spotify | `play_pause`, `next`, `previous`, `toggle_like`, `volume`, `playlist`, `shuffle`, `repeat`, `status` |
| Twitch | `marker`, `clip`, `ad`, `chat`, `title`, `category`, `slow_mode`, `emote_only`, `subscriber_only`, `status` |
| Discord | `toggle_mute`, `toggle_deafen`, `join_voice`, `leave_voice`, `push_to_talk`, `status` |

Parameter (`scene`, `source`, `input`, `db`, `percent`, `uri`, `message`,
`title`, `game_id`, `channel_id`, `seconds`, `enabled`, `path` usw.) werden über
typisierte Felder gepflegt. Operationen stehen als Auswahl bereit. OBS-Szenen,
Quellen und Eingänge, Spotify-Playlists und Geräte, Twitch-Kategorien sowie
Discord-Sprachkanäle werden vom Host geladen. Lädt eine Liste nicht (nicht
verbunden, Fehler), bleibt die manuelle ID-/Namenseingabe verfügbar. Der
JSON-Editor bleibt unter **Erweitert** erhalten. Unbekannte Operationen und
fehlende/ungeeignete Parameter werden vor einem Provider-Aufruf abgelehnt.

Die Tabelle lebt in `wsd-actions::integrations::schema`; die Antwortliste wird
30 Sekunden im Worker zwischengespeichert. Bei User-Geräten gehen
`OptionsRequest`/`OptionsResponse` an den Host. Nur freigegebene User/Admins
dürfen fragen, nicht Clients; pro Gerät gelten höchstens fünf Anfragen pro
Sekunde, die Antwort enthält ausschließlich Werte und Anzeigenamen, nie Tokens.

Spotify und Twitch verwenden Authorization Code + PKCE und einen lokalen
Loopback-Callback (`127.0.0.1`), validieren `state` und erneuern abgelaufene
Tokens automatisch. Twitch-Status nutzt Helix und außerdem ein
EventSub-WebSocket mit `session_welcome`/Reconnect-Handling und Stream-Online-
bzw. Offline-Benachrichtigungen. OBS nutzt obs-websocket v5 über `obws`.
Discord nutzt die lokale RPC-IPC mit Handshake/AUTHORIZE/AUTHENTICATE sowie
`SET_VOICE_SETTINGS`, `SELECT_VOICE_CHANNEL` und den Status-Kommandos.

`integrations.key` (32 zufällige Bytes, private Dateirechte) verschlüsselt
`integrations.vault` mit XChaCha20-Poly1305. Datei, Key und alle Access-,
Refresh- und OBS/Discord-Secrets verbleiben beim Host. Sie werden weder in
`config.json` noch in Realtime-Broadcasts serialisiert.

### Gespeicherte Integrationen und Auto-Connect (#17)

- Der Vault ist die einzige Quelle für Integrationsdaten: OBS speichert
  **Host, Port und Passwort** zusammen (`ObsCredentials`), Spotify/Twitch/Discord
  ihre Tokens. `settings.json` enthält keine OBS-Daten mehr.
- Migration: Ältere Versionen schrieben `obs_host`/`obs_port` in
  `settings.json`. Beim Start eines Hosts werden sie einmal in den Vault
  übernommen (nur wenn dort noch kein OBS-Eintrag liegt und die Werte nicht
  den alten Defaults `127.0.0.1:4455` entsprechen) und `settings.json` wird ohne
  sie neu geschrieben.
- `IntegrationWorker::saved()` liefert pro Provider „gespeichert ja/nein“ und
  den OBS-Endpunkt samt `has_password`, nie Passwörter oder Tokens.
- Integrationsseite: gespeichertes OBS-Passwort erscheint als „Gespeichert ••••“
  mit „Ändern“/„Entfernen“. Ein leeres Passwortfeld beim Verbinden verwendet
  das gespeicherte Passwort. „Trennen und vergessen“ löscht den Vault-Eintrag
  (Twitch beendet zusätzlich EventSub).
- Auto-Connect: Beim Start von Host (GUI und Headless) verbindet der Worker
  jeden gespeicherten Provider, dessen Schalter „Beim Start automatisch
  verbinden“ an ist (`settings.integrations.auto_connect`, Schlüssel
  `obs`/`spotify`/`twitch`/`discord`, fehlend = an).
  - OBS: Verbindungstest mit den gespeicherten Daten. Ist OBS nicht erreichbar,
    zeigt die Karte „Wartet auf OBS“ und der Worker versucht es leise erneut
    (10 s, 20 s, 40 s, dann alle 60 s). Andere Fehler (z. B. falsches Passwort)
    beenden die Versuche.
  - Spotify/Twitch/Discord: abgelaufene Tokens werden erneuert, kein Browser.
    Schlägt das fehl, zeigt die Karte „Neu anmelden“ statt endlos zu versuchen.
- Die künftige Rolle „Lokal“ (#7) nutzt denselben Startpfad
  (`headless::start_integration_worker`).

Der automatisierte Test nutzt lokale Mock-HTTP-/Frame-Antworten. Die finale
Live-Abnahme pro Integration (OBS-Instanz, Spotify-/Twitch-Konto und Discord-
RPC-Client) erfordert die Entwickler-App-IDs und Konten des Projektinhabers.

## Vollständiger Aktionseditor

Der GUI-Editor bildet alle `Action`-Varianten ab, einschließlich Seite öffnen,
Profil wechseln, Toggle, System-, Anzeige- und Plugin-Aktionen. URL-Browser,
Shell-Auswahl, HTTP-Header, Multi-Schritte samt Delay und mehrstufige
Verschachtelungen sind direkt editierbar.

Toggle-Tasten erhalten zwei voreingestellte Zustände; Name, Darstellung,
Farbe, Icon, Live-Status und Aktion jedes Zustands sind separat konfigurierbar.
Bei Stream-Deck-+-Seiten können Drehregler links/rechts/drücken sowie
Touchstrip-Segmente, Tap und beide Wischrichtungen bearbeitet und im virtuellen
Deck ausgelöst werden.

Anzeige-Aktionen erzeugen hostlokale Laufzeitstände:
`ToggleStopwatch`/`ResetStopwatch`, `StartTimer`/`ToggleTimer`/`ResetTimer`
sowie `AdjustCounter`/`ResetCounter`. Die zustandsabhängige Darstellung wird
sekündlich aktualisiert. Uhr und Datum bleiben die Tokens `clock` und `date`.

## Tasten-Darstellung
- Hintergrund: Farbe, eigenes Bild (PNG/JPG), **animiertes GIF** (Frames werden auf dem Gerät abgespielt, das das Deck hat), Lucide-Icon (mit Farbe)
- Titel: Text, Position (oben/mitte/unten), Größe, Farbe, Umriss
- Zustände: Toggle-Zustand, Fehler/OK-Feedback (kurz ✓/✗), Live-Status-Overlay
- Bilder werden beim Speichern auf die Zielgröße skaliert und per SHA-256 dedupliziert.

`wsd-deck` rendert dafür statische Bilder und GIF-Frames einheitlich in RGBA.
Titel und Status-Overlays verwenden die gebündelte Inter-Schrift aus
`fastframe-fonts`; Lucide-Icons kommen ausschließlich aus dem gemeinsamen,
lizenzierten Satz von `fastframe-icons` (unbekannte Namen führen explizit zu
einem Fehler). Die Animation wird mit ihren Frame-Delays und der GIF-Loopzahl
gecacht und erst beim Tick des Zielgeräts auf das Deck übertragen.

## Umsetzung M5

`wsd-actions` führt alle Aktionen in einem eigenen Host-Thread aus; egui, HID
und Realtime bleiben dabei responsiv. Eingaben, Ergebnisse und
Abbruchsignale laufen über typisierte Kanäle. Shell-/System-Prozesse haben ein
30-Sekunden-Limit, HTTP 30 s und 8 KiB Ergebnistext. Multi-Aktionen schlafen in
25-ms-Schritten und können über **Cancel action** zwischen den Schritten
abgebrochen werden.

- Hotkeys und Texte werden mit `enigo` erzeugt; Halte-Hotkeys werden beim
  Key-Up explizit freigegeben. Die Media-Tasten verwenden dieselbe Key-API.
- URL und Programme öffnen über `open` bzw. `std::process::Command`, ohne
  Shell-Interpolation. Browser-, Pfad- und Arbeitsverzeichniswerte bleiben
  getrennte Argumente.
- Shell-Ausgabe und HTTP-Antwort werden begrenzt und als `ActionResult`
  verschlüsselt an das auslösende Gerät zurückgeschickt.
- Seitennavigation, Profilwechsel, Toggle-Zustand und Deck-Helligkeit werden
  als Host-Effekte angewendet. Der Host sendet danach `RenderHint`, damit
  Clients dasselbe Ziel und den letzten Status zeigen.
- `KeyAppearance.live_status` versteht `clock`/`{clock}` und
  `date`/`{date}` und wird einmal pro Sekunde aktualisiert.
- Drehregler verwenden links/rechts/drücken aus `Dial`; Touchstrip-Taps und
  Wischrichtungen werden aus `Touchstrip` aufgelöst und mit demselben
  Renderer auf das physische oder virtuelle LCD-Strip geschrieben.

Automatisiert geprüft werden Action-Routing, Hotkey-Parser, Halten/Freigeben,
Multi-/Abbruch, HTTP mit lokalem Server, Toggle/Page/Profile/Brightness,
Display-Laufzeit, Editor-Abdeckung aller Varianten, Touchstrip-Komposition,
Uhr/Datum sowie der M4-Gate vor der Ausführung.
Folgende echte Desktop-Effekte bleiben manuelle Abnahme pro Betriebssystem:

| Prüfung | Windows | Linux | macOS |
|---|---|---|---|
| Hotkey/Text/Medien | Enigo, aktiver Desktop | Enigo/X11 oder unterstützter Display-Helper | Accessibility-Zugriff für Wireless Stream Deck |
| System Lock/Sleep/Reboot | `rundll32`/`shutdown` | `loginctl`/`systemctl` | `pmset`/Apple Events |
| Audio-Gerät/-Lautstärke | `Set-AudioDevice`/`Set-ApplicationVolume` PowerShell-Module | `wpctl` und `pactl` | `SwitchAudioSource` und AppleScript |
| Fokus/Minimieren | PowerShell `WScript.Shell` | `wmctrl` und `xdotool` | AppleScript |

Fehlende Host-Helfer werden als `ActionResult`-Fehler mit genauer Ursache
gemeldet; sie werden nicht als Erfolg dargestellt.
