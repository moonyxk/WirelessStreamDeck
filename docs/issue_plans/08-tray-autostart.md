# Plan: Tray mit Windows-Start (#8)

- Issue: [#8](https://github.com/moonyxk/WirelessStreamDeck/issues/8)
- Status: geplant (2026-11-30), Umsetzung offen

## Ziel
Die App läuft unauffällig im Tray, startet mit Windows und meldet sich nur, wenn etwas zu tun ist.

## Entscheidungen (mit Nutzer geklärt)
- Schließen (X) **minimiert in den Tray** (abschaltbar).
- Autostart im **Windows-Installer standardmäßig an**.
- Autostart **beim ersten Start abfragen**.
- **Tray-Menü erweitern**: Status, Profil wechseln, Beenden.
- **Tray-Benachrichtigungen** bei Freigabe-Anfragen.

## Fakten aus der Analyse
- Tray existiert: `fastframe_tray` mit Menü `show`, `save`, `quit` (`crates/wsd-app/src/main.rs:188-191`), Labels in `app.rs:2964-2969`.
- Autostart existiert: `Autostart::new("wireless-stream-deck", …)` (`app.rs:258`), Einstellung „Bei Anmeldung starten“, `--start-hidden`.
- Kein Close-to-Tray: Fenster schließen beendet die App.
- WiX (`packaging/windows/main.wxs`) setzt keinen Autostart.

## Schritte
1. **close-to-tray** – `AppSettings.close_to_tray: bool` (Default `true`). Bei `close_requested`: `ViewportCommand::CancelClose` + `Visible(false)`. Beim ersten Mal Hinweis „Läuft im Tray weiter“. Ohne Tray (`has_tray == false`) normal beenden.
2. **settings-ui** – Schalter unter Einstellungen › Bei Anmeldung starten (bzw. Allgemein).
3. **installer** – WiX-Checkbox „Mit Windows starten“ (Default an). Schreibt denselben Eintrag wie `fastframe-autostart` (gleicher Name, Argument `--start-hidden`), damit es keine doppelten Einträge gibt (vorher prüfen, welchen Mechanismus fastframe unter Windows nutzt: Run-Key oder Startup-Ordner).
4. **first-run** – Nach dem Rollen-Assistenten Frage „Mit dem System starten?“; Vorauswahl = aktueller Stand (an, wenn der Installer es gesetzt hat). Gilt auch für ZIP/Linux/macOS. Merker `autostart_asked` in `settings.json`.
5. **tray-menu** – Einträge: Status (deaktiviert, z. B. „Host · 2 Geräte online“), Profil-Untermenü (aktives Profil markiert), Fenster zeigen, Speichern, Beenden. Prüfen, ob `fastframe-tray` Untermenüs/Checkmarks kann; sonst Profile als flache Liste.
6. **notifications** – Neue `PermissionRequest` → System-Benachrichtigung „Gerät X möchte … ausführen“; Klick öffnet das Fenster auf der Berechtigungsseite. Nur wenn Fenster versteckt/nicht fokussiert. Prüfen, ob fastframe das anbietet; sonst `notify-rust` (Vermutung).
7. **i18n/docs** – `de.po`, `docs/architecture.md` (Tray/Autostart), Wiki (#15).
8. **verify** – App-Tests (Close → versteckt, ohne Tray → beendet), Installer-Test auf Windows (Autostart-Eintrag, keine Dopplung), manuell: Freigabe-Anfrage bei verstecktem Fenster.

## Abnahme
- MSI installieren → nach Neuanmeldung läuft die App im Tray; X schließt in den Tray; Freigabe-Anfrage erzeugt eine Benachrichtigung.

## Risiken / Hinweise
- Linux-Tray (AppIndicator) fehlt auf manchen Desktops → Fallback bleibt „Fenster öffnen statt verstecken“ (`docs/decisions.md`, Autostart-Hidden).

## Abhängigkeiten
- Keine. Passt gut zu #7 (Rolle Lokal).
