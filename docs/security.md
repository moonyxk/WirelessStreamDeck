# Sicherheit

## Bedrohungsmodell
- **Supabase und Vercel** gelten als *ehrlich, aber neugierig*. Sie dürfen keine Inhalte (Layouts, Befehle, Tokens) lesen oder manipulieren können.
- **Dritte** kennen eventuell eine Raum-ID, aber nicht das Passwort.
- **Gepairte Geräte** sind teilweise vertrauenswürdig. Gefährliche Aktionen brauchen trotzdem eine Freigabe (siehe [roles-and-permissions.md](./roles-and-permissions.md)).
- Der **Host-Rechner** ist vertrauenswürdig.

## Raum, Code und Passwort
- Der Host erzeugt einen Raum: `room_id` (UUID), ein **Raum-Passwort** (zufällig, 128 Bit, als Base32 anzeigbar) und einen 16-Byte-`salt`.
- **Pairing-Code** (6 Ziffern, gültig 10 min, einmal pro Gerät verwendbar): Er wird über `/api/pair` auf ein *mit dem Code verschlüsseltes* Paket abgebildet (siehe unten).
- Alternativ ist ein manueller Beitritt mit **Raum-ID + Passwort** möglich.

### Pairing-Ablauf per Code
1. Der Host erzeugt `code` (6 Ziffern) und `k_code = Argon2id(code, salt_code)` und verschlüsselt `{room_id, room_password, host_pubkey}` mit `k_code`.
2. Der Host lädt `{code_hash = SHA-256(code), salt_code, payload, expires_at}` über `/api/pair` hoch.
3. Das neue Gerät gibt den Code ein (GUI oder Ziffernblock auf dem Deck), ruft `/api/pair?code_hash=…` ab und entschlüsselt lokal.
4. Das neue Gerät tritt dem Kanal bei und sendet `Hello` mit seinem Public Key.
   Ein GUI-Host stellt das noch nicht freigegebene Gerät als Anfrage dar und
   blockiert Config-Patches, Eingaben und Assets bis zur ausdrücklichen
   Freigabe. Ein Headless-Host admits den gültigen Raum-Schlüssel-Inhaber
   automatisch, wie für die Pi-Konfiguration vorgesehen.
5. Nach Ablauf bzw. Nutzung wird der Code gelöscht.

Schutz vor Brute-Force: 6 Ziffern sind nur durch **Rate-Limit** (`/api/pair`: 5 Versuche/min/IP, 20 pro Code insgesamt, dann Löschung), eine kurze Gültigkeit und die Bestätigung durch den Host abgesichert.

## Schlüssel
| Schlüssel | Herleitung | Zweck |
|---|---|---|
| `room_key` | Argon2id(room_password, salt, m=64 MiB, t=3, p=1) → 32 B | XChaCha20-Poly1305 für Nachrichten und den Config-Blob |
| Geräteidentität | Ed25519, zufällig pro Installation | Signaturen, Geräte-ID = Public Key |
| ACL-Signatur | Ed25519 des Hosts | Rechte-Einträge |

Auf dem Pi (wenig RAM) wird der abgeleitete Schlüssel nach der ersten Berechnung lokal gespeichert (Dateirechte 0600).

## Weitere Maßnahmen
- TLS (rustls) für alle Verbindungen
- Replay-Schutz über `seq` pro Absender + Nonces
- Die Vercel-Pairing-API prüft Host-Signaturen in kanonischer, versionsfester
  Form: `wsd-pair-v1\n<room_id>\n<code_hash>\n<salt_code>\n<payload>\n<ttl>`.
  Config-Snapshots verwenden die im API-Vertrag dokumentierte
  Pipe-formige Signatur über Raum, Revision, Nonce und Ciphertext.
- Integrations-Tokens (Spotify, Twitch, Discord, OBS-Passwort) **nur beim Host**, nicht in der synchronisierten Config
- Die Supabase-**Anon-Key**-Rechte sind über RLS minimal gehalten. Der **Service-Role-Key** existiert nur in Vercel (serverseitig).
- Geräte speichern ihren 32-Byte-Ed25519-Schlüssel in `identity.key` mit
  privaten Dateirechten. Die öffentliche ID ist kanonisches Base64; private
  Schlüssel werden nie synchronisiert oder protokolliert.
- Das gepaarte Raum-Material (`room_id`, Raum-Passwort, Raum-Salt und
  Host-Public-Key) liegt getrennt in `room.json` mit privaten Dateirechten.
  `settings.json` enthält nur nicht-geheime Endpunkte, Rolle, Sprache,
  Theme, Deck-Modell und Gerätename.
- Transport-Nachrichten verwenden XChaCha20-Poly1305 mit
  `v|from|to|seq` als Associated Data und binden denselben Umschlag
  zusätzlich mit Ed25519. Zufällige 24-Byte-Nonces werden pro Nachricht neu
  erzeugt. Sequenzzähler starten aus der aktuellen Unix-Nanosekunde, damit
  ein Neustart nicht die anfängliche Sequenznummer eines laufenden Empfängers
  zurücksetzt.
- Synchronisierte Asset-Namen müssen eine einzelne lokale Datei ohne `/`,
  `\`, absoluten Pfad oder `..` ergeben. GUI, Headless und TUI lesen/schreiben
  Bilder ausschließlich über diese geprüfte Wurzel `assets/`; ein
  hostgelieferter Dateiname kann damit keine andere lokale Datei überschreiben.
  Der vorhandene Chunk-Assembler prüft zusätzlich den SHA-256 des Inhalts.
- Plugins laufen als WASM-Sandbox. `wsd:plugin@0.2.0` erlaubt ausschließlich
  ausdrücklich freigegebene `input`, `storage`, `net:<host>`- und
  `app-bridge:<name>`-Imports. Jede Host-Funktion prüft die Capability erneut
  zur Laufzeit; Wildcards, Ports in `net:<host>`, Prozess-/FS-Imports und
  unbekannte Capabilities werden abgelehnt. Komponenten der alten WIT 0.1
  laufen weiter, erhalten aber keine Host-Imports.
- Die PowerPoint-Bridge wird nur in GUI- und Headless-Hosts registriert und
  bleibt an `app-bridge:powerpoint` sowie die gespeicherte Plugin-Freigabe
  gebunden. Sie verbindet sich nur mit einer bereits laufenden PowerPoint-
  Instanz, startet nie unbemerkt eine unsichtbare Instanz und validiert jede
  Methode und jedes Feld. Argumente und Foliennummern werden strikt geprüft;
  Office-Fehler werden auf kurze Meldungen ohne COM-/AppleScript-Details
  reduziert.
- COM läuft auf einem dedizierten STA-Thread mit begrenzter Retry-/Wartezeit.
  macOS übergibt keine Plugin-Zeichenkette an `osascript`: nur feste Skripte
  und validierte Dezimalzahlen werden ausgeführt, mit 10-s-Timeout und
  Prozessgruppen-Bereinigung. Automation ohne Berechtigung wird abgewiesen.
- Netzwerkzugriffe folgen keinem Redirect, enthalten weder URL-Credentials
  noch explizite Ports und sind auf den exakt freigegebenen Host, 30 s und
  1 MiB begrenzt. Plugin-Speicher ist pro ID auf 64 KiB beschränkt. Eingaben
  laufen bewusst über den vorhandenen Action-Worker/`enigo` und erfordern
  deshalb die deutliche `input`-Freigabe beim Installieren.
- Die Installation speichert eine hostlokale Freigabe für Plugin-ID, Version
  und Capability-Hash. Geänderte Capabilities erzwingen erneut den
  Bestätigungsdialog. Die Zustimmung selbst enthält keine Tokens und wird
  nicht synchronisiert. Pluginverzeichnis und `grants.json` werden aus
  validierten Stufen als eine journalisierte Transaktion ersetzt. Fehler oder
  ein Crash stellen den früheren Zustand wieder her oder schließen nur
  vollständig geprüfte neue Stufen ab. Beschädigte Freigaben werden nie
  stillschweigend zurückgesetzt. Plugin-Speicher verwendet eine eigene,
  recovery-fähige `tmp`/`bak`-Ersetzung, bleibt außerhalb der Freigabe und
  wird bei Plugin-Updates beibehalten.
- Komponenten sind auf 16 MiB, Store-Speicher auf 32 MiB und Ausführung auf
  20 Mio. Fuel-Einheiten begrenzt. Manifest-IDs und die Component-Referenz
  werden validiert; Symlinks dürfen die Plugin-Wurzel nicht verlassen. Die
  WASI-Umgebung enthält weiterhin keine Preopens oder Integrationstokens.
- Plugin-Aktionen gelten automatisch als sensibel. Der Host-ACL-Gate läuft
  vor dem Plugin-Worker. Dynamische Plugin-Optionen bleiben auf zugelassene
  User/Admins sowie 5 Anfragen/s begrenzt; Clients dürfen sie nicht anfordern.
- Raum-Passwort wechseln („Raum neu verschlüsseln“) erzwingt ein erneutes Pairing aller Geräte.
- ACL-Einträge für sensible Aktionen sind einzeln hostsigniert. Ein
  kompromittierter oder manipuliert gespeicherter Client-Snapshot kann deshalb
  keine Shell-/HTTP-/Plugin-Freigabe selbst hinzufügen. Admin-Entscheidungen
  sind durch den signierten Umschlag des Admin-Geräts authentifiziert, die
  finale ACL-Änderung kann nur der Host signieren.
- Integrations-Tokens werden ausschließlich lokal beim Host gespeichert.
  `integrations.key` enthält einen zufälligen 256-Bit-Schlüssel; der mit
  XChaCha20-Poly1305 verschlüsselte Vault ist getrennt von `config.json` und
  wird nie synchronisiert. OAuth-Callbacks vergleichen State, PKCE bindet Code
  und Verifier, und Provider-Antworten werden nicht in Logs geloggt.
- Was liegt wo (Integrationen, #17): `integrations.vault` enthält OBS-Host,
  -Port und -Passwort, Spotify-/Twitch-Tokens sowie Discord-Client-ID,
  -Secret und -Tokens. `settings.json` enthält nur Client-IDs von Spotify/
  Twitch/Discord und die Auto-Connect-Schalter, keine OBS-Daten und keine
  Geheimnisse. Die UI sieht über `IntegrationWorker::saved()` nur, ob etwas
  gespeichert ist, plus den OBS-Endpunkt – nie Passwörter oder Tokens.
  „Trennen und vergessen“ löscht den Eintrag aus dem Vault.
- Update-Downloads verwenden nur HTTPS/GitHub-Hosts bzw. den streng begrenzten
  lokalen Test-Feed, folgen Redirects nur auf freigegebenen Release-Hosts und
  prüfen SHA-256 gegen `checksums.txt`. Ist
  `WSD_UPDATE_PUBLIC_KEY` beim Build gesetzt, müssen `checksums.txt.sig` und
  die Ed25519-Signatur zusätzlich übereinstimmen. Das Update wird erneut vor
  Handoff und beim nächsten Start geprüft; bei fehlendem Receipt wird der
  Helper zur vorherigen Installation zurückrollen.

## Debug-Modus und Admin-Login
- Die Admin-Zugangsdaten (`ADMIN_USERNAME`, `ADMIN_PASSWORD`) liegen nur in
  Vercel. Der Vergleich läuft konstantzeitig über SHA-256-Digests; Logins
  sind auf 5/min/IP begrenzt.
- Die Browser-Session ist ein HMAC-SHA256-signiertes Cookie
  (`ADMIN_SESSION_SECRET`, Kontext `wsd-admin-session-v1.`), HttpOnly, Secure,
  SameSite=Strict, 12 h gültig.
- Die App startet bei F8 einen Loopback-Listener auf `127.0.0.1` mit
  zufälligem Port und zufälligem `state` (Einmalverwendung, 5 min Timeout)
  und öffnet `/auth?callback=…&state=…`. Die Website akzeptiert als Ziel nur
  `http://127.0.0.1:<1024–65535>/callback` (kein Open Redirect).
- Nach dem Login leitet die Website mit einem Debug-Token zurück:
  `base64url(claims).base64url(sig)`, Ed25519 über
  `wsd-debug-v1.` + Claims. Claims: `v=1`, `scope="wsd-debug"`, `sub`,
  `state`, `iat`, `exp` (5 min). Signiert mit `ADMIN_SIGNING_KEY` (nur Vercel).
- Die App prüft das Token offline mit dem beim Build eingebetteten
  `WSD_ADMIN_PUBKEY`: Signatur, Scope, `state`, Ablauf (max. 10 min Laufzeit,
  2 min Uhrabweichung). Eine Online-Prüfung entfällt bewusst, weil die
  API-URL in den Einstellungen änderbar ist.
- System-Admin-Rechte liegen nur im RAM und gelten nur lokal. Sie geben
  keinem anderen Gerät mehr Rechte, als die lokale Rolle im Protokoll ohnehin
  hat. In einem selbst gebauten Open-Source-Build sind sie umgehbar; sie sind
  ein Komfort- und Diagnosewerkzeug, keine Sicherheitsgrenze gegenüber dem
  Besitzer des Computers.
- Das Diagnose-ZIP enthält Logs, Panic- und Audit-Log, `config.json`,
  `settings.json` ohne Geheimnisse und eine Systemübersicht, nie
  `identity.key`, `room.json` oder den Integrations-Vault.
- Schlüsselpaar erzeugen: `cargo xtask admin-keygen`.
