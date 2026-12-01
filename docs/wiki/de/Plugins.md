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

Der Dialog übersetzt Host-Fähigkeiten verständlich: Tastatureingaben,
maximal 64 KiB Plugin-Speicher, genau einen Netzwerk-Host oder eine benannte
App-Bridge. Die Bestätigung gilt nur für Plugin-ID, Version und den Hash dieser
Capability-Liste; nach einer Änderung wird erneut gefragt. Unbekannte,
Wildcard-, Prozess- und Dateisystem-Capabilities werden abgelehnt.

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

## Offizielle Galerie

Die Website zeigt unter `/plugins` ausschließlich Metadaten aus dem
öffentlichen Repository `moonyxk/wsd-plugins`. Ein aktuell leerer Index ist
gültig und zeigt bewusst keinen Ersatzinhalt. Neue Releases erscheinen nach
dem 10-Minuten-Index-Intervall automatisch.

Im Host gibt es unter **Plugins → Galerie** dieselben Einträge. „Installieren“
lädt höchstens 20 MiB in eine temporäre Datei, prüft Hash, Paket und offizielle
Signatur selbst und öffnet danach den normalen Freigabedialog. Website und
Galerie sind keine Vertrauensquelle. Installierte und aktualisierbare Versionen
werden per SemVer markiert; nichts wird automatisch aktualisiert.

Die lokale Paketinstallation bleibt unter **Plugins → Installiert** verfügbar.
Ohne eingebetteten `WSD_PLUGIN_PUBKEY` bleiben signierte Pakete unbekannt;
Galerie-Installationen und automatisierte offizielle Admin-Uploads sind dann
blockiert.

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
`.wsd`-Paket. Neue Projekte verwenden `wsd-plugin-sdk` und WIT
`wsd:plugin@0.2.0`. Signieren ist optional:

```powershell
wsd-plugin keygen --output C:\secure\wsd-plugin-signing.key
wsd-plugin sign mein-plugin-0.1.0.wsd --key C:\secure\wsd-plugin-signing.key
```

Der private Key wird nie ausgegeben; der Befehl schreibt ihn nur an den
angegebenen Pfad. Er gehört nicht ins Projekt oder Repository. Technische
Details stehen in [Plugin-API](../../plugin/plugin-api.md).

WIT 0.2 unterstützt außerdem dynamische Listen (`options`) und Live-Status
für sichtbare Plugin-Aktionen. Ältere WIT-0.1-Plugins bleiben weiterhin
ladbar. Die Galerie ist mit
[#13](https://github.com/moonyxk/WirelessStreamDeck/issues/13) umgesetzt.

## Offizielles PowerPoint-Plugin

[[PowerPoint]] nutzt die Host-Bridge `app-bridge:powerpoint`, unterstützt
Windows und macOS und startet PowerPoint nie selbst. Einrichtung,
Automation-Berechtigung und bekannte Laser-/Goto-Grenzen stehen auf der
eigenen Seite. Das Plugin wird im externen Repository separat veröffentlicht.
