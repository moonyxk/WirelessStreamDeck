# Build und Release

## Version
- **`version.txt`** im Repo-Root enthält **nur** die Version (SemVer, z. B. `1.0.1`, ohne `v`, mit Zeilenumbruch am Ende).
- `cargo xtask sync-version` überträgt sie nach:
  - `Cargo.toml` → `[workspace.package] version` (alle Crates nutzen `version.workspace = true`)
  - `Cargo.lock` (über `cargo update -w`)
  - `web/package.json` → `version`
  - `npm/wireless-stream-deck/package.json` → Hauptversion und alle
    `optionalDependencies`
  - `npm/wsd-plugin/package.json` → Hauptversion und alle
    `optionalDependencies`
  - `packaging/linux/*.metainfo.xml` (Flatpak/AppStream `<release>`)
  - `packaging/macos/Info.plist`, `packaging/windows/main.wxs`
- `cargo xtask sync-version --check` schlägt in der CI fehl, wenn eine Datei nicht passt.
- **Ablauf für ein neues Release:** `version.txt` ändern → `cargo xtask sync-version` → committen → pushen. Wird `sync-version` vergessen, synchronisiert der Release-Workflow selbst und committet `chore: sync version X.Y.Z` (ohne Co-authored-by).

## Workflows
### `.github/workflows/build.yml`
- **Trigger:** `push` (alle Branches), `pull_request`, `workflow_call` (wird von release.yml genutzt), `workflow_dispatch`
- `changes` ermittelt die geänderten Pfade: Änderungen nur unter `docs/` oder
  an der Root-`README.md` starten weder Rust- noch Web-Builds. Änderungen
  unter `web/` starten die Web-Prüfungen; `web/package.json` startet zusätzlich
  die Rust-Prüfungen und Paket-Builds wegen der Versionssynchronisierung.
  Andere Dateien starten die Rust-Prüfungen und Paket-Builds; Änderungen an
  `build.yml` starten beide Bereiche. Bei Pushes gilt der gesamte Push, bei
  Pull Requests der Vergleich mit dem Zielbranch. Manuelle Starts führen alle
  Prüfungen und Paket-Builds aus. Release-Aufrufe führen alle Rust-Prüfungen
  und Paket-Builds aus, aber keine Web-Prüfungen.
- **Jobs:**
  1. `check` (ubuntu): Rust-Format/Clippy/Tests, zusätzlicher
     `tui,hardware`-Build ohne GUI-Abhängigkeiten, npm-Launcher-Tests und
     Versionsabgleich
  2. `tui` (bei `build_tui: true`): TUI- und `wsd-plugin`-Binaries für
     musl/Windows/macOS und npm-Plattformpakete beider CLIs
  3. `build` (Matrix, siehe unten): Desktop-Pakete
  4. `web` (ubuntu): `npm ci`, Typecheck, Tests und Build in `web/`, unabhängig von `check`
- Cache: `Swatinem/rust-cache`
- Secrets und Variablen für den Build: `SUPABASE_URL`, `SUPABASE_ANON_KEY`,
  `WSD_API_BASE`, `WSD_ADMIN_PUBKEY`, `WSD_PLUGIN_PUBKEY` (Repository-Variable
  bzw. passende bestehende Secrets; `build.yml` reicht sie zur Compile-Zeit
  per `option_env!` weiter)
- Debug-Modus (F8): Repository-Variable `WSD_ADMIN_PUBKEY` (Standard-Base64,
  32-Byte-Ed25519-Public-Key) und optional `WSD_AUTH_URL` (Standard
  `https://wsd.service-runner.org/auth`). Ohne `WSD_ADMIN_PUBKEY` meldet F8
  „Debug-Modus ist in diesem Build nicht konfiguriert“. Das passende Paar
  erzeugt `cargo xtask admin-keygen`; der private Teil gehört als
  `ADMIN_SIGNING_KEY` nur in Vercel (siehe [security.md](./security.md)).
  Lokal (`cargo run -p wsd-app`) liest `crates/wsd-app/build.rs` diese Werte
  sowie `WSD_API_BASE`, `WSD_SUPABASE_URL`, `WSD_SUPABASE_ANON_KEY` und
  `WSD_PLUGIN_PUBKEY`
  auch aus der `.env` im Repo-Root (Anführungszeichen erlaubt); eine gesetzte
  Umgebungsvariable hat Vorrang. `WSD_PLUGIN_PUBKEY` darf mehrere Base64-
  oder Hex-Ed25519-Public-Keys enthalten (Leerzeichen/Komma/Semikolon
  getrennt). Leer bedeutet bewusst: gültige Signaturen werden als unbekannt
  statt offiziell eingestuft.

### `.github/workflows/release.yml`
- **Trigger:** `push` auf `main` mit `paths: [version.txt]`, dazu `workflow_dispatch`
- **Jobs:**
  1. `prepare`: Version lesen, SemVer prüfen, sicherstellen, dass der Tag `v<version>` noch **nicht** existiert (sonst Abbruch), ggf. sync-version + Commit
  2. `build`: `uses: ./.github/workflows/build.yml` → alle Paket-Artefakte, ohne Web-Job
  3. `release`: Artefakte laden, `SHA256SUMS.txt` erzeugen, Tag `v<version>` setzen, GitHub-Release (`softprops/action-gh-release`) mit allen Dateien, Release-Notes automatisch aus den Commits seit dem letzten Tag
  4. `publish-npm`: Plattformpakete zuerst, danach `wireless-stream-deck` und
     `wsd-plugin` veröffentlichen; echte Releases mit npm-Provenance
- Berechtigungen: `contents: write` für Releases, zusätzlich `id-token: write`
  im npm-Job. Das GitHub-Actions-Secret `NPM_TOKEN` wird nur dort eingelesen.

### `.github/workflows/copilot-bug.yml`
- **Trigger:** `issues` (`opened`, `labeled`). Weist Bug-Issues dem Copilot
  Coding Agent zu (REST `POST /repos/{owner}/{repo}/issues/{n}/assignees` mit
  `copilot-swe-agent[bot]` und `agent_assignment`). Regeln siehe
  [ai-workflow.md](./ai-workflow.md#fehlermeldungen-und-copilot).
- Secret `COPILOT_ASSIGN_TOKEN` (Pflicht für die Zuweisung): Personal Access
  Token des Projektinhabers (Copilot-Abo nötig). Fine-grained PAT für dieses
  Repo mit *Read* auf Metadata sowie *Read and write* auf Actions, Contents,
  Issues und Pull requests, oder klassischer PAT mit `repo`. `GITHUB_TOKEN`
  und GitHub-App-Installationstoken werden von der Copilot-Zuweisung abgelehnt.
  Fehlt das Secret, endet der Job mit einem Hinweis (kein Fehler).
- Variable `COPILOT_MODEL` (optional): Modell für Copilot (`agent_assignment.model`).
  Leer = automatische Modellwahl. Gültige Namen stehen in der Modellauswahl
  des Copilot Coding Agent; ein unbekannter Name lässt die Zuweisung scheitern.
- Berechtigungen: `permissions: {}`; der Job nutzt nur das PAT.

### `.travis.yml`
- Travis CI ergänzt die kompatiblen Prüfungen auf Ubuntu 22.04: Rust-Format,
  Clippy, Workspace- und TUI-Tests, npm-Launcher-Tests,
  Versionsabgleich sowie Web-Typecheck, Tests und Build.
- Zusätzlich werden native Linux-x64-Binaries für App, TUI und Plugin-CLI
  sowie `.deb`, `.rpm`, AppImage, Flatpak und `.tar.gz` gebaut. Die
  Travis-Konfiguration lädt diese Artefakte nicht hoch und veröffentlicht sie
  nicht.
- Travis führt alle hier definierten Schritte aus; der GitHub-Workflow
  `paths-filter` mit selektiven Builds sowie `workflow_call` und
  `workflow_dispatch` mit ihren Eingaben haben dort keine direkte Entsprechung.
- Ebenfalls GitHub-spezifisch bleiben das Actions-Artefakt-Handoff zwischen
  Jobs, GitHub-Releases samt Release-Notes und GitHub-OIDC-Provenance für npm,
  die Issue-Event-Zuweisung an den Copilot Coding Agent und die
  Wiki-Synchronisierung. GitHub-Secrets und -Variablen werden nicht automatisch
  nach Travis übertragen; benötigte Build-Variablen müssen dort separat
  konfiguriert werden.

## Build-Matrix
| Target | Runner | Pakete |
|---|---|---|
| `x86_64-pc-windows-msvc` | `windows-latest` | `.msi` (cargo-wix), portable `.zip` |
| `aarch64-pc-windows-msvc` | `windows-11-arm` | `.msi`, portable `.zip` |
| `x86_64-unknown-linux-gnu` | `ubuntu-22.04` | `.deb` (cargo-deb), `.rpm` (cargo-generate-rpm), AppImage, Flatpak (`.flatpak`-Bundle), `.tar.gz` |
| `aarch64-unknown-linux-gnu` | `ubuntu-22.04-arm` | `.deb` (Pi, arm64, inkl. systemd-Dienst), `.tar.gz` |
| `armv7-unknown-linux-gnueabihf` | `ubuntu-22.04` + `cross` | `.deb` (Pi, armhf, inkl. systemd-Dienst), `.tar.gz` |
| `aarch64-apple-darwin` | `macos-latest` | `.dmg` |

Ubuntu 22.04 wird wegen der älteren glibc genutzt (bessere Kompatibilität mit Raspberry Pi OS / Debian 12).

### TUI-/npm-Matrix
| Target | Runner | Verteilung |
|---|---|---|
| `x86_64-unknown-linux-musl` | `ubuntu-22.04` + `cross` | `.tar.gz`, `wireless-stream-deck-linux-x64` (ohne HID) |
| `aarch64-unknown-linux-musl` | `ubuntu-22.04` + `cross` | `.tar.gz`, `wireless-stream-deck-linux-arm64` (ohne HID) |
| `armv7-unknown-linux-musleabihf` | `ubuntu-22.04` + `cross` | `.tar.gz`, `wireless-stream-deck-linux-arm` (ohne HID) |
| `x86_64-pc-windows-msvc` | `windows-latest` | `.zip`, `wireless-stream-deck-win32-x64` |
| `aarch64-pc-windows-msvc` | `windows-11-arm` | `.zip`, `wireless-stream-deck-win32-arm64` |
| `x86_64-apple-darwin` | `macos-latest` | `.tar.gz`, `wireless-stream-deck-darwin-x64` |
| `aarch64-apple-darwin` | `macos-latest` | `.tar.gz`, `wireless-stream-deck-darwin-arm64` |

Jedes TUI-Ziel erzeugt außerdem
`wsd-plugin-v<version>-<target>.tar.gz` bzw. `.zip` und das passende
`wsd-plugin-<os>-<arch>`-npm-Paket.

## Dateinamen der Release-Anhänge
Die für `fastframe-update` selbst aktualisierbaren Kopien folgen direkt dem
Target-Namen aus Rust:
- `wireless-stream-deck-v1.0.1-x86_64-pc-windows-msvc.msi` und
  `…-aarch64-pc-windows-msvc.msi`
- `wireless-stream-deck-v1.0.1-x86_64-pc-windows-msvc.zip` und
  `…-aarch64-pc-windows-msvc.zip`
- `wireless-stream-deck-v1.0.1-x86_64-unknown-linux-gnu.tar.gz`,
  `…-aarch64-unknown-linux-gnu.tar.gz` und
  `…-armv7-unknown-linux-gnueabihf.tar.gz`
- `wireless-stream-deck-v1.0.1-macos-arm64.dmg`
- `wireless-stream-deck-1.0.1-x86_64.AppImage`
- `wsd-v1.0.1-<rust-target>.tar.gz` bzw. `.zip` für die sieben TUI-Targets
- `wsd-plugin-v1.0.1-<rust-target>.tar.gz` bzw. `.zip` für dieselben sieben
  Targets

Die übrigen Paketmanager-Artefakte behalten ihre etablierte Benennung:
- `wireless-stream-deck_1.0.1_amd64.deb`, `…_arm64.deb`, `…_armhf.deb`
- `wireless-stream-deck-1.0.1-1.x86_64.rpm` und
  `wireless-stream-deck-1.0.1-linux-x86_64.flatpak`
- `checksums.txt`, optional `checksums.txt.sig`, sowie `SHA256SUMS.txt`

## Paket-Details
- **Linux-Pakete** enthalten: Binary, `.desktop`, Icons, AppStream-Metainfo,
  shared-mime-info-XML für `application/x-wireless-stream-deck-plugin` (`.wsd`)
  und udev-Regel. Die **Pi-.debs** enthalten zusätzlich
  `wireless-stream-deck.service` (deaktiviert installiert; Aktivierung mit
  `sudo systemctl enable --now wireless-stream-deck`).
- Alle Pakete enthalten außerdem die benötigten Fastframe-, Inter-,
  Lucide-/Feather- und elgato-streamdeck-Lizenztexte aus `/licenses`.
- **AppImage / tar.gz:** Die udev-Regel muss manuell installiert werden: `sudo cp 70-streamdeck.rules /etc/udev/rules.d/ && sudo udevadm control --reload`.
  Die Archive enthalten den fastframe-Marker
  `wireless-stream-deck-portable.txt`; er identifiziert nur diese portable
  Installation und ermöglicht die Selbstaktualisierung.
- **Flatpak:** Manifest `packaging/linux/io.github.moonyxk.WirelessStreamDeck.yml`. Für den HID-Zugriff ist `--device=all` nötig.
- **Windows MSI:** Wird pro Benutzer installiert, registriert `.wsd` über
  WiX-`ProgId`/`Extension` und startet bei Doppelklick die bestehende
  Einzelinstanz-App. Die `INSTALLFOLDER`-Variable
  und der Marker `wireless-stream-deck-installer.txt` erlauben dem
  Updater-Helfer einen stillen, rollback-fähigen Austausch.
- **macOS:** `Info.plist` exportiert den UTI
  `io.github.moonyxk.WirelessStreamDeck.plugin` und das `.wsd`-Dokument. Das
  Bundle enthält den LaunchAgent
  `io.github.moonyxk.WirelessStreamDeck.autostart.plist` für versteckten
  Login-Start. `NSAppleEventsUsageDescription` erklärt die ausschließlich
  auf ausdrückliche Plugin-Aktionen beschränkte PowerPoint-Automation.
- **Code-Signierung:** macOS und Windows bleiben zurzeit unsigniert.

## Update-Prüfung

Die Anwendung fängt zuerst `fastframe-update`-Helper/Receipt-Flags ab. Nach
einem erfolgreichen GitHub-Release-Check lädt sie das Paket der aktuellen
Plattform in ein Staging-Verzeichnis, prüft SHA-256 gegen `checksums.txt`,
führt den mitgelieferten Helper aus und quittiert die neue Version nach dem
Start. Eine fehlende Quittung oder ein fehlgeschlagener Helfer-Schritt stellt
die vorherige Installation wieder her. Heruntergeladene, noch nicht installierte
Updates werden beim nächsten Start erneut geprüft.

Damit ein Release zusätzlich publisher-signiert ist, müssen dieselbe
Ed25519-Identität in zwei GitHub-Konfigurationen stehen:

- Repository-Variable `WSD_UPDATE_PUBLIC_KEY`: genau 64 Hex-Zeichen. Sie wird
  als öffentliche, vertrauenswürdige Identität in die App kompiliert.
- Secret `WSD_UPDATE_SIGNING_KEY`: der zugehörige private Ed25519-Key als
  OpenSSL-PEM. Der Release-Workflow erzeugt nur daraus `checksums.txt.sig` und
  löscht die temporäre Datei.

Sind beide Werte leer, baut die App mit SHA-256-Verifikation; ist nur einer
gesetzt, bricht der Release-Workflow explizit ab. Nach Einbettung des
öffentlichen Schlüssels verweigert `fastframe-update` jedes Release ohne
gültige Signatur.

Der lokale N→N+1-Test in `wsd-app` verwendet einen Loopback-Feed, eine
temporäre Ed25519-Testidentität und genau die Release-/Assetform. Er prüft
Version, Namensvertrag und Publisher-Signatur. Die reale Paketinstallation
und das Receipt/Rollback bleiben Teil des Release-Dry-Runs bzw. der manuellen
Plattformabnahme, damit keine installierte Benutzerkopie im Test ersetzt wird.
Das gepinnte `fastframe-update` 0.18.0 unterstützt ARMv7 noch nicht als
Selbstupdate-Ziel; das ARMHF-Paket wird weiter gebaut und muss per
Paketmanager bzw. als neues tar.gz manuell aktualisiert werden.

## Lokal bauen
```bash
cargo build --release -p wsd-app
cargo run -p wsd-app                 # GUI
cargo run -p wsd-app -- --headless   # headless
cargo run -p wsd-app -- --headless --pair-code 123456
cargo run -p wsd-app --no-default-features --features tui,hardware -- tui
cargo run -p wsd-plugin -- new demo
cargo run -p wsd-plugin -- build demo
cargo run -p wsd-plugin -- pack demo
cargo xtask package deb              # einzelnes Paket lokal
```

`cargo xtask package` erkennt das Host-Target automatisch und akzeptiert für
Cross-Builds `--target <rust-triple>`. Unterstützt werden `portable-zip`, `msi`,
`deb`, `rpm`, `appimage`, `flatpak`, `tar-gz` und `dmg` auf dem jeweils passenden
Betriebssystem.

Das manuelle Auslösen von `release.yml` bietet **Build and verify only / `dry_run`**.
So kann die vollständige Artefaktmenge geprüft werden, ohne `version.txt` zu ändern
oder einen Release-Tag anzulegen. Der reguläre Release bleibt an die Änderung von
`version.txt` auf `main` gebunden.

Der npm-Job verwendet denselben Dry-Run-Schalter: Plattformpakete und Launcher
werden mit `npm publish --dry-run` erzeugt, ohne einen Registry-Schreibzugriff.
Ein echter Release benötigt das npm-Automation-Token `NPM_TOKEN`.

Lokale Launcher-Tests (`npm test --prefix npm/wireless-stream-deck` und
`npm test --prefix npm/wsd-plugin`) benötigen kein Token oder anderes Secret.

**Owner-Aufgaben (#6/#11):** `WSD_PLUGIN_PUBKEY` als öffentliche
GitHub-Variable setzen und bei Rotation mehrere Keys vorübergehend parallel
einbetten. `WSD_PLUGIN_SIGNING_KEY` gehört ausschließlich als Secret in
`moonyxk/wsd-plugins`; der Wert darf niemals in diesen Checkout, in Build-Logs
oder in eine Repository-Variable gelangen. Für einen echten Release der beiden
npm-Launcher ist zusätzlich `NPM_TOKEN` als GitHub-Secret erforderlich. Diese
Werte sind für Dry-Runs nicht nötig.

Der App-Build kompiliert die PO-Kataloge aus `/i18n` über
`fastframe-i18n` direkt in `$OUT_DIR`; weder ein installiertes GNU Gettext
noch Laufzeit-Dateien werden benötigt.

Linux-Build-Abhängigkeiten (endgültige Liste in M1): `libudev-dev libhidapi-dev libxkbcommon-dev libgtk-3-dev libayatana-appindicator3-dev pkg-config`
