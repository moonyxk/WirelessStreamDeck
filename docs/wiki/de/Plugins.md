🌐 **Deutsch** · [[English|Plugins-en]]

# Plugins

## Installieren

Plugins werden als eine einzelne `.wsd`-Datei verteilt. Auf dem Host:

1. Die Datei doppelt anklicken oder auf das App-Fenster ziehen. Alternativ in
   **Einstellungen → Plugins** den Paketpfad eingeben.
2. Name, Version, Signatur und Capabilities im Bestätigungsdialog prüfen.
3. **Plugin installieren** wählen.

Nur die Host-Rolle darf Plugins installieren. Vorher installierte
Plugin-Verzeichnisse bleiben weiterhin ladbar, lassen sich aber nicht mehr im
normalen UI als Ordner installieren.

## Signaturstatus

- **Offiziell:** gültige Ed25519-Signatur eines im App-Build eingebetteten
  Herausgeber-Schlüssels.
- **Unbekannter Herausgeber:** gültige Signatur, aber der Schlüssel ist diesem
  Build nicht bekannt.
- **Unsigniert:** es ist keine `signature.json` enthalten.

Unbekannte und unsignierte Pakete können nach ausdrücklicher Bestätigung
installiert werden. Beschädigte Pakete, falsche Hashes oder ungültige
Signaturen werden abgelehnt. Das Archiv darf höchstens 20 MiB groß sein und
enthält nur flache, bekannte Dateien; Pfad-Traversal und Symlinks sind gesperrt.

## Plugins entwickeln

```powershell
wsd-plugin new mein-plugin
cd mein-plugin
wsd-plugin build
wsd-plugin pack
wsd-plugin verify mein-plugin-0.1.0.wsd
```

`build` erzeugt eine WASI-Preview-2-Komponente mit
`cargo build --release --target wasm32-wasip2`. `pack` erzeugt daraus das
`.wsd`-Paket. Signieren ist optional:

```powershell
wsd-plugin keygen --output C:\secure\wsd-plugin-signing.key
wsd-plugin sign mein-plugin-0.1.0.wsd --key C:\secure\wsd-plugin-signing.key
```

Der private Key wird nie ausgegeben; der Befehl schreibt ihn nur an den
angegebenen Pfad. Er gehört nicht ins Projekt oder Repository. Technische
Details stehen in [Plugin-API](../../plugin/plugin-api.md).

Die Capability-Freigaben, Galerie und offiziellen Plugins aus
[#11](https://github.com/moonyxk/WirelessStreamDeck/issues/11) /
[#13](https://github.com/moonyxk/WirelessStreamDeck/issues/13) sind noch nicht
Teil dieser Version.
