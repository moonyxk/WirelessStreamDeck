# Wireless Stream Deck

Steuere ein Elgato Stream Deck über das Internet: Das Deck hängt an einem Gerät (z. B. einem Raspberry Pi), die Aktionen laufen auf einem anderen (z. B. deinem PC), und das Layout kann remote bearbeitet werden.

Geschrieben in Rust mit [egui](https://www.egui.rs/) und [fastframe](https://fastframe.dev/), läuft auf Windows, Linux, macOS und dem Raspberry Pi.

📚 Die Dokumentation liegt in [`docs/`](./docs/README.md). Plan: [docs/plan.md](./docs/plan.md), Meilensteine: [docs/milestones.md](./docs/milestones.md).

## Entwicklung

```powershell
cargo build
cargo test
cargo run -p wsd-app
cargo run -p wsd-app -- --headless
cargo xtask sync-version --check
```

Die Version wird ausschließlich in `version.txt` gepflegt und mit `cargo xtask sync-version`
synchronisiert.

Lizenz: MIT OR Apache-2.0