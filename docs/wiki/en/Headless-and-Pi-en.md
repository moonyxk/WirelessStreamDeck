🌐 [[Deutsch|Headless-und-Pi]] · **English**

# Headless and Raspberry Pi

## Headless client (no screen)
- Start: `wireless-stream-deck --headless`. On Linux the app starts headless automatically when no display is found.
- Enter the pairing code on the deck itself or pass it with `--pair-code 123456`.
- A long press (3 s) on the top-left key opens the **system menu** (status, re-pair …).
- Test the deck: `wireless-stream-deck --deck-test --deck-test-seconds 10`.

## Terminal (TUI)
`npx wireless-stream-deck tui --pair-code 123456`

## Autostart with systemd
> 🚧 **Coming soon.** This feature is still in progress ([#3](https://github.com/moonyxk/WirelessStreamDeck/issues/3)). This page will be filled in once it ships.
