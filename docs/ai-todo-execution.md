# Interne Copilot-Arbeitsanleitung: TODO-Umsetzung

Diese Datei ist eine Arbeitsanleitung für Copilot im Projekt, keine Nutzerhilfe. Vor jeder Umsetzung die aktuelle Root-`TODO.md`, den Issue-Planindex und den konkreten Issue-Plan prüfen.

## Maschinen- und Build-Kontext

- Zielumgebung: Windows-PC; der Projektinhaber sagt, dass für Tests ein Elgato Stream Deck angeschlossen und OBS geöffnet sein wird.
- Visual Studio 2026 mit „Desktopentwicklung mit C++“ ist laut Projektinhaber installiert. `cl.exe` und `link.exe` waren in der Copilot-Shell zuletzt nicht im `PATH`. Bei Builds die VS-Entwicklerumgebung über `VsDevCmd.bat` oder `vcvars64.bat` laden und Build im selben Prozess ausführen. Einen fehlenden PATH-Eintrag nicht mit fehlender Installation gleichsetzen.
- Das vorhandene Paket `dist\wireless-stream-deck-v0.1.0-x86_64-pc-windows-msvc.zip` ist Version 0.1.0, Zeitstempel 2026-12-01, und älter als der Checkout `5c17a50` vom 2026-12-10. Für Abnahmen des aktuellen Quellcodes frisch aus dem Checkout bauen.
- Copilot CLI hat hier keine direkte Steuerung der nativen Windows-GUI. GUI-/Maus-/Hardware-Abnahmen können mit Claude Desktop und `prompt.md` durchgeführt werden; als manuelle Abnahme dokumentieren, nicht als automatisierten Test.

## Lokal umsetzbar

- **#7 – Rolle „Lokal“:** Rolle, Startup, GUI/Headless, Tests und Doku implementieren. Mit angeschlossenem Deck die lokale Bedienung prüfen; vor einem Tastendruck nur eine bekannte, harmlose Aktion verwenden.
- **#23/#24 – Geräteliste und Logging:** Code, Doku und automatisierte Tests lokal umsetzen. Tests für Peer-Lifecycle, Redaction, Diagnostikpaket und Rotation nutzen. Echte Remote-Logs bzw. Live-Status eines anderen Geräts erst als abgenommen melden, wenn ein weiterer Client und die nötige Netzwerk-Konfiguration vorhanden sind.
- **#17 – OBS-Auto-Connect:** Code ist umgesetzt. Mit geöffnetem OBS nach einem App-Neustart Auto-Connect prüfen, sofern bereits eine gültige Verbindung gespeichert ist. Zugangsdaten nie anzeigen, kopieren oder ändern.
- **#8 – Tray/Autostart:** Nur den Windows-Anteil (Tray, verborgenes Fenster, Benachrichtigung, MSI-Installation/-Upgrade) auf dieser Maschine abnehmen. MSI/Systemänderungen nur nach ausdrücklicher Freigabe. Linux-/macOS-Abnahmen bleiben offen.

## Umsetzbar, aber nicht vollständig lokal abnehmbar

- **#4 – LAN-Modus:** Implementierung und lokale Tests möglich. Die vollständige Abnahme braucht einen Pi/zweiten Peer im selben Netz und einen echten Offline-Test.
- **#25 – Physische Client-Decks:** Implementierung sowie automatisierte Hotplug-/Routing-Tests möglich. Mehrere physische Decks und die vollständige Client-Host-Abnahme brauchen zusätzliche Geräte/Peers.
- **#9 – Mehrere Hosts:** Implementierung und lokale Tests möglich. Die geplante Abnahme benötigt einen Pi-Client und mehrere Hosts.
- **#14/#19 – Web-Client/WebHID:** Browser-/WASM-Implementierung und lokale Tests möglich. Echte Host-Browser-WebHID-Abnahme erfordert passende Browser-/Netzwerk-Konfiguration und verbundene Geräte; Abhängigkeiten aus dem Plan einhalten.
- **#15 – Wiki:** Wiki-Quellen und App-Hilfe im Repo bearbeiten. Aktivierung/Initialisierung des GitHub-Wikis bleibt ein Owner-Schritt.
- **#3 – TUI:** Implementierung ist erledigt; Zwei-Geräte-/frische-Distro-Abnahme und `NPM_TOKEN` bleiben offen.

## Owner- oder externe Voraussetzungen

- Keine Secrets oder Schlüsselwerte anfordern, ausgeben oder committen. Supabase-, GitHub-, npm- und Vercel-Variablen/Secrets sowie signierte Releases sind Owner-Aufgaben.
- #6 Linux/macOS, #8 Linux/macOS und #12 macOS nicht als auf diesem Windows-PC abgenommen markieren.
- #10 Copilot-Zuweisung und #13 Admin-Upload nur nach Owner-Konfiguration und ausdrücklicher Freigabe testen.
- #11 offizieller signierter Plugin-Release braucht die externen Signatur-/Release-Voraussetzungen; ein angeschlossenes Deck reicht nicht.
- #18 mit echten Spotify-/Twitch-/Discord-Konten nur in einer freigegebenen Testumgebung prüfen.
- Für #20, #26 und #27 vor Einzelplänen die Scope-Entscheidungen des Projektinhabers einholen. #16 erst schließen, wenn alle Sub-Issues erledigt sind.

## Arbeitsregeln

1. `git status --short` vor Änderungen prüfen und vorhandene Änderungen anderer nicht überschreiben.
2. Planreihenfolge und Abhängigkeiten aus `docs/issue_plans/README.md` einhalten. Pro Aufgabe Code, passende Doku und gezielte Tests zusammen bearbeiten.
3. Vor dem Test Geräte/OBS tatsächlich erkennen. OBS nicht streamen oder aufnehmen lassen; Szenen und Verbindungseinstellungen nicht ändern.
4. Vor einem Deck-Tastendruck die Belegung prüfen; bei unbekannter oder folgenreicher Aktion stoppen und den Projektinhaber fragen.
5. TODO-Punkte nur abhaken, wenn die jeweils dokumentierte Abnahme tatsächlich erfüllt ist. Blockierte Live-/Cross-OS-Tests klar als offen benennen.
