# Plan: Link zum Bugs-Melden (#10)

- Issue: [#10](https://github.com/moonyxk/WirelessStreamDeck/issues/10)
- Status: umgesetzt (2026-11-30)

## Ziel
Nutzer melden Fehler mit einem Klick als GitHub-Issue. Neue Bug-Issues werden automatisch an den Copilot Coding Agent übergeben.

## Entscheidungen (mit Nutzer geklärt)
- Link in der **App (Hilfe-Menü + Debug-Fenster)** und im **Website-Footer**.
- Issue wird **vorbefüllt** (Version, OS, Rolle); **Issue-Template** im Repo.
- **Workflow**: neue Bug-Issues automatisch an den **Copilot Coding Agent** zuweisen; Modell (z. B. „GPT-Luna6“) als Option.

## Fakten aus der Analyse
- Ziel-URL: `https://github.com/moonyxk/WirelessStreamDeck/issues/new`.
- Es gibt noch kein `.github/ISSUE_TEMPLATE/`.
- Website verlinkt GitHub bereits in `web/app/layout.tsx:9,32`.
- Debug-Fenster kann eine Diagnose-ZIP erzeugen (`crates/wsd-app/src/debug/bundle.rs`).

## Schritte
1. **template** – `.github/ISSUE_TEMPLATE/bug_report.yml` (Issue-Form) mit Feldern `version`, `os`, `role`, `steps`, `expected`, `actual`, `logs`; Label `bug`. `config.yml` mit Link zum Wiki (#15).
2. **url-builder** – `crates/wsd-app/src/help.rs`: `bug_report_url(version, os, role) -> String` mit `?template=bug_report.yml&version=…&os=…&role=…` (Issue-Forms befüllen Felder über Query-Parameter mit der Feld-ID). Keine Logs/IDs in der URL (Datenschutz, URL-Länge).
3. **help-menu** – Hilfe-Knopf (Icon `circle-help`) unten in der App-Rail: „Hilfe“ (Wiki, #15), „Fehler melden“, „Über“. Öffnet per `open`.
4. **debug-window** – Knopf „Fehler melden“ im Tab Info: erstellt erst die Diagnose-ZIP, öffnet dann die URL mit Hinweis „ZIP anhängen“.
5. **website** – Footer-Link „Fehler melden“ in `web/app/layout.tsx`.
6. **copilot-workflow** – `.github/workflows/copilot-bug.yml` bei `issues: [opened, labeled]` mit Label `bug`:
   - Sicherheit: nur automatisch, wenn der Autor Collaborator ist **oder** ein Maintainer das Label `copilot` setzt (Schutz vor Prompt-Injection durch Fremde).
   - Zuweisung an Copilot per GraphQL (`replaceActorsForAssignable` mit dem Copilot-Bot) bzw. `gh issue edit --add-assignee @copilot` (Vermutung: braucht PAT-Secret `COPILOT_ASSIGN_TOKEN`, `GITHUB_TOKEN` reicht nicht).
   - Modell: Repo-Variable `COPILOT_MODEL` (z. B. GPT-Luna6), sofern die API eine Modellwahl erlaubt (Vermutung, vorher prüfen).
   - Copilot öffnet einen PR; Merge nur nach Review durch den Projektinhaber.
7. **i18n/docs** – `de.po`, `docs/ai-workflow.md` (Copilot-Ablauf), README.
8. **verify** – Unit-Test für `bug_report_url` (Encoding, keine sensiblen Daten), Workflow mit Test-Issue prüfen.

## Abnahme
- „Fehler melden“ öffnet ein vorbefülltes Formular; ein Bug-Issue eines Collaborators bekommt automatisch Copilot zugewiesen.

## Risiken / Hinweise
- Copilot-Zuweisung braucht ein passendes Copilot-Abo und Token-Rechte.
- Öffentliche Issues können schädliche Anweisungen enthalten → Freigabe-Gate (Schritt 6) ist Pflicht.

## Abhängigkeiten
- Hilfe-Menü wird von #15 (Wiki-Links) mitgenutzt → #10 zuerst.

## Umsetzung (2026-11-30)
- „Hilfe“ öffnet vorerst `docs/` auf GitHub (`help::HELP_URL`); #15 stellt auf das Wiki um.
- Copilot-Zuweisung per REST (`agent_assignment`), Modellwahl über `COPILOT_MODEL` wird von der API unterstützt (leer = Auto).
- `GITHUB_TOKEN` reicht nicht, PAT-Secret `COPILOT_ASSIGN_TOKEN` ist nötig (siehe `docs/build-and-release.md`).
- Das Feld `logs` hat kein `render`, damit die Diagnose-ZIP angehängt werden kann.
