# Plan: Nur-LAN-Verbindung (#4)

- Issue: [#4](https://github.com/moonyxk/WirelessStreamDeck/issues/4)
- Status: geplant (2026-11-30), Umsetzung offen

## Ziel
Geräte verbinden sich direkt im lokalen Netz, ohne Supabase und Vercel. Domain/Cloud wird optional.

## Entscheidungen (mit Nutzer geklärt)
- **Modus-Wahl Cloud / LAN**, kein Auto-Modus.
- LAN: **mDNS-Suche + lokaler WebSocket**, Pairing per 6-stelligem Code, E2E-Verschlüsselung bleibt.

## Fakten aus der Analyse
- Transport ist fest Supabase Realtime: `crates/wsd-net/src/realtime.rs` (`spawn_realtime`, `RealtimeHandle::broadcast`, Presence), kein Transport-Trait.
- `SessionConfig::new` verlangt `supabase_url` + `anon_key` (`crates/wsd-net/src/session.rs:90`).
- Pairing löst den Code über Vercel auf: `GET /api/pair?code_hash=…` → `ResolvedRoom::resolve` (`crates/wsd-net/src/pairing.rs:223`).
- Envelope `{v,from,to,seq,nonce,ct,sig}` ist bereits E2E (`docs/protocol.md`) → kann unverändert über einen anderen Kanal laufen.

## Architektur
```
wsd-net
  ├─ relay.rs          trait Relay { broadcast, track_presence, close } + RelayEvent (Message/Presence/Status)
  ├─ realtime.rs       SupabaseRelay (bestehend, hinter dem Trait)
  └─ lan/
       ├─ server.rs    Host: WebSocket-Server (tokio-tungstenite accept), verteilt Envelopes, emuliert Presence
       ├─ client.rs    Client/User: Verbindung zum Host, Reconnect 1–30 s
       ├─ discovery.rs mDNS (_wsd._tcp.local) mit TXT: room_id, host_key_fp, protocol, name
       └─ pairing.rs   lokales Pairing: Code-Hash → verschlüsseltes Paket (gleiches Format wie /api/pair)
```
`session.rs` arbeitet nur noch gegen `Relay`. `RoomMaterial` bekommt `transport: Cloud | Lan { addr, port }`.

## Schritte
1. **relay-trait** – `Relay`-Trait einführen, Supabase-Implementierung dahinter verschieben, Tests unverändert grün.
2. **settings** – `NetworkSettings.mode: Cloud | Lan` (Default Cloud), `lan_port` (Default z. B. 47321). UI: Einstellungen › Netzwerk + Onboarding. Ohne Cloud-Config ist nur LAN wählbar.
3. **lan-server** – Host startet Server auf `0.0.0.0:<port>`, verteilt Envelopes nach `to` (Broadcast oder Gerät), Presence-Join/Leave aus Verbindungen. 64-KiB-Limit wie Realtime.
4. **discovery** – mDNS mit `mdns-sd`; Host annonciert, Clients/User listen gefundene Hosts in der Verbindungsseite. Fallback: IP:Port manuell eintragen.
5. **lan-pairing** – Host erzeugt Code wie bisher, hält das Paket lokal statt bei Vercel. Client schickt Code-Hash, Host antwortet mit dem signierten, verschlüsselten Paket. Rate-Limit 5 Versuche/min pro IP, Code-TTL 600 s (`PAIRING_TTL_SECONDS`).
6. **headless** – Headless-Client (Pi) sucht per mDNS, zeigt Hosts auf den Tasten; Pairing-Tastatur bleibt.
7. **firewall** – Windows: Firewall-Regel im WiX-Installer (nur privates Netz) bzw. Hinweis beim ersten LAN-Start; Linux/macOS Hinweis in der Doku.
8. **docs** – `docs/architecture.md`, `docs/protocol.md` (LAN-Transport), `docs/security.md` (Metadaten im LAN sichtbar, Inhalte E2E), Wiki (#15).
9. **verify** – Unit-Tests: Relay-Trait mit Fake, LAN-Server/Client im selben Prozess (Loopback), Pairing-Rate-Limit. Manuell: Host-PC + Pi im WLAN ohne Internet.

## Abnahme
- Host und Client im selben Netz ohne Internet koppeln sich per Code; Tastendruck wird ausgeführt.
- Build ohne `WSD_SUPABASE_URL`/`WSD_API_BASE` funktioniert im LAN-Modus vollständig.

## Risiken / Hinweise
- mDNS ist in manchen Netzen (Gäste-WLAN, VLANs) blockiert → manueller Fallback ist Pflicht.
- Klartext-WebSocket: Inhalte sind E2E, aber Gerätekennungen/Größen sichtbar (Vermutung: TLS mit selbstsigniertem Zertifikat lohnt nicht, da Host-Key ohnehin geprüft wird).
- Der Web-Client (#14/#19) kann LAN nicht nutzen (HTTPS-Seite → kein `ws://`, kein mDNS).

## Abhängigkeiten
- Basis für #9 (jeder Host-Eintrag hat seinen eigenen Transport) und #3 (TUI im LAN).
- Vor #14/#19 umsetzen, damit `wsd-net` nur einmal umgebaut wird (Relay-Trait + WASM-Feature-Gates).
