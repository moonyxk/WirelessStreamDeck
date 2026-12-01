# Plan: Plugin-Galerie `web/plugins` (#13)

- Issue: [#13](https://github.com/moonyxk/WirelessStreamDeck/issues/13)
- Status: **Umgesetzt** (2026-12-01)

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
- Der aktuell gültige leere `index.json = []` wird als echte leere Galerie
  gezeigt; kein PowerPoint-Stub wird erzeugt.
- Ein von #12 später veröffentlichtes PowerPoint-Release erscheint automatisch
  nach dem nächsten 10-Minuten-Revalidate; die App kann es nach Download-,
  Hash-, Paket- und Signaturprüfung bestätigen.
- Ein Admin kann ein offiziell signiertes Paket bis 4 MiB hochladen; größere
  Pakete bleiben im CI-Pfad von `wsd-plugins`.

## Umsetzung
- `web/lib/plugins.ts`: Root-Index und Releases, strikte GitHub-/SemVer-/Asset-
  Prüfung, 10-Minuten-Revalidate, leerer Zustand und explizite Fehler.
- Website: deutsche Galerie, Detail-/Versionsseiten, Admin-Upload und Links.
- `web/app/api/plugins`: GET für die App; POST mit Admin-Session, begrenztem
  Multipart-Stream, eigenständigem Node-`.wsd`-Verifier und atomarem Draft-
  Release-Flow.
- App: Tabs **Galerie**/**Installiert**, aktualisierbare Versionen, 20-MiB-
  Streamgrenze, SHA-256/`.wsd`/Offizial-Signaturprüfung und bestehender
  Sicherheitsdialog.
- Vitest mockt GitHub, Releases, Upload, ungültige Signatur/Hashes, 4-MiB-Limit
  und 401; Rust verwendet einen lokalen HTTP-Testserver.

## Grenzen und Owner-Aufgaben
- `WSD_PLUGIN_PUBKEY` muss in der App und als Vercel-Variable gesetzt sein.
  Ohne Key bleibt die Signatur eines normal signierten Pakets unbekannt; Galerie-
  Installation und automatisierter offizieller Upload sind blockiert.
- `GITHUB_PLUGINS_TOKEN` auf Vercel benötigt ausschließlich `contents:write`
  für `moonyxk/wsd-plugins`.
- `#12 PowerPoint` wurde bewusst nicht implementiert. Die Galerie ist bereits
  korrekt leer und benötigt keine weitere Codeänderung, wenn #12 publiziert.
- Nach Beginn eines GitHub-Release-Publish-Schritts kann ein verlorenes Netzwerk-
  Ergebnis nicht sicher zurückgerollt werden; der Handler meldet dann eine
  notwendige manuelle Prüfung. Vor diesem Schritt löscht er den Draft.

## Risiken / Hinweise
- Token mit Schreibrecht liegt auf Vercel → minimal berechtigen, nur dieses Repo.
- Die App vertraut nur der Signatur, nicht der Website (Website kann kompromittiert sein).

## Abhängigkeiten
- Braucht #6 (Format/Signatur) und #11 (Repo `wsd-plugins` + CI).
- #12 ist das erste Plugin in der Galerie.
