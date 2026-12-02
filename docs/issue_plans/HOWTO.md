# Anleitung: Plan für ein neues Issue schreiben

Gilt für jede Person und jede KI. Pläne liegen in `docs/issue_plans/`, sind deutsch und folgen dem Aufbau unten.

## Ablauf
1. **Issue lesen:** `gh issue view <nr> --comments`. Bei leerem Body nur der Titel → Fragen sind Pflicht.
2. **Prüfen, ob es schon einen Plan gibt:** [README.md](README.md) und Dateinamen in diesem Ordner. Verwandte Issues im selben Plan zusammenfassen (z. B. `14-19-web-client.md`).
3. **Code und Doku analysieren**, bevor gefragt wird: betroffene Crates/Dateien, was es schon gibt, was fehlt.
   Relevante Doku: `docs/architecture.md`, `docs/protocol.md`, `docs/roles-and-permissions.md`, `docs/actions.md`,
   `docs/plugin/plugin-api.md`, `docs/decisions.md`.
4. **Projektinhaber fragen** – nie raten. Fragen mit konkreten Optionen und Empfehlung stellen, z. B. Umfang,
   Plattformen, Rollen, Speicherort, UI-Ort, Grenzen/Limits. Hinweise aus der Analyse mitgeben
   („gibt es schon“, „geht technisch nicht, weil …“). Rückfragen stellen, bis nichts mehr offen ist.
5. **Plan schreiben** (Aufbau unten).
6. **[README.md](README.md) aktualisieren:** Zeile in der Übersicht, Mermaid-Graph, Querschnittsthemen,
   neue Secrets, Reihenfolge.
7. **Commit:** `docs(issue-plans): plan for #<nr>` (Regeln in [ai-workflow.md](../ai-workflow.md)).

## Dateiname
- `<NN>-<kurzer-slug>.md`, Nummer zweistellig mit führender Null, Slug englisch, klein, Bindestriche.
  Beispiele: `07-local-role.md`, `25-client-physical-decks.md`.
- Mehrere Issues in einem Plan: `<NN>-<MM>-<slug>.md`.

## Aufbau eines Plans
```markdown
# Plan: <Titel auf Deutsch> (#<nr>)

- Issue: [#<nr>](https://github.com/moonyxk/WirelessStreamDeck/issues/<nr>)   (+ „Sub-Issue von …“ / „Sammel-Issue“)
- Status: geplant (JJJJ-MM-TT), Umsetzung offen

## Ziel
1–3 Sätze: was der Nutzer danach kann.

## Entscheidungen (mit Nutzer geklärt)
- Nur Antworten des Projektinhabers, fett hervorgehoben, was gewählt wurde.

## Fakten aus der Analyse
- Was es im Code schon gibt, mit `pfad/datei.rs:zeile` und Typ-/Funktionsnamen.

## Architektur            (optional, bei größeren Features)
Codeblock mit Dateien/Modulen/Typen oder Protokoll-/WIT-/Format-Skizze.

## Schritte
1. **kurz-id** – konkrete Aufgabe mit Dateien, Typen, Defaults.
…
n-1. **docs** – welche Dateien in `docs/` + Wiki (#15) anzupassen sind.
n. **verify** – Tests (`cargo test`, Clippy, `npm test` …) und manuelle Prüfung.

## Abnahme
- Prüfbare Aussagen aus Nutzersicht.

## Risiken / Hinweise
- Technische Risiken, Sicherheit, Grenzen. Unsicheres mit „(Vermutung)“ markieren.

## Abhängigkeiten
- Welche Issues vorher/nachher, was geteilt wird.
```

Sammel-Issues (nur Titel, enthalten Sub-Issues) bekommen einen kurzen Plan mit Tabelle der Sub-Issues und
deren Reihenfolge (Beispiel: `16-fix-change.md`).

## Regeln
- **Konkret:** Pfade, Typnamen, Defaultwerte, Limits, Befehle. Keine Formulierungen wie „irgendwie anpassen“.
- **Nichts erfinden:** Ungeprüfte API-/Plattformdetails als „(Vermutung)“ kennzeichnen.
- **Sicherheit mitdenken:** Rollen (Host, Client, User, Admin, Lokal), Freigaben/ACL, Secrets nie im Repo
  (nur Namen nennen, Ablage in GitHub-Secrets/Vercel-Envs), Eingaben von außen prüfen.
- **Querschnitt beachten** (siehe README): Protokolländerungen (exakter `app_version`-Abgleich),
  Plugin-WIT-Versionen, npm-Pipeline, Signaturschlüssel, i18n (`i18n/de.po` als UTF-8 mit Edit-Tool bearbeiten).
- **Doku-Schritt** ist Pflicht: betroffene Dateien in `docs/`, `docs/decisions.md` bei neuen Entscheidungen, Wiki (#15).
- **Kurz:** Stichpunkte, keine Füllsätze. Ein Plan passt typischerweise auf 50–100 Zeilen.

## Nach der Umsetzung
- Jeden Schritt, jede Abnahme und jede bekannte Abweichung gegen Code, Tests,
  Doku und CI prüfen; manuelle/Owner-Aufgaben als solche kennzeichnen.
- Vor dem Löschen der Einzeldatei in `README.md` unter „Abgeschlossen und geprüft“
  eine dauerhafte Zeile mit Ergebnis, Nachweislinks und Restpunkten eintragen.
  Offene Eltern-/Sammelpläne müssen deren erledigte Unterissues und verbleibende
  Sub-Issues weiterhin benennen.
- Nur wenn das GitHub-Issue geschlossen und kein offener Einzelplan mehr nötig
  ist: die exakte `<NN>-<slug>.md` entfernen. `README.md`, `HOWTO.md`, offene
  Pläne und Pläne mit ausstehender manueller Abschlussabnahme bleiben.
- Das Issue mit Verweis auf Commits, CI und dokumentierte manuelle/Owner-Restpunkte
  schließen.
