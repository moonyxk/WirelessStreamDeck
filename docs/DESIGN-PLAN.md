# Design-Plan: Wireless Stream Deck

## Auftrag an die umsetzende KI

Arbeite diesen Plan **von oben nach unten und phasenweise** ab. Ersetzt wird die
komplette visuelle Shell und das Layout, nicht die Fachlogik. Jede Phase braucht
einen sichtbaren, getesteten Zwischenstand; eine reine Neufarbung gilt nicht als
Fortschritt.

Die App ist ein **operatives Desktop-Werkzeug**. Die Benutzeroberfläche muss den
Weg vom Stream Deck über Netzwerk und Host bis zur ausgeführten Aktion sofort
verständlich machen. Sie darf nie wie ein dekoratives Dashboard oder ein
Gamer-Cockpit wirken.

## 1. Verbindliche Ausgangsentscheidungen

| Thema | Entscheidung |
|---|---|
| Zielprodukt | Native egui/eframe-App für Host, Client und User |
| Autorität | **Replace:** kompletter visueller und struktureller Austausch der Shell |
| Richtung | **Modern Control Center** |
| Dichte | **Balanced:** professionelle Arbeitsdichte, aber mit klarer Gruppierung und Luft |
| Primäre Viewports | `1440 × 900` und zusätzlich `1180 × 760` |
| References | Keine externe Referenz; das Produkt selbst liefert Identität und Arbeitslogik |
| Plattformsprache | Deutsch und Englisch |
| Themes | Dunkel, Hell und System |
| Nicht verhandelbar | Alle bisherigen Funktionen, Rollen, Rechte, Netzwerksicherheitsregeln und Datenverträge bleiben erhalten |

Diese Entscheidungen dürfen von der umsetzenden KI nicht eigenmächtig geöffnet
werden. Fehlende Detailentscheidungen werden am klarsten Punkt des Plans
konservativ gelöst; sie rechtfertigen kein neues Design-Turnier.

## 2. Produktwahrheit und visueller Mechanismus

### Hauptmechanismus

Wireless Stream Deck verbindet vier sichtbare Stationen:

1. **Deck** – Taste, Drehregler oder Touchstrip erzeugen Eingaben.
2. **Verbindung** – verschlüsselte Pairing-/Realtime-Verbindung.
3. **Host** – führt Aktionen aus oder verweigert sie über Rechte.
4. **Ergebnis** – Action-Result, Live-Status, Warnung oder Wiederherstellung.

Diese Kette ist die zentrale visuelle Signatur. Die Oberfläche darf sie nicht
mit beliebigen KPI-Karten ersetzen. In der GUI muss erkennbar sein:

- welche Rolle diese Installation besitzt,
- mit welchem Raum/Gerät sie verbunden ist,
- welches Profil/Seite/Element bearbeitet wird,
- welcher Status oder Fehler gerade gilt,
- welche nächste Aktion möglich und sicher ist.

### Benutzeraufgaben nach Priorität

1. Tasten und Stream-Deck-+-Bedienelemente schnell finden, auswählen und bearbeiten.
2. Wirkung der gewählten Taste auf einem virtuellen Deck verstehen.
3. Raum/Netzwerk/Pairing und Geräte sicher verwalten.
4. Aktionen, Integrationen, Plugins und Status konfigurieren.
5. Berechtigungsanfragen und Audit-Ereignisse ohne Kontextverlust entscheiden.
6. Auf kleinerem oder headlosem Bildschirm den Betriebszustand erkennen.

## 3. Visual Contract

### Thesis

> **Ein ruhiges, präzises Control Center für reale Hardware-Eingaben – mit dem
> Deck als Arbeitsfläche und einem eindeutigen Signalpfad zur Host-Ausführung.**

Zu vermeiden ist das übliche Gegenstück: viele gleichförmige Dashboard-Karten,
neonfarbene Gamer-Chrome, überflüssige Graphen, weiche Glas-Effekte oder ein
Browser-Admin-Template in egui.

### Palette

Ausgangspunkt ist das vorhandene Anthrazit/Blau-System aus `icon.svg` und
`theme.rs`, aber mit klareren Rollen:

| Rolle | Dunkel | Hell | Verwendung |
|---|---:|---:|---|
| Canvas | `#0B111A` | `#F4F7FB` | globaler Hintergrund |
| Shell/Nav | `#0F1723` | `#FFFFFF` | Navigation und stabile Rahmen |
| Workspace | `#131D2B` | `#FBFCFE` | Arbeitsfläche |
| Raised | `#1A2636` | `#EEF3F8` | Inputs, Inspector-Gruppen, Menüs |
| Border | `#29384C` | `#CFD8E5` | nur echte Gruppierung |
| Text | `#EEF4FC` | `#152033` | Primärtext |
| Secondary | `#A8B7CB` | `#516079` | Sekundärtext |
| Accent | `#5B8DEF` | `#3167D4` | Auswahl, Primäraktion, Fokus |
| Connected | `#35C98A` | `#168A5F` | verbunden/erfolgreich |
| Warning | `#E8B24B` | `#9E650F` | warten/reconnect/approval |
| Danger | `#ED5E69` | `#B93442` | Fehler/sperren/trennen |

Regeln:

- Farbe kommuniziert immer Zustand oder Interaktion, nie bloße Dekoration.
- Status wird zusätzlich durch Text und Icon/Shape ausgedrückt.
- Accent-Farben werden nicht über ganze Arbeitsbereiche gekippt; große
  Flächen bleiben ruhig und niedrig kontrastiert.
- Das bestehende Signal-Blau und das grüne Verbindungssignal im App-Icon
  bleiben die wiedererkennbare Markenbasis.

### Typografie

- Primär: die bereits im Projekt vorhandene Fastframe-Inter-Schrift bzw. die
  plattformsichere System-/Fastframe-Schrift.
- Keine dekorative Display-Schrift und kein Monospace als Tech-Kostüm.
- Monospace nur für IDs, Hashes, Logs, JSON und technische Statuswerte.
- Zielskala:
  - Page Title: 26–30 px, semibold
  - Section Title: 17–19 px, semibold
  - Body/Control: 13–15 px
  - Meta/Status: 11–12 px
- Lange Geräte-, Profil- und Integrationsnamen müssen mit verständlichem
  Ellipsis/Tooltip funktionieren, niemals Kernaktionen aus dem Layout drücken.

### Spacing, Form und Tiefe

- 4-px-Basis, bevorzugt Werte 4/8/12/16/24/32.
- Kleine Controls: 32–36 px; Hauptaktionen: 40 px; Touch-/Deck-Interaktion:
  Mindestfläche 44 px, sofern die Plattform es zulässt.
- Radius-System:
  - 6 px: Input, Badge, kleine Komponente
  - 10 px: funktionale Gruppe
  - 14–16 px: Deck-/Modalfläche, nie jede Zeile einzeln
- Border wird zur Navigation und für Inputs genutzt, nicht für jede Textgruppe.
- Ein konsistenter weicher Schatten ist für Menüs, Dialoge und schwebende
  Inspector-Flächen reserviert. Keine Glows und keine farbigen Null-Offset-Halos.
- Bewegung: 120–180 ms für Hover, Auswahl, Panelwechsel und Statusfeedback;
  reduzierte Bewegung respektieren.

### Icon- und Komponentenregel

- Ausschließlich das vorhandene Fastframe-/Lucide-Iconset verwenden.
- Icon und Label müssen in normal lesbaren Aktionen zusammen erscheinen;
  icon-only nur für etablierte sekundäre Aktionen mit Tooltip.
- Ein einheitliches Vokabular für:
  - Buttons: primär, sekundär, leise, gefährlich
  - Status: verbunden, wartend, Fehler, gesperrt, unbekannt
  - Auswahl: Nav, Profil, Seite, Taste, Tab
  - Daten: Inline-Feld, JSON-Feld, Schlüssel/Wert-Tabelle
  - Feedback: Toast/Banner, nicht-modaler Inline-Fehler, Bestätigungsdialog
  - Deck: Taste, Drehregler, Touchsegment

## 4. Zielarchitektur der GUI

### Global Shell

Die neue Shell besteht aus:

1. **App Rail / Sidebar**
   - Editor
   - Virtuelles Deck
   - Verbindungen
   - Integrationen
   - Plugins
   - Berechtigungen
   - Einstellungen
   - unten: Rolle, Version, Verbundstatus

2. **Kontextleiste**
   - aktuelle Rolle
   - Raum-/Verbindungszustand
   - Profil und Seite, falls relevant
   - globale Suche/Command-Kürzel, sofern ohne unklare Abhängigkeit umsetzbar
   - Speicherstatus und primäre Kontextaktion

3. **Arbeitsbereich**
   - deck-, seiten- oder workflow-spezifisch
   - eine klare primäre Aktion
   - keine verschachtelten, bedeutungslosen Panels

4. **Kontext-Inspector**
   - nur bei ausgewähltem Objekt
   - Taste, Dial, Touchstrip-Segment, Integration, Plugin oder Berechtigungsfall
   - bei fehlender Auswahl: hilfreicher leerer Zustand

5. **Bottom/Activity Strip**
   - letzte Aktion, Live-Status, Warnung und relevante Recovery-Aktion
   - ersetzt verstreute Event-Textblöcke

### Interaktionsprinzip

- Eine Auswahl ist überall sichtbar und konsistent: Navigation, Objekt, State.
- Kontextänderungen dürfen die Auswahl nicht unerwartet verwerfen.
- Häufige Arbeit geschieht ohne Modal: Taste wählen → Inspector bearbeiten →
  Deck aktualisiert sich.
- Modale Dialoge nur für destruktive, irreparable oder besondere
  Freigabeentscheidungen.
- Long-press, Tastaturfokus, Drag/Drop und Scroll müssen in der Zielstruktur
  vorhersehbar bleiben.
- Jede Datenänderung führt sichtbar zu `queued`, `saving`, `saved` oder `error`.

## 5. Screen-Verträge

### 5.1 Erststart / Rollenwahl

Ziel:

- Produktmechanismus in wenigen Sekunden erklären.
- Rolle über eine echte, lesbare Entscheidung wählen.
- Host/Client/User nicht nur mit Text, sondern mit ihrem Platz in der
  Geräte-/Host-Kette darstellen.
- Zeigen, was danach passiert: Raum erstellen, Deck koppeln oder Layout
  bearbeiten.

States:

- noch keine Rolle
- Rolle gewählt, Backend wird vorbereitet
- vorhandene lokale Konfiguration gefunden
- fehlerhafte/unkompatible Konfiguration
- Neustart/Hinweis nach Update

### 5.2 Editor

Der Editor ist der wichtigste Screen.

Primärkomposition:

- links: Profile/Seiten oder kompakte Seitenliste
- Mitte: authentisches Deck-Raster für das aktive Modell
- rechts: Inspector des gewählten Elements
- unten/in der Seite: Plus-Dials und Touchstrip, nicht versteckt hinter generischen
  Menüs

Requirements:

- Leere Tasten sind als echte Ergänzungspunkte erkennbar.
- Gewählte Taste, Hover und Drop-Ziel sind voneinander unterscheidbar.
- Titel, Icon, Bild/GIF, Farben, Outline, Live-Status, Basisaktion und
  Toggle-Zustände liegen in klaren Inspector-Sektionen.
- Für `Action::Display`, Timer, Zähler und Stoppuhr sind laufende Werte sichtbar.
- Multi-Actions zeigen Reihenfolge, Schritt, Delay und sensible Scope-Hinweise.
- `OpenPage`, `SwitchProfile`, `System`, Integrationen und Plugins sind mit
  richtigen Labels und Parametern editierbar.
- Drag-Reorder liefert eindeutige Vorschau und Keyboard-Alternative.
- Das virtuelle Deck ist nicht nur Vorschau: Eingaben müssen die reale
  Host-Logik durchlaufen.

### 5.3 Virtuelles Deck

- Das gewählte Modell muss sofort erkennbar sein.
- Deck, Dials und Touchstrip bilden den Hauptblick, Logs/Status sind sekundär.
- Aktionen zeigen kurz Ergebnis, Fehler oder Permission-Required.
- Modellwechsel, Bildschirmgrößenwechsel und leeres Profil dürfen nicht
  springen oder Teilzustände verdecken.
- Das virtuelle Deck bleibt auf kleinen Fenstern benutzbar.

### 5.4 Host-Netzwerk / Pairing / Geräte

- Ein prominenter, aber ruhiger Connection-Summary:
  offline, pairing, verbunden, reconnect, Fehler.
- Geräte nach Host/Client/User/Admin unterscheiden.
- Pairing-Code klar, kopierbar und mit Ablauf visualisiert.
- Pending Devices erhalten die Entscheidungen `Allow`, `Reject` und Kontext;
  keine isolierte rohe Liste ohne Konsequenz.
- Endpoint- und Key-Felder sind in einer klaren „Verbindung“-Sektion;
  Publishable/Supabase-Key niemals als harmlose Textfläche behandeln.

### 5.5 Einstellungen

Einstellungen in echte Kategorien:

- Allgemein
- Darstellung & Sprache
- Netzwerk
- Integrationen
- Plugins
- Updates
- Autostart
- Diagnose

Nur die aktuelle Kategorie zeigt ihre Details. Der globale Save-/Dirty-Status
darf nicht unsichtbar werden. Sensible Felder verwenden Password-Inputs und
dürfen den Vault nicht in die synchronisierte Config legen.

### 5.6 Integrationen

Pro Provider eine konsistente Übersicht:

- verbunden/getrennt/fehlerhaft
- Kontos-/Client-Kontext, soweit nicht geheim
- Verbindung/Trennung
- aktueller Status
- letzte nutzbare Fehlermeldung und Recovery-Aktion

OBS, Spotify, Twitch und Discord dürfen nicht vier völlig verschiedene
Mini-Layouts bekommen. Provider-spezifisch ist nur, was fachlich anders ist.

### 5.7 Plugins

- Installationsquelle, Validierungsstatus und Installationsfehler sichtbar.
- Gefundene Plugins: Name, Version, ID, Capabilities, Aktionen.
- Fehlerhafte/abgelehnte Manifeste dürfen nicht die übrige UI blockieren.
- Aktion und JSON-Schema müssen im Editor aus dem Plugin-Deskriptor lesbar sein.
- Plugin-Aktionen sichtbar als sensibel markieren.

### 5.8 Berechtigungen / Audit

- Pending Request mit Aktion, Scope, anfragendem Gerät und Ablauf.
- Entscheidungen: einmal, 15/30/60 Minuten, benutzerdefiniert, permanent,
  ablehnen.
- Aktive Rechte und Geräteadministration in getrennten Listen.
- Audit als filterbare, scanbare Zeitleiste, nicht als endloser Rohtextblock.
- Kritische Entscheidung in einem fokussierten Overlay/Dialog, das die
  betroffene Aktion eindeutig nennt.

### 5.9 Headless-Status

Der Headless-Modus bleibt hardware-orientiert:

- deckseitiges Rollen-/Verbindungsstatussymbol
- Pairing-Zahlen
- online/offline/reconnect/permission-error
- Tastenziele klar genug für die vorhandenen Layouts
- keine vorausgesetzte GUI für kritische Recovery-Schritte

## 6. Zustandsmatrix

Jeder umgesetzte Screen muss mindestens die erreichbaren Varianten behandeln:

| Zustand | Pflicht |
|---|---|
| Loading | klarer Fortschritt ohne Blocking der gesamten App |
| Empty | konkrete nächste Aktion, nicht nur „leer“ |
| Connected/Healthy | lesbarer Status, nicht nur grüner Punkt |
| Reconnecting | sichtbare Unterbrechung, keine falschen Erfolgswerte |
| Error | Ursache, Auswirkung und Recovery |
| Saving | Dirty/queued/saved getrennt |
| Disabled | sichtbarer Grund, wo relevant |
| Selected | Navigation, Objekt und State konsistent |
| Permission required | richtige `ActionResult`-Semantik und Scope |
| Offline | lokale Bearbeitung bleibt möglich, Erwartungen sind sichtbar |
| Long/overflow values | keine abgeschnittene Kernaktion |

## 7. Umsetzungsphasen

### Phase 0 – Baseline und Inventar

1. Die App im aktuellen Stand auf `1440 × 900` und `1180 × 760` starten.
2. Jeden priorisierten Screen im Dark- und Light-Theme erfassen.
3. Alle `show_*`-Funktionen, vorhandenen UI-States und Theme-Tokens inventarisieren.
4. Funktionale Wege dokumentieren:
   - Rolle wählen
   - Taste erstellen/bearbeiten/löschen
   - Toggle und Multi-Action
   - Virtual-Deck-Eingabe
   - Raum/Pairing
   - Integration verbinden
   - Plugin installieren
   - Berechtigungsentscheidung
5. Keine UI-Mutation in dieser Phase.

**Exit:** Baseline-Screenshots, State-Liste, keine unbekannte Arbeitsroute.

### Phase 1 – Zielbild und Designfreigabe

1. Aus Thesis, Palette, Shell und den realen App-Inhalten einen stabilen
   Editor-Zielscreen für `1440 × 900` vorbereiten.
2. Kein UI-Code. Bei verfügbarem, ausdrücklich autorisiertem Bildgenerator ein
   realistisches, gerade aufgenommenes UI-Zielbild erzeugen. Ist Bildgenerierung
   nicht autorisiert/verfügbar, zuerst dem Projektinhaber einen präzisen
   Low-fidelity-Comp als Sketch/SVG bzw. strukturierte Beschreibung vorlegen.
3. Echte Labels, echte Aktionen, realistische Beispielprofile und sinnvolle
   Statuswerte verwenden; keine erfundenen Produktmetriken.
4. Zielbild mit dem Projektinhaber freigeben lassen.
5. Erst danach ist die visuelle Identität fest.

**Exit:** genau ein freigegebenes Zielbild/Comp pro relevanter Baseline,
mit gesicherten Dimensionen.

### Phase 2 – Designsystem im Code

1. `theme.rs` zu benannten Design-Tokens erweitern:
   Farben, Spacing, Radius, Stroke, Shadow und Fokus.
2. Wiederverwendbare egui-Helfer einführen, z. B. für:
   - Header/App Bar
   - Navigationseintrag
   - Statusbadge
   - Section und Divider
   - Primary/Secondary/Danger Button
   - Field/Label/Hint/Error
   - leeren Zustand
   - Toast/Inline-Notice
   - Modal/Dialog
3. Keine großen Widget-Abhängigkeiten hinzufügen, wenn egui/Hilfsfunktionen
   ausreichen.
4. Dark/Light/System im selben Commit validieren.
5. Bestehende App-Funktionen noch nicht umbauen; Tokens und Helpers müssen
   isoliert testbar/kompilierbar bleiben.

**Exit:** ein kohärentes primitives System, keine Pixelwerte quer durch neue UI-Codes.

### Phase 3 – Shell-Ersatz

1. Alte Topbar/Screen-Umschaltung durch die neue Navigation, Kontextbar und
   globale Statusfläche ersetzen.
2. Editor, Virtual Deck und Settings hinter die neue Shell verschieben.
3. Workspace/Inspector/Activity-Strip einführen.
4. Rollenwechsel, Tray-Signale, Save, Update und globale Fehler in die Shell
   integrieren.
5. Zwischen 1440 und 1180 px kein überlappendes oder abgeschnittenes UI.
6. Bei zu schmalem Fenster priorisiert die App:
   Navigation → Auswahl → Inspector scrollt, statt alles gleichmäßig schrumpfen.

**Exit:** App-Shell funktioniert auf allen bisherigen Routen, old-school-Gestalt
ist visuell nicht mehr dominant.

### Phase 4 – Editor und Decks

1. Editor gemäß Screen-Vertrag neu komponieren.
2. Deck, Dials und Touchstrip als zusammengehörigen Hardware-Workspace behandeln.
3. Inspector in lesbare Sektionen umbauen.
4. Toggle, Multi, JSON, HTTP, System und Integrationen mit denselben Controls
   darstellen.
5. Drop-Ziele, Drag-Reorder, Fokus, Auswahl und Result-Feedback testen.
6. Virtuelles Deck mit identischem Designvokabular, aber fokussiertem
   Ausführungsmodus.

**Exit:** vollständige Editor-/Virtual-Deck-Aufgabe ohne Funktionsverlust.

### Phase 5 – Settings, Netzwerk, Integrationen, Plugins

1. Settings in Kategorien überführen.
2. Verbindungs- und Pairing-Weg visuell als Signalpfad behandeln.
3. Geräte-, Permission-, Integration- und Plugin-Listen auf gemeinsame
   Zeilen-/Statuskomponenten bringen.
4. Felder nur zeigen, wenn sie für die Rolle/Konfiguration relevant sind.
5. Kritische Secrets, Freigaben und destruktive Entscheidungen geschützt halten.
6. Update und Autostart als eigener Settings-Workflow mit Status/Fehler/Retry.

**Exit:** alle Settings- und Admin-Aufgaben sind auffindbar und konsistent.

### Phase 6 – Native Polish und Responsive-Verhalten

1. Keyboard-Navigation, Focus, Hover, Disabled und Error-States prüfen.
2. Scrollbar, Context Menus, Dialoge und Tooltips auf Clipping prüfen.
3. Fenster bei 1180 × 760 vollständig operational halten.
4. 1440 × 900 gegen das freigegebene Zielbild prüfen.
5. Dark und Light auf Textkontrast, Semantik und Statusfarben prüfen.
6. Headless-Deck-Status an die neue Farb-/Icon-/Statussprache angleichen, ohne
   die physische Lesbarkeit zu verschlechtern.

**Exit:** wichtiger Workflow funktioniert visuell und per Tastatur in beiden
Themes und beiden Zielgrößen.

### Phase 7 – Finish Gate

Die Arbeit ist erst fertig, wenn alle Punkte gleichzeitig erfüllt sind:

- Rust: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`,
  `cargo test --workspace`, `cargo xtask sync-version --check`
- Web bleibt unverändert und grün oder wird separat validiert.
- Echte Screenshots aus der laufenden App bei `1440 × 900` und `1180 × 760`.
- Dark- und Light-Ansicht geprüft.
- Vollständige Abdeckung: Onboarding, Editor, Virtual Deck, Settings,
  Netz/Pairing, Integrationen, Plugins, Permissions/Audit.
- Loading/Empty/Error/Connected/Dirty/Disabled/Selected/Permission-Required
  mindestens einmal geprüft.
- Keine Regression in Action, Netzwerk, Config, Permissions, Plugin, Update oder
  Autostart.
- Finaler Vergleich mit dem freigegebenen Zielbild; verbleibende Abweichungen
  werden konkret benannt, nicht als fertig erklärt.
- `docs/decisions.md` und `docs/milestones.md` entsprechend aktualisieren.
- Kleine Conventional-Commits direkt auf `main`, pushen und die sechs
  Paket-Targets in CI grün erhalten.

## 8. Harte Nicht-Ziele

- Keine neue Dashboard-Metrik ohne Produktnutzen.
- Keine Karte um jede Kontrollgruppe nur um Rundung/Schichten zu erzeugen.
- Keine dekorativen Sparklines, Glassmorphism-Flächen, Gradient-Headlines oder
  Tech-Monospace als Stilmittel.
- Keine Kopie von Elgato, OBS, Discord, Spotify oder Fastframe als Markenidentität.
- Keine versteckten Features nur zugunsten eines „cleanen“ Looks.
- Keine generierten Claims, erfundenen Kunden, Nutzungszahlen oder Benchmarks.
- Keine rasterflachgebügelte Screenshot-UI; alle Elemente bleiben echte Controls.
- Keine Änderung an Krypto, Rollen, Realtime-Protokoll oder Action-Verträgen
  ohne fachlich getrennten Auftrag.
- Keine UI-Abhängigkeit, die Windows ARM64, ARMv7 oder macOS ARM64 bricht.

## 9. Akzeptanzfragen für den letzten Review

1. Erkennt ein neuer Nutzer innerhalb weniger Sekunden, welche Rolle er hat und
   womit die App verbunden ist?
2. Ist im Editor auf einen Blick klar, welches Deckmodell, Profil, Seite und
   Element bearbeitet werden?
3. Führt die visuelle Hierarchie vom Deck zur Aktion und anschließend zum
   Ergebnis?
4. Können Host, User und Client dieselbe Shell verstehen, ohne falsche Aktionen
   für ihre Rolle angeboten zu bekommen?
5. Sind Netzwerk-, Freigabe- und Integrationsfehler mit einer echten
   Recovery-Aktion versehen?
6. Bleibt die Oberfläche bei `1180 × 760` vollständig bedienbar?
7. Ist der neue Stil nach Entfernung von Text/Labels noch durch Anordnung,
   Farben, Auswahl und Statusrollen erkennbar?

## 10. Erste konkrete Arbeitsanweisung

Nach Öffnung dieses Plans startet die KI mit:

1. Phase 0 vollständig durchführen.
2. Baseline-Material und eine kurze Design-Contract-Validierung speichern.
3. Bevor UI-Code geschrieben wird, dem Projektinhaber den Editor-Zielscreen
   aus Phase 1 zur Freigabe vorlegen.
4. Bei Freigabe nur Phase 2 beginnen und nach jeder Phase stoppen, prüfen und
   erst dann weiterarbeiten.

