# Plugin-API

Plugins sind WebAssembly-Komponenten. Der Host lädt sie mit Wasmtime 51 in
einem eigenen Plugin-Worker, daher blockiert ein langsam laufendes oder
fehlerhaftes Plugin weder egui noch das Deck-I/O.

## WIT

```wit
package wsd:plugin;

world plugin {
    export execute: func(action-id: string, settings-json: string) -> result<string, string>;
    export status: func() -> string;
}
```

`execute` erhält die ID der ausgewählten Aktion und die im Editor
konfigurierten Einstellungen als JSON-Text. `Ok(message)` wird als
`ActionResult`-Text und `RenderHint` verwendet; `Err(message)` beendet die
Aktion als Fehler. `status` ist für spätere Live-Abfragen reserviert; die
aktuelle App nutzt während der Installation den Manifest-Status und ruft
WASM-Aktionen nur über `execute` auf.

## Installation und Manifest

Der Host kann in den Einstellungen ein lokales Plugin-Verzeichnis angeben.
Die Installation prüft `plugin.toml` und die Komponente, kopiert nur diese
beiden Teile in das Konfigurationsverzeichnis und ersetzt eine bestehende
Installation erst nach erfolgreicher Prüfung.

```toml
id = "sample"
name = "Sample Plugin"
version = "0.1.0"
component = "plugin.wasm"
capabilities = []

[[actions]]
id = "echo"
name = "Echo"
description = "Gibt die übergebenen JSON-Einstellungen zurück."
settings_schema = { type = "object", additionalProperties = true }
```

IDs und Aktions-IDs enthalten nur ASCII-Buchstaben, Ziffern, `-` und `_`.
`component` muss relativ bleiben und darf nicht außerhalb des
Plugin-Verzeichnisses aufgelöst werden. Doppelte Plugin- bzw. Aktions-IDs
werden abgelehnt. `settings_schema` ist ein JSON-Schema und wird im
Aktionseditor als einfaches Formular angezeigt (`string`, `number`, `integer`,
`boolean`, `enum`); unbekannte Teile bleiben im JSON-Editor unter
**Erweitert**. Dynamische Felder können `"x-wsd-options": "dynamic"` setzen.
Die Options-Nachricht ist vorbereitet, die tatsächliche Guest-Funktion
`options(action-id, field, settings-json, query)` folgt mit
`wsd:plugin@0.2.0` (#11). Die Guest-Implementierung muss die Eingaben zusätzlich
validieren.

## Capabilities und Grenzen

M7 akzeptiert ausschließlich `capabilities = []` (beziehungsweise den
reservierten Eintrag `"none"`). Die folgenden Werte werden bereits beim Lesen
des Manifests abgelehnt: `net`, `process`, `fs-*` und `input`. Wasmtime erhält
einen leeren WASI-Kontext ohne Preopened-Dateiverzeichnisse, Netzwerk- oder
Prozesszugriff.

| Grenze | Wert |
|---|---:|
| `plugin.toml` | 1 MiB |
| Komponente | 16 MiB |
| Store-Speicher | 32 MiB |
| Rechenbudget pro Instanz | 20 Mio. Fuel-Einheiten |
| Instanzen / Memories / Tabellen | 4 / 4 / 16 |
| Erfolgs-/Fehlertext | 64 KiB |

Plugin-Aktionen sind automatisch sensible Aktionen. Remote-Geräte benötigen
dafür die vorhandene, hostsignierte Freigabe; Tokens oder Host-Credentials
werden nicht in Plugin-Einstellungen oder die WASM-Umgebung gelegt.

## Beispiel

[`plugins/sample`](../plugins/sample) implementiert `echo` und `status`:

```powershell
cd plugins\sample
cargo build --release --target wasm32-wasip2
Copy-Item target\wasm32-wasip2\release\wsd_sample_plugin.wasm plugin.wasm
```

Das resultierende `plugin.wasm` ist eine WASI-Preview-2-Komponente. Im
Repository wird die getestete Komponente mitgeführt; die Unit-Tests
installieren sie in ein temporäres Plugin-Verzeichnis und führen beide
Aktionen in der Sandbox aus. Nach einer Installation in der GUI erscheinen
die Plugin-Aktionen in der Auswahl des Tasteneditors.
