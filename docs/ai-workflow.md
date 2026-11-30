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
