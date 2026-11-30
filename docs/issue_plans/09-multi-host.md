# Plan: Ein Client mit mehreren Hosts (#9)

- Issue: [#9](https://github.com/moonyxk/WirelessStreamDeck/issues/9)
- Status: geplant (2026-11-30), Umsetzung offen

## Ziel
Ein Client ist mit mehreren Hosts gekoppelt und wechselt per Taste zwischen ihnen.

## Entscheidungen (mit Nutzer geklärt)
- Maximal **3 Hosts**; der System-Admin (F8, Debug-Fenster) kann das Limit ändern.
- **Alle Hosts gleichzeitig verbunden**; der Switch wechselt nur Anzeige und Eingabeziel.
- **Host-Switch-Taste frei wählbar** am Client.
  - Bei nur einem Host gibt es keine Switch-Taste.
  - Ab zwei Hosts braucht ein **Hardware-Deck** zwingend eine Switch-Taste; bis eine gewählt ist, ist das Deck **gesperrt**.
  - Beim **virtuellen Deck** ist der Switch ein **zusätzlicher Knopf** außerhalb des Rasters.

## Fakten aus der Analyse
- Client hat genau einen Raum: `NetworkWorker { room: Option<RoomMaterial>, session: Option<SessionHandle> }` (`crates/wsd-app/src/network.rs:41-50`), Datei `room.json` (`settings.rs:195`).
- Client speichert eine lokale `config.json`-Kopie; Assets nach SHA-256 unter `assets/`.
- Debug-Fenster hat Tabs `Logs`, `Info`, `Actions`, `Admin` (`crates/wsd-app/src/app/debug_window.rs:57-75`).

## Architektur
```
rooms.json            [{ room_id, name, color, transport (#4), material }]  max = settings.max_hosts
rooms/<room_id>/      config.json + Asset-Index je Host
NetworkWorker         HashMap<RoomId, Session>; Events tragen room_id
ActiveHost            room_id, dessen Config gerendert wird und der KeyEvents bekommt
HostSwitch            pro Deck (Seriennummer bzw. "virtual"): Option<KeyIndex>
```

## Schritte
1. **storage** – `rooms.json` + Migration aus `room.json` (einmalig, alte Datei nach `room.json.bak`). Config/Assets pro Raum trennen.
2. **multi-session** – `NetworkWorker` verwaltet n Sessions; `NetworkUpdate` bekommt `room_id`. Reconnect je Session unabhängig.
3. **limit** – `AppSettings.max_hosts` (Default 3). Änderbar nur im Debug-Fenster › Admin (System-Admin). Pairing weiterer Hosts wird ab Limit abgelehnt („Maximal N Hosts“).
4. **ui-connections** – Verbindungsseite: Liste der Hosts (Name, Status, Entfernen), „Host hinzufügen“ (Pairing-Code), aktiven Host wählen.
5. **switch-key** – Einstellung pro Deck: „Host-Switch-Taste“ wählen (Editor-Raster am Client, nur lokal gespeichert). Die Taste überdeckt die Host-Belegung an dieser Position und zeigt Name/Farbe des aktiven Hosts + Online-Punkt. Drücken → nächster Host; langes Drücken → Host-Liste auf den Tasten (Vorschlag).
6. **lock** – Hardware-Deck mit ≥ 2 Hosts und ohne Switch-Taste: Deck zeigt „Switch-Taste wählen: Taste drücken“; die nächste gedrückte Taste wird gespeichert (funktioniert auch headless). Bis dahin keine `KeyEvent`s an Hosts.
7. **virtual** – Virtuelles Deck: Knopf „Host wechseln“ neben dem Raster, nur ab 2 Hosts sichtbar.
8. **events** – `ActionResult`/`PermissionRequired` inaktiver Hosts sammeln und beim Wechsel bzw. als Hinweis anzeigen.
9. **headless** – Deck-Menü: Host hinzufügen/entfernen, Switch-Taste festlegen.
10. **docs** – `docs/roles-and-permissions.md`, `docs/hardware.md`, Wiki (#15).
11. **verify** – Tests: Migration `room.json` → `rooms.json`, Limit, Sperre ohne Switch-Taste, Eingaben gehen nur an aktiven Host, Overlay der Switch-Taste. Manuell: 1 Pi-Client, 2 Hosts.

## Abnahme
- Pi mit Deck gekoppelt mit 2 Hosts; Switch-Taste wechselt Layout und Ziel; ohne Switch-Taste ist das Deck gesperrt.

## Risiken / Hinweise
- Die vom Client überdeckte Taste sieht der Host im Editor nicht → Vorschlag: Presence enthält `reserved_keys`, Editor zeigt Hinweis.
- Mehr gleichzeitige Realtime-Verbindungen pro Client (Supabase-Limits beachten).

## Abhängigkeiten
- Nach #4 (Transport pro Host-Eintrag) und #25 (Deck-IDs für physische und virtuelle Geräte).
- #3 (TUI) und #14/#19 (Web-Client) übernehmen später die Host-Liste.
