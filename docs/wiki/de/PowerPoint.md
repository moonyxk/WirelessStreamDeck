🌐 **Deutsch** · [[English|PowerPoint-en]]

# PowerPoint

Das offizielle PowerPoint-Plugin steuert eine bereits geöffnete Präsentation
auf dem **Host**: Show starten/beenden, nächste/vorherige Folie, zu Folie N,
Folienscreen schwarz/weiß und Pfeil/Stift. Die Taste kann Folie/Gesamtzahl und
einen hostlokalen Timer anzeigen.

## Einrichten

1. Das offizielle Plugin `.wsd` aus der [[Plugins|Plugin-Galerie]]
   installieren.
2. Im Freigabedialog `app-bridge:powerpoint` und den begrenzten Plugin-Speicher
   prüfen und bestätigen.
3. Microsoft PowerPoint starten und die gewünschte Präsentation **im selben
   Benutzerkontext wie Wireless Stream Deck** öffnen.
4. Die Plugin-Aktionen im Editor an Tasten binden.

Wireless Stream Deck startet PowerPoint nicht selbst und hält keine unsichtbare
Kopie offen. Für `start` benötigt PowerPoint eine aktive Präsentation.

## Plattformen

### Windows

Die App verbindet sich über COM mit einer bereits laufenden
`PowerPoint.Application`. Befinden sich PowerPoint und Wireless Stream Deck in
verschiedenen Benutzer- oder Berechtigungskontexten, ist die laufende Instanz
nicht erreichbar. Läuft PowerPoint beschäftigt, wartet die Bridge nur kurz und
zeigt danach eine klare Fehlermeldung.

Der Laserpointer verwendet die eigene PowerPoint-Eigenschaft
`LaserPointerEnabled`. Bei älteren Office-Versionen, die diese nicht anbieten,
meldet die Aktion „nicht verfügbar“; sie erzeugt absichtlich keine riskante
Tastenkombination.

### macOS

Beim ersten PowerPoint-Aufruf fragt macOS nach Automation-Berechtigung. Falls
die Freigabe fehlt oder später entzogen wird, unter
**Systemeinstellungen → Datenschutz & Sicherheit → Automation** die Steuerung
von Microsoft PowerPoint für Wireless Stream Deck erlauben.

`go to` für eine laufende Show ist im PowerPoint-Wörterbuch nicht direkt
verfügbar. Deshalb bewegt das Plugin die Show mit einer begrenzten
Next/Previous-Schleife zur Zielnummer. Ist keine Show aktiv, gibt `goto`
einen Fehler statt die Präsentation zu verändern. Der Laserpointer ist auf
macOS nicht per AppleScript steuerbar; Pfeil und Stift funktionieren.

## Timer und Fehler

Der Timer ist Plugin- und Hostzustand, nicht ein Office-Timerwert. Er wird im
begrenzten Plugin-Speicher gehalten und über Live-`status()` angezeigt.

Linux unterstützt die Bridge derzeit nicht. Fehler sind bewusst kurz: PowerPoint
nicht laufend, keine aktive Präsentation, keine laufende Show, Folie außerhalb
des Bereichs, PowerPoint beschäftigt oder plattformspezifisch nicht
unterstützt.
