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
- Größenlimit pro Nachricht: 64 KiB. Größere Daten werden in Chunks verschickt.

## Nachrichten (`Message`-Enum)
### Verbindung
| Nachricht | Richtung | Inhalt |
|---|---|---|
| `Hello` | alle → Host | Rolle, Gerätename, Deck-Modell(e), Public Key, App-Version |
| `Welcome` | Host → Gerät | Zugewiesene Rechte/Stufe, Config-Revision |
| `Reject` | Host → Gerät | Grund (zweiter Host, gesperrt, falsche Version …) |
| `Kick` | Host → Gerät | – |

### Konfiguration
| Nachricht | Richtung | Inhalt |
|---|---|---|
| `ConfigSnapshotRequest` | Gerät → Host | – |
| `ConfigSnapshot` | Host → Gerät | Komplette Config (ggf. in Chunks) |
| `ConfigPatch` | User/Host → alle | Liste von Änderungen mit `Rev` (LWW) |
| `AssetRequest` / `AssetChunk` | ↔ | Bilder/GIFs nach SHA-256, 48-KiB-Chunks |
| `RenderHint` | Host → Client | Aktive Seite/Profil pro Deck, Live-Status (Toggle, Uhrzeit, OBS-Status …) |

### Eingaben
| Nachricht | Richtung | Inhalt |
|---|---|---|
| `KeyEvent` | Client/User → Host | Deck-ID, Taste, `down`/`up`, Zeitstempel |
| `DialEvent` | Client → Host | Deck-ID, Regler, `rotate(delta)` / `press` / `release` |
| `TouchEvent` | Client → Host | Deck-ID, `tap(x,y)` / `long` / `swipe(from,to)` |
| `ActionResult` | Host → Absender | ok/fehler, kurzer Text (Anzeige z. B. als ✓/✗ auf der Taste) |

### Rechte
`PermissionRequest`, `PermissionDecision` (Admin → Host), `PermissionGranted`, `PermissionDenied`, `PermissionExpired`, `PermissionRevoked`, `AclUpdate` (vom Host signiert), `SetAdmin`.

## Live-Sync / Last-Write-Wins
- Jede Taste, jeder Drehregler, jede Seite und jedes Profil trägt `Rev { rev, updated_at, updated_by }`.
- Beim Merge gewinnt der höhere `(updated_at, updated_by)`-Wert. Sind beide
  Werte exakt gleich, bricht das höhere `rev` den deterministischen Gleichstand;
  sonst dient es der Wiederholungs-/Änderungserkennung.
- Der Host wendet Patches an, persistiert sie und leitet sie mit autoritativem `Rev` weiter. Clients und User übernehmen den Host-Stand.
- Alle 30 s bzw. bei Änderungen (debounced 2 s) speichert der Host den verschlüsselten Snapshot in `room_configs`. So kann ein User auch arbeiten, während der Host offline ist: Er bearbeitet dann eine Kopie, die beim Wiederverbinden per LWW gemergt wird.

## Versionierung des Protokolls
Das Feld `v` im Envelope und `app_version` in `Hello` bestimmen die Kompatibilität. Bei inkompatiblen Versionen schickt der Host `Reject{reason: "version"}`, und die GUI zeigt einen Update-Hinweis.
