# Supabase

## Wofür?
1. **Realtime** (Broadcast + Presence) als Nachrichten-Relay zwischen den Geräten
2. **Datenbank** für Räume, Pairing-Codes und den verschlüsselten Konfigurations-Snapshot

## Einrichtung (Projektinhaber)
1. Ein Supabase-Projekt anlegen (falls noch nicht geschehen).
2. Die SQL-Dateien aus `supabase/migrations/` der Reihe nach im **SQL Editor** ausführen.
3. Unter *Project Settings → API* die `Project URL` und den `anon`-Key notieren, außerdem den `service_role`-Key (geheim!).
4. GitHub → *Settings → Secrets and variables → Actions*:
   - `SUPABASE_URL`, `SUPABASE_ANON_KEY` (werden beim Build in die App eingebettet; der Anon-Key ist nicht geheim, RLS schützt die Daten)
5. Vercel → *Environment Variables*: `SUPABASE_URL`, `SUPABASE_SECRET_KEY`
   (älter: `SUPABASE_SERVICE_ROLE_KEY`, siehe [vercel.md](./vercel.md))
6. Unter *Realtime*: Broadcast und Presence müssen aktiv sein (Standard).

Die verbindliche Einrichtung liegt in
`supabase/migrations/0001_init.sql`. Sie kann als vollständiger Block im SQL
Editor ausgeführt werden und enthält Tabellen, RLS, atomare
Rate-/Pairing-/Config-Funktionen sowie den minütlichen Cleanup. Bis die
Migration ausgeführt und Vercel mit dem Service-Role-Key verbunden ist,
antworten die API-Routen mit einem kontrollierten `503`; sie haben keinen
lokalen Geheimwert-Fallback.

## Funktionsrechte der Migration
- `get_room(uuid)` und `get_config(uuid)` sind die einzigen
  öffentlichen Lesefunktionen für `anon`/`authenticated`.
- `consume_rate_limit`, `consume_pair_code` und `store_room_config` sind nur
  für `service_role` ausführbar.
- Direkter Zugriff auf `rooms`, `pair_codes`, `room_configs` und
  `rate_limits` ist für Client-Rollen widerrufen.
- `store_room_config` schreibt nur bei strikt höherer Revision und decodiert
  Nonce/Ciphertext serverseitig aus Base64.

## Geplantes Schema (`0001_init.sql`)
```sql
create table public.rooms (
  id            uuid primary key default gen_random_uuid(),
  salt          bytea not null,               -- für Argon2id(room_password)
  host_pubkey   text  not null,               -- Ed25519 (base64)
  verifier      bytea not null,               -- HMAC(room_key, "verify") zum Prüfen des Passworts
  created_at    timestamptz not null default now(),
  last_seen_at  timestamptz not null default now()
);

create table public.pair_codes (
  code_hash     text primary key,             -- sha256(code)
  room_id       uuid not null references public.rooms(id) on delete cascade,
  salt_code     bytea not null,
  payload       bytea not null,               -- mit Argon2id(code) verschlüsselt
  attempts      int not null default 0,
  expires_at    timestamptz not null
);

create table public.room_configs (
  room_id       uuid primary key references public.rooms(id) on delete cascade,
  revision      bigint not null,
  nonce         bytea not null,
  ciphertext    bytea not null,               -- XChaCha20-Poly1305(config.json)
  updated_at    timestamptz not null default now()
);

create table public.rate_limits (
  key           text primary key,             -- z. B. "ip:1.2.3.4"
  window_start  timestamptz not null,
  count         int not null
);
```

### Row Level Security
- RLS ist auf **allen** Tabellen aktiv.
- `pair_codes`, `rate_limits`: **kein** Zugriff für `anon`. Nur Vercel (Service Role) liest und schreibt.
- `rooms`: `anon` darf **keine Liste** abfragen. Lesen läuft per RPC `get_room(id uuid)`, das nur `salt`, `host_pubkey` und `verifier` liefert.
- `room_configs`: Lesen über das RPC `get_config(room uuid)`. Schreiben läuft über Vercel (`/api/config`), das die **Host-Signatur** (Ed25519 über `room|rev|nonce|ct`) und `rev > aktuelle revision` prüft.
- Aufräumen: `pg_cron` löscht abgelaufene `pair_codes` jede Minute und Räume, die seit 90 Tagen nicht gesehen wurden.

### Realtime-Kanäle
- Öffentliche Broadcast-Kanäle `room:<uuid>`. Die Inhalte sind E2E-verschlüsselt, die UUID ist nicht erratbar.
- Optional später: private Kanäle mit Realtime-Authorization (JWT pro Raum über Vercel).

## Limits beachten
Die Supabase-Free-Tier-Limits für Realtime-Nachrichten, gleichzeitige Verbindungen und Nachrichtengröße sind zu berücksichtigen. Darum werden Assets gechunkt, Live-Status gedrosselt (max. 4 Updates/s) und GIF-Frames **auf dem Client** abgespielt statt gestreamt.
