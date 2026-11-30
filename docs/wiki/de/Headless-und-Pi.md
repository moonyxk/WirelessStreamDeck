🌐 **Deutsch** · [[English|Headless-and-Pi-en]]

# Headless und Raspberry Pi

## Headless-Client (ohne Bildschirm)
- Start: `wireless-stream-deck --headless`. Unter Linux startet die App automatisch headless, wenn kein Display gefunden wird.
- Den Pairing-Code gibst du direkt am Deck ein oder übergibst ihn mit `--pair-code 123456`.
- Langer Druck (3 s) auf die Taste oben links öffnet das **Systemmenü** (Status, Neu koppeln …).
- Deck testen: `wireless-stream-deck --deck-test --deck-test-seconds 10`.

## Terminal (TUI)
`npx wireless-stream-deck tui --pair-code 123456`

## Autostart mit systemd
> 🚧 **Kommt bald.** Diese Funktion ist noch in Arbeit ([#3](https://github.com/moonyxk/WirelessStreamDeck/issues/3)). Die Seite wird ergänzt, sobald sie fertig ist.
