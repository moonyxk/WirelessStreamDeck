# Plan: PowerPoint-Plugin (#12)

- Issue: [#12](https://github.com/moonyxk/WirelessStreamDeck/issues/12) – Sub-Issue von [#11](11-premade-plugins.md)
- Status: umgesetzt (2026-12-02); Windows-Live-Abnahme gegen PowerPoint 365
  vollständig; macOS-Laufzeitabnahme bleibt Betreiberprüfung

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
             ├─ mod.rs          trait AppBridge { call(method, args_json) -> Result<String, String> }, Registry
             └─ powerpoint/
                  ├─ windows.rs COM late binding (GetActiveObject "PowerPoint.Application"), eigener STA-Thread
                  ├─ macos.rs   osascript (Microsoft PowerPoint AppleScript)
                  └─ mock.rs    für Tests
wsd-plugins  plugins/powerpoint/   WASM, capabilities = ["app-bridge:powerpoint", "storage"]
```

## Bridge-Methoden
| Methode | Windows (verifizierter COM-Vertrag) | macOS (verifizierter AppleScript-Vertrag) |
|---|---|---|
| `state` → `{running, slide, total}` | `SlideShowWindows` mit aktivem Fenster/Item(1), `View.CurrentShowPosition`, `Presentation.Slides.Count` | `current show position` des `slideshow view`, Slides des Show-Fensters |
| `start {from}` / `end` | `Run()`; optional validiertes `View.GotoSlide(N)` / `View.Exit()` | `run slide show`; begrenzte `next`/`previous`-Schleife für `from` / `exit slide show` |
| `next` / `previous` / `goto {n}` | `View.Next()` / `Previous()` / `GotoSlide(n)` | `go to next/previous slide`; `goto` nur als begrenzte Schleife in laufender Show |
| `screen {black\|white\|normal}` | `View.State = 3 / 4 / 1` | `slide state of slideshow view` = `black screen` / `white screen` / `slide show running` |
| `pointer {arrow\|pen\|laser}` | `PointerType = 1 / 2`; Laser separat `LaserPointerEnabled = true` | `pointer type` = `arrow` / `pen`; Laser klar als nicht skriptbar melden |

## Plugin-Aktionen
`start`, `end`, `next`, `previous`, `goto` (Einstellung `slide`), `black`, `white`, `pen`, `laser`, `timer_reset`.
`status()`: je nach Aktion „3/12“, „05:23“ oder „● Live“; Timer-Start in `storage` beim Wechsel `running: false → true`.

## Schritte
1. **bridge-trait** – Registry in `wsd-actions`, Freigabe über Capability `app-bridge:powerpoint` (aus #11).
2. **windows** – COM-Late-Binding über `windows`/`IDispatch`, eigener STA-Thread, `GetActiveObject`, begrenztes IMessageFilter-Retry/CoWait, sichere Fehler. Keine neue unsichtbare Instanz.
3. **macos** – `osascript` mit festen Skripten, Running-Check vor `tell`, numerischer `argv`-Übergabe, ca. 10-s-Timeout und Prozessgruppen-Kill. Kein System-Events-/Accessibility-Fallback.
4. **linux** – Bridge meldet „nicht unterstützt“.
5. **plugin** – umgesetzt in `moonyxk/wsd-plugins`, Commit `2087593`: Aktionen, `status()`, persistenter Timer und Optionen.
6. **icons** – Tastenvorlagen (Lucide: `presentation`, `chevron-left/right`, `timer`, `pen`, `square`).
7. **docs** – Plugin-README, Wiki-Seite (#15) mit Einrichtung und macOS-Berechtigung.
8. **verify** – Unit-Tests mit `mock.rs` (Zustände, Timer, Fehler). Manuelle Checkliste Windows (PowerPoint 365) und macOS.

## Abnahme
- Windows: Präsentation starten, vor/zurück, Folie 5, schwarz/weiß, Stift und
  Laser funktionieren.
- macOS: dieselbe Steuerung für Start/Ende, Navigation, Folie 5, Bildschirm,
  Pfeil/Stift; Laser liefert ausdrücklich „nicht skriptbar“.
- Taste zeigt „5/12“ und den Timer live.

## Verifizierter Vertrag / offene Abnahme
- Windows COM: Office-16-Namen/-Werte nach Recherche; Laser ist strikt
  `LaserPointerEnabled`, niemals `PointerType = 3`.
- `IDispatch::GetIDsOfNames` und `Invoke` erhalten den **nicht-null Pointer auf
  `IID_NULL`**, nicht `null`. Ein Null-REFIID wird auf Office ROT/Proxying mit
  `0x800706F4` (`RPC_X_NULL_REF_POINTER`) abgewiesen. Varianteigenschaften
  akzeptieren `VT_DISPATCH` und `VT_UNKNOWN` (QueryInterface zu `IDispatch`);
  fokussierte Tests sichern den nicht-null IID-Pointer und die VARIANT-Typen.
- macOS: direkte Lasersteuerung und ein gültiger `goto`-Befehl der laufenden
  Show sind im Wörterbuch nicht verfügbar; Laser wird abgelehnt, Goto ist eine
  begrenzte Next/Previous-Schleife.
- Automatische Tests verwenden einen reinen Mock und echte Adapter-Parser.
  Ignorierter Read-only-Live-Probe:
  `cargo test -p wsd-actions powerpoint_live_state_probe -- --ignored`.
- Ignorierter Read-only/Control-Workflow für eine vorbereitete Präsentation mit
  mindestens fünf Folien prüft Start ab Folie 2, vor/zurück, Goto, Schwarz/Weiß,
  Pen/Laser/Arrow und Ende:
  `cargo test -p wsd-actions powerpoint_live_workflow -- --ignored --nocapture`.
  Der Test verändert weder Inhalte noch Dateispeicher.
- Windows-Live-Abnahme am 2026-12-02 mit PowerPoint 365 und fünf Folien: Start
  ab Folie 2, vor/zurück, Sprung zu Folie 4, Schwarz/Weiß/Normal sowie
  Stift/Laser/Pfeil und Ende jeweils erfolgreich. State meldete 5 Folien und
  wechselte am Ende auf `running: false`.
- macOS wurde im CI kompiliert und die Skripte wurden unit-getestet; die
  Laufzeit gegen eine reale Microsoft-PowerPoint-App bleibt eine manuelle
  Betreiberprüfung einschließlich Automation-Freigabe.
- PowerPoint muss auf dem **Host** laufen; Remote-Auslösung braucht die übliche Plugin-Freigabe.

## Abhängigkeiten
- Braucht #11 (Capabilities, `storage`, Status-Polling) und #6 (`.wsd`).
- `options()` für Foliensprung nutzt #18.
