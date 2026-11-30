# Plan: Plugin-Galerie `web/plugins` (#13)

- Issue: [#13](https://github.com/moonyxk/WirelessStreamDeck/issues/13)
- Status: geplant (2026-11-30), Umsetzung offen

## Ziel
Offizielle Plugins auf der Website ansehen und herunterladen; ein Admin lädt neue Plugins hoch. Die App zeigt die Galerie und installiert mit einem Klick.

## Entscheidungen (mit Nutzer geklärt)
- Speicherort: **GitHub Releases** (Repo `moonyxk/wsd-plugins`), da auf der Website nur offizielle Plugins stehen.
- Admin-Login mit den bestehenden Admin-Credentials (`.env`/Vercel-Env).
- **In der App**: Galerie durchsuchen + mit einem Klick installieren.

## Fakten aus der Analyse
- Admin-Session: `adminSession(request: Request, options?): AdminSession | null` (`web/lib/auth.ts:145`), Login `/auth`.
- GitHub-API wird schon genutzt: `web/lib/releases.ts:35` (Releases des App-Repos).
- Vercel-Funktionen begrenzen Request-Bodys auf ca. 4,5 MB; Plugin-Komponenten dürfen bis 16 MiB groß sein.

## Architektur
```
moonyxk/wsd-plugins Releases   Tag <id>-v<version>, Asset <id>-<version>.wsd, Release-Body = JSON-Metadaten
web/lib/plugins.ts             Index aus GitHub-Releases bauen (ISR, revalidate 10 min)
web/app/plugins/page.tsx       Galerie: Karte je Plugin (Icon, Name, Version, Beschreibung, Capabilities, Download)
web/app/plugins/[id]/page.tsx  Details, Versionen, Changelog
web/app/plugins/upload/page.tsx  nur Admin
web/app/api/plugins/route.ts   GET Index (JSON für die App), POST Upload (Admin)
```
Index-Eintrag: `{ id, name, version, description, capabilities, size, sha256, signature_key, download_url, icon_url }`.

## Schritte
1. **index** – `lib/plugins.ts`: Releases von `wsd-plugins` lesen, `.wsd` + Metadaten zuordnen; Env `GITHUB_PLUGINS_REPO` (Default `moonyxk/wsd-plugins`), optional `GITHUB_TOKEN` gegen Rate-Limits.
2. **gallery** – Seiten `/plugins` und `/plugins/[id]`, Navigation + Landingpage-Link, deutsch.
3. **api-get** – `GET /api/plugins` liefert den Index (Cache-Header).
4. **upload** – `/plugins/upload` + `POST /api/plugins` (Admin via `adminSession`): `.wsd` prüfen (ZIP-Struktur, Hashes, **offizielle Signatur** mit Node-`crypto` Ed25519, Manifest), dann Release in `wsd-plugins` anlegen und Asset hochladen. Env `GITHUB_PLUGINS_TOKEN` (fine-grained PAT, nur `contents:write` auf `wsd-plugins`). Limit ≤ 4 MB; größere Plugins nur über die CI von `wsd-plugins` (#11).
5. **app-gallery** – Seite „Plugins“ in der App: Tab „Galerie“ lädt `GET /api/plugins` (über `WSD_API_BASE`), zeigt installiert/Update verfügbar. „Installieren“: herunterladen → SHA-256 + Signatur prüfen → Installationsdialog mit Capabilities (#6/#11). Nur Host/Lokal.
6. **updates** – Hinweis/Badge, wenn eine neuere Version im Index steht.
7. **docs** – `docs/vercel.md` (neue Envs), `docs/plugin/plugin-api.md` (Veröffentlichen), Wiki (#15).
8. **verify** – Vitest: Index-Bau mit gemockter GitHub-API, Upload-Prüfung (gültig, falsche Signatur, zu groß, kein Admin → 401). Rust: Galerie-Download mit lokalem Testserver. `npm run typecheck; npm test; npm run build`.

## Abnahme
- `/plugins` zeigt das PowerPoint-Plugin; die App installiert es mit einem Klick; ein Admin lädt ein signiertes `.wsd` hoch und es erscheint nach Revalidate.

## Risiken / Hinweise
- Token mit Schreibrecht liegt auf Vercel → minimal berechtigen, nur dieses Repo.
- Die App vertraut nur der Signatur, nicht der Website (Website kann kompromittiert sein).

## Abhängigkeiten
- Braucht #6 (Format/Signatur) und #11 (Repo `wsd-plugins` + CI).
- #12 ist das erste Plugin in der Galerie.
