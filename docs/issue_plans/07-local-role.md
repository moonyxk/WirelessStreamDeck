# Plan: Nur am PC nutzen – Rolle „Lokal“ (#7)

- Issue: [#7](https://github.com/moonyxk/WirelessStreamDeck/issues/7)
- Status: geplant (2026-11-30), Umsetzung offen

## Ziel
Wireless Stream Deck als einfaches Programm für ein Stream Deck am selben PC nutzen: kein Netzwerk, kein Pairing, kein Raum.

## Entscheidungen (mit Nutzer geklärt)
- Neue Rolle **„Lokal“**: Host + Deck am selben PC.

## Fakten aus der Analyse
- `AppRole { Host, Client, User }` in `crates/wsd-app/src/settings.rs:28-35`; Rollen-Assistent in `crates/wsd-app/src/app/shell.rs`.
- Host startet `NetworkWorker` (`crates/wsd-app/src/network.rs`), `IntegrationWorker` (`app.rs:225`), Action- und Plugin-Worker.
- Der Host braucht für eigene Tastendrücke keine Freigabe (`docs/roles-and-permissions.md`) → Lokal braucht kein ACL-Gate.
- Lokales Deck und virtuelles Deck funktionieren schon ohne Netz (M2c-Abnahme).

## Schritte
1. **role** – `AppRole::Local` ergänzen (serde-Name `local`), alle `match`-Stellen anpassen. Mapping auf das Protokoll entfällt (kein `Role` in `wsd-net`).
2. **startup** – Bei Lokal: kein `NetworkWorker`, kein `room.json`; Action-, Integration- und Plugin-Worker wie beim Host. Deck-Eingaben gehen direkt in den Executor (wie Host-eigene Eingaben).
3. **ui** – Rail: Verbindungen und Berechtigungen ausblenden; Editor, Integrationen, Plugins, Einstellungen wie Host. Statusleiste zeigt „Lokal“ statt Verbindungsstatus.
4. **onboarding** – Karte „Nur an diesem PC“ als erste Option im Rollen-Assistenten (Icon `laptop`).
5. **rollenwechsel** – Lokal ↔ Host behält `config.json` (gleiche Datei, Host ist Quelle der Wahrheit). Wechsel zu Client/User mit dem bestehenden Bestätigungsdialog.
6. **headless** – `--headless` mit Rolle Lokal: Deck + Aktionen ohne Netzwerk (z. B. Pi mit Deck, Aktionen auf dem Pi).
7. **i18n** – neue Strings in `i18n/de.po` (UTF-8, mit Edit-Tool bearbeiten).
8. **docs** – `docs/roles-and-permissions.md` (Rollentabelle), `docs/decisions.md`, Wiki (#15).
9. **verify** – `cargo test -p wsd-app` (Rollenwechsel, kein Netzwerk-Start, Tastendruck führt Aktion aus), egui_kittest-Capture für Onboarding, Clippy.

## Abnahme
- Neuinstallation → „Nur an diesem PC“ → Deck einstecken → Taste belegen → Aktion läuft, ohne dass eine Netzwerkverbindung aufgebaut wird.

## Risiken / Hinweise
- Viele `match AppRole`-Stellen; Compiler hilft, Tests für jede Rollen-Sichtbarkeit nötig.
- Tray + Autostart (#8) sind für diese Rolle besonders wichtig.

## Abhängigkeiten
- Keine harten. Passt gut vor #4 (Rollen-/Netzwerk-Startlogik wird ohnehin angefasst).
- #6: `.wsd`-Installation auch in der Rolle Lokal erlauben.
