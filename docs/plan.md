# Projektplan – Wireless Stream Deck

## Ziel
Ein **einziges Rust-Programm** (GUI mit [egui](https://www.egui.rs/)/eframe plus Hilfs-Crates von [fastframe](https://fastframe.dev/)) steuert ein Elgato Stream Deck **„wireless“** über das Internet. Es läuft unter Windows, Linux, macOS und auf dem Raspberry Pi.

Beispiel: Am Raspberry Pi im Wohnzimmer hängt ein Stream Deck (**Client**). Ein Tastendruck dort löst auf dem Gaming-PC (**Host**) eine Aktion aus, etwa eine OBS-Szene, einen Hotkey oder ein Skript. Ein Freund kann vom Laptop (**User**) das Layout mitbearbeiten.

## Rollen (Kurzfassung, Details in [roles-and-permissions.md](./roles-and-permissions.md))
| Rolle | Anzahl pro Raum | Aufgabe |
|---|---|---|
| **Host** | genau 1 | Führt alle Aktionen aus, hält die maßgebliche Konfiguration, darf bearbeiten, vergibt Rechte und die Admin-Stufe |
| **Client** | beliebig viele | Hat ein physisches oder virtuelles Deck, zeigt die Tasten an und meldet Eingaben an den Host. Kann **headless** laufen. |
| **User** (Stufe *User* oder *Admin*) | beliebig viele | Bearbeitet das Layout remote wie der Host, auf seinem Gerät wird aber nichts ausgeführt. Ein Admin darf Berechtigungsanfragen bestätigen. |

Die Rolle wird beim ersten Start bzw. in den Einstellungen gewählt. Es gibt **ein Programm für alle Rollen**.

## Technische Eckpunkte
- **Sprache/GUI:** Rust (stable), `eframe`/`egui`. Von fastframe kommen u. a. `fastframe-i18n`, `-theme`, `-tray`, `-autostart`, `-update`, `-dirs`, `-file`, `-log`, `-instance` und `-icons`.
  `fastframe-now-playing` wird bewusst nicht verwendet, weil es einen eigenen
  Mediaplayer publiziert; Wireless Stream Deck steuert vorhandene Medienplayer
  über globale Media-Keys.
- **Echtzeit-Verbindung:** Supabase Realtime (WebSocket, Broadcast + Presence). Vercel unterstützt keine dauerhaften WebSockets.
- **Vercel:** Landingpage + Downloads (aus den GitHub Releases) + kleine API `/api/pair` (Pairing-Code erzeugen/auflösen, Rate-Limit).
- **Supabase-Datenbank:** Räume und verschlüsselter Konfigurations-Sync.
- **Kein Account:** Pairing per 6-stelligem Code bzw. Raum-ID + Passwort.
- **Sicherheit:** Ende-zu-Ende-Verschlüsselung (Argon2id → XChaCha20-Poly1305) und Ed25519-Geräteidentitäten. Sensible Aktionen brauchen eine Freigabe durch Host oder Admin, einmalig, befristet (z. B. 30 min) oder dauerhaft.
- **Speicherung:** Lokal beim Host (atomare Datei) + verschlüsselter Sync in die Supabase-Tabelle.
- **Gleichzeitiges Bearbeiten:** Live-Sync, *Last-Write-Wins*.
- **Sprachen der App:** Deutsch + Englisch.
- **Lizenz:** MIT OR Apache-2.0.

## Funktionsumfang (Ziel)
- Stream Deck Original/MK.2, Mini, XL, Neo und + (Drehregler + Touchstrip), dazu ein virtuelles Deck in der GUI
- Profile, Seiten/Ordner, Toggle-Tasten, Multi-Actions
- Große Auswahl an Aktionen: Hotkey, Programm, URL, Text, Medien, Shell, HTTP, System, OBS, Discord, Spotify, Twitch, Plugins (Details in [actions.md](./actions.md))
- Tasten-Darstellung: eigene Bilder, animierte GIFs, Lucide-Icons, Text und Live-Status

## Build und Release (Details in [build-and-release.md](./build-and-release.md))
- `version.txt` im Repo-Root ist die **einzige Versionsquelle** (z. B. `1.0.1`).
- `build.yml` baut bei jedem Push alle Plattformen.
- `release.yml` läuft, wenn sich `version.txt` auf `main` ändert. Er setzt den Tag `v<version>` und erstellt ein GitHub-Release mit allen Paketen als Anhang.
- Plattformen: Windows x64 + ARM64, Linux x64, Linux ARM64 + ARMv7 (Raspberry Pi), macOS Apple Silicon.
- Pakete: `.msi`, portable `.zip`, `.deb`, `.rpm`, AppImage, Flatpak, `.tar.gz`, `.dmg` und Pi-`.deb` mit systemd-Dienst.

## Vorgehen
Die Entwicklung läuft in 7 Meilensteinen, siehe [milestones.md](./milestones.md). Arbeitsregeln stehen in [ai-workflow.md](./ai-workflow.md).

## Risiken und offene Punkte
- macOS-Builds sind **unsigniert** (Gatekeeper-Warnung), solange es kein Apple-Developer-Zertifikat gibt. Windows-Builds sind ebenfalls unsigniert (SmartScreen-Warnung).
- Linux braucht **udev-Regeln** für den Zugriff auf das Stream Deck. Die Pakete installieren sie mit.
- Spotify, Twitch und Discord brauchen **eigene Developer-App-IDs**. Der Projektinhaber trägt sie später ein.
- Die fastframe-Crates sind jung. Wenn eine Crate auf einem Target (z. B. Windows ARM64, ARMv7) nicht baut, wird per Feature-Flag auf eine Alternative ausgewichen (`tray-icon`, `auto-launch`, `directories`).
- Supabase Realtime hat Limits für Nachrichten und Größe. Große Bilder werden deshalb nicht per Broadcast verschickt, sondern als Datei-Chunks bzw. über die Datenbank (siehe [protocol.md](./protocol.md)).
