# Issue-Pläne

Pläne und Reihenfolge der offenen GitHub-Issues. Stand des Audits: 2026-12-02.
Abgeschlossene, einzeln gelöste Issues werden nach Abschlussprüfung als
Zusammenfassung unten dokumentiert; ihre einzelnen Plan-Dateien werden danach
gelöscht. Die Git-Historie bleibt unverändert.

## Neuen Plan anlegen

Anleitung: [HOWTO.md](HOWTO.md). Kurzform: Issue lesen → Code analysieren →
Projektinhaber fragen → `<NN>-<slug>.md` nach HOWTO schreiben → diese README
(Übersicht, Zusammenhänge, Reihenfolge und Restpunkte) aktualisieren.

## Offene oder weiterlaufende Pläne

| Aufgaben-Nr. | Issue | Titel | Plan | Status |
|---:|---|---|---|---|
| 1 | #3 | Headless/Command Line for AnyDistro | [03-tui-client.md](03-tui-client.md) | Code/Build umgesetzt; Issue bleibt offen, manuelle Zwei-Geräte- und `npx`-Abnahme fehlen |
| 2 | #4 | Only-LAN-Verbindung | [04-lan-mode.md](04-lan-mode.md) | Nicht gemacht |
| 5 | #7 | Nur am PC nutzen (Rolle „Lokal“) | [07-local-role.md](07-local-role.md) | Nicht gemacht |
| 7 | #9 | Ein Client, mehrere Hosts | [09-multi-host.md](09-multi-host.md) | Nicht gemacht |
| 12 | #14 + #19 | Web-Client + WebHID | [14-19-web-client.md](14-19-web-client.md) | Nicht gemacht |
| 13 | #15 | Wiki (Hilfeseiten) | [15-wiki.md](15-wiki.md) | Grundgerüst; Inhalte und kontextbezogene „?“-Hilfe werden laufend ergänzt |
| 14 | #16 | Fix/Change (Sammel-Issue) | [16-fix-change.md](16-fix-change.md) | #17/#18 erledigt; #20/#25 bleiben offen und verhindern den Abschluss |
| 17 | #23 + #24 | Live-Geräteliste + besseres Logging | [23-24-realtime-devices-logging.md](23-24-realtime-devices-logging.md) | Nicht gemacht |
| 18 | #25 | Client mit angeschlossenem Stream Deck | [25-client-physical-decks.md](25-client-physical-decks.md) | Nicht gemacht |

Ohne Plan (bewusst ignoriert):

- **#1 Zukunfts Ideen** – nur Sammel-Issue für Ideen.
- **#2 Checken** – ignoriert. Die darin genannte fehlende Plugin-Liste wurde durch
  #18 überarbeitetes Protokoll und durch #11 Plugin-Kataloge bearbeitet.
- **#20 Zwei Build-Versionen mit/ohne Domain** – ist auf GitHub ein Sub-Issue
  von #16, hat aber noch keinen freigegebenen Einzelplan.

## Abgeschlossen und geprüft

Die folgenden Issue-Pläne wurden gegen Code, Tests, Dokumentation und GitHub-Status
geprüft. Die Issue-spezifischen Plan-Dateien wurden anschließend gezielt entfernt;
offene Betreiber-/Ownerpunkte stehen hier, nicht nur in der Git-Historie.

| Issue | Ergebnis und dauerhafter Nachweis | Restpunkt nach Abschluss |
|---|---|---|
| #5 TurboRepo | Keine Einführung. Entscheidung mit Messwerten in [decisions.md](../decisions.md); Issue geschlossen. | Keiner. Optional neu bewerten, sobald mindestens zwei JS-Pakete voneinander abhängen oder der Web-CI-Job über drei Minuten braucht. |
| #6 `.wsd` + Doppelklick | Sicheres ZIP/Ed25519-Format, `wsd-plugin`, Host-Installationsdialog, Dateizuordnungen, Release/npm; dokumentiert in [plugin-api.md](../plugin/plugin-api.md) und [build-and-release.md](../build-and-release.md). | `WSD_PLUGIN_PUBKEY`, `WSD_PLUGIN_SIGNING_KEY`, `NPM_TOKEN`; Linux/macOS-Doppelklick weiterhin reale Betreiberprüfung. |
| #8 Tray + Autostart | Close-to-Tray, erstes Autostart-Prompt, Menü, Benachrichtigung, MSI-Autostart und Upgrade-Erhalt; dokumentiert in [architecture.md](../architecture.md). | **Dokumentierte Abweichung:** statt sichtbarer WiX-Checkbox gibt es die Property `AUTOSTART` (Default `1`, `msiexec ... AUTOSTART=0`). MSI-/Tray-Abnahme unter Windows/Linux/macOS bleibt manuell. |
| #10 Bugs melden | Issue-Form, URL-Prefill, Hilfe-/Debug-UI, Website-Link und Copilot-Workflow; dokumentiert in [ai-workflow.md](../ai-workflow.md) und [build-and-release.md](../build-and-release.md). | `COPILOT_ASSIGN_TOKEN`, optional `COPILOT_MODEL`, Live-Test mit neuem Bug-Issue. |
| #11 Pre-Made Plugins | WIT 0.2, Capabilities, Freigaben, Status/Options, SDK, Recovery und offizielles Repo `moonyxk/wsd-plugins`; dokumentiert in [plugin-api.md](../plugin/plugin-api.md) und [security.md](../security.md). | Signing-/Public-Key und reale signierte Veröffentlichung; Plugin-/Input-Abnahme mit echten Deck-Tasten. |
| #12 PowerPoint | Host-Bridge plus offizielles Plugin und Wiki; Windows/PowerPoint-365-Live-Workflow geprüft, siehe [PowerPoint.md](../wiki/de/PowerPoint.md). | macOS-Automation/Laufzeit sowie End-to-End über ein physisches Stream Deck bleibt Betreiberprüfung. macOS-Laser ist ausdrücklich nicht skriptbar. |
| #13 Plugin-Galerie | Website-/Admin-/App-Galerie, sichere Upload-/Download-Prüfung und Updatehinweis; dokumentiert in [vercel.md](../vercel.md) und [plugin-api.md](../plugin/plugin-api.md). | Vercel `GITHUB_PLUGINS_TOKEN`, `WSD_PLUGIN_PUBKEY`; reale Upload-/Release-Abnahme nach konfigurierten Secrets. |
| #17 Integrationsdaten | Vault-Migration, gespeicherte OBS-Zugangsdaten, Auto-Connect, Backoff, Vergessen; dokumentiert in [actions.md](../actions.md) und der Wiki-Seite [Integrationen](../wiki/de/Integrationen.md). | Automatischer OBS-Connect gegen eine reale OBS-Instanz manuell verifizieren. |
| #18 Auswahllisten | Typisierte Integrations-/Plugin-Felder, Host-Listen, User-Protokoll, Rate-Limit, WIT-`options()` und Plugin-Katalog; dokumentiert in [actions.md](../actions.md), [protocol.md](../protocol.md) und [plugin-api.md](../plugin/plugin-api.md). | OBS/Spotify/Twitch/Discord und Remote-User-Picker gegen echte Konten/Geräte manuell verifizieren. |

## Zusammenhänge

```mermaid
graph LR
  subgraph Integrationen
    I17["#17 Credentials + Auto-Connect"] --> I18["#18 Auswahlfelder"]
    I16["#16 Sammel"] -.- I17
    I16 -.- I18
    I20["#20 Build mit/ohne Domain"] -.-> I16
    I25B["#25 Physische Client-Decks"] -.-> I16
  end
  subgraph Plugins
    I6["#6 .wsd + wsd-plugin"] --> I11["#11 Capabilities + wsd-plugins"]
    I11 --> I12["#12 PowerPoint"]
    I6 --> I13["#13 Galerie"]
    I11 --> I13
    I11 --> I18
  end
  subgraph Netzwerk
    I7["#7 Rolle Lokal"] --> I4["#4 LAN-Modus"]
    I4 --> I25["#25 Physische Client-Decks"]
    I25 --> I9["#9 Multi-Host"]
    I9 --> I3["#3 TUI-Client"]
    I4 --> I19["#14/#19 Web-Client"]
    I9 --> I19
  end
  subgraph Status + Diagnostik
    I23["#23 Live-Geräteliste"] --> I24["#24 Besseres Logging"]
    I24 --> I10
  end
  I5["#5 TurboRepo"] --> I3
  I5 --> I6
  I6 -. npm-Pipeline .- I3
  I18 -. Protokoll .- I19
  I10["#10 Bug-Link + Hilfe-Menü"] --> I15["#15 Wiki"]
```

## Querschnittsthemen

- **Protokoll:** Host und Geräte vergleichen `app_version` exakt. #18 ist
  umgesetzt; #4/#9/#14/#19 müssen ihre Änderungen vor einem gemeinsamen Release
  koordinieren.
- **`wsd-net`:** #4 (Relay-Trait) und #19 (WASM-Feature-Gates) ändern denselben
  Crate; #4 bleibt zuerst.
- **WIT:** `wsd:plugin@0.2.0` bündelt Capabilities/Imports (#11) und `options()`
  (#18) und ist umgesetzt.
- **npm:** #3 (`wireless-stream-deck`) und #6 (`wsd-plugin`) teilen die
  Release-Logik und `NPM_TOKEN`.
- **Signaturen:** `WSD_PLUGIN_PUBKEY` + `WSD_PLUGIN_SIGNING_KEY` sind Voraussetzung
  für offizielle Releases der #11/#12/#13-Pipeline.
- **Rollen:** #7 (Lokal) muss in #8, #17, #6 und #11 sowie in den kommenden
  Plugin-/Deck-Flows wie Host behandelt werden.
- **Physische Client-Decks:** #25 nutzt GUI und Headless dieselbe `DeckRegistry`;
  virtuelle Vorschau bleibt Fallback.
- **Wiki (#15):** jedes Feature aktualisiert DE/EN und prüft interne Links.
- **Live-Geräte/Logging (#23/#24):** Präsenz und Diagnostik enthalten keine
  Secrets; Remote-Logs bleiben System-Admin-geschützt.

## Secrets und Variablen

| Name | Ort | Verwendung |
|---|---|---|
| `NPM_TOKEN` | GitHub-Secret | #3, #6 |
| `WSD_PLUGIN_PUBKEY` | GitHub-Variable + `.env` | #6, #11, #12, #13 |
| `WSD_PLUGIN_SIGNING_KEY` | Secret in `moonyxk/wsd-plugins` | Offizielle Plugin-Releases |
| `GITHUB_PLUGINS_TOKEN` | Vercel-Env | #13 Admin-Upload |
| `GITHUB_PLUGINS_READ_TOKEN` | Vercel-Env, optional | höhere GitHub-Leselimits |
| `WSD_PLUGIN_RELEASE_TAG`, `WSD_PLUGIN_RELEASE_SHA256` | GitHub-Repo-Variablen in `wsd-plugins` | gepinnte `wsd-plugin`-Release-CLI |
| `COPILOT_ASSIGN_TOKEN`, `COPILOT_MODEL` | GitHub-Secret/-Variable | #10 |

## Empfohlene Reihenfolge

| Phase | Stand |
|---|---|
| 1 – Schnelle Gewinne | **Erledigt:** #5 → #10 → #8. |
| 2 – Integrationen | **Implementierung erledigt:** #17 → #18. `#16` bleibt offen, weil dessen GitHub-Sammel-Issue zusätzlich #20 und #25 enthält. |
| 3 – Plugin-Pipeline | **Erledigt:** #6 → #11 → #13 → #12. Owner-/Livepunkte stehen in der Abschlusstabelle. |
| 4 – Rollen + Netzwerk | **Nächste offene Phase:** #7 → #4 → #25 → #9 → #3 (nur Abschlussabnahme). |
| 5 – Web-Client | #14/#19 nach #4 sowie #18/#9. Alternative: direkt nach #4, danach #25/#9/#3. |
| 6 – Status + Diagnostik | #23 → #24. |
| Laufend | #15: Inhalte und kontextbezogene Hilfe nach jedem Feature. |

## Audit- und Aufbewahrungsregel

- Ein Einzelplan wird nur nach Issue-Schluss und dokumentiertem Abnahme-Audit
  entfernt.
- Davor müssen Implementierungsnachweis, bekannte Abweichung und sämtliche
  Owner-/manuellen Restpunkte in dieser README oder der jeweiligen
  Architektur-/Release-Doku stehen.
- Offene Issues und Sammel-Issues behalten ihren Plan. Dazu gehören #3 (manuelle
  Abnahme), #15 und #16 auch dann, wenn einzelne Unterissues schon erledigt sind.
