# Plan: PowerPoint-Plugin (#12)

- Issue: [#12](https://github.com/moonyxk/WirelessStreamDeck/issues/12) – Sub-Issue von [#11](11-premade-plugins.md)
- Status: geplant (2026-11-30), Umsetzung offen

## Ziel
Präsentationen in PowerPoint vom Stream Deck steuern, mit Folien-Nr. und Timer live auf der Taste.

## Entscheidungen (mit Nutzer geklärt)
- Umsetzung als **offizielles Plugin** (Repo `moonyxk/wsd-plugins`).
- Zugriff auf PowerPoint über neue Capability **`app-bridge:powerpoint`**: Der Host stellt einen WIT-Import bereit (Rust: COM bzw. AppleScript), das Plugin nutzt ihn.
- Plattformen: **Windows** und **macOS**.
- Plugin-Zustand (z. B. Timer-Start) **persistent beim Host**, `status()` wird regelmäßig abgefragt (Live-Anzeige).
- Funktionen: Präsentation starten/beenden, Folie vor/zurück, zu Folie X springen, Folien-Nr./Gesamt auf Taste, Timer seit Start, schwarzer/weißer Bildschirm, Laserpointer/Stift.

## Architektur
```
Hauptrepo  crates/wsd-actions/src/bridges/
             ├─ mod.rs          trait Bridge { call(method, args) -> Result<Value> }, Registry
             └─ powerpoint/
                  ├─ windows.rs COM late binding (GetActiveObject "PowerPoint.Application"), eigener STA-Thread
                  ├─ macos.rs   osascript (Microsoft PowerPoint AppleScript)
                  └─ mock.rs    für Tests
wsd-plugins  plugins/powerpoint/   WASM, capabilities = ["app-bridge:powerpoint", "storage"]
```

## Bridge-Methoden
| Methode | Windows (COM, Vermutung) | macOS (AppleScript, Vermutung) |
|---|---|---|
| `state` → `{running, slide, total}` | `SlideShowWindows(1).View.CurrentShowPosition`, `Presentation.Slides.Count` | `slide index of slide of slide show view of slide show window 1` |
| `start {from}` / `end` | `SlideShowSettings.Run()` / `View.Exit()` | `run slide show` / `exit slide show` |
| `next` / `previous` / `goto {n}` | `View.Next()` / `Previous()` / `GotoSlide(n)` | `go to next slide` / `go to previous slide` / … |
| `screen {black\|white\|normal}` | `View.State = 3 / 4 / 1` | Tastendruck `B`/`W` als Fallback |
| `pointer {arrow\|pen\|laser}` | `View.PointerType` (Laser ggf. per Strg+L) | Tastendruck als Fallback |

## Plugin-Aktionen
`start`, `end`, `next`, `previous`, `goto` (Einstellung `slide`), `black`, `white`, `pen`, `laser`, `timer_reset`.
`status()`: je nach Aktion „3/12“, „05:23“ oder „● Live“; Timer-Start in `storage` beim Wechsel `running: false → true`.

## Schritte
1. **bridge-trait** – Registry in `wsd-actions`, Freigabe über Capability `app-bridge:powerpoint` (aus #11).
2. **windows** – COM über `windows`-Crate (IDispatch, late binding), eigener Thread mit `CoInitializeEx(STA)`; Fehler „PowerPoint läuft nicht“ sauber zurückgeben.
3. **macos** – `osascript` mit festen Skripten (keine Nutzereingaben interpolieren, Folien-Nr. als Zahl prüfen); Automation-Berechtigung beim ersten Aufruf.
4. **linux** – Bridge meldet „nicht unterstützt“.
5. **plugin** – `plugins/powerpoint` in `wsd-plugins`: Aktionen, `status()`, `options()` für `goto` (Folienliste, mit #18).
6. **icons** – Tastenvorlagen (Lucide: `presentation`, `chevron-left/right`, `timer`, `pen`, `square`).
7. **docs** – Plugin-README, Wiki-Seite (#15) mit Einrichtung und macOS-Berechtigung.
8. **verify** – Unit-Tests mit `mock.rs` (Zustände, Timer, Fehler). Manuelle Checkliste Windows (PowerPoint 365) und macOS.

## Abnahme
- Windows + macOS: Präsentation starten, vor/zurück, Folie 5, schwarz/weiß, Stift/Laser funktionieren; Taste zeigt „5/12“ und den Timer live.

## Risiken / Hinweise
- COM-Namen/Konstanten vor Umsetzung gegen die Office-Doku prüfen (Tabelle oben ist Vermutung).
- PowerPoint muss auf dem **Host** laufen; Remote-Auslösung braucht die übliche Plugin-Freigabe.

## Abhängigkeiten
- Braucht #11 (Capabilities, `storage`, Status-Polling) und #6 (`.wsd`).
- `options()` für Foliensprung nutzt #18.
