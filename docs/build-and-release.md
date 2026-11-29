# Build und Release

## Version
- **`version.txt`** im Repo-Root enthält **nur** die Version (SemVer, z. B. `1.0.1`, ohne `v`, mit Zeilenumbruch am Ende).
- `cargo xtask sync-version` überträgt sie nach:
  - `Cargo.toml` → `[workspace.package] version` (alle Crates nutzen `version.workspace = true`)
  - `Cargo.lock` (über `cargo update -w`)
  - `web/package.json` → `version`
  - `packaging/linux/*.metainfo.xml` (Flatpak/AppStream `<release>`)
  - `packaging/macos/Info.plist`, `packaging/windows/main.wxs`
- `cargo xtask sync-version --check` schlägt in der CI fehl, wenn eine Datei nicht passt.
- **Ablauf für ein neues Release:** `version.txt` ändern → `cargo xtask sync-version` → committen → pushen. Wird `sync-version` vergessen, synchronisiert der Release-Workflow selbst und committet `chore: sync version X.Y.Z` (ohne Co-authored-by).

## Workflows
### `.github/workflows/build.yml`
- **Trigger:** `push` (alle Branches), `pull_request`, `workflow_call` (wird von release.yml genutzt), `workflow_dispatch`
- **Jobs:**
  1. `check` (ubuntu): `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`, `cargo xtask sync-version --check`
  2. `build` (Matrix, siehe unten): Release-Build + Pakete → `actions/upload-artifact`
  3. `web` (ubuntu): `npm ci && npm run build` in `web/`
- Cache: `Swatinem/rust-cache`
- Secrets und Variablen für den Build: `SUPABASE_URL`, `SUPABASE_ANON_KEY`, `WSD_API_BASE` (werden zur Compile-Zeit per `option_env!` eingebettet)

### `.github/workflows/release.yml`
- **Trigger:** `push` auf `main` mit `paths: [version.txt]`, dazu `workflow_dispatch`
- **Jobs:**
  1. `prepare`: Version lesen, SemVer prüfen, sicherstellen, dass der Tag `v<version>` noch **nicht** existiert (sonst Abbruch), ggf. sync-version + Commit
  2. `build`: `uses: ./.github/workflows/build.yml` → alle Artefakte
  3. `release`: Artefakte laden, `SHA256SUMS.txt` erzeugen, Tag `v<version>` setzen, GitHub-Release (`softprops/action-gh-release`) mit allen Dateien, Release-Notes automatisch aus den Commits seit dem letzten Tag
- Berechtigungen: `contents: write`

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

## Dateinamen der Release-Anhänge
`wireless-stream-deck-<version>-<os>-<arch>.<ext>`, z. B.
- `wireless-stream-deck-1.0.1-windows-x64.msi`, `…-windows-x64-portable.zip`, `…-windows-arm64.msi`, `…-windows-arm64-portable.zip`
- `wireless-stream-deck_1.0.1_amd64.deb`, `…_arm64.deb`, `…_armhf.deb`
- `wireless-stream-deck-1.0.1-1.x86_64.rpm`, `…-linux-x86_64.AppImage`, `…-linux-x86_64.flatpak`, `…-linux-<arch>.tar.gz`
- `wireless-stream-deck-1.0.1-macos-arm64.dmg`
- `SHA256SUMS.txt`

## Paket-Details
- **Linux-Pakete** enthalten: Binary, `.desktop`, Icons, AppStream-Metainfo, udev-Regel. Die **Pi-.debs** enthalten zusätzlich `wireless-stream-deck.service` (deaktiviert installiert; Aktivierung mit `sudo systemctl enable --now wireless-stream-deck`).
- Alle Pakete enthalten außerdem die benötigten Fastframe-, Inter-,
  Lucide-/Feather- und elgato-streamdeck-Lizenztexte aus `/licenses`.
- **AppImage / tar.gz:** Die udev-Regel muss manuell installiert werden: `sudo cp 70-streamdeck.rules /etc/udev/rules.d/ && sudo udevadm control --reload`.
- **Flatpak:** Manifest `packaging/linux/io.github.moonyxk.WirelessStreamDeck.yml`. Für den HID-Zugriff ist `--device=all` nötig.
- **macOS/Windows:** unsigniert. Signierung kann später über Secrets ergänzt werden.

## Lokal bauen
```bash
cargo build --release -p wsd-app
cargo run -p wsd-app                 # GUI
cargo run -p wsd-app -- --headless   # headless
cargo run -p wsd-app -- --headless --pair-code 123456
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

Der App-Build kompiliert die PO-Kataloge aus `/i18n` über
`fastframe-i18n` direkt in `$OUT_DIR`; weder ein installiertes GNU Gettext
noch Laufzeit-Dateien werden benötigt.

Linux-Build-Abhängigkeiten (endgültige Liste in M1): `libudev-dev libhidapi-dev libxkbcommon-dev libgtk-3-dev libayatana-appindicator3-dev pkg-config`
