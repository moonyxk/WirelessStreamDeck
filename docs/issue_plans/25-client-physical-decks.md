# Plan: Client mit angeschlossenen Stream Decks (#25)

- Issue: [#25](https://github.com/moonyxk/WirelessStreamDeck/issues/25)
- Status: geplant (2026-11-30), Umsetzung offen

## Ziel
Ein Client kann Eingaben von allen angeschlossenen physischen Stream Decks an den Host senden und ein virtuelles Deck weiterhin parallel im GUI nutzen. Ist kein physisches Deck vorhanden, bleibt das virtuelle Deck der sofortige Fallback.

## Entscheidungen (mit Nutzer geklärt)
- **Physische und virtuelle Decks werden parallel unterstützt und in der Client-Ansicht auswählbar**.
- **Das virtuelle Deck bleibt bei fehlendem physischem Deck aktiv**.
- **Alle angeschlossenen unterstützten physischen Stream Decks werden verwaltet**.
- Der Host bleibt die einzige Instanz, die Aktionen ausführt und die autoritative Konfiguration besitzt.

## Fakten aus der Analyse
- `AppRole::Client` startet aktuell direkt mit `Screen::VirtualDeck` und erzeugt immer ein lokales `VirtualDeck` (`crates/wsd-app/src/app.rs:188-202`).
- Das GUI besitzt keine eigene `DeckRegistry`; physische Geräte werden in der `wsd-app`-Headless-Pfadeingabe verwaltet (`crates/wsd-app/src/headless.rs:277-330`, `480-520`).
- `DeckRegistry` erkennt Geräte, bietet Hotplug-Ereignisse und hält mehrere `PhysicalDeck`-Instanzen (`crates/wsd-deck/src/hotplug.rs:1-74`).
- `DeckDeviceDescriptor` enthält Serien-ID, Name, Modell, Layout und Kennzeichen `physical` (`crates/wsd-deck/src/device.rs:7-42`).
- `RealtimePresence.deck_models` und `Message::Hello.deck_models` melden aktuell nur ein virtuelles Modell, das beim Start in `NetworkWorker::new` übergeben wird (`crates/wsd-app/src/network.rs:318-322`).
- `KeyEvent`, `DialEvent` und `TouchEvent` tragen bereits eine `deck_id` und können daher physische sowie virtuelle Geräte unterscheiden (`crates/wsd-net/src/protocol.rs:123-145`).
- Das GUI pollt virtuellen Eingaben und wandelt diese über `forward_deck_event` in Netzwerknachrichten um (`crates/wsd-app/src/app.rs:2889-2894`, `3129-3223`).
- `RenderHint` ist für Client/User vorhanden, aber das GUI aktualisiert damit nur den virtuellen Deck-/Renderstand (`crates/wsd-app/src/app.rs:2191-2223`).
- Die Rollenhilfe beschreibt Client noch als „physisch oder virtuell“ und zeigt sogar virtuelle Deck-Notation in der Rolle (`crates/wsd-app/src/app/shell.rs:650-790`).

## Architektur
```text
DeckRegistry
  +-> PhysicalDeck-IDs/Modelle/Layouts
  +-> DeckHotplugEvent Added/Removed/Unsupported/Failed

GUI Client
  +-> virtuelle Vorschau
  +-> physische Deck-Auswahl/Vorschau
  +-> Key/Dial/Touch an forward_deck_event(deck_id, ...)
  +-> Presence.deck_models + Hello.deck_models aus Registry

Host
  +-> empfängt deck_id
  +-> führt Aktionen aus
  +-> sendet RenderHint / ActionResult

PhysicalDeck
  +-> lokale Config-Seite anhand deck_id
  +-> Renderer-Ausgabe auf Tasten/Touchstrip
```

## Schritte
1. **deck-runtime** – Im GUI-Client eine `DeckRegistry` neben dem bestehenden `VirtualDeck` halten; Discovery-Hotplug alle 1 s im UI-Frame prüfen.
2. **deck-catalog** – Einheitliche Liste lokaler Decks: virtuelle ID, serieller physischer ID, Name, Modell, Layout und `physical`-Status.
3. **presence-models** – Beim Netzwerkstart und nach Hotplug die aktuellen Deck-Modelle in `RealtimePresence` und `Message::Hello.deck_models` aktualisieren; virtuelle Modelle nur einschließen, wenn die virtuelle Ansicht aktiv ist.
4. **client-view** – In der Client-Ansicht eine Deck-Auswahl mit „Virtual“ und allen physischen Geräten ergänzen; ohne physisches Gerät den bestehenden virtuellen Fallback anzeigen.
5. **physical-input** – PhysicalDecks im UI-Takt pollen und über bestehendes `forward_deck_event(deck_id, event)` als `KeyEvent`/`DialEvent`/`TouchEvent` senden.
6. **physical-render** – Für jedes physische Deck Layout, aktive Profil-/Seite und Live-Status mit demselben `Renderer` wie für VirtualDeck rendern; `RenderHint`, Config-Patches, Assets und `ActionResult` aktualisieren betroffene Geräte.
7. **brightness-lifecycle** – Hotplug Add/Remove/Failure protokollieren, entfernte IDs aus Auswahl und Status entfernen und keine Eingaben für fremde/entfernte IDs senden.
8. **host-routing** – Host-Eingabepfad auf physische `deck_id` absichern: bekannte Geräte, Layoutgrenzen und bestehende Berechtigungen unverändert prüfen; keine Ausgabe auf physische Geräte des Hosts bei reiner Client-Rolle.
9. **headless-consistency** – Gemeinsame Deck-Hotplug-/Forwarding-Helfer so weit wie möglich mit der Headless-App wiederverwenden, ohne deren Menü-/Hotplug-Verhalten zu verändern.
10. **i18n** – Labels für Deck-Auswahl, physische Geräte, virtuelle Ansicht, kein Gerät und Hotplugfehler in DE/EN ergänzen; `i18n/de.po` per UTF-8-Editor/Patch pflegen.
11. **docs** – `docs/roles-and-permissions.md`, `docs/protocol.md`, `docs/architecture.md` und `docs/decisions.md` aktualisieren; Wiki-Seite #15 um physische Client-Decks ergänzen.
12. **verify** – Tests für Registry-Hotplug, Fallback, Multi-Deck-ID, Eingabeforwarding, Rendering pro Modell und Remove/Add-Pfade; danach `cargo fmt`, `cargo clippy -- -D warnings`, `cargo test`.

## Abnahme
- Mit einem angeschlossenen physischen Stream Deck erscheint es in der Client-Deckauswahl und meldet Key-/Dial-/TouchEvents mit seiner Serien-ID.
- Mehrere physische Decks funktionieren gleichzeitig und werden über unterschiedliche `deck_id`-Werte getrennt.
- Das virtuelle Deck bleibt nutzbar; bei Trennen aller physischen Geräte wird es weiter angezeigt und sendet Eingaben.
- Das Abstecken eines Geräts beendet Eingaben und entfernt es aus der Auswahl innerhalb eines normalen Refresh-Takts.
- Presence und Hello enthalten alle aktuell verbundenen lokalen Modelle, ohne virtuelle oder entfernte Geräte zu vermischen.
- Tastenbilder, Profil-/Seitenwechsel und Live-Status werden auf physischen Geräten gerendert.
- Eine reine Client-Rolle kann Layouts nicht bearbeiten oder Aktionen ausführen.

## Risiken / Hinweise
- Gleichzeitiger Zugriff auf dasselbe USB-Gerät durch GUI und Headless-Prozess kann HID-Verbindungsfehler verursachen; bestehende Einzellauf-Sperre sollte Deck-Besitz vor oder nach Hotplug prüfen.
- Serien-IDs sind Gerätekennungen und können in Logs/Diagnose-Bundles als personenbezogene Metadaten behandelt werden.
- Rendering muss deck-spezifische Layouts beachten; globale Seitenindizes dürfen nicht still auf inkompatible Raster angewendet werden.
- Das GUI kann HID nur mit einem dedizierten Poll-/Registry-Takt zuverlässig verwalten; Blocking-Polling darf den egui-Frame nicht blockieren.

## Abhängigkeiten
- Baut auf `DeckRegistry`, `PhysicalDeck`, `DeckDeviceDescriptor` und `wsd-net`-Ereignissen mit `deck_id` auf.
- Nach #4, damit physische und virtuelle Eingaben gegen den stabilisierten Transport-Trait laufen.
- Vor #9, damit Multi-Host pro physischem oder virtuellem Deck eine eindeutige Deck-ID für seine Switch-Taste verwenden kann.
- Berührt #23, sofern Live-Präsenz zur Geräteanzeige erweitert wird.
- NPM-, Plugin- und Web-Protokollpfade benötigen keine neue Paket-/Versionsänderung.
