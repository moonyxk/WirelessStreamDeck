# Vercel

## Inhalt (`web/`)
- **Landingpage**: Was ist Wireless Stream Deck, Screenshots, Features
- **Downloads**: Liest das neueste Release über die GitHub-API (`/repos/moonyxk/WirelessStreamDeck/releases/latest`, serverseitig gecacht, 10 min) und bietet den passenden Download zum Betriebssystem an, dazu eine Liste aller Pakete.
- **Plugin-Galerie**: `/plugins`, Detailseiten unter `/plugins/<id>` sowie der
  Admin-Upload `/plugins/upload`. Index, Release-Verlauf, Icons und Download-
  URLs werden aus dem öffentlichen Plugin-Repository validiert.
- **API** (Serverless Functions, TypeScript):

| Route | Methode | Zweck |
|---|---|---|
| `/api/rooms` | `POST` | Raum anlegen (`salt`, `host_pubkey`, `verifier`) |
| `/api/pair` | `POST` | Host legt einen Pairing-Code an: `{ room_id, code_hash, salt_code, payload, ttl }` (max. 10 min, vom Host signiert) |
| `/api/pair?code_hash=…` | `GET` | Gerät löst den Code auf → `{ salt_code, payload }`, zählt `attempts` hoch |
| `/api/pair` | `DELETE` | Host widerruft den Code (signiert) |
| `/api/config` | `PUT` | Host speichert den verschlüsselten Config-Snapshot (signiert, `rev` muss steigen) |
| `/api/health` | `GET` | Statusprüfung |
| `/api/plugins` | `GET` | Verifizierter JSON-Index für Website und Desktop-App |
| `/api/plugins` | `POST` | Admin-only Multipart-Upload eines signierten `.wsd`-Pakets |
| `/auth` | Seite | Admin-Login. Mit `?callback=http://127.0.0.1:<port>/callback&state=…` (Debug-Modus der App) leitet sie nach dem Login mit einem signierten Debug-Token zurück |
| `/api/auth/login` | `POST` | Formular-Login (`username`, `password`, optional `callback`, `state`); setzt das Session-Cookie `wsd_admin` (HttpOnly, Secure, SameSite=Strict, 12 h) |
| `/api/auth/logout` | `POST` | Löscht das Session-Cookie |

Admin-Routen prüfen die Session mit `adminSession(request)` aus
`web/lib/auth.ts`. `/api/plugins` verlangt außerdem Same-Origin (wenn ein
`Origin`-Header vorhanden ist) und die konfigurierte offizielle Publisher-Key-
Liste.

Die Handler laufen ausdrücklich in der Node.js-Runtime. Der geheime
`SUPABASE_SECRET_KEY` (bzw. bei älteren Supabase-Projekten
`SUPABASE_SERVICE_ROLE_KEY`) wird nur serverseitig gelesen; er wird nie in die
App oder die Downloads-Seite serialisiert.

## Signaturen und Grenzwerte
- Alle Binärfelder sind kanonisches Standard-Base64. Erwartete Längen:
  Raum-Salt 16 B, Host-Public-Key 32 B, Verifier 32 B, Pair-Salt 16 B,
  XChaCha20-Nonce 24 B und Ed25519-Signatur 64 B.
- Pairing-POST signiert UTF-8 über sechs Zeilen:
  `wsd-pair-v1`, Raum-ID, `code_hash`, `salt_code`, `payload`, `ttl_seconds`.
- Pairing-DELETE signiert:
  `wsd-pair-delete-v1`, Raum-ID und `code_hash` jeweils auf eigener Zeile.
- Config-PUT signiert exakt
  `<room_id>|<revision>|<nonce>|<ciphertext>`, mit `|` wie dokumentiert in
  [security.md](./security.md).
- Schreibende Routen erlauben 10 Anfragen/Minute/IP, Pairing-GET 5. Die
  Datenbankfunktion zählt atomar; in Tabellen liegt nur ein SHA-256 der IP.
- Pairing-Code-Auflösung konsumiert den Code in einem Schritt. Unbekannter und
  abgelaufener Code liefern dieselbe `404 Pairing code not found`.
- Supabase-Schreibzugriffe mit `return=minimal` benötigen keinen Antwort-Body;
  ungültiges JSON bei anderen Supabase-Antworten führt zu `502 Backend unavailable`.
- `GET /api/plugins` nutzt einen 10-Minuten-ISR-/CDN-Cache. Ein aktuell leeres,
  gültiges `index.json = []` ist ein erfolgreicher, leerer Zustand; kaputte
  GitHub-Metadaten werden nicht durch erfundene Einträge ersetzt.
- `POST /api/plugins` liest Multipart als begrenzten Stream. Die Vercel-Grenze
  liegt bei ungefähr 4,5 MiB; deshalb ist die Plugin-Datei hier auf 4 MiB
  begrenzt. Größere Pakete werden über die CI von `moonyxk/wsd-plugins`
  veröffentlicht. ZIP-Struktur, Pfade, Symlinks, Eintrags- und Expandierungs-
  grenzen, TOML, SHA-256 und offizielle Ed25519-Signatur werden serverseitig
  geprüft, bevor ein Draft-Release, Assets und die veröffentlichte Release-
  Version erzeugt werden.

- **Rate-Limit** über die Tabelle `rate_limits` in Supabase: 5 Anfragen/min/IP für `GET /api/pair`, 10/min für schreibende Routen.
- Antworten bei unbekanntem oder abgelaufenem Code sind identisch (`404`), damit nichts verraten wird.

## Technik
- **Next.js** (App Router) + Vercel Functions: Website und API liegen in einem Projekt.
- Aktueller Build: Next.js 16.4.6, React 19.3.1 und Node.js 20.9 oder neuer.
  `npm ci`, `npm run typecheck` und `npm test` prüfen das Projekt; `npm run build`
  erzeugt die Vercel-Ausgabe. `/downloads` liest die Release-Liste serverseitig
  und cached sie 10 Minuten.
- `web/package.json` → `version` wird von `cargo xtask sync-version` gesetzt.

## Einrichtung (Projektinhaber)
1. Auf Vercel *New Project* → GitHub-Repo `moonyxk/WirelessStreamDeck` importieren, **Root Directory = `web`**.
2. Environment Variables: `SUPABASE_URL`, `SUPABASE_SECRET_KEY`
   (`SUPABASE_SERVICE_ROLE_KEY` bleibt als Altname kompatibel), optional
   `GITHUB_TOKEN` (höheres API-Limit für `/downloads`).
   Admin-Login: `ADMIN_USERNAME`, `ADMIN_PASSWORD`, `ADMIN_SESSION_SECRET`
   (mindestens 32 Zeichen, zufällig) und für den Debug-Modus der App
   `ADMIN_SIGNING_KEY` (Ausgabe von `cargo xtask admin-keygen`; der zugehörige
   Public Key kommt als GitHub-Variable `WSD_ADMIN_PUBKEY` in den App-Build).
   Logins sind auf 5 Versuche/min/IP begrenzt.
   Plugin-Galerie: `GITHUB_PLUGINS_REPO` (Standard
   `moonyxk/wsd-plugins`), optional `GITHUB_PLUGINS_READ_TOKEN` für das
   öffentliche Leselimit, sowie `WSD_PLUGIN_PUBKEY` mit dem öffentlichen
   offiziellen Ed25519-Key. Der Upload braucht zusätzlich
   `GITHUB_PLUGINS_TOKEN`: ein Fine-grained PAT mit **nur**
   `contents:write` und Zugriff ausschließlich auf das konfigurierte
   `wsd-plugins`-Repository. Dieses Token bleibt ausschließlich eine
   serverseitige Vercel-Variable.
3. Domain zuweisen. Die URL wird der App beim Build über die GitHub-Variable `WSD_API_BASE` mitgegeben (Standard: `https://wsd.service-runner.org`). Leere Werte in einer alten `settings.json` werden beim Laden durch den Build-Standard ersetzt.
4. Ignored Build Step: Nur bauen, wenn sich `web/` ändert (`git diff --quiet HEAD^ HEAD -- .`).

Vor dem Verbinden reichen lokale Prüfungen:

```bash
cd web
cp .env.example .env.local
npm ci
npm run typecheck
npm test
npm run build
```

`SUPABASE_SECRET_KEY` und `GITHUB_TOKEN` bleiben leer, solange nur
Build und Unit-Tests ausgeführt werden.

`SUPABASE_PUBLISHABLE_KEY` ist für browserseitige Supabase-Aufrufe gedacht und
wird von diesem Backend nicht benötigt. `SUPABASE_JWKS_URL` wird nur benötigt,
wenn die App selbst Supabase-User-JWTs verifizieren soll; dieser Ablauf ist
nicht Teil des signierten Pairing-Protokolls.
