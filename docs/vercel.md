# Vercel

## Inhalt (`web/`)
- **Landingpage**: Was ist Wireless Stream Deck, Screenshots, Features
- **Downloads**: Liest das neueste Release über die GitHub-API (`/repos/moonyxk/WirelessStreamDeck/releases/latest`, serverseitig gecacht, 10 min) und bietet den passenden Download zum Betriebssystem an, dazu eine Liste aller Pakete.
- **API** (Serverless Functions, TypeScript):

| Route | Methode | Zweck |
|---|---|---|
| `/api/rooms` | `POST` | Raum anlegen (`salt`, `host_pubkey`, `verifier`) |
| `/api/pair` | `POST` | Host legt einen Pairing-Code an: `{ room_id, code_hash, salt_code, payload, ttl }` (max. 10 min, vom Host signiert) |
| `/api/pair?code_hash=…` | `GET` | Gerät löst den Code auf → `{ salt_code, payload }`, zählt `attempts` hoch |
| `/api/pair` | `DELETE` | Host widerruft den Code (signiert) |
| `/api/config` | `PUT` | Host speichert den verschlüsselten Config-Snapshot (signiert, `rev` muss steigen) |
| `/api/health` | `GET` | Statusprüfung |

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
2. Environment Variables: `SUPABASE_URL`, `SUPABASE_SERVICE_ROLE_KEY`, optional `GITHUB_TOKEN` (höheres API-Limit).
3. Domain zuweisen. Die URL wird der App beim Build über die GitHub-Variable `WSD_API_BASE` mitgegeben (Standard: die Vercel-Projekt-URL).
4. Ignored Build Step: Nur bauen, wenn sich `web/` ändert (`git diff --quiet HEAD^ HEAD -- .`).
