🌐 [[Deutsch|Fehlerbehebung]] · **English**

# Troubleshooting

## Common problems
- **Invalid pairing code** – the code expired. Let the host show a new one.
- **Deck not detected (Linux)** – udev rules for Stream Decks are missing. See the [hardware docs](https://github.com/moonyxk/WirelessStreamDeck/blob/main/docs/hardware.md#linux-zugriffsrechte).
- **Action does nothing** – actions run on the host. Is the host online? Does the action need an approval (🔒)? See [[Permissions|Permissions-en]].
- **Integration disconnected** – reconnect it in the [[Settings|Settings-en]] under Integrations.

## Report a bug
1. In the app choose **Help → Report a bug** at the bottom of the sidebar.
2. A prefilled form opens on GitHub (version, operating system, role).
3. Describe what happened and what you expected.

### Diagnostics ZIP
In the debug window (**F8**), **Info → Report a bug** first creates a **diagnostics ZIP** (logs, system info) and then opens the form. Attach the ZIP to the issue. It contains no passwords; still check it before uploading.
