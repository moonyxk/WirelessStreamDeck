# Plan: Web-Client mit virtuellem Stream Deck (#19) + WebHID-Deck (#14)

- Issues: [#19](https://github.com/moonyxk/WirelessStreamDeck/issues/19), [#14](https://github.com/moonyxk/WirelessStreamDeck/issues/14)
- Status: geplant (2026-11-30), Umsetzung offen

## Ziel
Browser-Client unter `web/` auf `/virtual-deck?room=…`, der als Rolle **Client** einem Raum beitritt,
das Deck des Hosts anzeigt und Eingaben sendet. Optional (Chrome/Edge) ein **echtes Stream Deck per WebHID** (#14).

## Entscheidungen (mit Nutzer geklärt)
- **Rust→WASM** statt TS-Neuimplementierung: Krypto, Protokoll, Pairing und Key-Renderer kommen aus den
  bestehenden Crates. `.wasm` wird in GitHub Actions gebaut und nach `web/public/wasm/` committet (Vercel unverändert).
- Route: `/virtual-deck`. `?room=<room_id>` wählt einen gespeicherten Raum, `?code=<6 Ziffern>` füllt den Pairing-Code vor.
- Deck-Katalog: nur Modelle aus `config.devices` des Hosts; ist die Liste leer → Fallback MK.2.
- Identität: Ed25519-Key + Raum-Secrets in IndexedDB (Reconnect ohne erneutes Pairing).
- MVP-Umfang: Pairing, Tasten (Titel/Farben/Bilder/GIFs/Live-Status), Seiten/Profile (`RenderHint`),
  Dials + Touchstrip (Plus), Freigabe-Anfragen, PWA, WebHID (#14).

## Fakten aus der Analyse
- Transport: Supabase Realtime (Phoenix-WS, `realtime:room:<id>`, Event `msg`, Heartbeat 25 s, Presence-Key = Geräte-ID) – `crates/wsd-net/src/realtime.rs`.
- Envelope `{v,from,to,seq,nonce,ct,sig}`, XChaCha20-Poly1305 + Ed25519, Argon2id m=64 MiB – `wsd-net/src/{protocol,secure,crypto}.rs`, `docs/protocol.md`.
- Pairing: `GET /api/pair?code_hash=…` → verschlüsseltes, vom Host signiertes Paket – `wsd-net/src/pairing.rs`.
- Host lehnt bei `app_version != CARGO_PKG_VERSION` ab (`wsd-app/src/app.rs:1855`) → WASM muss Workspace-Version liefern, Web-Client und Desktop-Release müssen zusammenpassen.
- Neue Geräte landen beim Host in `pending_peers` und brauchen manuelle Freigabe (`app.rs:2285`).
- Nicht WASM-fähig: `tokio`, `reqwest`, `tokio-tungstenite`, `fastframe-file` (wsd-net), `elgato-streamdeck`, `hidapi` (wsd-deck).
- Web: Next.js 16, eigenes CSS, Vitest, kein Supabase-JS, keine `NEXT_PUBLIC_*`-Envs bisher.

## Architektur
```
web/app/virtual-deck/page.tsx  (React, Client Component)
  ├─ lib/deck/realtime.ts      Phoenix-WS (join, presence, heartbeat, reconnect 1–30 s)
  ├─ lib/deck/session.ts       Zustandsmaschine: pairing → hello → pending → welcome → snapshot → live
  ├─ lib/deck/store.ts         IndexedDB (identity, rooms, asset-cache)
  ├─ lib/deck/worker.ts        Web Worker: lädt wsd_web.wasm (Argon2 blockiert sonst UI)
  ├─ lib/deck/webhid.ts        Stream-Deck-HID-Protokoll (#14)
  └─ components/deck/*         Grid, Key, Dial, Touchstrip, Pairing, Freigabe-Dialog
crates/wsd-web (cdylib, wasm-bindgen)
  └─ nutzt wsd-net (ohne Feature "native") + wsd-deck (ohne Feature "hardware") + wsd-core
```
WebSocket bleibt in JS (Browser-API); WASM macht nur reine Logik: seal/open, Pairing-Paket entschlüsseln,
Config/Patch-Merge, Chunk-Assembly, Key-Rendering → RGBA bzw. JPEG/BMP für HID.

## Schritte (Todos)
1. **wasm-gates** – `wsd-net`: Feature `native` (default) um `realtime`, HTTP-Client (`reqwest`), `tokio`, Datei-I/O; `getrandom` `wasm_js`, `uuid` `js`, `time` `wasm-bindgen` für `wasm32`. `wsd-deck`: Feature `hardware` (default) um `physical`/`hotplug`/`elgato-streamdeck`/`hidapi`; Renderer + Bildkonvertierung (JPEG/BMP, Rotation pro Modell) hardwarefrei verfügbar machen. Desktop-Build unverändert (`cargo test`, `clippy`).
2. **wsd-web-crate** – neues Crate `crates/wsd-web` (wasm-bindgen): `Identity` (gen/import/export), `pair_code_hash`, `open_pairing`, `Channel{seal,open}`, `ConfigState{apply_snapshot, apply_chunk, apply_patch, apply_render_hint, deck_catalog}`, `AssetAssembler`, `render_key/render_touchstrip` (RGBA + HID-Format), `app_version()`, `protocol_version()`. Rust-Tests (nativ) + `wasm-bindgen-test` für Smoke.
3. **wasm-ci** – `xtask wasm` (`wasm-pack build crates/wsd-web --target web --release` → `web/public/wasm/`), Job in `build.yml` prüft, dass committete Artefakte aktuell sind; `release.yml` baut sie zur Version.
4. **realtime-config** – Supabase-URL + Anon-/Publishable-Key in den Browser: `NEXT_PUBLIC_WSD_SUPABASE_URL`, `NEXT_PUBLIC_WSD_SUPABASE_ANON_KEY` (`web/.env.example`, Doku). CSP/Headers: `wasm-unsafe-eval`, `connect-src` auf Supabase.
5. **web-realtime** – `lib/deck/realtime.ts`: Phoenix-Protokoll v1 (phx_join mit `broadcast.self=false`, `presence.key`), Presence-Track `{device_id, role:"client", deck_model, app_version}`, Heartbeat, Backoff, 64-KiB-Limit. Vitest mit Fake-WebSocket.
6. **web-session** – Worker + Zustandsmaschine: Pairing (`/api/pair`), `Hello` (role client, gewähltes Modell, `device_name` = Browser/Eingabe), Warten auf Freigabe, `Welcome`/`Reject`/`Kick`, `ConfigSnapshotRequest`, Assets nachladen (IndexedDB-Cache nach SHA-256), `RenderHint`, `ActionResult`, `Permission*`. IndexedDB-Store. Vitest gegen von Rust erzeugte Test-Vektoren.
7. **web-ui** – `/virtual-deck`: Pairing-Formular, Raumliste (gespeicherte Räume), Deck-Auswahl aus Host-Katalog, Grid nach `DeviceLayout`, Tasten als Canvas aus WASM-Renderer (GIF-Frames abspielen), Pointer-Events → `KeyEvent` down/up, Dials (Drag/Wheel → rotate, Klick → press), Touchstrip (tap/long/swipe), `ActionResult` ✓/✗, Freigabe-Dialog bei `PermissionRequired`, Status (verbunden/wartet auf Host/abgelehnt). Vollbild, Touch-optimiert, Deutsch.
8. **pwa** – `app/manifest.ts`, Icons, Service Worker (App-Shell + WASM cachen, nie Realtime), `display: fullscreen`, Wake-Lock während live.
9. **webhid** (#14) – `lib/deck/webhid.ts`: `navigator.hid.requestDevice` (Elgato VID `0x0fd9`, PIDs pro Modell), Input-Reports → Key/Dial/Touch-Events, Bild-Reports (Gen1 BMP / Gen2 JPEG, Chunking, Rotation/Spiegelung) mit Bildern aus WASM, Helligkeit, Reset beim Trennen. Modell aus PID; muss im Host-Katalog stehen (sonst Hinweis). UI-Button „Echtes Stream Deck verbinden“ nur bei `'hid' in navigator`.
10. **host-qr** (klein, passend zu `?code=`) – optional nicht im MVP; nur Link-Format dokumentieren.
11. **docs** – `docs/` (architecture, protocol: Web-Client, Version-Match, Envs), README/Landingpage-Link, Downloads-Seite Hinweis.
12. **verify** – `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo xtask wasm`, `cd web; npm run typecheck; npm test; npm run build`, manueller E2E: Desktop-Host ↔ Browser-Client (Pairing, Freigabe, Tastendruck, Seitenwechsel, Freigabe-Anfrage, WebHID mit echtem Deck).

## Risiken / Hinweise
- Exakter Versionsabgleich: Web läuft immer auf neuester Version; ältere Desktop-Hosts lehnen ab. Klare Fehlermeldung „Host-Version X, Web-Client Y“ (Version aus `Reject{reason:"version"}` ist nicht enthalten → nur generischer Hinweis). Lockerung (gleiche Protokollversion statt App-Version) wäre separater Schritt – bewusst nicht Teil dieses Plans.
- Argon2id 64 MiB im Browser: ~1–3 s, im Worker; Mobile-Speicher prüfen.
- WASM-Größe (resvg, image, Fonts): Ziel < 3 MiB gzip, sonst Renderer-Features abspecken (Vermutung).
- WebHID nur Chromium + HTTPS; Linux braucht udev-Regel.
