🌐 [[Deutsch|Integrationen]] · **English**

# Integrations

Connect integrations in the [[Settings|Settings-en]] under **Integrations**. The status (connected, error) is shown there.

| Integration | Examples |
|---|---|
| **OBS** | Switch scene, toggle source, start stream/recording, save replay |
| **Spotify** | Control playback, show track |
| **Twitch** | Chat/stream actions |
| **Discord** | Mute microphone and sound |

Official plugins add further approval-gated integrations: [[PowerPoint|PowerPoint-en]]
controls presentations, slide status, screen and pen.

**OBS:** In OBS enable the server under *Tools → WebSocket Server Settings* and enter address, port and password in the app.

Credentials stay encrypted in the integration vault on this computer and are
used automatically at startup. A saved OBS password appears as **Saved ••••**.
Use **Disconnect and forget** to remove the saved entry.

When editing a key, choose its operation and values directly: OBS scenes,
sources and inputs, Spotify playlists/devices, Twitch categories and Discord
voice channels. If a list cannot be loaded, manual entry remains available.
Raw JSON is still available under **Advanced**. Connected user devices receive
the lists from the host; clients do not.
