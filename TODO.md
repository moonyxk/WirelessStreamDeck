# TODO – Offene Arbeiten

Stand: 2026-12-03.

Diese Liste bündelt offene Implementierung, Abnahmen und Owner-Aufgaben. Die
Detailpläne, Abhängigkeiten und technischen Abnahmekriterien stehen in
`docs\issue_plans\README.md` und den dort verlinkten Plänen.

## Owner-, Konfigurations- und Release-Aufgaben

### Supabase und Admin-Login
- [ ] Lokale `.env` mit `WSD_SUPABASE_URL` und `WSD_SUPABASE_ANON_KEY` vervollständigen.
- [ ] Prüfen, dass `ADMIN_SIGNING_KEY` in Vercel und `WSD_ADMIN_PUBKEY` im App-Build aus demselben `cargo xtask admin-keygen`-Lauf stammen.
- [ ] Vercel-Variablen `ADMIN_USERNAME`, `ADMIN_PASSWORD` und `ADMIN_SESSION_SECRET` (mindestens 32 Zeichen) setzen bzw. prüfen.
- [ ] Optional `WSD_AUTH_URL` als GitHub-Variable setzen; Standard ist `https://wsd.service-runner.org/auth`.

### Plugin-, npm- und Galerie-Releases
- [ ] `WSD_PLUGIN_PUBKEY` als GitHub-Variable und in der lokalen `.env` setzen; für die Website auch in Vercel konfigurieren.
- [ ] `WSD_PLUGIN_SIGNING_KEY` ausschließlich als Secret im Repository `moonyxk/wsd-plugins` hinterlegen.
- [ ] `WSD_PLUGIN_RELEASE_TAG` und `WSD_PLUGIN_RELEASE_SHA256` als Repository-Variablen in `moonyxk/wsd-plugins` für die gepinnte Release-CLI setzen.
- [ ] `NPM_TOKEN` als GitHub-Secret im Hauptrepository für die Releases von #3 und #6 setzen.
- [ ] Vercel-Variable `GITHUB_PLUGINS_TOKEN` mit ausschließlich `contents:write` auf `moonyxk/wsd-plugins` konfigurieren; optional `GITHUB_PLUGINS_READ_TOKEN` für höhere Leselimits setzen.
- [ ] Nach Host-Bridge-, App- und CLI-Abnahme das signierte PowerPoint-Paket `powerpoint-v0.1.0` veröffentlichen und `index.json` aktualisieren.

### Copilot und optionale Integrationen
- [ ] `COPILOT_ASSIGN_TOKEN` als GitHub-Secret setzen und die Bug-Zuweisung mit einem Test-Issue prüfen; `COPILOT_MODEL` ist optional.
- [ ] Optional `WSD_UPDATE_PUBLIC_KEY`/`WSD_UPDATE_SIGNING_KEY` für signierte App-Updates einrichten.
- [ ] Optional Spotify-, Twitch- und Discord-Client-IDs in der Build-Konfiguration ergänzen.

## Ausstehende Abnahmen bereits geschlossener Issues

Die Issues bleiben auf GitHub geschlossen; diese dokumentierten Betriebs- und
Abnahmepunkte sind noch offen.

- [ ] **#6:** Doppelklick und Dateizuordnung für `.wsd` unter Linux und macOS praktisch prüfen; Signatur- und npm-Voraussetzungen siehe oben.
- [ ] **#8:** MSI-Installation und -Upgrade, Benachrichtigung bei verborgenem Fenster sowie Tray-Verhalten unter Windows/Linux/macOS manuell prüfen. Die fehlende WiX-Checkbox ist bewusst durch `AUTOSTART=0` ersetzt.
- [ ] **#10:** Nach Einrichtung von `COPILOT_ASSIGN_TOKEN` die automatische Copilot-Zuweisung mit einem Test-Bug-Issue Ende zu Ende prüfen.
- [ ] **#11:** Signiertes offizielles Plugin veröffentlichen und Installation/Freigabe einer Input-Capability mit echten Stream-Deck-Tasten abnehmen.
- [ ] **#12:** PowerPoint-Automation auf macOS und Plugin-Ende-zu-Ende mit einem physischen Stream Deck testen; den bereits bestandenen Windows-365-Test nicht wiederholen.
- [ ] **#13:** Nach Vercel-Konfiguration einen echten Admin-Upload und den vollständigen Release-/Galerie-Ablauf prüfen.
- [ ] **#17:** OBS-Auto-Connect nach einem App-Neustart mit einer echten OBS-Instanz prüfen.
- [ ] **#18:** Auswahllisten und Remote-User-Picker mit echten OBS-, Spotify-, Twitch- und Discord-Konten/Geräten abnehmen.

## Offene geplante Issues

Empfohlene Reihenfolge: **#7 → #4 → #25 → #9 → #3**. Danach #14/#19
(abhängig von #4, #9 und #18); #23 vor #24. #15 läuft fortlaufend.

### Phase 4 – Rollen und Netzwerk
- [ ] **#7 – Rolle „Lokal“:** Offline-Rolle für Deck und Aktionen am selben PC implementieren; kein Netzwerk, Pairing oder Raum. Rollenwechsel, Onboarding, GUI/Headless und Tests/Doku ergänzen.
- [ ] **#4 – LAN-Modus:** Cloud/LAN-Wahl, mDNS, lokaler WebSocket, lokales Pairing und E2E-Verschlüsselung umsetzen. Host und Pi müssen im selben Netz auch ohne Internet funktionieren; manueller IP-Fallback und Pairing-Rate-Limit einbeziehen.
- [ ] **#25 – Physische Client-Decks:** Client-GUI um DeckRegistry, Hotplug, mehrere physische Decks und Eingabe-/Renderweiterleitung ergänzen; virtuelles Deck als Fallback erhalten. Nach #4, vor #9.
- [ ] **#9 – Mehrere Hosts:** Bis zu drei Hosts pro Client, unabhängige Verbindungen und Host-Wechsel per konfigurierbarer Taste umsetzen; Hardware-Deck ohne gewählte Switch-Taste sperren. Nach #4 und #25.
- [ ] **#3 – TUI-Abnahme:** Desktop-Host ↔ TUI mit zwei Geräten koppeln und Pairing, Tastendruck und Seitenwechsel prüfen; danach `npx wireless-stream-deck tui` auf einer frischen Distro abnehmen und Issue schließen. `NPM_TOKEN` siehe oben.

### Phase 5 – Web-Client
- [ ] **#14/#19 – Web-Client und WebHID:** `/virtual-deck` mit WASM-Protokoll/Krypto, Pairing, Live-Deck, PWA und optionalem WebHID umsetzen. Desktop-Host ↔ Browser sowie echtes Deck manuell Ende zu Ende testen; App-Versionen müssen übereinstimmen.

### Phase 6 – Geräteübersicht und Diagnose
- [ ] **#23 – Live-Geräteliste:** Online/Pending/Offline, Name, Rolle, Modelle, App-Version und Konfigurationsrevision in Verbindungen/Einstellungen live anzeigen.
- [ ] **#24 – Besseres Logging:** Strukturierte, rotierende Logs und Diagnose-Export ergänzen; Remote-Logs nur für System-Admins, mit Redaction und ohne Secrets. Nach #23.

### Laufende Arbeit und Sammel-Issue
- [ ] **#15 – Wiki:** GitHub-Wiki aktivieren und erste Seite anlegen, danach Sync-Workflow starten. Fehlende DE/EN-Inhalte und Screenshots zu #3, #4, #7–#9, #14/#19 und #23/#25 ergänzen sowie kontextbezogene „?“-Hilfe in den App-Seiten einbauen.
- [ ] **#16 – Fix/Change:** Erst schließen, wenn alle Sub-Issues erledigt sind. #17/#18 sind geschlossen; #20 und #25 bleiben offen.
- [ ] **#20 – Builds mit/ohne Domain:** Mit dem Projektinhaber den Scope freigeben, danach einen Einzelplan erstellen und zwei Build-Varianten samt Admin-Freigabe für Domain-Nutzer, Login und Projektübersicht umsetzen. #20 ist Sub-Issue von #16.

## Noch zu klärende Issues ohne freigegebenen Einzelplan

- [ ] **#26 – Release-Dateien beschreiben:** Mit dem Projektinhaber klären, welche Datei-/Plattformzuordnung in den Releases angezeigt werden soll; danach umsetzen und Planindex aktualisieren.
- [ ] **#27 – Räume über die Website erstellen:** Das Issue nennt nur ein Raspberry-Pi-Host-Szenario. Gewünschten Ablauf und Abnahmekriterien mit dem Projektinhaber klären; danach planen und umsetzen.
- [ ] Für #20, #26 und #27 nach der Klärung Einzelpläne gemäß `docs\issue_plans\HOWTO.md` anlegen und `docs\issue_plans\README.md` aktualisieren.

## Nicht als offene Arbeit aufgenommen

- #5 ist als dokumentierte Entscheidung erledigt; der zugrunde liegende Fehler aus #21/#22 ist behoben.
- #1 und #2 sind im Issue-Planindex bewusst ignoriert.
