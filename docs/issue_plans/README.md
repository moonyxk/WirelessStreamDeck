# Issue-Pläne

Pläne für die offenen GitHub-Issues. Stand: 2026-11-30. Jeder Plan enthält die mit dem Projektinhaber geklärten Entscheidungen.

## Neuen Plan anlegen
Anleitung: [HOWTO.md](HOWTO.md). Kurzform: Issue lesen → Code analysieren → Projektinhaber fragen →
`<NN>-<slug>.md` nach dem Aufbau in HOWTO schreiben → diese README (Übersicht, Graph, Reihenfolge) aktualisieren.

## Übersicht
| Aufgaben-Nr. | Issue | Titel | Plan | Art | Status |
|---|---|---|---|---|---|
| 1 | #3 | Headless/Command Line for AnyDistro | [03-tui-client.md](03-tui-client.md) | Feature | Umgesetzt |
| 2 | #4 | Only-LAN-Verbindung | [04-lan-mode.md](04-lan-mode.md) | Feature (Netzwerk) | Nicht gemacht |
| 3 | #5 | TurboRepo? | [05-turborepo.md](05-turborepo.md) | Evaluierung | Umgesetzt |
| 4 | #6 | Plugins als `.wsd` + Doppelklick-Installation | [06-wsd-plugin-package.md](06-wsd-plugin-package.md) | Feature (Plugins) | Umgesetzt |
| 5 | #7 | Nur am PC nutzen (Rolle „Lokal“) | [07-local-role.md](07-local-role.md) | Feature | Nicht gemacht |
| 6 | #8 | Tray (mit Windows-Start) | [08-tray-autostart.md](08-tray-autostart.md) | Feature | Umgesetzt |
| 7 | #9 | Ein Client, mehrere Hosts | [09-multi-host.md](09-multi-host.md) | Feature (Netzwerk) | Nicht gemacht |
| 8 | #10 | Link zum Bugs-Melden | [10-bug-report-link.md](10-bug-report-link.md) | Feature + Workflow | Umgesetzt |
| 9 | #11 | Pre-Made Plugins (Sammel-Issue) | [11-premade-plugins.md](11-premade-plugins.md) | Feature (Plugins) | Grundlage umgesetzt |
| 10 | #12 | PowerPoint (Sub-Issue von #11) | [12-powerpoint-plugin.md](12-powerpoint-plugin.md) | Plugin | Nicht gemacht |
| 11 | #13 | web/plugins (Galerie) | [13-plugin-gallery.md](13-plugin-gallery.md) | Web + App | Umgesetzt |
| 12 | #14 + #19 | Web-Client + WebHID | [14-19-web-client.md](14-19-web-client.md) | Feature (bestehender Plan) | Nicht gemacht |
| 13 | #15 | Wiki (Hilfeseiten) | [15-wiki.md](15-wiki.md) | Doku | Teilweise (Grundgerüst) |
| 14 | #16 | Fix/Change (Sammel-Issue) | [16-fix-change.md](16-fix-change.md) | Sammel-Issue | Nicht gemacht |
| 15 | #17 | Host speichert Integrationsdaten (Sub-Issue von #16) | [17-integration-credentials.md](17-integration-credentials.md) | Fix | Umgesetzt |
| 16 | #18 | Auswahlfelder statt JSON (Sub-Issue von #16) | [18-integration-pickers.md](18-integration-pickers.md) | Fix/Feature | Umgesetzt |
| 17 | #23 + #24 | Live-Gerateliste + besseres Logging | [23-24-realtime-devices-logging.md](23-24-realtime-devices-logging.md) | Live-Status + Debug | Nicht gemacht |
| 18 | #25 | Client mit angeschlossenem Stream Deck | [25-client-physical-decks.md](25-client-physical-decks.md) | Feature (Deck/GUI) | Nicht gemacht |

Ohne Plan (bewusst ignoriert):
- **#1 Zukunfts Ideen** – nur Sammel-Issue für Ideen.
- **#2 Checken** – ignoriert. Hinweis: User-Geräte bekommen aktuell keine Plugin-Liste vom Host; #18 berührt das teilweise.

## Zusammenhänge
```mermaid
graph LR
  subgraph Integrationen
    I17["#17 Credentials + Auto-Connect"] --> I18["#18 Auswahlfelder"]
    I16["#16 Sammel"] -.- I17
    I16 -.- I18
  end
  subgraph Plugins
    I6["#6 .wsd + wsd-plugin"] --> I11["#11 Capabilities + wsd-plugins-Repo"]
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
    I23["#23 Live-Gerateliste"] --> I24["#24 Besseres Logging"]
    I24 --> I10
  end
  I5["#5 TurboRepo"] --> I3
  I5 --> I6
  I6 -. npm-Pipeline .- I3
  I18 -. Protokoll .- I19
  I10["#10 Bug-Link + Hilfe-Menü"] --> I15["#15 Wiki"]
```

## Querschnittsthemen
- **Protokolländerungen** (#4 Relay/LAN, #9 Multi-Host, #18 `OptionsRequest`, #14/#19 Web-Client): Host prüft `app_version` exakt → alle Geräte brauchen dieselbe Version. Möglichst gebündelt in einem Release.
- **`wsd-net`-Umbau**: #4 (Relay-Trait) und #19 (WASM-Feature-Gates) ändern dasselbe Crate → #4 zuerst.
- **WIT `wsd:plugin@0.2.0`**: Capabilities/Imports (#11) und `options()` (#18) in **einer** Version.
- **npm-Pipeline**: #3 (`wireless-stream-deck`) und #6 (`wsd-plugin`) nutzen dieselbe Release-Logik, Secret `NPM_TOKEN`.
- **Signaturschlüssel**: #6 führt den offiziellen Plugin-Key ein (`WSD_PLUGIN_PUBKEY` / `WSD_PLUGIN_SIGNING_KEY`), genutzt von #11 und #13.
- **Rollen**: #7 (Lokal) muss in #8, #17, #6 und #11 überall wie Host behandelt werden.
- **Physische Client-Decks** (#25): GUI und Headless nutzen dieselbe `DeckRegistry`; virtuelle Vorschau bleibt der Fallback.
- **Wiki (#15)**: jedes Feature-Issue bekommt den Schritt „Wiki-Seite aktualisieren“.
- **Live-Geräte + Logging** (#23/#24): Peer-Präsenz und Diagnostikdaten dürfen keine Secrets enthalten; Remote-Logs bleiben System-Admin-geschützt.

## Neue Secrets/Variablen (Projektinhaber)
| Name | Wo | Für |
|---|---|---|
| `NPM_TOKEN` | GitHub-Secret | #3, #6 |
| `WSD_PLUGIN_PUBKEY` | GitHub-Variable + `.env` | #6 |
| `WSD_PLUGIN_SIGNING_KEY` | Secret in `moonyxk/wsd-plugins` | #6, #11 |
| `GITHUB_PLUGINS_TOKEN` | Vercel-Env | #13 (Upload) |
| `COPILOT_ASSIGN_TOKEN`, `COPILOT_MODEL` | GitHub-Secret/-Variable | #10 |

## Empfohlene Reihenfolge
| Phase | Issues | Warum |
|---|---|---|
| 1 – Schnelle Gewinne | **#5** → **#10** → **#8** | #5 ist nur eine Entscheidung und legt die npm-Struktur fest. #10 schafft das Hilfe-Menü, das #15 braucht. #8 ist unabhängig und klein. |
| 2 – Integrationen | **#17** → **#18** (schließt **#16**) | Behebt bestehende Schwächen. #18 braucht verbundene Integrationen aus #17. Plugin-Teil von #18 kann bis nach #11 warten. |
| 3 – Plugin-Pipeline | **#6 (umgesetzt)** → **#11 (Grundlage umgesetzt)** → **#13 (umgesetzt)** → **#12** | `.wsd`, Signatur und #11-Capability-Grundlage sind umgesetzt; das externe `wsd-plugins`-Repo steht. Die Galerie (#13) ist mit dem absichtlich leeren/stub-freien Index lauffähig. PowerPoint (#12) veröffentlicht das erste Plugin später. |
| 4 – Rollen + Netzwerk | **#7** → **#4** → **#25** → **#9** → **#3** | #7 vereinfacht die Startlogik, bevor #4 den Transport umbaut. #25 integriert physische und virtuelle Client-Decks. #9 baut danach die Switch-Taste pro Deck auf. Die TUI (#3) kommt zuletzt und übernimmt den stabilisierten Deck-/Multi-Host-Pfad. |
| 5 – Web-Client | **#14/#19** | Nach #4 (ein `wsd-net`-Umbau statt zwei) und nach #18/#9 (stabiles Protokoll). |
| 6 – Status + Diagnostik | **#23** → **#24** | #23 nutzt vorhandene Presence-/Hello-Daten. #24 baut auf dieser Oberfläche und der Diagnostikfläche auf. |
| Laufend | **#15** | Grundgerüst nach #10, Inhalte nach jeder Phase. |

Alternative: Ist der Web-Client wichtiger, kann Phase 5 direkt nach #4 kommen; #25, #9 und #3 folgen danach.
