# Plan: Wiki für das gesamte Programm (#15)

- Issue: [#15](https://github.com/moonyxk/WirelessStreamDeck/issues/15)
- Status: Grundgerüst umgesetzt (2026-11-30); Inhalte werden pro Phase nachgezogen
- Offen: „?“-Knöpfe in den Seiten-Kopfzeilen (es gibt keine gemeinsame Kopfzeilen-Funktion; `HelpTopic` ist vorbereitet), Screenshots und Inhalte zu #3, #4, #7–#9, #14/#19, #23/#25
- Aktualisiert: Inhalte zu #6, #8, #10–#13, #17 und #18 sind in den DE/EN-Wiki-Quellen vorhanden

## Ziel
Hilfeseiten für Nutzer (nicht Entwickler-Doku) mit Verweisen direkt aus dem Programm.

## Entscheidungen (mit Nutzer geklärt)
- Ort: **GitHub Wiki** des Repos.
- Sprache: **Deutsch + Englisch**.
- Referenz mit Link im Programm.

## Fakten aus der Analyse
- `docs/` enthält Entwickler-/Architektur-Doku (deutsch); Nutzer-Hilfe fehlt.
- Icon `circle-help` liegt bereits in `crates/wsd-app/assets/icons/`.
- Hilfe-Menü entsteht in #10.
- Das GitHub-Wiki ist ein eigenes Git-Repo (`WirelessStreamDeck.wiki.git`) mit flachem Namensraum; es muss einmal im Browser mit einer ersten Seite angelegt werden.

## Aufbau
- Quelle im Hauptrepo: `docs/wiki/de/*.md` und `docs/wiki/en/*.md` (reviewbar in PRs).
- Workflow `.github/workflows/wiki.yml` synchronisiert bei Push auf `main` nach `*.wiki.git`.
- Seitennamen: deutsch ohne Suffix, englisch mit `-en` (z. B. `Erste-Schritte` / `Getting-Started-en`), Sprachumschalter oben auf jeder Seite, `_Sidebar.md` je Sprache gruppiert.

| Seite (DE) | Inhalt |
|---|---|
| Home | Überblick, Rollen, Links |
| Erste-Schritte | Installation, Rolle wählen, erstes Deck |
| Rollen | Host, Client, User, Admin, Lokal (#7) |
| Verbinden | Pairing-Code, Cloud/LAN (#4), mehrere Hosts (#9) |
| Editor | Profile, Seiten, Tasten, Drehregler/Touchstrip |
| Aktionen | alle Aktionen inkl. 🔒-Freigaben |
| Integrationen | OBS, Spotify, Twitch, Discord |
| Plugins | Installieren (.wsd), Galerie, Capabilities, PowerPoint |
| Berechtigungen | Freigaben, ACL, Kicken/Sperren |
| Einstellungen | alle Kategorien, Tray/Autostart (#8) |
| Headless-und-Pi | Pi-Client, TUI (#3), systemd |
| Web-Client | Browser-Deck, WebHID (#14/#19) |
| Fehlerbehebung | häufige Fehler, Diagnose-ZIP, Fehler melden (#10) |

## Schritte
1. **wiki-init** – Wiki in den Repo-Einstellungen aktivieren, Startseite anlegen (Projektinhaber).
2. **sync-workflow** – `wiki.yml` (Checkout Wiki-Repo, Dateien aus `docs/wiki/{de,en}` kopieren, committen). Rechte: `GITHUB_TOKEN` mit `contents: write` reicht für das Wiki (Vermutung, sonst PAT).
3. **content** – Seiten oben schreiben (DE zuerst, dann EN). Screenshots aus `docs/design/final/` wiederverwenden.
4. **app-links** – `help.rs` (aus #10): `enum HelpTopic { Editor, Connections, Integrations, Plugins, Permissions, Settings, … }`, `help_url(topic, locale)`. „?“-Knopf in jeder Seiten-Kopfzeile + Hilfe-Menü. Englischer Locale → `-en`-Seite.
5. **link-check** – CI-Test: jede `HelpTopic`-Seite existiert in `docs/wiki/de` und `docs/wiki/en`.
6. **docs** – `docs/README.md` auf Wiki verweisen; README-Link.

## Abnahme
- Jede App-Seite hat einen „?“-Knopf zur passenden Wiki-Seite in der App-Sprache.
- Wiki-Änderung über PR → nach Merge automatisch im GitHub-Wiki.

## Risiken / Hinweise
- Inhalte veralten schnell → Plan-Schritt „Wiki aktualisieren“ in jedes Feature-Issue aufnehmen.

## Abhängigkeiten
- Nach #10 (Hilfe-Menü). Inhalte zu #3, #4, #6–#9, #11–#13 nachziehen, sobald diese fertig sind; Grundgerüst kann früh starten.
