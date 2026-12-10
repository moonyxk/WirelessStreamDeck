# Claude Desktop – Windows-Testauftrag

Nutze Computer Use, um die vorhandene Wireless-Stream-Deck-App auf diesem Windows-PC manuell über ihre sichtbare Oberfläche zu prüfen. Führe keine Codeänderungen durch und behaupte nicht, ungeprüfte oder blockierte TODO-Punkte seien erledigt.

## Vorhandener Build

- Repository: `C:\.vscode\REPOS\WirelessStreamDeck`
- Portables ZIP: `C:\.vscode\REPOS\WirelessStreamDeck\dist\wireless-stream-deck-v0.1.0-x86_64-pc-windows-msvc.zip`
- Programm im ZIP: `wireless-stream-deck-v0.1.0-x86_64-pc-windows-msvc\wireless-stream-deck.exe`
- Optionaler MSI-Installer für einen später ausdrücklich freigegebenen Installationstest: `C:\.vscode\REPOS\WirelessStreamDeck\dist\wireless-stream-deck-v0.1.0-x86_64-pc-windows-msvc.msi`
- Version: `0.1.0`
- SHA-256 des portablen ZIPs: `2B2430FB1A64E71954FCFCABF1DED3722CCDD39AA4F18FB864D68A90DB2A0D11`
- Das Paket trägt den Dateizeitstempel `2026-12-01 12:54`. Der aktuelle Checkout ist neuer (`5c17a50`, `2026-12-10`); behandle den Build daher als vorhandenen Test-Build, nicht als Build des aktuellen Quellcodes.

## Testvoraussetzungen laut Nutzer

- OBS wird während des Tests geöffnet sein.
- Ein Elgato Stream Deck wird angeschlossen sein. Prüfe in Windows und in der App, ob es tatsächlich erkannt wird; falls nicht, markiere geräteabhängige Tests als blockiert.

## Sicherer Ablauf

1. Verwende zuerst nur das portable ZIP. Entpacke es in `%TEMP%\WSD-Claude-Test` und starte dort `wireless-stream-deck.exe`. Das Paket enthält die Portable-Markierung; halte diese Testkopie im Temp-Ordner getrennt von einer eventuellen normalen Installation.
2. Installiere den MSI nicht und ändere keine Registry-, Autostart-, Benutzerkonto- oder System-Einstellungen ohne vorherige ausdrückliche Zustimmung des Nutzers. Falls ein Test den MSI erfordert, halte an und frage zuerst.
3. Öffne oder lies keine `.env`-Datei, Passwörter, Tokens, privaten Schlüssel oder echten Zugangsdaten. Gib keine Daten an GitHub, Vercel, Supabase oder andere externe Dienste weiter.
4. Erzeuge keine Releases, Uploads, Issues, Räume oder externen Konfigurationen. Führe keine destruktiven Aktionen aus.
5. Teste nur Funktionen, die in diesem Build vorhanden sind. Laut `TODO.md` sind unter anderem #7, #4, #25, #9, #14/#19 und #23/#24 noch nicht umgesetzt; markiere sie als „nicht in diesem Build testbar“, statt sie als bestanden zu melden.

## Sinnvolle lokale Prüfung

- Startet die App, erscheint ein Fenster, und gibt es sichtbare Fehlermeldungen?
- Lassen sich vorhandene Menüs und Ansichten bedienen, ohne Zugangsdaten einzugeben oder externe Dienste zu konfigurieren?
- Prüfe, soweit in der portablen App verfügbar, das Windows-Tray-Verhalten: Fenster verbergen, App über das Tray wieder öffnen und normal beenden. Autostart nicht aktivieren.
- Beobachte, ob ein Fehlerdialog hilfreiche Informationen zeigt. Keine Diagnosepakete oder Logs extern hochladen.
- #8: Der Windows-Teil der Tray-/Fenster-Abnahme ist mit dem portablen Build prüfbar. MSI-Installation und -Upgrade nur nach ausdrücklicher Nutzerfreigabe testen.
- #17: OBS geöffnet lassen, die App normal beenden und neu starten; prüfen, ob die gespeicherte OBS-Verbindung automatisch wiederhergestellt wird. Keine OBS-Passwörter anzeigen, ändern oder erneut eingeben. Kein Streaming oder Recording starten/stoppen.
- Stream Deck: prüfe, ob Modell und Verbindungsstatus in der App erscheinen. Vor einem Tastendruck zuerst die zugewiesene Aktion ansehen; nur drücken, wenn sie nachweislich harmlos ist. Keine Profile, Tastenbelegungen oder Firmware ändern. Bei unbekannter/folgenreicher Aktion erst den Nutzer fragen.
- #11: Capability-/Plugin-Abnahme nur mit einem bereits vorhandenen, vom Nutzer freigegebenen offiziellen Test-Plugin. Keine unbekannten oder unsignierten Plugins installieren und keine Signaturschlüssel verwenden.
- Tests mit Spotify, Twitch, Discord, GitHub oder Vercel nur durchführen, wenn der Nutzer sie ausdrücklich freigibt und bereits sichere Testkonten/-umgebungen eingerichtet sind.

## Ergebnisbericht

Berichte knapp und sachlich:

- verwendeter ZIP-Pfad und SHA-256;
- je Test: `Bestanden`, `Fehlgeschlagen` oder `Blockiert`;
- die beobachteten Schritte und Fehlermeldungen, ohne Vermutungen als Fakten darzustellen;
- benötigte Hardware, Konten, Berechtigungen oder weitere Freigaben;
- ausdrücklich: Diese Prüfung betrifft den Build vom 1. Dezember 2026 und bestätigt nicht den aktuellen Checkout.

Ändere keine Dateien im Repository und markiere keine GitHub-Issues als erledigt.
