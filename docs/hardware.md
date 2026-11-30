# Hardware

## Unterstützte Geräte
| Modell | Tasten | Extras |
|---|---|---|
| Stream Deck Original / MK.2 | 15 (5×3) | – |
| Stream Deck Mini | 6 (3×2) | – |
| Stream Deck XL | 32 (8×4) | – |
| Stream Deck Neo | 8 (4×2) | 2 Touch-Tasten + Info-Display |
| Stream Deck + | 8 (4×2) | 4 Drehregler (drehen/drücken) + Touchstrip |

Die Umsetzung erfolgt über die Crate `elgato-streamdeck` 0.14.0 und
`hidapi` 2.6.7. Bildgrößen, Formate und Rotation kommen aus dem Treiber und
werden nicht hart kodiert. Die Linux-Regel enthält die vom Treiber
unterstützten Elgato-Produkt-IDs und gilt für USB- sowie hidraw-Knoten.

`wsd-deck` liest Eingaben über `DeviceStateReader` in einem eigenen
I/O-Pfad und übersetzt die Rohzustände in langlebige Tasten-, Drehregler- und
Touch-Ereignisse. Der gleiche `DeckDevice`-Vertrag wird vom virtuellen Deck
implementiert, sodass Editor und Tests ohne USB-Hardware laufen.

## Stream Deck +
- **Drehregler** (frei belegbar): je eine Aktion für *links drehen*, *rechts drehen*, *drücken*. Vorlagen: Lautstärke (System/App), Scrollen, Hotkey links/rechts, OBS-Quellen-Lautstärke.
- **Touchstrip**: pro Regler ein Segment mit Icon, Titel und Wert/Balken. Tippen = Aktion, Wischen = Seite wechseln.

M5 rendert den gesamten Touchstrip als zusammengesetzten RGBA-Frame aus den
Segment-Appearances. Der Host löst Tap per relativer X-Position und Swipe
links/rechts in die dazugehörige Aktion auf; Drehregler-Rotation und Druck
werden als eigene Eingaben mit derselben Berechtigungsprüfung wie Tasten
behandelt.

## Virtuelles Deck
- In der GUI als Panel, wählbares Modell-Layout
- Funktioniert in jeder Rolle: Host (lokal testen), User (Remote-Auslösen), Client (Deck-Ersatz)
- Die Taste setzt `KeyDown`/`KeyUp` auf dem `VirtualDeck`; Drehregler und
  Touchstrip erzeugen ebenfalls echte `DeckEvent`-Werte. Bilder, GIF-Frames,
  Text und Lucide-Icons werden mit demselben RGBA-Renderer wie beim
  physischen Deck gezeichnet.

## Terminal-Client (Linux ohne GUI, Windows, macOS)

```bash
npx wireless-stream-deck tui
# oder mit bereits bekanntem Host-Code:
npx wireless-stream-deck tui --pair-code 123456
```

Das npm-Hauptpaket lädt nur das zum System passende optionale Plattformpaket.
Die Linux-Binaries sind statisch für musl gebaut, enthalten keinen
GUI-/GTK-/AppIndicator-Pfad und laufen als reines virtuelles Terminal-Deck ohne
HID. `hidapi` braucht für Linux-Hardware sonst libudev und wäre damit nicht
plattformunabhängig; x64/ARM64 für Windows und macOS werden mit `hardware`
gebaut. Außerdem bleibt der lokale Linux-Build `tui,hardware` für Systeme mit
libudev verfügbar.

Die TUI ist ausschließlich ein **Client**:

- 6-stelliger Pairing-Code als Terminalformular, Fehler und Wartezustand
- Deck-Raster aus dem in `settings.json` gespeicherten `virtual_model`
- Titel, Farbe und Live-Status jeder Taste, abgerundete Pink/Violett-Rahmen
- Pfeiltasten wählen, Enter/Leertaste oder Maus drücken; `1`–`9`/`0` drücken
  die ersten zehn Tasten direkt
- `ActionResult` erscheint unmittelbar mit Erfolgs-/Fehlerstatus; `RenderHint`
  wechselt Profil und Seite
- `l` wechselt zwischen Deck und lokalem Log; `q`, Escape oder Strg+C beendet
- Wenn das Binary mit `hardware` gebaut ist, wird ein angeschlossenes physisches
  Deck parallel erkannt, gerendert und als Eingabegerät weitergeleitet

Bis #9 umgesetzt ist, verwaltet die TUI genau einen Raum/Host wie der
bestehende Desktop-Client.

```bash
cargo build --release -p wsd-app \
  --no-default-features --features tui,hardware
```

Ohne das Feature `hardware` läuft weiterhin das virtuelle TUI-Raster ohne HID.

## Headless-Client (z. B. Raspberry Pi ohne Bildschirm)
- Start: `wireless-stream-deck --headless` oder automatisch, wenn kein Display gefunden wird (Linux: weder `DISPLAY` noch `WAYLAND_DISPLAY` gesetzt)
- systemd-Dienst `wireless-stream-deck.service` (im Pi-.deb enthalten, läuft als eigener Benutzer `wsd`, Gruppe `plugdev`)
- Diagnose eines angeschlossenen physischen Decks:
  `wireless-stream-deck --deck-test --deck-test-seconds 10`.
  Der Befehl rendert pro Taste Bild/Text/Icon, protokolliert Tasten-, Drehregler-
  und Touch-Eingaben und leert die Testseite danach wieder.
- **Ablauf auf dem Deck:**
  1. Kein Deck gefunden → wartet (Hotplug).
  2. Deck gefunden, nicht gepairt → Tasten zeigen **„Pairing“** und einen
     Ziffernblock (`0`–`9`, `<`, `OK`, `>`). Der 6-stellige Code vom Host wird
     **direkt auf dem Deck eingegeben**. Bei Decks mit wenig Tasten wird der
     Ziffernblock mit `>` auf mehrere Seiten verteilt.
  3. Verbindet sich → Animation, dann das Layout vom Host.
  4. Verbindung verloren → Statusseite und Reconnect mit Backoff.
- **Systemmenü** über langen Druck (3 s) auf die Taste oben links: Status,
  Helligkeit und Kopplung zurücksetzen; Restart wird über den systemd-Dienst
  ausgeführt.
- Alternativ kann `--pair-code 123456` den Code ohne Tastatur übernehmen.
  Nicht-geheime API-/Supabase-Endpunkte liegen in `settings.json`; das
  entschlüsselte Raum-Material wird nur privat in `room.json` gespeichert.

## Linux-Zugriffsrechte
udev-Regel `packaging/linux/70-streamdeck.rules` (Vendor `0fd9`, `MODE="0660", GROUP="plugdev", TAG+="uaccess"`). Sie wird mit allen Linux-Paketen installiert. Für AppImage und tar.gz gibt es eine Anleitung in [build-and-release.md](./build-and-release.md).
