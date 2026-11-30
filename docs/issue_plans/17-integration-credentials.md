# Plan: Host speichert Integrationsdaten inkl. Passwort (#17)

- Issue: [#17](https://github.com/moonyxk/WirelessStreamDeck/issues/17) – Sub-Issue von [#16](16-fix-change.md)
- Status: umgesetzt (2026-11-30)
- Umsetzung: Startpfad `headless::start_integration_worker` (GUI + Headless; Rolle Lokal #7 hängt sich dort ein).
  Wiki-Seite „Integrationen“ (#15) noch nachziehen.

## Ziel
Einmal eingerichtete Integrationen bleiben gespeichert und verbinden sich beim Start von selbst.

## Entscheidungen (mit Nutzer geklärt)
- Integrationen **beim Start automatisch verbinden**.
- **OBS Host/Port/Passwort zusammen im Vault**, nicht mehr in `settings.json`.

## Fakten aus der Analyse
- Vault existiert: `integrations.vault` (XChaCha20-Poly1305), `IntegrationTokens { obs: Option<ObsCredentials>, … }` (`crates/wsd-actions/src/integrations/vault.rs:16-53`).
- `connect_obs` legt die Credentials bereits im Vault ab (`crates/wsd-actions/src/integrations/runtime.rs:466-471`).
- Aber: die UI liest Host/Port aus `settings.integrations.obs_host/obs_port` (`crates/wsd-app/src/settings.rs:57-62`), das Passwortfeld `obs_password` startet leer (`crates/wsd-app/src/app.rs:361`) und wird nach dem Verbinden geleert (`:1390`).
- Verbunden wird nur per Klick (`connect_integration`, `app.rs:519`); Headless-Host startet einen `IntegrationWorker` (`headless.rs:242`), verbindet aber nicht von selbst (Vermutung, prüfen).

## Schritte
1. **vault-obs** – `ObsCredentials { host, port, password }` ist die einzige Quelle. Migration: vorhandene `obs_host`/`obs_port` aus `settings.json` einmalig in den Vault übernehmen, Felder danach ignorieren (serde `default`, nicht mehr schreiben).
2. **worker-api** – `IntegrationWorker::saved()` liefert pro Provider „gespeichert ja/nein“ + nicht geheime Felder (OBS Host/Port), nie Passwörter/Tokens.
3. **ui** – Integrationsseite zeigt gespeicherte Werte; Passwort als „Gespeichert ••••“ mit „Ändern“/„Entfernen“. Leeres Passwortfeld beim Verbinden = gespeichertes Passwort verwenden.
4. **auto-connect** – `IntegrationSettings.auto_connect: BTreeMap<Provider, bool>` (Default `true`). Beim Start von Host/Lokal (GUI und Headless) alle Provider mit gespeicherten Daten verbinden. OBS: leise erneut versuchen (10 s → 60 s Backoff), weil OBS oft später startet; Status „Wartet auf OBS“.
5. **forget** – „Trennen und vergessen“ löscht den Vault-Eintrag.
6. **i18n/docs** – `de.po`, `docs/actions.md` (M6-Abschnitt), `docs/security.md` (was liegt wo), Wiki (#15).
7. **verify** – Tests: Migration settings → Vault, `saved()` gibt keine Geheimnisse heraus, Auto-Connect sendet Connect-Befehle, Backoff. Manuell: OBS einrichten, App neu starten → verbunden ohne Eingabe.

## Abnahme
- Nach Neustart ist OBS ohne erneute Passworteingabe verbunden; `settings.json` enthält keine OBS-Daten mehr.

## Risiken / Hinweise
- Spotify/Twitch-Refresh-Tokens können ablaufen → bei Fehler Status „Neu anmelden“ statt Endlos-Retry.
- Rolle Lokal (#7) muss dieselbe Logik nutzen.

## Abhängigkeiten
- Vor #18 (Auswahllisten brauchen verbundene Integrationen).
