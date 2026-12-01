# Entscheidungslog

Antworten aus der Planungsphase (Stand: 2026-11-30). Wer eine Entscheidung ändert, ergänzt hier einen neuen Eintrag, statt alte zu löschen.

## Grundlagen
| Thema | Entscheidung |
|---|---|
| Name | Wireless Stream Deck |
| Sprache | Rust |
| GUI | egui (eframe) + fastframe-Crates (https://fastframe.dev/) |
| App-Struktur | Ein Programm, die Rolle wird beim Start bzw. in den Einstellungen gewählt |
| Rollen | Host (genau 1) führt aus und darf bearbeiten. Client (n) hat das Deck. User (n) bearbeitet remote wie der Host, auf seinem Gerät wird aber nichts ausgeführt. |
| Admin | Stufe innerhalb der User-Rolle (*User* / *Admin*), wird vom Host vergeben |
| Mengen | 1 Host : mehrere Clients/Decks : mehrere User |
| Headless-Client | Ja. Erkennt selbst, ob ein Deck angeschlossen ist, zeigt Verbindungsdetails (Pairing-Code/Status) auf den Tasten und wird über das Deck bedient. |
| TUI-Client | Ja. Client-Rolle als ratatui/crossterm-Binary ohne GUI/GTK; Veröffentlichung auch über npm. |
| Virtuelles Deck | Ja, in der GUI (zum Testen und als Ersatz-Deck) |

## Verbindung und Daten
| Thema | Entscheidung |
|---|---|
| Transport | Supabase Realtime + Vercel für API und Website |
| Auth | Kein Account. Pairing per 6-stelligem Code bzw. Raum-ID + Passwort |
| Konfliktlösung | Live-Sync, letzte Änderung gewinnt |
| Speicherung | Lokal beim Host (Datei) + verschlüsselter Sync über die Supabase-Tabelle |
| Sicherheit | E2E-verschlüsselt. Shell und andere sensible Aktionen erfordern eine Anfrage, die nur Host **oder** Admin annehmen dürfen. Freigabe auch befristet (z. B. 30 min), danach erneut anfragen. |
| Vercel | Landingpage + Downloads + kleine API (Pairing, Rate-Limit) |
| Supabase-Setup | SQL-Migrationen liegen im Repo, der Projektinhaber führt sie aus und trägt URL/Key als Secret ein |

## Funktionen
| Thema | Entscheidung |
|---|---|
| Hardware | Original/MK.2 (15), Mini (6), XL (32), + (Drehregler + Touchstrip), Neo |
| Stream Deck + | Drehregler frei belegbar (Lautstärke, Scrollen, Hotkey links/rechts) + Touchstrip-Anzeige |
| Aktionen | Alle: Hotkey, Programm/Datei/Skript, URL, Text, Medien, Multi-Action, Ordner/Seiten, Shell, HTTP/Webhook, OBS, Toggle, Discord, Spotify, Twitch, Plugins. Ziel ist eine *möglichst große Auswahl*, also auch Systemfunktionen. |
| Darstellung | Eigene Bilder (PNG/JPG), animierte GIFs, Lucide-Icons, Text/Titel, Live-Status |
| Profile | Ja, mit Umschalten über eine Taste |
| App-Sprache | Deutsch + Englisch (fastframe-i18n) |

## Build, Release, Repo
| Thema | Entscheidung |
|---|---|
| Plattformen | Windows x64, Windows ARM64, Linux x64, Linux ARM64, Linux ARMv7, macOS Apple Silicon |
| Pakete | .msi + portable .zip, .deb, .rpm, AppImage, Flatpak, .tar.gz, .dmg, Pi-.deb (arm64 + armhf) mit systemd-Dienst |
| Version | `version.txt` ist die einzige Quelle und wird überallhin übernommen |
| Release | Bei Änderung von `version.txt` auf main: Tag + Release mit allen Paketen |
| Repo | https://github.com/moonyxk/WirelessStreamDeck, lokal `C:\.vscode\REPOS\WirelessStreamDeck` (einziger Projektordner) |
| Git | Nur `main`, direkte gezielte Commits, **ohne Co-authored-by**, globale Git-Identität |
| Docs | Alle Docs in `/docs`, außer README |
| Lizenz | MIT OR Apache-2.0 |
| Vorgehen | Meilensteine (siehe [milestones.md](./milestones.md)) |
| Monorepo-Tooling (#5) | **Kein Turborepo, keine npm-Workspaces.** Cargo-Workspace + `xtask` für Rust, eigenständige npm-Projekte (`web/`, `npm/<paket>/`). Messung 2026-11-30: lokal `web` typecheck 1,0 s, test 1,8 s, build 7,5 s; CI-Job „Web“ 21 s gegenüber „Rust checks“ 301 s und Packaging 135–777 s (Run `46522250143`). Turborepo cached Rust nicht, die npm-Wrapper (#3, #6) werden in CI erzeugt und haben keinen Task-Graph. Wiedervorlage: ab ≥ 2 voneinander abhängigen JS-Paketen mit eigenem Build oder Web-CI > 3 min. Zielstruktur: `web/`, `npm/wireless-stream-deck*`, `npm/wsd-plugin*`, WASM unter `web/public/wasm` (#19). |

## Ergänzungen der Umsetzung
| Thema | Entscheidung |
|---|---|
| egui/eframe | Version 0.37; die native App startet über die dokumentierte `eframe::run_native`-API. |
| Rust-Anforderung | Der Workspace verlangt Rust 1.98 oder neuer und folgt dem stabilen Toolchain-Kanal. |
| fastframe-Verteilung | `fastframe` ist noch nicht auf crates.io veröffentlicht. Beim Einsatz werden alle fastframe-Crates über einen gemeinsamen Git-Release-Tag eingebunden. |
| fastframe/egui-Ausrichtung | Der gemeinsame fastframe-Tag ist `v0.18.0`; dieser baut auf egui/eframe 0.37.0. Der Workspace ist gemeinsam aktualisiert, damit keine inkompatiblen egui-Typen parallel entstehen. |
| Config-Schema | Die erste aktuelle JSON-Schema-Version ist `1`. Fehlende/Version-0-Konfigurationen werden vor der Deserialisierung migriert; größere Versionen werden strikt abgewiesen. Zeitstempel werden als RFC3339 serialisiert. |
| LWW-Gleichstand | Der vorgesehene Vergleich `(updated_at, updated_by)` bleibt maßgeblich. Bei exaktem Gleichstand gewinnt das höhere `rev`, damit parallele Einträge desselben Geräts und Zeitstempels deterministisch bleiben. |
| Deck-Treiber | Das Hardware-Backend verwendet `elgato-streamdeck` 0.14.0 über `hidapi` 2.6.7. Das Bildformat und die Modellgeometrie kommen aus dem Treiber; eigene feste Pixelgrößen werden nicht dupliziert. |
| Deck-Assets | Physische und virtuelle Tasten teilen denselben RGBA-Renderer. Inter wird aus `fastframe-fonts`, die erlaubte Lucide-Auswahl aus `fastframe-icons` eingebettet. Die vier zugehörigen Lizenztexte werden mit jedem Paket ausgeliefert. |
| HID-Thread | `hidapi 2.6.7` bietet kein thread-sicheres HID-Backend. `PhysicalDeck` und seine Hotplug-Registry bleiben daher vollständig im dedizierten Deck-I/O-Thread; über die Threadgrenze gehen nur typisierte Befehle und Ereignisse. |
| Offline-Editor | Host und User teilen denselben lokalen Editor und dürfen Layouts ändern. Der Client erhält nur die virtuelle Deck-Ansicht und Eingabeereignisse. Das UI speichert nach 800 ms Debounce über den asynchronen fastframe-Datei-Writer. |
| GUI-Fastframe-Stack | M2c verwendet fastframe `v0.18.0` für i18n, Theme, Tray, Einzellauf und Logging. Übersetzungen werden zur Build-Zeit aus `/i18n` kompiliert; Tray und Einzellauf übergeben nur typisierte `show/wake`-Signale an egui. |
| Netzwerk-Crates | M3b verwendet Tokio 1.54, tungstenite 0.30 mit rustls, Reqwest 0.13 mit JSON/rustls, Argon2 0.6, XChaCha20-Poly1305 0.11 und ed25519-dalek 3.0. Diese Versionsfamilien werden gemeinsam gepinnt und getestet. |
| Realtime-Chunks | Rohdaten werden in 24-KiB-Blöcke geteilt. Dadurch bleibt nach JSON/Base64 und Verschlüsselung der Phoenix-Umschlag unter 64 KiB; jede Gruppe wird vor Index, Gesamtzahl, Länge und SHA-256 begrenzt. |
| Gerätefreigabe | GUI-Hosts stellen neue `Hello`-Nachrichten vorläufig zur Genehmigung und ignorieren alle weiteren Nachrichten bis dahin. Headless-Hosts mit absichtlich vorab gepaartem Raum-Schlüssel admit automatisch. |
| Sensible Scopes | Die Risikoentscheidung arbeitet auf kanonischen Action-SHA-256-Scopes (`shell`, `http`, `launch`, `system`, `plugin`). Config-Patches und verschachtelte Multi-Aktionen werden rekursiv geprüft; Host-Eingaben sind ausgenommen. |
| ACL-Signatur | M4 verwendet `wsd-acl-v1` mit Host-Ed25519, strukturierten `AclEntry`-Werten und RFC3339-Ablauf. `once` wird atomar beim lokalen Host-Zulassen verbraucht, `timed` wird periodisch bereinigt. |
| Action-Ausführung | M5 verwendet einen eigenen synchronen Host-Worker mit typisierten Jobs/Results. `enigo`, `open`, stdlib-Prozesse und Reqwest laufen nie im egui-Thread; externe Befehle werden getrennt als Argumente übergeben und haben Zeit-/Ausgabegrenzen. |
| Integrationen | M6 trennt Provider-Operationen vom schnellen Action-Worker. Ein eigener Tokio-Worker besitzt Vault, OAuth-/REST- und OBS-WebSocket-/Discord-IPC-Clients; der GUI-Thread sieht nur Status-/Result-Events ohne Tokens. |
| Gespeicherte Integrationen (#17) | Der Vault ist die einzige Quelle: OBS-Host, -Port und -Passwort liegen zusammen in `ObsCredentials`, nicht mehr in `settings.json`. Alte `obs_host`/`obs_port` werden beim Host-Start einmal übernommen, außer es sind die alten Defaults `127.0.0.1:4455` (die jeder Host geschrieben hatte; sie würden sonst bei allen „Wartet auf OBS“ auslösen). Hosts verbinden gespeicherte Provider beim Start automatisch (`settings.integrations.auto_connect`, Default an). OBS wird bei „nicht erreichbar“ leise mit 10 s → 60 s Backoff erneut versucht, andere OBS-Fehler beenden die Versuche. OAuth-Provider erneuern nur Tokens; scheitert das, heißt der Status „Neu anmelden“ statt endlos zu wiederholen. Ein leeres OBS-Passwortfeld behält das gespeicherte Passwort; „Entfernen“ löscht es sofort, „Trennen und vergessen“ löscht den ganzen Eintrag. |
| macOS-Runner | `macOS-14` ist im aktuellen Runner-Katalog nicht mehr als nativer Apple-Silicon-Runner geführt. Der Release-Build verwendet deshalb `macos-latest` mit dem ARM64-Target. |
| WiX-Version | MSI-Pakete werden mit WiX 6.0.2 gebaut. WiX 7 erzwingt zusätzlich eine explizite OSMF-EULA-Bestätigung; das Projekt akzeptiert für CI keine neue Lizenzbedingung im Namen des Projektinhabers. |
| ARMv7-Sysroot | Das offizielle Cross-ARMv7-Image basiert noch auf Ubuntu Xenial und bietet `libayatana-appindicator3-dev` nicht als ARMHF-Paket. Dieses nur für den späteren Tray benötigte Paket wird dort nicht vorinstalliert; bei M2c wird vor dem ARMv7-Bau ein getesteter Fallback gewählt, falls fastframe-tray es verlangt. |
| ARMv7-Deb | Das native Strip-/`dpkg-shlibdeps` des x64-Runners kann das Cross-ARMHF-Binary nicht analysieren. Die Pi-ARMv7-Variante wird daher unge-strippt mit expliziten glibc/libgcc-Abhängigkeiten gepackt; ARM64 bleibt nativ analysiert. |
| Flatpak-AppStream | Ubuntu 22.04 liefert flatpak-builder 1.2 mit dem veralteten Aufruf `appstream-compose`, während der SDK 24.08 dessen Ersatz bereitstellt. Die automatische AppStream-Cache-Erzeugung wird deshalb im Manifest deaktiviert; die unveränderten und separat validierten Metainfo-XML-Daten bleiben im Bundle enthalten. |
| Plugin-Capabilities | M7 führt WASM-Komponenten mit leerem WASI-Kontext ein. Netzwerk, Prozess, Dateisystem und Eingaben bleiben vollständig gesperrt, bis eine spätere WIT/Capability-API samt Berechtigungsmodell beschlossen ist. |
| Plugin-Installation (#6) | Der Host installiert im normalen UI nur geprüfte `.wsd`-ZIP-Pakete. Bereits installierte Plugin-Verzeichnisse bleiben zum Laden kompatibel; die Entwickler-API für Ordner bleibt bestehen. Pakete zeigen vor der atomaren Installation Name, Version, Signaturstatus und bekannte Capabilities. |
| Plugin-Signatur (#6) | `WSD_PLUGIN_PUBKEY` kann mehrere Base64-/Hex-Ed25519-Publisher-Keys enthalten (Schlüsselrotation). Fehlende/leere Konfiguration macht gültige Signaturen „unbekannt“, nicht ungültig. Der private offizielle Key `WSD_PLUGIN_SIGNING_KEY` existiert ausschließlich als GitHub-Secret in `moonyxk/wsd-plugins`; im App-Repository liegt kein privater Key und es wird kein offizielles Testpaket erzeugt. |
| Plugin-Galerie (#13) | Website und App lesen ausschließlich validierte Metadaten aus Root-`index.json` und Releases von `moonyxk/wsd-plugins` (10-min-Revalidate). Die Website ist nie Vertrauensquelle: Die App streamt höchstens 20 MiB in eine temporäre Datei und prüft SHA-256, `.wsd` und offizielle Signatur selbst, bevor sie den normalen Bestätigungsdialog öffnet. Admin-Uploads sind 4 MiB begrenzt, benötigen Session, offiziellen Public Key und den repo-spezifischen `GITHUB_PLUGINS_TOKEN`; sie erzeugen zunächst einen löschbaren Draft-Release. Ein leerer offizieller Index ist gültig; PowerPoint bleibt #12 und bekommt keinen Stub. |
| Plugin-Capabilities (#11) | WIT `wsd:plugin@0.2.0` ergänzt exakt `input`, `storage`, `net:<host>` und `app-bridge:<name>` als laufzeitgeprüfte Imports sowie `status()` und `options()`. Jeder Capability-Hash ist an Plugin-ID und Version gebunden und wird erst nach Host-Bestätigung gültig. WIT-0.1-Komponenten laufen über einen getrennten, importlosen Linker weiter. `net` erlaubt keinen Wildcard, kein explizites Portfragment und keine Redirects; `storage` ist 64-KiB-JSON je Plugin, Bridge-Implementierungen bleiben bis #12 unregistriert. |
| PowerPoint-Bridge (#12) | GUI und Headless registrieren beim Host-Pluginworker genau `powerpoint`; der `PluginHost` hält die Registrierungslebensdauer. Windows bindet ausschließlich an eine aktive `PowerPoint.Application`-Instanz auf einem STA-Thread. `start.from` nutzt `Run()` und validiertes `GotoSlide`; Laser ist die separate Eigenschaft `LaserPointerEnabled`, nie ein `PointerType`-Wert. macOS nutzt feste AppleScript-Befehle, prüft Running vor dem `tell`, begrenzt direkte Vor-/Zurück-Sprünge auf `total + 1` und meldet Laser ausdrücklich als nicht skriptbar. Die Bridge startet kein PowerPoint und Linux meldet `unsupported`. |
| Plugin-Transaktionen (#11) | Bestätigte Installation ersetzt Pluginverzeichnis und Capability-Freigabe in einer journalisierten Same-Filesystem-Transaktion. Neue Plugin-/Grant-Daten und Hashes werden vor sichtbarer Änderung vollständig validiert; normale Fehler rollen zurück, Start-Recovery darf nur vollständig valide Stufen committen. `grants.json` wird bei Korruption abgewiesen statt neu erzeugt. Laufzeit-`storage.json` bleibt separat, wird bei Updates bewahrt und hat selbst eine recovery-fähige `tmp`/`bak`-Ersetzung. |
| Update-Sicherheit | `fastframe-update` prüft immer SHA-256. Publisher-Signaturen werden aktiv, sobald `WSD_UPDATE_PUBLIC_KEY` eingebettet ist; Key-Paar und Release-Secret sind Projektinhaber-Aufgaben und werden nie im Repository abgelegt. |
| Update-Zielvertrag | Updater-fähige Assets verwenden fastframes Rust-Target-Namen. MSI, Windows-portable ZIP, Linux-portable tar.gz, AppImage und macOS-DMG erhalten Marker/Struktur aus diesem Vertrag; Deb/RPM/Flatpak bleiben paketverwaltet. |
| ARMv7-Selbstupdate | `fastframe-update` 0.18.0 erkennt ARMv7 nicht als selbstaktualisierbare Plattform, obwohl der normale ARMv7-Build weiterhin erfolgreich gebaut und als Deb/tar.gz ausgeliefert wird. Auf ARMv7 bleibt deshalb vorerst ein manueller bzw. Paketmanager-Update; das Selbstupdate gilt für Windows x64/ARM64, Linux x64/ARM64, AppImage und macOS ARM64. |
| Autostart-Hidden | `--start-hidden` hält die GUI im Tray. Ist beim Start kein Tray verfügbar, öffnet die App das Fenster statt ohne sichtbaren Rückweg weiterzulaufen. macOS bekommt den vom fastframe-Generator spezifizierten LaunchAgent im Bundle. |
| Mediensteuerung | `fastframe-now-playing` modelliert einen eigenen Player und liefert dessen System-/Panel-Kommandos. Wireless Stream Deck besitzt keine eigene Medienwiedergabe; deshalb werden Play/Pause, Titel, Lautstärke und Mute weiterhin als globale plattformeigene Media-Keys über `enigo` an den aktiven Player gesendet. |
| Display-Laufzeit | Stoppuhr, Timer und Zähler sind hostlokale Laufzeitstände pro `ActionOrigin`. Sie werden nicht in die persistent synchronisierte Konfiguration geschrieben; das GUI/Headless-Gerät des Hosts aktualisiert sie sekündlich. Konfiguration und Aktionen bleiben synchronisierbar. |
| Historische Commit-Namen | Die Audit-Historie enthält die bereits gepushten Agent-/Aufzeichnungs-Commits `2baa0d1` (`IN WORK`) und `edf5936` (`Ai Agent chat-logs`), die nicht den aktuellen Conventional-Commit-Regeln entsprechen. Sie werden wegen der Vorgabe, Historie nicht umzuschreiben, nicht nachträglich geändert; alle auditrelevanten Abschluss-Commits verwenden den regulären Stil. |
| Release-Dry-Run | Der reguläre Code-/Paketpfad ist vollständig grün, aber `moonyxk/WirelessStreamDeck` hat noch kein GitHub-Release. Ein Test-Bump bzw. echter N→N+1-Release wird bewusst nicht erzeugt, solange der Projektinhaber `version.txt` nicht freigibt; der signierbare `dry_run`-Pfad bleibt dafür vorbereitet. |
| TUI-Feature-Grenze | `wsd-app` trennt `gui` und `tui`; `hardware` bleibt optional. Der npm-Build verwendet `--no-default-features --features tui,hardware` und enthält weder `eframe` noch `fastframe-tray`. |
| TUI-HID auf Linux | Die portablen musl-Binaries aktivieren absichtlich kein `hardware`, weil `elgato-streamdeck`/`hidapi` selbst für statisches hidraw target-libudev benötigt. Lokale Linux-Builds mit libudev und die Windows-/macOS-Binaries verwenden `tui,hardware`. |
| TUI-Distribution | `wireless-stream-deck` ist der JS-Launcher; binäre optionale Pakete heißen `wireless-stream-deck-<os>-<arch>`. `version.txt` synchronisiert alle npm-Versionen, Release-CI publiziert mit `NPM_TOKEN` und Provenance. |

## Redesign „Modern Control Center“ (docs/DESIGN-PLAN.md)
| Thema | Entscheidung |
|---|---|
| Zielbild-Freigabe | Der Plan wurde im Autopilot-Modus ohne erreichbaren Projektinhaber umgesetzt. Bildgenerierung war nicht ausdrücklich autorisiert; das Low-fidelity-Zielbild `docs/design/editor-target-1440.svg` (Editor, Host, Dunkel, 1440 × 900) gilt daher als **per Autopilot-Annahme freigegeben**. Der Projektinhaber kann es nachträglich verwerfen; Abweichungen werden im Finish-Gate benannt. |
| Screenshot-Nachweis | Echte Screenshots entstehen aus der laufenden App über `egui_kittest` (wgpu) im ignorierten Test `ui_capture` (`crates/wsd-app/src/ui_capture.rs`). Jede Aufnahme baut die echte `WirelessStreamDeckApp` in einem eigenen Thread mit temporären Pfaden. |
| Shell-Icons | Neben den gemeinsamen fastframe-Lucide-Icons bündelt die App wenige weitere unveränderte Lucide-Umrisse (ISC, `licenses/LUCIDE-ISC.txt`) in `crates/wsd-app/assets/icons/` über `fastframe_icons::icons!`. Es bleibt bei einem einzigen Iconset; die Tasten-Icons des Decks nutzen weiterhin nur `fastframe_icons::lucide`. |
| Schrift | Die GUI installiert `fastframe_fonts::FontSetup` (Inter 400/500/600/700 mit System-Fallbacks). Dadurch verschwinden Tofu-Glyphen (`→ ↑ ↓`) und die Typo-Skala nutzt echte Gewichte. |
| Verwaltungsseiten | Einstellungen sind in acht Kategorien mit eigener Navigation gegliedert (Allgemein, Darstellung & Sprache, Netzwerk, Integrationen, Plugins, Updates, Bei Anmeldung starten, Diagnose). Integrationen und Plugins bleiben zusätzlich eigene Rail-Bereiche des Hosts; die Kategorie zeigt denselben Inhalt inline, damit es keine zweite Implementierung gibt. |
| Verbindungsfelder | Die Netzwerkfelder existieren nur einmal (`network_fields`) und erscheinen unter Einstellungen › Netzwerk sowie als einklappbare „Verbindungseinstellungen“ auf der Verbindungsseite. Bei `Link::Failed` ist dieser Bereich geöffnet. |
| Bestätigungen | Rollenwechsel, Gerät sperren und dauerhafte Berechtigung laufen immer über einen Bestätigungsdialog. Zeitlich begrenzte und einmalige Freigaben bleiben Ein-Klick-Aktionen. |
| Plugin-Erkennung | `PluginManager::discover` überspringt ungültige oder doppelte Manifeste und meldet sie über `rejected()`, statt alle Plugins zu verwerfen. GUI (Hinweis + Rail-Badge) und Headless-Log zeigen die übersprungenen Plugins. Die Sicherheitsprüfung pro Plugin bleibt unverändert. |
| Plugin-Aktionen | Jede Plugin-Aktion ist sichtbar als „Sensibel“ markiert, weil der Scope `plugin` immer eine Host-Freigabe braucht. Capabilities werden angezeigt; ohne Capabilities steht „Isoliert, kein Host-Zugriff“. |
| Fristen in der UI | Kopplungscodes (`PAIRING_TTL_SECONDS`, 600 s) und Berechtigungsanfragen (`PERMISSION_REQUEST_TTL`, 120 s) verwenden dieselben Konstanten wie die Logik; Countdown und Ablaufzustand werden daraus berechnet. |
| Kontrast | Statusfarben erreichen als Text auf Arbeitsfläche und erhöhten Flächen WCAG AA (≥ 4,5:1). Dafür wurden gegenüber dem Plan angepasst: Danger dunkel `#F06A74`, Connected hell `#127A54`, Warning hell `#93600E`. Primärbuttons nutzen `accent_fill` (dunkel `#3D6FD9`, Hover `#3563C8`), damit weiße Beschriftung ≥ 4,5:1 erreicht; `accent` bleibt für Fokus, Auswahl und Links. Ein Test in `theme.rs` sichert die Werte. |
| Tastatur in Dialogen | Bestätigungsdialoge setzen den Fokus beim Öffnen auf „Abbrechen“. Enter wählt die sichere Option, Escape bricht ab, Tab/Shift+Tab erreicht die Bestätigung. |
| Doppelte Aktionen | Fehlerhinweise mit eigener Aktion ersetzen die gleichwertige Schaltfläche darunter (Integration: „Erneut versuchen“ statt zusätzlich „Verbinden“). Beim Update-Fehler bleibt die Hauptaktion sichtbar und der Hinweis hat keine eigene Schaltfläche. |
| Deck-Statussprache | Der Headless-Host zeigt Status, Menü und Kopplungstastatur mit derselben Statussprache wie die GUI (`widgets::Status` → Icon + Ton aus der dunklen Palette). Farbe färbt nur Icons und kurze Beschriftungen; längere Statustexte bleiben weiß und werden wortweise auf mehrere Tasten verteilt, statt zu schrumpfen. Alle Icons stammen aus `fastframe_icons::lucide` (vorher führten `radio`/`hash` zu einem Renderfehler). |
| Endabgleich | Der Endstand (`docs/design/final/`, `final.md`) folgt dem Zielbild in Aufbau und Maßen. Bewusst abweichend: echte Renderer-Tasten statt Textplatzhaltern, Raum-ID im Verbindungschip nur bei aktivem Relay-Raum, Deckmodell als beschriftete Auswahl, Typ-Badge unter dem Titel und ruhiges Löschen-Icon im Inspector, kompakte Farbfelder, „Oben/Mitte/Unten“ gemäß Datenvertrag, Tastenzähler „belegt/gesamt“. |
