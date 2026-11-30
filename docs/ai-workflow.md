# Regeln für den (KI-)Entwicklungsablauf

Diese Regeln gelten für jede Person und jede KI, die an diesem Projekt arbeitet.

## Repository
- Einziger Projektordner: `C:\.vscode\REPOS\WirelessStreamDeck`, Remote: https://github.com/moonyxk/WirelessStreamDeck
- Es wird nur auf **`main`** gearbeitet, direkt committen (keine Feature-Branches/PRs).

## Commits
- **Gezielte, kleine Commits**: Ein Commit hat genau einen logischen Zweck (z. B. „Workspace anlegen“, „udev-Regel hinzufügen“, „OBS-Szenenwechsel“).
- **Kein `Co-authored-by`-Trailer.** Commits laufen mit der globalen Git-Identität.
- Nachrichten im Stil der [Conventional Commits](https://www.conventionalcommits.org/): `feat(deck): …`, `fix(net): …`, `docs: …`, `ci: …`, `build: …`, `chore: …`, `refactor: …`, `test: …`
- Vor jedem Commit: `cargo fmt`, `cargo clippy -- -D warnings`, `cargo test` (soweit Rust-Code betroffen ist)
- Nach Abschluss eines Meilensteins pushen und prüfen, ob die CI grün ist.
- **Niemals** Secrets committen (Supabase-Keys, Tokens). Sie gehören in GitHub Secrets/Variablen bzw. in Vercel Environment Variables.

## Dokumentation
- **Alle Docs** liegen in `/docs`, außer `README.md` im Root.
- Wer etwas am Verhalten, an der Architektur, am Protokoll oder am Build ändert, passt die passende Datei in `/docs` **im selben Commit** an.
- Neue Entscheidungen werden in [decisions.md](./decisions.md) eingetragen, der Meilensteinstatus in der Tabelle in [milestones.md](./milestones.md).
- Pläne für GitHub-Issues liegen in [issue_plans/](./issue_plans/README.md); neue Pläne nach [issue_plans/HOWTO.md](./issue_plans/HOWTO.md) schreiben.

## Version und Release
- Die Version wird **nur** in `version.txt` geändert, danach `cargo xtask sync-version` ausführen.
- Eine Änderung von `version.txt` auf `main` löst automatisch ein Release aus. Deshalb die Version nur bewusst ändern.

## Vorgehen
1. Meilensteine der Reihe nach umsetzen (siehe [milestones.md](./milestones.md)), unter Beachtung der Abhängigkeiten
2. Pro Meilenstein: Aufgaben → kleine Commits → Tests → Docs aktualisieren → Push → CI prüfen
3. Bei Unklarheiten den Projektinhaber fragen, statt zu raten.
4. Was der Projektinhaber selbst erledigen muss (Supabase-SQL ausführen, Secrets setzen, Vercel verbinden, Developer-Apps anlegen), wird klar gemeldet und in [supabase.md](./supabase.md) bzw. [vercel.md](./vercel.md) beschrieben.

## Fehlermeldungen und Copilot
- Nutzer melden Fehler über das Issue-Formular `.github/ISSUE_TEMPLATE/bug_report.yml`
  (App: Hilfe → „Fehler melden“ bzw. Debug-Fenster → Info, Website-Footer). Die App
  befüllt nur Version, OS und Rolle vor; Logs kommen als Diagnose-ZIP-Anhang.
- `.github/workflows/copilot-bug.yml` weist ein Issue mit Label `bug` dem
  **Copilot Coding Agent** zu, wenn
  - der Autor `OWNER`, `MEMBER` oder `COLLABORATOR` ist, oder
  - ein Maintainer (Schreibrecht) das Label `copilot` setzt (Freigabe für Issues von Fremden).
- Schutz vor Prompt-Injection: Fremde Issues laufen nie automatisch. Der Workflow
  liest den Issue-Text nicht und führt ihn nie aus; Copilot bekommt die Anweisung,
  den Text nur als Fehlerbeschreibung zu behandeln.
- Copilot arbeitet als einzige Ausnahme in einem eigenen Branch und öffnet einen PR.
  Gemergt wird nur nach Review durch den Projektinhaber.
- Einrichtung: Secret `COPILOT_ASSIGN_TOKEN` und optional Variable `COPILOT_MODEL`,
  siehe [build-and-release.md](./build-and-release.md#githubworkflowscopilot-bugyml).
  Ohne Secret überspringt der Workflow die Zuweisung mit einem Hinweis.
