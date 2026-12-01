# Plan: Auswahlfelder statt JSON für Integrationen und Plugins (#18)

- Issue: [#18](https://github.com/moonyxk/WirelessStreamDeck/issues/18) – Sub-Issue von [#16](16-fix-change.md)
- Status: umgesetzt (2026-12-01), einschließlich dynamischer Plugin-Optionen
  über WIT `wsd:plugin@0.2.0` aus #11

## Ziel
Statt `Operation` als Text und Parameter als JSON wählt man z. B. „OBS › Szene wechseln › Szene: [Intro ▾]“ aus echten Listen.
Gilt auch für Plugins.

## Entscheidungen (mit Nutzer geklärt)
- Listen für **OBS** (Szenen, Quellen, Inputs), **Spotify** (Playlists, Geräte), **Twitch** (Kategorien),
  **Discord** (Voice-Kanäle), **Plugins** (dynamische Optionen per WIT).
- **Auch User-Geräte** bekommen die Listen: der Host fragt live ab und schickt sie.

## Fakten aus der Analyse
- Editor: `Operation` ist ein Textfeld, Parameter ein JSON-Editor (`edit_json`, `crates/wsd-app/src/app.rs:4039-4057`).
- Modell: `IntegrationOperation { name: String, parameters: BTreeMap<String, Value> }` (`crates/wsd-core/src/model.rs:501`) – bleibt unverändert, nur die UI wird typisiert.
- Feste Operationsnamen und Parameter stehen in `docs/actions.md` (Umsetzung M6).
- Plugin-Einstellungen: JSON-Editor mit `settings_schema` aus dem Manifest.
- User-Geräte haben keine Integrations-/Plugin-Daten; im Protokoll gibt es dafür keine Nachricht (`crates/wsd-net/src/protocol.rs`).

## Architektur
```
wsd-actions/src/integrations/schema.rs
  operations(provider) -> &[OperationSpec { name, label, fields: &[FieldSpec] }]
  FieldSpec { name, label, kind: Text | Number{min,max} | Bool | Select { source: OptionSource } }
  OptionSource: ObsScenes | ObsInputs | ObsSceneItems{scene_field} | SpotifyPlaylists | SpotifyDevices
              | TwitchCategories (Suche) | DiscordVoiceChannels
IntegrationWorker::list_options(source, query) -> Vec<Choice { value, label }>
Protokoll: OptionsRequest { request_id, target: Integration{source} | Plugin{plugin_id, action_id, field},
                            settings, query }
           OptionsResponse { request_id, choices, error }
```

## Schritte
1. **schema** – Operation-/Feld-Tabelle für alle vier Provider (aus `docs/actions.md`), Test: jede Operation des Workers hat ein Spec.
2. **list-options** – OBS: `GetSceneList`, `GetInputList`, `GetSceneItemList`; Spotify: `/me/playlists`, `/me/player/devices`; Twitch: `search/categories?query=`; Discord RPC: `GET_GUILDS` + `GET_CHANNELS` (nur Voice). Ergebnisse 30 s cachen.
3. **editor-ui** – Operation als ComboBox; Felder je `FieldSpec`; `Select` als durchsuchbare ComboBox mit Lade-/Fehlerzustand („OBS nicht verbunden“ → Freitext erlaubt). JSON-Editor bleibt unter „Erweitert“.
4. **protocol** – `OptionsRequest`/`OptionsResponse`; Host beantwortet nur zugelassene User/Admins (keine Clients), Rate-Limit 5/s pro Gerät, nur Namen/IDs, keine Tokens. Protokoll-Doku + Versionshinweis.
5. **plugins** – Manifest-Schema-Erweiterung: `enum` → Select; `"x-wsd-options": "dynamic"` → `options(action-id, field, settings-json, query)` aus WIT 0.2 (#11). Einfacher Formular-Renderer für JSON-Schema (string, number, boolean, enum), JSON-Editor als Fallback. Remote-User: Host ruft `options()` auf.
6. **i18n/docs** – `de.po`, `docs/actions.md`, `docs/protocol.md`, `docs/plugin/plugin-api.md`, Wiki (#15).
7. **verify** – Tests: Schema-Abdeckung, `list_options` mit Mock-OBS/HTTP, Protokoll-Roundtrip, User bekommt Liste, Client wird abgewiesen, Plugin-`options()` mit Test-Plugin. Manuell: User-Gerät wählt OBS-Szene aus Liste.

## Abnahme
- OBS-Szene, Spotify-Playlist, Twitch-Kategorie, Discord-Kanal und ein Plugin-Feld lassen sich am Host **und** am User-Gerät aus Listen wählen.

## Stand der Umsetzung
- Fertig: Schema für alle vier Integrationen, Worker-Listen mit 30-s-Cache,
  typisierte GUI-Felder, Freitext-Fallback, JSON unter „Erweitert“,
  statischer Plugin-Formular-Renderer (`string`/`number`/`boolean`/`enum`),
  `OptionsRequest`/`OptionsResponse` für User-Geräte, Freigabe nur für
  User/Admin, Limit 5/s pro Gerät, GUI- und Headless-Host.
- Fertig: dynamische Plugin-Funktion `options()` im WIT-0.2-Worker, GUI- und
  Headless-Routing, gleiche Größen- und Rate-Limits sowie Test-Plugin-Abnahme.
- Die separate Live-Abnahme mit echten externen Provider-Konten ist eine
  Betreiberprüfung und verhindert keine weitere Umsetzung des Issues.

## Risiken / Hinweise
- Protokolländerung → Host und User brauchen dieselbe Version (exakter `app_version`-Abgleich).
- WIT-Änderung (`options`) zusammen mit #11 in `wsd:plugin@0.2.0` veröffentlichen.

## Abhängigkeiten
- Nach #17 (verbundene Integrationen). Plugin-Teil nach #11.
- Protokolländerung vor dem Web-Client (#14/#19) einplanen.
