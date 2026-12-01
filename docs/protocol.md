# Protokoll

## Transport
- **Supabase Realtime** (Phoenix-Channels über `wss://<project>.supabase.co/realtime/v1/websocket?apikey=<anon>&vsn=1.0.0`)
- Ein Kanal pro Raum: `room:<room_id>` (Konfiguration: `broadcast.self = false`, `presence.key = <device_id>`)
- Heartbeat alle 25 s, Reconnect mit exponentiellem Backoff (1 s … 30 s)
- **Presence-Payload** (unverschlüsselt, nur Metadaten): `{ device_id, role, deck_model?, app_version }`

## Umschlag (Envelope)
Jede Broadcast-Nachricht (Event `msg`) hat diese Form:
```json
{ "v": 1, "from": "<device_id>", "to": "<device_id>|*", "seq": 42, "nonce": "<24 B base64>", "ct": "<base64 ciphertext>", "sig": "<ed25519 base64>" }
```
- `ct` = XChaCha20-Poly1305 über die serialisierte `Message`, mit dem Raumschlüssel. `from`, `to` und `seq` laufen als Associated Data mit.
- `sig` = Ed25519-Signatur des Absenders über `v|from|to|seq|nonce|ct`
- Ein Empfänger akzeptiert nur `to == eigene Geräte-ID` oder Broadcast (`*`).
  Der `from`-Wert muss zur verifizierenden Ed25519-ID passen; unbekannte
  Absender werden vor der Entschlüsselung verworfen.
- `seq` steigt pro Absender monoton. Empfänger verwerfen Wiederholungen (Replay-Schutz).
- Größenlimit pro verschlüsseltem Umschlag: 64 KiB. Größere Nutzdaten werden
  in 24-KiB-Rohdaten-Chunks verschickt. Nach Base64, XChaCha20-Poly1305 und
  Phoenix-Framing bleibt jeder Umschlag unter der Grenze.

## Nachrichten (`Message`-Enum)
### Verbindung
| Nachricht | Richtung | Inhalt |
|---|---|---|
| `Hello` | alle → Host | Rolle, Gerätename, Deck-Modell(e), Public Key, App-Version |
| `Welcome` | Host → Gerät | Zugewiesene Rechte/Stufe, Config-Revision |
| `Reject` | Host → Gerät | Grund (zweiter Host, gesperrt, falsche Version …) |
| `Kick` | Host → Gerät | – |
| `PluginCatalog` | Host → User | Plugin-/Aktions-IDs, Namen, Version, Capabilities und JSON-Schemata für den Editor |

### Konfiguration
| Nachricht | Richtung | Inhalt |
|---|---|---|
| `ConfigSnapshotRequest` | Gerät → Host | – |
| `ConfigSnapshot` | Host → Gerät | Komplette Config; große Snapshots als `ConfigSnapshotChunk` |
| `ConfigPatch` | User/Host → alle | Liste von Änderungen mit `Rev` (LWW) |
| `AssetRequest` / `AssetChunk` | ↔ | Bilder/GIFs nach SHA-256, 24-KiB-Chunks |
| `RenderHint` | Host → Client | Aktive Seite/Profil pro Deck, Live-Status (Toggle, Uhrzeit, OBS-Status …) |

Tasten und Drehregler in Seiten verwenden JSON-Objektschlüssel mit
Dezimalindizes von `0` bis `255`; dies gilt auch innerhalb von Snapshots und
Patches.

### Eingaben
| Nachricht | Richtung | Inhalt |
|---|---|---|
| `KeyEvent` | Client/User → Host | Deck-ID, Taste, `down`/`up`, Zeitstempel |
| `DialEvent` | Client → Host | Deck-ID, Regler, `rotate(delta)` / `press` / `release` |
| `TouchEvent` | Client → Host | Deck-ID, `tap(x,y)` / `long` / `swipe(from,to)` |
| `ActionResult` | Host → Absender | ok/fehler, kurzer Text (Anzeige z. B. als ✓/✗ auf der Taste) |

### Rechte
`PermissionRequest`, `PermissionDecision` (Admin → Host), `PermissionGranted`, `PermissionDenied`, `PermissionExpired`, `PermissionRevoked`, `AclUpdate` (Liste von `AclEntry`), `SetAdmin`.
`AclUpdate` trägt strukturierte Einträge mit Host-Ed25519-Signatur; die
Broadcast-Signatur allein reicht dafür nicht, da die ACL auch im lokalen
Config-Blob persistiert wird.

### Auswahllisten (#18)
| Nachricht | Richtung | Inhalt |
|---|---|---|
| `OptionsRequest` | User → Host | `request_id`, `target`, `settings`, `query` |
| `OptionsResponse` | Host → Absender | `request_id`, `choices` (Liste aus `{ value, label }`), `error` |

Damit bekommt der Editor eines User-Geräts echte Listen vom Host, z. B. die
OBS-Szenen. `target` ist eines von:

```json
{ "type": "integration", "source": { "type": "obs_scenes" } }
{ "type": "plugin", "plugin_id": "…", "action_id": "…", "field": "…" }
```

- `source.type`: `obs_scenes`, `obs_inputs`, `obs_sources` (Szenen und Inputs),
  `obs_scene_items` (mit `scene_field`: Name des Eintrags in `settings`, der die
  Szene nennt), `spotify_playlists`, `spotify_devices`, `twitch_categories`
  (Suche über `query`, leer = meistgesehene Kategorien), `discord_voice_channels`.
- `settings`: die aktuellen Parameter bzw. Plugin-Einstellungen als JSON-Wert,
  `query`: Suchtext (leer = ganze Liste).
- Die Antwort enthält entweder `choices` oder `error`. Sie trägt höchstens
  200 Einträge und 24 KiB (`limit_choices`), damit sie in einen Umschlag passt.
- Nur freigegebene Geräte mit Rolle `User` (einschließlich Admins) dürfen
  anfragen; Clients werden abgewiesen. Host und Headless-Host begrenzen jede
  Geräte-ID auf fünf Anfragen pro Sekunde. Provider-Listen werden 30 Sekunden
  im Host gecacht. `settings` wird nur zur Abhängigkeit einer Liste verwendet
  (z. B. die Szene), in Antworten stehen ausschließlich IDs/Namen.
- Dynamische Plugin-Listen (`OptionsTarget::Plugin`) werden beim Host als
  `options(action_id, field, settings_json, query)` in der WIT-0.2-Komponente
  aufgerufen. Vorher muss Plugin und Aktion lokal installiert bzw. bereits in
  der Host-Konfiguration vorhanden sein, und das Feld muss im Schema mit
  `"x-wsd-options": "dynamic"` markiert sein. Der Host bildet aus genau den
  angefragten `settings` denselben `plugin:sha256:…`-Scope wie für die
  Ausführung. Nur permanente oder zeitlich begrenzte Grants erlauben den
  Worker-Aufruf; fehlende/abgelaufene Freigaben liefern einen Fehler und
  erzeugen höchstens einen normalen Rechte-Dialog. Einmal-Freigaben werden
  dafür nicht verbraucht. GUI- und Headless-Host verwenden denselben
  Resultatpfad;
  WIT-0.1-Komponenten melden dafür „requires wsd:plugin@0.2.0“.
  Statische Plugin-Enums funktionieren weiterhin als Auswahlfelder.
- Der Host schickt den Plugin-Katalog direkt nach `Welcome` und nach jedem
  Plugin-Reload ausschließlich an freigegebene User/Admins, niemals an
  Clients. Die Übertragung enthält weder Storage-Inhalte noch Grants oder
  Host-Dateipfade. Große Kataloge werden wie Config-Snapshots in
  SHA-256-geschützten 24-KiB-Chunks übertragen; der Empfänger übernimmt den
  Katalog erst nach vollständiger Rekonstruktion.

## Live-Sync / Last-Write-Wins
- Jede Taste, jeder Drehregler, jede Seite und jedes Profil trägt `Rev { rev, updated_at, updated_by }`.
- Beim Merge gewinnt der höhere `(updated_at, updated_by)`-Wert. Sind beide
  Werte exakt gleich, bricht das höhere `rev` den deterministischen Gleichstand;
  sonst dient es der Wiederholungs-/Änderungserkennung.
- Der Host wendet Patches an, persistiert sie und leitet sie mit autoritativem `Rev` weiter. Clients und User übernehmen den Host-Stand.
- Unvollständige/abweichende Chunk-Übertragungen werden mit Index-, Anzahl-,
  Größen- und SHA-256-Prüfung verworfen. Gleichzeitige Übertragungen sind
  begrenzt. Nicht-Hosts akzeptieren nur den gepaarten Host-Key; Hosts lassen
  neue Raum-Mitglieder vor der Gerätefreigabe ausschließlich eine signierte
  `Hello`-Nachricht senden.
- Bei Änderungen (nach dem 800-ms-Editor-Debounce) und beim erneuten
  Verbinden speichert der Host den mit dem Raum-Schlüssel verschlüsselten
  Snapshot in `room_configs`. Revisionen beginnen nach Programmneustarts aus
  der aktuellen Unix-Zeit, damit sie streng weitersteigen. Associated Data
  sind `wsd-config-v1|<room_id>|<revision>`.

## Versionierung des Protokolls
Das Feld `v` im Envelope und `app_version` in `Hello` bestimmen die Kompatibilität. Bei inkompatiblen Versionen schickt der Host `Reject{reason: "version"}`, und die GUI zeigt einen Update-Hinweis.

Der Host vergleicht `app_version` exakt. Neue Nachrichten wie `OptionsRequest`/`OptionsResponse` (#18)
ändern `v` deshalb nicht, setzen aber voraus, dass **Host und User dieselbe App-Version** nutzen.
Ältere Geräte kennen die Nachrichten nicht und werden schon beim `Hello` abgewiesen.
