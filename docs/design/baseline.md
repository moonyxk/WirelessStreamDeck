# Design baseline (Phase 0)

Captured from the real app before the redesign with the `egui_kittest` harness in
`crates/wsd-app/src/ui_capture.rs`:

```powershell
$env:WSD_CAPTURE_DIR = "$PWD\docs\design\baseline"
cargo test -p wsd-app ui_capture -- --ignored --nocapture
```

Each scenario renders at 1440×900 and 1180×760 in dark and light theme
(`{scenario}-{theme}-{size}.png`). Scenarios: `onboarding`, `editor-empty`, `editor`,
`editor-plus`, `virtual-deck`, `settings`, `client`, `user`. Sample data comes from
`populate_sample()` (profile "Streaming", pages Live/Scenes/Audio, OBS/Discord/Twitch/media/
system/timer keys, one pending peer, one pending permission, pairing code, audit log).

## Surface inventory

| Function | Purpose |
| --- | --- |
| `show_role_wizard` | first start: choose Host / Client / User |
| `show_header` | top bar: title, Editor / Virtual deck / Settings tabs, status text, cancel, save, pending count |
| `show_editor` | three equal `ui.columns(3)`: navigation, key grid, inspector |
| `show_navigation` | profile combo, add/rename/delete profile, page combo, add/rename/delete page |
| `show_key_grid` | 82 px key buttons, drag-to-reorder via egui memory |
| `show_plus_editor` | Stream Deck + dials and touch strip |
| `show_inspector` | key appearance, action editor, toggle states, multi steps inline |
| `show_virtual_deck` | clickable deck for hosts/clients, dials, touch strip, event log |
| `show_settings` | one long scroll: role, language, theme, deck model, updates, autostart, networking/pairing, pending peers, integrations, plugins, permission requests, devices/admins, blocked devices, active permissions, audit log, paths |
| `edit_*` free functions | appearance, color, actions (core/OBS/Discord/Twitch/Spotify/media/system/display/plugin/multi/toggle/open page), maps, lists, JSON |

## Theme tokens (before)

`theme.rs` defines a `Palette` (background, surface, text, muted, accent, danger, success)
implementing `fastframe_theme::Palette`, and `apply()` sets egui `Visuals`. No spacing,
radius, typography, or status tokens; fonts are egui defaults (Ubuntu-Light), so arrows like
`→ ↑ ↓` render as tofu.

## Functional routes to preserve

- Role choice (Host / Client / User) and role change in settings.
- Create, rename, delete profiles and pages; select, edit, delete, reorder keys.
- Toggle actions with per-state appearance; multi actions with steps and delays.
- Virtual-deck input: key down/up, dials, touch strip; cancel current action.
- Room creation, pairing code create/join, pending peer approve/reject, admin, kick/block.
- Integration connect (OBS credentials, Discord OAuth, Twitch, Spotify).
- Plugin install and worker restart.
- Permission decisions (once, timed, permanent, deny), revoke, audit log.
- Updates (check, download, install) and autostart.

## Baseline defects

1. Flat, unstyled control rows; no hierarchy between page, section, and field.
2. Text fields without labels (network fields only show values, Supabase anon key only a hint).
3. Unlabeled combo boxes; the strict accessibility check reports widgets without names.
4. `Color32::YELLOW` warning text ("Pending devices") is unreadable on the light theme.
5. `network_status` is overwritten by integration errors ("integration is not connected:
   Discord" appears in the header as network status).
6. Event log shows raw `Debug` strings in monospace.
7. "Drag keys to reorder them" appears on the read-only virtual deck; drag is the only
   reorder path (no keyboard alternative).
8. Settings is one long page mixing personal, network, admin, and diagnostic content.
9. Inspector shows nested toggle-state editors inline; it overflows and overlaps the key
   grid at 1180 px.
10. Key titles render with all glyphs stacked at the top-left corner: `paint_text` in
    `wsd-deck/src/render.rs` ignores the glyph pixel-bounds offset (also affects hardware).
11. Plus dials appear as empty "Add dial" boxes without context.
12. Role wizard is full-width cards with a tofu arrow in "Continue".
13. Missing glyph tofu in title position buttons (`↑ • ↓`).
