# Dokumentation – Wireless Stream Deck

Alle Projekt-Dokumente (außer dem Haupt-`README.md`) liegen in diesem Ordner.

Hilfe für Nutzer steht im [Wiki](https://github.com/moonyxk/WirelessStreamDeck/wiki). Die Seiten liegen in
[`wiki/de`](./wiki/de) und [`wiki/en`](./wiki/en) und werden beim Push auf `main` per
`.github/workflows/wiki.yml` ins GitHub-Wiki kopiert. Seitennamen: deutsch ohne Suffix, englisch mit `-en`;
neue Seiten auch in `wiki/_Sidebar.md` und, falls die App sie verlinkt, in `HelpTopic` (`crates/wsd-app/src/help.rs`)
eintragen.

| Dokument | Inhalt |
|---|---|
| [plan.md](./plan.md) | Gesamtplan: Ziel, Entscheidungen, Überblick |
| [milestones.md](./milestones.md) | Meilensteine mit Aufgaben, Abhängigkeiten und Abnahmekriterien |
| [decisions.md](./decisions.md) | Entscheidungslog (alle Antworten aus der Planungsphase) |
| [architecture.md](./architecture.md) | Komponenten, Crates, Repo-Struktur, Datenfluss |
| [roles-and-permissions.md](./roles-and-permissions.md) | Host / Client / User / Admin und Rechte-System |
| [protocol.md](./protocol.md) | Nachrichtenprotokoll über Supabase Realtime |
| [security.md](./security.md) | Ende-zu-Ende-Verschlüsselung, Pairing, Bedrohungsmodell |
| [supabase.md](./supabase.md) | Datenbank-Schema, RLS, Einrichtung |
| [vercel.md](./vercel.md) | Website, Downloads, `/api/pair` |
| [hardware.md](./hardware.md) | Unterstützte Stream Decks, virtuelles Deck, Headless-Modus |
| [actions.md](./actions.md) | Aktionen, Integrationen, Tasten-Darstellung, Plugin-System |
| [plugin-api.md](./plugin-api.md) | WIT, Manifest, Capabilities, Sandbox und Beispiel-Plugin |
| [DESIGN-PLAN.md](./DESIGN-PLAN.md) | KI-ausführbarer Plan für den vollständigen GUI-/UX-Neuentwurf |
| [build-and-release.md](./build-and-release.md) | `version.txt`, CI-Workflows, Plattformen, Pakete |
| [ai-workflow.md](./ai-workflow.md) | Regeln für die (KI-)Entwicklung: Commits, Docs, Vorgehen |
| [ai-todo-execution.md](./ai-todo-execution.md) | Interne Copilot-Arbeitsanleitung für lokale TODO-Umsetzung und Abnahmen |
