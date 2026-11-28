# Rollen und Rechte

## Rollen
| Rolle | Anzahl | Bearbeiten | Führt Aktionen aus | Freigaben erteilen | Deck |
|---|---|---|---|---|---|
| **Host** | genau 1 pro Raum | ✅ | ✅ (alle laufen hier) | ✅ | optional (lokales Deck oder virtuelles Deck) |
| **Client** | n | ❌ | ❌ – meldet nur Eingaben | ❌ | ✅ physisch oder virtuell |
| **User** | n | ✅ | ❌ | ❌ | optional virtuelles Deck zum Auslösen |
| **User (Admin-Stufe)** | n | ✅ | ❌ | ✅ | optional virtuelles Deck |

- Ein Raum hat **genau einen Host**. Versucht ein zweiter Host, demselben Raum beizutreten, wird er abgewiesen.
- Die **Admin-Stufe** vergibt und entzieht nur der Host.
- Der Host kann Geräte **kicken** oder **sperren** (Gerätekennung auf der Blockliste).

## Risikostufen von Aktionen
| Stufe | Beispiele | Verhalten |
|---|---|---|
| **Normal** | Seite/Profil wechseln, Medien, URL, Text tippen, Hotkey, OBS, Spotify, Twitch, Discord, Toggle, Uhrzeit | Läuft sofort |
| **Sensibel** | Shell-Befehl, Programm/Skript starten, HTTP-Request, Systemfunktionen (Sleep/Shutdown/Sperren), Plugin-Aktionen | Braucht eine **Freigabe** |

Wichtig: Die Freigabe hängt am **auslösenden Gerät** (Client oder User) und an der **Aktion**, z. B. `shell:<hash des Befehls>` oder die ganze Kategorie `shell:*`. Der Host selbst braucht für eigene Tastendrücke keine Freigabe.

Auch **das Anlegen oder Ändern** einer sensiblen Taste durch einen User braucht eine Freigabe. So kann niemand eine harmlose, bereits freigegebene Taste heimlich gegen einen gefährlichen Befehl tauschen. Ändert sich der Befehl, ändert sich sein Hash, und die alte Freigabe gilt nicht mehr.

## Ablauf einer Berechtigungsanfrage
```
Client/User            Host (oder Admin)                    Host
    │ PermissionRequest     │                                   │
    │──────────────────────►│ Dialog: „Gerät X möchte          │
    │                       │  'shell: obs.sh' ausführen“       │
    │                       │  [Einmal] [15/30/60 min]          │
    │                       │  [Dauerhaft] [Ablehnen]           │
    │                       │──── Decision ────────────────────►│ prüft, signiert ACL-Eintrag
    │◄──────────────────────────────── PermissionGranted/Denied ─│
```
- Entscheidet ein Admin, sendet er seine Entscheidung an den Host. Der Host prüft, ob der Absender Admin ist, und **signiert** den ACL-Eintrag. Nur der Host schreibt die ACL.
- Nach Ablauf (`expires_at`) wird die Aktion wieder blockiert. Der Client bekommt `PermissionExpired` und kann erneut anfragen.
- Offene Anfragen verfallen nach 2 Minuten.
- Gehen mehrere Anfragen gleichzeitig ein, landen sie gesammelt in einer Liste in der GUI. Auf einem headless Host gibt es keine Dialoge: Anfragen dort werden abgelehnt, sofern kein Admin online ist.

## ACL-Eintrag
```json
{ "device": "<ed25519 pubkey>", "scope": "shell:sha256:ab12…", "grant": "timed",
  "expires_at": "2026-11-28T14:05:00Z", "granted_by": "<device>", "sig": "<host signature>" }
```
`grant` ∈ `once | timed | permanent`. Die ACL wird beim Host in `config.json` gespeichert und mitsynchronisiert, damit User den Stand sehen.

## Audit-Log
Der Host protokolliert jede sensible Ausführung, jede Freigabe, jede Ablehnung und jeden Widerruf (`audit.log`, in der GUI einsehbar).
