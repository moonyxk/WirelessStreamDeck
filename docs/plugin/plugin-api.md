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

## Plugin-Manifest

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

[[actions]]
id = "status"
name = "Status"
description = "Gibt den Bereitschaftsstatus zurück."
settings_schema = { type = "object", additionalProperties = false }
```

IDs und Aktions-IDs enthalten nur ASCII-Buchstaben, Ziffern, `-` und `_`.
`id` und `version` müssen mit `wsd-package.toml` übereinstimmen. In
`.wsd`-Paketen heißt die Komponente zwingend `plugin.wasm`. Doppelte
Plugin- bzw. Aktions-IDs werden abgelehnt. `settings_schema` ist ein
JSON-Schema und wird im Aktionseditor als einfaches Formular angezeigt
(`string`, `number`, `integer`, `boolean`, `enum`); unbekannte Teile bleiben
im JSON-Editor unter **Erweitert**. Die Guest-Implementierung muss alle
Eingaben zusätzlich validieren.

## `.wsd`-Paketformat

`wsd-plugin pack` erzeugt das ZIP-basierte Format 1. Erlaubt sind ausschließlich
diese flachen Einträge:

```text
<id>-<version>.wsd
├── wsd-package.toml
├── plugin.toml
├── plugin.wasm
├── icon.png        # optional, 256 × 256 PNG
└── signature.json  # optional, Ed25519
```

`wsd-package.toml` enthält Identität und SHA-256-Werte:

```toml
format = 1
id = "sample"
version = "0.1.0"

[files]
"plugin.toml" = "<64 hex>"
"plugin.wasm" = "<64 hex>"
"icon.png" = "<64 hex>" # nur wenn icon.png enthalten ist
```

Die Prüfung erfolgt in dieser Reihenfolge:

1. Datei bzw. ZIP ist höchstens 20 MiB groß.
2. Nur die oben genannten flachen Einträge sind erlaubt; Zip Slip,
   Verzeichnisse, doppelte Einträge und Symlinks werden abgelehnt. Auch
   dekomprimierte Daten sind zusammen auf 20 MiB begrenzt.
3. `wsd-package.toml` wird geprüft; SHA-256 von `plugin.toml`,
   `plugin.wasm` und optional `icon.png` muss exakt passen.
4. Die optionale Ed25519-Signatur wird über die unveränderten Bytes von
   `wsd-package.toml` geprüft.
5. `plugin.toml` und die WASI-P2-Komponente werden validiert; erst danach
   ersetzt der Host eine bestehende Installation atomar.

`signature.json` enthält den 32-Byte-Ed25519-Public-Key und die 64-Byte-Signatur,
jeweils Base64:

```json
{
  "key": "<public key base64>",
  "sig": "<signature base64>"
}
```

Das Ergebnis ist **offiziell** (gültige Signatur eines eingebetteten
Vertrauensschlüssels), **fremd/unbekannt** (gültige Signatur, aber anderer Key)
oder **unsigniert**. Eine fehlerhafte Signatur macht das Paket ungültig.
Fehlende oder leere `WSD_PLUGIN_PUBKEY`-Konfiguration macht jede gültige
Signatur unbekannt, aber nicht fehlerhaft. Mehrere Schlüssel können durch
Leerzeichen, Komma oder Semikolon getrennt eingebettet werden; so bleibt eine
Schlüsselrotation kompatibel.

## CLI

```powershell
wsd-plugin new demo
cd demo
wsd-plugin build
wsd-plugin pack
wsd-plugin verify demo-0.1.0.wsd
wsd-plugin keygen --output C:\secure\wsd-plugin-signing.key
wsd-plugin sign demo-0.1.0.wsd --key C:\secure\wsd-plugin-signing.key
```

- `new` verwendet das eingebettete `plugins/sample`-Template und erzeugt ein
  eigenständiges Rust-Projekt mit der unveränderten WIT 0.1.
- `build` ruft
  `cargo build --release --target wasm32-wasip2` auf und kopiert das erzeugte
  Component-Binary als `plugin.wasm` in das Projekt.
- `pack [PROJEKT] [--output DATEI]` erzeugt ein unsigniertes Paket.
- `sign PAKET --key DATEI [--output DATEI]` ersetzt das Paket direkt oder
  schreibt eine signierte Kopie.
- `verify PAKET [--public-key SCHLÜSSEL-ODER-DATEI]` liest zusätzlich
  `WSD_PLUGIN_PUBKEY`.
- `keygen --output DATEI [--public-key DATEI.pub]` erzeugt den privaten und
  öffentlichen Teil. **Der private Schlüssel wird nie auf der Konsole
  ausgegeben**, nur der Pfad zur erzeugten Datei.

Private Signierschlüssel gehören außerhalb des Repositories, z. B. in einen
Benutzer-Ordner mit Dateiberechtigungen nur für den Besitzer. Der offizielle
Schlüssel wird ausschließlich als GitHub-Secret
`WSD_PLUGIN_SIGNING_KEY` im Repository `moonyxk/wsd-plugins` verwendet. Die
zugehörigen öffentlichen Schlüssel stehen in `WSD_PLUGIN_PUBKEY` bzw. in der
lokalen `.env`; niemals den privaten Wert in diesem Repository oder als
öffentliche Variable ablegen.

## Capabilities und Grenzen

Die aktuelle WIT- und Host-Version akzeptiert ausschließlich
`capabilities = []` beziehungsweise den reservierten Eintrag `"none"`.
Netzwerk-, Prozess-, Dateisystem- und Eingabe-Capabilities aus #11 sind noch
nicht Teil dieser Implementierung. Wasmtime erhält einen leeren WASI-Kontext
ohne Preopened-Dateiverzeichnisse, Netzwerk- oder Prozesszugriff.

| Grenze | Wert |
|---|---:|
| Archivdatei / dekomprimierte Summe | 20 MiB |
| `plugin.toml` | 1 MiB |
| Komponente | 16 MiB |
| `icon.png` | 4 MiB, 256 × 256 |
| `signature.json` | 64 KiB |
| Store-Speicher | 32 MiB |
| Rechenbudget pro Instanz | 20 Mio. Fuel-Einheiten |
| Instanzen / Memories / Tabellen | 4 / 4 / 16 |
| Erfolgs-/Fehlertext | 64 KiB |

Plugin-Aktionen sind automatisch sensible Aktionen. Remote-Geräte benötigen
dafür die vorhandene, hostsignierte Freigabe; Tokens oder Host-Credentials
werden nicht in Plugin-Einstellungen oder die WASM-Umgebung gelegt.

## Installation

Der normale Host installiert nur noch `.wsd`-Dateien. Ein Doppelklick bzw.
`wireless-stream-deck datei.wsd`, Drag&Drop auf das App-Fenster oder die
Eingabe unter **Einstellungen → Plugins** öffnet einen Bestätigungsdialog mit
Name, Version, Signaturstatus und aktuell bekannten Capabilities. Erst nach
Bestätigung wird die Installation durchgeführt. Die App erlaubt dies nur in
der Host-Rolle; die spätere Rolle Lokal aus #7 wird über denselben Rollen-Check
ergänzt.

Bereits installierte Plugin-Verzeichnisse bleiben beim Laden kompatibel.
Die frühere Ordnerinstallation ist im normalen UI entfernt; Entwickler können
die bestehende `PluginManager::install`-API weiterhin verwenden.

## Beispiel

[`plugins/sample`](../../plugins/sample) implementiert `echo` und `status`:

```powershell
cargo run -p wsd-plugin -- build plugins\sample
cargo run -p wsd-plugin -- pack plugins\sample
```

Das resultierende `plugin.wasm` ist eine WASI-Preview-2-Komponente. Im
Repository wird die getestete Komponente mitgeführt; die Unit-Tests bauen aus
dem Sample bei jedem Lauf eine `.wsd`-Fixture, installieren sie und führen beide
Aktionen in der Sandbox aus. Nach einer Installation in der GUI erscheinen
die Plugin-Aktionen in der Auswahl des Tasteneditors.
