# Plan: Pre-Made Plugins (#11)

- Issue: [#11](https://github.com/moonyxk/WirelessStreamDeck/issues/11) – Sammel-Issue, Sub-Issue: [#12 PowerPoint](12-powerpoint-plugin.md)
- Status: umgesetzt (2026-12-02); WIT 0.2/Capabilities/SDK/`options()`/Status,
  offizielles Plugin-Repo, Galerie und #12 PowerPoint sind fertig

## Ziel
Offizielle, von uns gebaute Plugins. Dafür bekommt das Plugin-System echte, freigabepflichtige Host-Zugriffe (Capabilities),
und es gibt ein eigenes Repo mit CI, das signierte `.wsd`-Pakete veröffentlicht.

## Entscheidungen (mit Nutzer geklärt)
- Erstes Plugin ist nur **#12 PowerPoint**.
- **Capabilities einführen**: `net` (Host-Allowlist) und `input`, mit **Freigabe beim Installieren**.
  Für #12 zusätzlich `app-bridge:<name>` und persistenter Plugin-Zustand (`storage`) + regelmäßiges `status()`.
- Ablage: **eigenes Repo `moonyxk/wsd-plugins`**.

## Fakten aus der Analyse
- WIT heute: nur Exporte `execute(action-id, settings-json)` und `status()` (`crates/wsd-actions/wit/plugin.wit`).
- Linker bekommt nur WASI (`wasmtime_wasi::p2::add_to_linker_sync`, `crates/wsd-actions/src/plugins.rs:300-301`), leerer WASI-Kontext.
- Jede Capability außer `none` wird abgelehnt (`validate_manifest`, `plugins.rs:417-427`).
- Pro Aufruf neuer `Store` (`plugins.rs:288`) → kein Zustand zwischen Aufrufen.
- `status()` ist reserviert, wird nicht aufgerufen (`docs/plugin/plugin-api.md`).
- Entscheidung M7 „keine Capabilities“ in `docs/decisions.md` (Plugin-Capabilities) → neuer Eintrag nötig.

## WIT `wsd:plugin@0.2.0`
```wit
package wsd:plugin@0.2.0;

interface host-net     { fetch: func(req: request) -> result<response, string>; }   // nur erlaubte Hosts
interface host-input   { send-keys: func(combo: string) -> result<_, string>;
                         type-text: func(text: string) -> result<_, string>; }
interface host-storage { get: func(key: string) -> option<string>;
                         set: func(key: string, value: string) -> result<_, string>; } // pro Plugin, max 64 KiB
interface host-bridge  { call: func(bridge: string, method: string, args-json: string) -> result<string, string>; }

world plugin {
    import host-net; import host-input; import host-storage; import host-bridge;
    export execute: func(action-id: string, settings-json: string) -> result<string, string>;
    export status: func(action-id: string, settings-json: string) -> result<string, string>;
    export options: func(action-id: string, field: string, settings-json: string, query: string)
        -> result<list<tuple<string, string>>, string>;   // für #18
}
```
Jeder Import prüft zur Laufzeit die freigegebene Capability; nicht freigegeben → Fehler. `0.1`-Komponenten laufen weiter (eigener Linker ohne Imports).

## Manifest
```toml
capabilities = ["input", "storage", "net:api.example.com", "app-bridge:powerpoint"]
status_interval_ms = 1000   # optional, ≥ 500
```

## Schritte (Hauptrepo)
1. **wit-v2** – neue WIT-Datei, `bindgen!` für 0.1 und 0.2, Versionserkennung der Komponente.
2. **capabilities** – Parser/Validierung (`input`, `storage`, `net:<host>`, `app-bridge:<name>`; `net:*` verboten). `process`/`fs-*` bleiben gesperrt.
3. **host-imports** – `net` über `reqwest` mit Allowlist, 30 s, 1 MiB; `input` über den bestehenden Action-Worker (`enigo`); `storage` als JSON-Datei `plugins/<id>/storage.json`; `bridge` als Registry `BridgeRegistry` (Implementierungen in #12).
4. **approval** – Installationsdialog (aus #6) listet Capabilities verständlich („Darf Tastatureingaben senden“, „Darf api.example.com aufrufen“). Freigabe wird mit Plugin-ID + Version + Capability-Hash gespeichert; ändert ein Update die Capabilities → erneute Freigabe.
5. **status-polling** – Plugin-Worker ruft `status()` für sichtbare Plugin-Tasten im `status_interval_ms` auf → `RenderHint` (Text/Live-Status) an alle Geräte. Fehler drosseln.
6. **risk** – Plugin-Aktionen bleiben 🔒 sensibel für Remote-Geräte (unverändert).
7. **sdk** – Rust-Hilfscrate `wsd-plugin-sdk` (Typen + Makros), `wsd-plugin new` (#6) nutzt es.
8. **docs** – `docs/plugin/plugin-api.md` (WIT 0.2, Capabilities, Grenzen), `docs/security.md`, `docs/decisions.md` (neue Capability-Entscheidung), Wiki (#15).
9. **verify** – Tests: Capability abgelehnt/erlaubt, `net` blockiert fremde Hosts, `storage`-Limit, 0.1-Plugin läuft weiter, Status-Polling erzeugt `RenderHint`.

## Umsetzungsstand

- WIT 0.2 mit vier prüfenden Host-Imports sowie separater 0.1-Linkerpfad ist umgesetzt.
- Capability-Parsing, Installationsdialog, persistente Freigaben, Optionen,
  Status-Polling, SDK und CLI-Template sind umgesetzt und getestet.
- `BridgeRegistry` ist bewusst leer: konkrete Bridges wie PowerPoint kommen erst
  mit #12. Galerie und Releaseindex-Verbrauch sind mit #13 umgesetzt.
- Das offizielle, separat veröffentlichte Repository
  [`moonyxk/wsd-plugins`](https://github.com/moonyxk/wsd-plugins) enthält
  Workspace, Lizenz und CI/Release-Skelett, aber keinen Plugin-Inhalt.
- Offene Betreiberaufgabe: `WSD_PLUGIN_SIGNING_KEY` dort als Secret setzen und
  den dazugehörigen offiziellen Public Key in `WSD_PLUGIN_PUBKEY` hinterlegen.

## Schritte (Repo `moonyxk/wsd-plugins`)
1. **repo** – Cargo-Workspace `plugins/<id>/`, Lizenz MIT OR Apache-2.0, README.
2. **ci** – Workflow: `wsd-plugin build` + `pack` + `sign` (Secret `WSD_PLUGIN_SIGNING_KEY`) → GitHub-Release je Plugin, Tag `<id>-v<version>`, Asset `<id>-<version>.wsd` + `index.json`-Eintrag (für #13).
3. **erstes plugin** – #12 PowerPoint.

## Abnahme
- Ein Test-Plugin mit `input` sendet nach Freigabe eine Tastenkombination; ohne Freigabe schlägt es fehl.
- `wsd-plugins` veröffentlicht ein signiertes `.wsd`, das die App als „offiziell“ erkennt.

## Risiken / Hinweise
- `input` ist mächtig (kann alles tippen) → Dialog deutlich formulieren, nur bei Host/Lokal installierbar.
- WIT 0.2 zusammen mit #18 (`options`) in **einer** Version veröffentlichen, sonst zwei Brüche.

## Abhängigkeiten
- Braucht #6 (Format, Signatur, Installationsdialog).
- Liefert die Grundlage für #12, #13 (Galerie zeigt Capabilities) und #18 (`options`).
