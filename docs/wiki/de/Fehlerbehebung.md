🌐 **Deutsch** · [[English|Troubleshooting-en]]

# Fehlerbehebung

## Häufige Probleme
- **Pairing-Code ungültig** – Code abgelaufen. Auf dem Host einen neuen Code anzeigen lassen.
- **Deck wird nicht erkannt (Linux)** – udev-Regeln für Stream Decks fehlen. Siehe [Hardware-Doku](https://github.com/moonyxk/WirelessStreamDeck/blob/main/docs/hardware.md#linux-zugriffsrechte).
- **Aktion passiert nicht** – Aktionen laufen auf dem Host. Ist der Host online? Braucht die Aktion eine Freigabe (🔒)? Siehe [[Berechtigungen]].
- **Integration getrennt** – In den [[Einstellungen]] unter Integrationen neu verbinden.

## Fehler melden
1. In der App in der Seitenleiste unten **Hilfe → Fehler melden** wählen.
2. Es öffnet sich ein vorbefülltes Formular auf GitHub (Version, Betriebssystem, Rolle).
3. Beschreibe, was passiert ist und was du erwartet hast.

### Diagnose-ZIP
Im Debug-Fenster (**F8**) erzeugt **Info → Fehler melden** zuerst eine **Diagnose-ZIP** (Logs, Systeminfos) und öffnet dann das Formular. Hänge die ZIP im Issue an. Die ZIP enthält keine Passwörter; prüfe sie trotzdem vor dem Hochladen.
