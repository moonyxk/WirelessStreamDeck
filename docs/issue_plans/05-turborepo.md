# Plan: TurboRepo evaluieren (#5)

- Issue: [#5](https://github.com/moonyxk/WirelessStreamDeck/issues/5)
- Status: umgesetzt (2026-11-30) – Ergebnis: kein Turborepo, siehe `docs/decisions.md` („Monorepo-Tooling“)

## Ziel
Entscheiden, ob Turborepo das Repo verbessert. Ergebnis wird dokumentiert, nicht automatisch eingeführt.

## Entscheidungen (mit Nutzer geklärt)
- Nur **evaluieren und dokumentieren**. Erwartung: eher nein, Cargo + npm reichen.

## Fakten aus der Analyse
- JS gibt es nur in `web/` (ein Next.js-Projekt, `package-lock.json`, Vitest).
- Rust-Teil nutzt Cargo-Workspace + `xtask`; Turborepo cached Rust nicht sinnvoll.
- Geplant kommen npm-Pakete dazu: `wireless-stream-deck` (#3), `wsd-plugin` (#6), ggf. WASM-Paket für den Web-Client (#19).

## Schritte
1. **bestand** – Build-/Test-Zeiten messen: `web` (`npm ci`, `typecheck`, `test`, `build`) lokal und in `build.yml`.
2. **szenario** – Zielstruktur nach #3/#6/#19 skizzieren: `web/`, `npm/wireless-stream-deck*`, `npm/wsd-plugin*`, `web/public/wasm`.
3. **vergleich** – Optionen bewerten:
   - nichts ändern
   - npm-Workspaces (Root-`package.json`)
   - Turborepo (+ Vercel Remote Cache)
   Kriterien: Zeitgewinn CI, Aufwand, Vercel-Kompatibilität, Lernkurve, Nutzen für Rust (keiner).
4. **probe** (optional, ≤ 1 h) – Turborepo auf einem Branch nur für `web/` + ein Dummy-npm-Paket, Cache-Hit messen.
5. **entscheidung** – Ergebnis als neuer Eintrag in `docs/decisions.md` (Tabelle „Build, Release, Repo“) mit Begründung und Wiedervorlage-Kriterium, z. B. „ab ≥ 2 voneinander abhängigen JS-Paketen neu prüfen“.
6. **issue** – Ergebnis im Issue kommentieren, Issue schließen.

## Abnahme
- Entscheidung mit Messwerten in `docs/decisions.md`.

## Risiken / Hinweise
- Die npm-Wrapper aus #3/#6 sind dünn und werden in CI erzeugt → kaum Task-Graph, wenig Cache-Nutzen.

## Abhängigkeiten
- Am besten **vor** #3 und #6 klären, damit die npm-Ordnerstruktur feststeht.
