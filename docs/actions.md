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
| Medien | Play/Pause, Weiter, Zurück, Stopp, Lautstärke ±, Mute | Media-Keys / `fastframe-now-playing` |
| Multi-Action | Liste von Aktionen + Delays, abbrechbar | intern |
| Ordner/Seite | Seite öffnen, Zurück, Startseite | intern |
| Profil wechseln | Zielprofil (pro Deck) | intern |
| Toggle | 2 Zustände, je eigene Aktion und eigenes Aussehen | intern |
| System 🔒 | Sperren, Abmelden, Sleep, Neustart, Herunterfahren | plattformspezifisch |
| System | Audio-Ausgabegerät wechseln, App-Lautstärke, Mikro-Mute, Fenster fokussieren/minimieren, Deck-Helligkeit | plattformspezifisch |
| Anzeige | Uhrzeit/Datum, Timer/Stoppuhr, Zähler | intern (Live-Status) |

## Integrationen (M6)
| Integration | Aktionen | Status auf der Taste |
|---|---|---|
| **OBS** (obs-websocket v5, `obws`) | Szene wechseln, Quelle ein/aus, Mute, Lautstärke (Drehregler), Stream/Aufnahme/Replay-Buffer start/stopp, Replay speichern, Studio-Modus, Screenshot | aktive Szene, Live/REC-Anzeige, Mute |
| **Spotify** (Web API, OAuth PKCE) | Play/Pause, Weiter/Zurück, Like, Lautstärke, Playlist starten, Shuffle/Repeat | Cover + Titel |
| **Twitch** (Helix + EventSub) | Marker, Clip, Werbung, Chat-Nachricht, Titel/Kategorie ändern, Slow/Emote/Sub-only-Modus | Live-Status, Zuschauerzahl |
| **Discord** (lokale RPC) | Mute, Deafen, Voice-Kanal betreten/verlassen, Push-to-Talk | Mute/Deafen-Status |

Developer-App-IDs (Spotify, Twitch, Discord) kommen aus Build-Variablen bzw. lassen sich in den Einstellungen eintragen. Die Tokens werden nur beim Host gespeichert.

## Plugin-System (M7)
- Plugins sind **WASM-Komponenten** (`wasmtime`, WIT-Schnittstelle `wsd:plugin`) mit `plugin.toml` (Name, Version, Capabilities: `net`, `process`, `fs-read:<pfad>`, `input`).
- Ein Plugin kann Aktionen (mit Einstellungsformular als JSON-Schema → egui-Formular) und Live-Status bereitstellen.
- Installation nur am Host. Plugin-Aktionen sind immer 🔒.
- Die API wird in `docs/plugin-api.md` dokumentiert (entsteht in M7).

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
