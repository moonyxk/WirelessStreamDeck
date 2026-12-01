# Plugin-API

Plugins sind WebAssembly-Komponenten. Der Host lädt sie mit Wasmtime 51 in
einem eigenen Plugin-Worker, daher blockiert ein langsam laufendes oder
fehlerhaftes Plugin weder egui noch das Deck-I/O.

## WIT

```wit
package wsd:plugin@0.2.0;

interface host-net {
    record request {
        method: string,
        url: string,
        headers: list<tuple<string, string>>,
        body: option<string>,
    }
    record response {
        status: u16,
        headers: list<tuple<string, string>>,
        body: string,
    }
    fetch: func(req: request) -> result<response, string>;
}

interface host-input {
    send-keys: func(combo: string) -> result<_, string>;
    type-text: func(text: string) -> result<_, string>;
}

interface host-storage {
    get: func(key: string) -> option<string>;
    set: func(key: string, value: string) -> result<_, string>;
}

interface host-bridge {
    call: func(bridge: string, method: string, args-json: string) -> result<string, string>;
}

world plugin {
    import host-net;
    import host-input;
    import host-storage;
    import host-bridge;
    export execute: func(action-id: string, settings-json: string) -> result<string, string>;
    export status: func(action-id: string, settings-json: string) -> result<string, string>;
    export options: func(action-id: string, field: string, settings-json: string, query: string)
        -> result<list<tuple<string, string>>, string>;
}
```

`execute` erhält die ID der ausgewählten Aktion und die im Editor
konfigurierten Einstellungen als JSON-Text. `Ok(message)` wird als
`ActionResult`-Text und `RenderHint` verwendet; `Err(message)` beendet die
Aktion als Fehler. `status` liefert Live-Text für derzeit sichtbare Aktionen,
`options` die dynamischen `Choice(value, label)`-Listen eines mit
`"x-wsd-options": "dynamic"` markierten Schemafelds. Komponenten der früheren
WIT-0.1-Welt (`status() -> string`, keine Imports) bleiben über einen eigenen
Linker ladbar und ausführbar; 0.1 kennt keine dynamischen Optionen.

Bei Remote-Usern wird `options` nicht allein aufgrund der Rolle aufgerufen.
Der Host prüft installierte und konfigurierte Plugin-/Aktions-IDs, das
markierte Schemafeld sowie die aus den aktuellen Einstellungen berechnete
`sensitive_scopes`-Freigabe. Nur dauerhaft oder zeitlich erlaubte Scopes
erreichen die Komponente; einmalige Grants bleiben unverbraucht.

## Plugin-Manifest

```toml
id = "sample"
name = "Sample Plugin"
version = "0.1.0"
component = "plugin.wasm"
capabilities = []
status_interval_ms = 1000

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
Eingaben zusätzlich validieren. `status_interval_ms` ist optional und muss
mindestens `500` betragen. Es steuert Abfragen nur für Plugin-Aktionen auf der
aktuell sichtbaren Seite; ausgeblendete Aktionen werden nicht abgefragt.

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

- `new` verwendet das eingebettete WIT-0.2-Template und das
  `wsd-plugin-sdk`-Crate. Das erzeugte Projekt baut für `wasm32-wasip2`.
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

## Offizielle Galerie und Veröffentlichung

`moonyxk/wsd-plugins` ist die Quelle für offizielle Paketmetadaten. Jeder
unveränderliche Release verwendet den Tag `<id>-v<version>`, die Assets
`<id>-<version>.wsd`, `index.json` und optional `<id>-<version>.png`. Die
GitHub-Release-Beschreibung und `index.json` enthalten den Eintrag:

```json
{
  "id": "sample",
  "name": "Sample Plugin",
  "version": "1.0.0",
  "description": "Beschreibung",
  "capabilities": [],
  "size": 123456,
  "sha256": "<64 Zeichen lowercase Hex>",
  "signature_key": "<Base64 Ed25519 Public Key>",
  "download_url": "https://github.com/moonyxk/wsd-plugins/releases/download/sample-v1.0.0/sample-1.0.0.wsd",
  "icon_url": null
}
```

`GET /api/plugins` kombiniert den Root-Index und Release-Metadaten. Repository,
URL, Tag, SemVer, Größe, Hash, Key, Capabilities und Asset-Namen werden gegen
`GITHUB_PLUGINS_REPO` validiert. Fehlende oder unvollständige GitHub-Daten
liefern einen sichtbaren Fehler bzw. verifizierte Teildaten, niemals erfundene
Plugins. `index.json = []` ist ein absichtlich erfolgreicher, leerer Zustand.

Administratoren laden über `/plugins/upload` höchstens 4 MiB hoch. Der
Node.js-Server reproduziert die `.wsd`-Prüfung ohne clientseitige
Vertrauensentscheidung: begrenzter ZIP-Reader, ausschließlich flache bekannte
Dateien, keine Traversal/Symlinks/Duplikate, CRC, Größen-/ZIP-Bomb-Grenzen,
TOML, interne SHA-256-Werte, WASM-Header und Ed25519-Signatur gegen
`WSD_PLUGIN_PUBKEY`. Fehlt dieser öffentliche offizielle Key, ist „offiziell“
nicht erkennbar und automatisches Veröffentlichen bleibt mit `503` gesperrt.
Uploads größer als 4 MiB gehören ausschließlich in die geprüfte CI von
`wsd-plugins`.

Der Vercel-Handler erzeugt zunächst einen Draft-Release, lädt die Assets hoch
und veröffentlicht erst nach bestätigten Größen und Hashes. Vor der
Veröffentlichung wird der Draft im Fehlerfall gelöscht. Ist die Veröffentlichung
selbst möglicherweise begonnen oder der Rollback fehlgeschlagen, weist die
Antwort ausdrücklich auf eine manuelle GitHub-Prüfung hin. `GITHUB_PLUGINS_TOKEN`
darf nur `contents:write` für dieses Repository besitzen.

Die Desktop-App behandelt Website-Metadaten immer als untrusted. Sie lädt
höchstens 20 MiB in eine neue temporäre Datei, begrenzt den Stream, prüft
angegebenen und tatsächlichen SHA-256, verifiziert Paket und offizielle
Signatur erneut mit eingebettetem `WSD_PLUGIN_PUBKEY` und zeigt erst dann den
normalen Bestätigungsdialog mit Capabilities. Ein Klick bedeutet „laden +
selbst prüfen + bestätigen“, nie automatische Installation. SemVer bestimmt
nur „Update verfügbar“; Updates werden nicht automatisch installiert.

## Capabilities und Grenzen

Unterstützt werden exakt `input`, `storage`, `net:<host>` und
`app-bridge:<name>`. Ein `net`-Eintrag bezeichnet **einen** ausgeschriebenen,
kleingeschriebenen Host ohne Schema, Port, Pfad oder Wildcard, z. B.
`net:api.example.com`; `net:*` und `net:*.example.com` sind ungültig. Bridges
sind kleingeschriebene ASCII-Identifier. `process`, `fs-*`, unbekannte
Capabilities sowie `"none"` zusammen mit anderen Einträgen werden abgelehnt.
Leeres Array und allein `"none"` sind identisch.

- Jeder Import prüft die manifestierten Capabilities zur Laufzeit.
- `host-net.fetch` erlaubt nur HTTP(S) zum freigegebenen Host, keine
  URL-Credentials oder expliziten Ports. Redirects sind aus. Der Client hat
  30 s Timeout und begrenzt Anfrage- und Antwortkörper auf je 1 MiB.
- `host-input` läuft über denselben `ActionWorker`/`enigo`-Pfad wie normale
  Tastaturaktionen. Abkürzung und Text sind auf je 64 KiB begrenzt.
- `host-storage` liegt pro Plugin in `plugins/<id>/storage.json`, wird als
  begrenztes JSON-Objekt mit Staging-, Backup- und Wiederherstellungsmarker
  ersetzt und überlebt Plugin-Updates. Verwaiste `.tmp`/`.bak`-Dateien werden
  beim Start deterministisch bereinigt; ungültiger Speicher wird nicht
  zurückgesetzt. Dateigröße inklusive JSON höchstens 64 KiB.
- `host-bridge.call` prüft `app-bridge:<name>` und leitet an die
  `BridgeRegistry` weiter. Nicht registrierte Bridges antworten als
  `unsupported`. GUI- und Headless-Hosts registrieren PowerPoint mit der
  Capability `app-bridge:powerpoint`; Client- und User-Rollen starten keinen
  Plugin-Worker.
- Wasmtime erhält weiterhin keine WASI-Preopens. Prozess- und eigener
  Dateisystemzugriff bleiben unmöglich.

### PowerPoint-App-Bridge

Der Host exponiert ausschließlich die Bridge `powerpoint`. Das Plugin sendet
den JSON-String `args-json` an eine dieser Methoden:

| Methode | Argumente (strict JSON) | Ergebnis |
|---|---|---|
| `state` | `{}` | `{"running":bool,"slide":u32,"total":u32}` |
| `start` | `{}` oder `{"from":positive_integer}` | `{"ok":true}` |
| `end` | `{}` | `{"ok":true}` |
| `next` / `previous` | `{}` | `{"ok":true}` |
| `goto` | `{"n":positive_integer}` | `{"ok":true}` |
| `screen` | `{"mode":"normal\|black\|white"}` | `{"ok":true}` |
| `pointer` | `{"mode":"arrow\|pen\|laser"}` | `{"ok":true}` |

Unbekannte Methoden, Felder, Typen, `null`, 0 und Foliennummern über 100000
werden abgewiesen. Bei `state` ist das gestoppte Ergebnis exakt
`{"running":false,"slide":0,"total":0}`. Ohne laufendes PowerPoint liefert die
Methode einen Fehler statt PowerPoint zu starten. Der Timer gehört zum Plugin
und wird über dessen `storage` gespeichert; Office ist nur die Quelle für
Präsentationszustand und Navigation.

`start` ist idempotent. Läuft bereits eine Show, wird ohne `from` nichts
geändert, andernfalls springt die Bridge zur gewünschten Folie. Windows
verwendet dafür eine vorhandene COM-Instanz in einem eigenen STA-Thread;
macOS ruft ausschließlich feste `osascript`-Skripte mit numerischen
Kommandozeilenargumenten auf (ca. 10 s). Beide Pfade sind zeitbegrenzt, und COM wartet bei
Busy-Fehlern nur kurz und begrenzt.

Windows setzt Laser über die separate Bool-Eigenschaft
`LaserPointerEnabled`; der Wert wird nie als `PointerType` interpretiert.
Unter macOS ist der Laserpointer nicht per PowerPoint-Wörterbuch skriptbar und
liefert den klaren Fehler `laser pointer control is not scriptable on macOS`.
Für `goto` und `start.from` wechselt macOS nach dem Start nur mit einer durch
die Folienanzahl begrenzten Vor-/Zurück-Schleife; erreicht die Show die Folie
nicht, wird kein Tastatur- oder Accessibility-Fallback ausgelöst. Linux
antwortet bei allen Methoden mit `unsupported`.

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
| Netzwerk-Anfrage / -Antwort | 1 MiB |
| Plugin-Speicher | 64 KiB pro Plugin |
| Tastaturtext / Shortcut | 64 KiB |
| PowerPoint-Bridge-Argumente | 8 KiB |
| Statusintervall | mindestens 500 ms |
| Dynamische Optionen | 200 Einträge / 24 KiB, gleiche Protokollgrenze |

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

Bei einem Paket mit Host-Capabilities speichert der Host nach Bestätigung eine
Freigabe für Plugin-ID, Version und SHA-256 über die kanonische
Capability-Menge. Andere Version oder geänderte Capabilities erzwingen erneut
den Dialog und eine Freigabe. Eine gültige `grants.json` ist vor jedem
Schreibzugriff Pflicht; beschädigtes JSON wird nicht neu erzeugt oder
überschrieben.

Plugin und neue Freigabe werden gemeinsam vorbereitet. Ein Journal im
Plugin-Hauptverzeichnis beschreibt Generation, Pfade, Phasen und Hashes. Erst
danach wird das alte Pluginverzeichnis auf demselben Dateisystem als Backup
umbenannt, die validierte Stufe sichtbar gemacht und anschließend die
Freigabe ersetzt. Normale Fehler rollen Plugin und Freigabe auf die alten
Bytes zurück. Beim nächsten `PluginManager`-/Worker-Start validiert die
Wiederherstellung beide Stufen: vollständig gültige neue Daten werden
abgeschlossen, andernfalls wird das alte Plugin samt Freigabe
wiederhergestellt und der Vorgang als `rejected` gemeldet. Die Freigabe wird
erst beim Commitpunkt sichtbar; `storage.json` bleibt separat und wird bei
Updates bytegenau übernommen.

Bestehende Plugin-Verzeichnisse mit Host-Capabilities, deren Manifest keine
passende Freigabe hat, werden beim Laden als unbestätigt abgelehnt. Bereits
installierte isolierte Plugin-Verzeichnisse bleiben beim Laden kompatibel.
Die frühere Ordnerinstallation ist im normalen UI entfernt; Entwickler können
die bestehende `PluginManager::install`-API weiterhin verwenden.

## Beispiel

[`plugins/sample`](../../plugins/sample) verwendet `wsd-plugin-sdk`,
implementiert `echo`, `status()` und dynamische `options()`:

```powershell
cargo run -p wsd-plugin -- build plugins\sample
cargo run -p wsd-plugin -- pack plugins\sample
```

Das resultierende `plugin.wasm` ist eine WASI-Preview-2-Komponente. Im
Repository wird die getestete Komponente mitgeführt; die Unit-Tests bauen aus
dem Sample bei jedem Lauf eine `.wsd`-Fixture, installieren sie und führen beide
Aktionen in der Sandbox aus. Nach einer Installation in der GUI erscheinen
die Plugin-Aktionen in der Auswahl des Tasteneditors.
