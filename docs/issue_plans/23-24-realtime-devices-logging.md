# Plan: Live-Gerateliste und besseres Logging (#23, #24)

- Issue: [#23](https://github.com/moonyxk/WirelessStreamDeck/issues/23)
- Issue: [#24](https://github.com/moonyxk/WirelessStreamDeck/issues/24)
- Status: geplant (2026-11-30), Umsetzung offen

## Ziel
Der Benutzer sieht in Einstellungen und Verbindungen den aktuellen Status, Namen, Rolle, Modelle und Profil-/Konfigurationsstand verbundener Gerate. Debug-Logging lauft weiterhin im Normalbetrieb, aber die detaillierte Ansicht bleibt auf den System-Admin-Bereich beschrankt.

## Entscheidungen (mit Nutzer geklart)
- **#23 bedeutet eine Live-Statusliste in Einstellungen/Verbindungen**, keine Echtzeit-Synchronisierung aller App-Settings.
- **#23 zeigt nur geraterelevante Live-Daten:** Geratename, Rolle, verbundene Deck-Modelle, App-Version und online/offline bzw. ausstehend.
- Profil- und Deck-Modell-Angaben werden nach Moglichkeit mit dem existierenden Protokoll-Feld `RealtimePresence` und `Message::Hello` aktualisiert.
- **#24 loggt immer**; die Auswertung bleibt ausschliesslich im per System-Admin geschutzten Debug-Fenster.
- **#24 enthalt** strukturierte Kategorien, Gerate-/Rollen-/Verbindungs-/Revisionskontext, Remote-Logs verbundener Gerate, Log-Rotation sowie den Export eines Diagnostikpakets.

## Fakten aus der Analyse
- `network_peers: BTreeMap<String, Role>` verwaltet nur ID und Rolle; Pending-Gerate halten zudem Name, Modelle und App-Version (`crates/wsd-app/src/app.rs:120-122`, `1840-1902`).
- `RealtimePresence` enthalt bereits Gerate-ID, Rolle, Geratename, Deck-Modelle und App-Version (`crates/wsd-app/src/network.rs:318-322`).
- Die Verbindungsseite zeigt zwar gekoppelte/pending Gerate, aber keine persistente Gerate- bzw. Konfigurationsansicht (`crates/wsd-app/src/app/admin.rs:1380-1430`).
- Die Settings-Seite enthalt Geratename und shared Netzwerkfelder (`crates/wsd-app/src/app/admin.rs:829-850`).
- Debug-Logs sind bereits Live lesbar, filterbar und kopierbar; Level, Suche, Follow und Clear liegen in `debug_window.rs:522-626`.
- Diagnostics-Export erzeugt bereits ein ZIP mit Log, Previous-Log, Panic-, Audit-, Config- und redigierten Settings-Daten (`debug/bundle.rs`, `app/debug_window.rs:920-940`).
- Der normale Logger schreibt in `wireless-stream-deck.log`; Default-Level ist INFO (`main.rs:75-82`, `debug/logs.rs:20-25`).

## Architektur
```text
SessionPresence/Hello
  -> normalisierte Live-Peer-Daten
  -> Verbindungsseite + Settings-Gerateliste
  -> optionale Profil-/Deck-Snapshot-Aktualisierung

App-/Netzwerk-/Peer-Ereignisse
  -> strukturierte Log-Record-Felder
  -> lokaler Rolling-Log
  -> gefilterte Debug-Ansicht
  -> optionaler Peer-Diagnostikbericht
  -> redigiertes ZIP-Diagnostikpaket
```

## Schritte
1. **peer-model** – `network_peers` durch einen reicheren, aber kleinen Live-Peer-Typ ersetzen oder daneben einen `connected_peers`-Katalog halten: Gerate-ID, Name, Rolle, Modelle, App-Version, `Link`-/Präsenzstatus und letzter Aktualisierungstimestamp.
2. **peer-events** – Presence-Diffs, Hello/Welcome, Kick, Block und Session Close in den Peer-Katalog schreiben; unbekannte/disconnected Gerate nicht als `pending` behalten.
3. **devices-settings-ui** – Einstellungen/Verbindungen um eine kompakte Gerateliste erweitern. Anzeigen: Name/ID, Rolle, online, Deck-Modelle, App-Version und Konfigurationsrevision; Aktionen kick/block bleiben in der Verbindungsseite.
4. **profile-snapshot** – Profil-ID/Name und aktive Deck-/Modellzuordnung nur lesend in die Peer-Statusmeldung aufnehmen. Keine bidirektionalen Settingskopien oder Secrets versenden.
5. **logging-fields** – zentrale Logging-Helfer fur Kategorie, Gerate-ID, Rolle, Link, Revisionsstand und Config-Version einfuhren; sensible Felder und Secrets nicht loggen.
6. **always-log** – Normalbetrieb weiterhin immer auf Dateilog, Standard mindestens INFO; Trace/Debug nur explizit uber Admin-Session oder Build-/Umgebungsfilter.
7. **log-retention** – Rotation/Retention fur Haupt- und Previous-Log festlegen, Dateigrossen- und Altersgrenzen testen und Remote-Daten separat begrenzen.
8. **remote-diagnostics** – fur verbundene, freigegebene Gerate einen Diagnose-Request mit Rollenfreigabe und Mindest-App-Version definieren; Peer-Logs im Admin-Bundle mit eindeutiger Gerate-ID kennzeichnen.
9. **diagnostics-export** – bestehendes ZIP erweitern um Peer-Manifest, Remote-Logs, Config-/Profile-Snapshot und Versions-/Revisionszusammenfassung; bestehendes Secret-Redaction-Pflicht verwenden.
10. **i18n** – neue Labels und Hinweise in `i18n/de.po` und `i18n/en.po` aufnehmen; fur DE UTF-8 mit Edit-Tool/Patch erhalten.
11. **docs** – Architektur-, Protokoll-/Prasenz-, Debug- und Entscheidungsdokumentation aktualisieren; Wiki-Seite #15 mit Debug-/Diagnostikablauf vorbereiten.
12. **verify** – gezielte Rust-Tests fur Peer-Lifecycle, Statusansicht, Logging-Kontext, Redaction, Bundle-Inhalt und Retention; danach `cargo fmt`, `cargo clippy -- -D warnings`, `cargo test`.

## Abnahme
- Die Verbindungs-/Settingsansicht aktualisiert online/pending/offline, Rolle, Name, Modelle und App-Version nach Hello, Presence oder Disconnect ohne Neustart.
- Kick, Block und Reapproval aktualisieren die Live-Gerateliste innerhalb einer UI-Repaint-Phase.
- Keine Integrations-Secrets, Supabase-Keys oder Passwörter erscheinen in Peer- oder App-Logs.
- Das Debug-Fenster bleibt nur fur entschlüsselte System-Admins zuganglich; Normalbetrieb schreibt weiterhin Logs.
- Das Diagnostik-ZIP enthalt lokale Logs plus, sofern freigegeben und kompatibel, gekennzeichnete Remote-Logs.
- Rotation begrenzt Logdateien; ein neuer Start erzeugt kein unkontrolliertes Wachstum.

## Risiken / Hinweise
- Presence-Updates konnen unzuverlassig sein: Session Close muss als Fallback fuer Offline gelten.
- App-Versionen werden derzeit exakt abgeglichen (`app.rs:1848-1889`); Remote-Diagnostik darf inkompatible Protokollfelder nicht als stille Annahme behandeln.
- Logging grober Kontext darf Geratenamen/IDs als personenbezogene Daten kennzeichnen; Diagnose-Bundles bleiben lokal und werden nur manuell geteilt.
- Mehr Remote-Daten erhohen Speicher-, Datenschutz- und Netzwerkkosten; Remote-Logs nur auf Admin-Anforderung und TTL begrenzt.
- Rotation muss mit dem Debug-Log-Tail ubereinstimmen, damit Truncation und Previous-Log keine verlorenen/duplizierten Zeilen erzeugen.

## Abhangigkeiten
- Baut auf der aktuellen Session-Presence und dem `app_version`-Abgleich auf.
- #9 Mehrfach-Hosts/Multi-Device kann denselben Peer-Katalog wiederverwenden.
- #18 Config/Options kann Profil-/Settings-Revisionsdaten liefern, aber ist fur die Statusliste nicht verpflichtend.
- #24 ist an der gleichen Debug-/Diagnostikflache wie #10 Bug-Link und #15 Wiki.
