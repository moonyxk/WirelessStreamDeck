# Final captures (Phase 7)

Captured from the real app after the redesign with the same `egui_kittest` harness as the
[baseline](./baseline.md):

```powershell
$env:WSD_CAPTURE_DIR = "$PWD\target\ui-captures"
cargo test -p wsd-app --bins -- ui_capture deck_capture --ignored
```

`WSD_CAPTURE_ONLY=<substring>` limits the run to matching scenarios. `final/` keeps a curated
subset: the core screens in both themes at 1440 × 900 and 1180 × 760, every state scenario in
dark 1440 and light 1180, and the headless deck grids.

## Coverage

| Area | Scenarios |
| --- | --- |
| Onboarding | `onboarding` |
| Editor | `editor`, `editor-empty`, `editor-dirty`, `editor-delete`, `editor-plus` |
| Virtual deck | `virtual-deck` |
| Settings | `settings`, `settings-network`, `settings-updates`, `settings-updates-downloading`, `settings-autostart`, `settings-diagnostics`, `settings-role-confirm` |
| Network and pairing | `connections`, `connections-failed`, `connections-block`, `client`, `client-connections`, `user` |
| Integrations | `integrations` |
| Plugins | `plugins`, `plugins-empty`, `plugins-broken` |
| Permissions and audit | `permissions`, `permissions-permanent` |
| Headless deck | `deck-status-*`, `deck-menu`, `deck-pairing`, `deck-host-code` |

| State | Where it is visible |
| --- | --- |
| Loading | `settings-updates-downloading` (spinner with progress), "Connecting" chip in `client`, `deck-status-reconnecting` |
| Empty | `editor-empty`, `plugins-empty`, dashed add targets in `editor` |
| Error | `connections-failed`, `settings-updates`, Spotify card in `integrations`, `plugins-broken`, `deck-status-error` |
| Connected | context bar chip and rail footer everywhere, OBS card in `integrations`, `deck-status-connected` |
| Dirty | `editor-dirty` ("Unsaved changes" in the context bar) |
| Disabled | "Install plugin" without a path in `plugins`, "Check for updates" while downloading |
| Selected | key 3 with the accent ring in `editor`, active rail item and settings category |
| Permission required | `permissions` (request with expiry), `permissions-permanent` (confirmation) |

## Comparison with the target comp

The editor at 1440 × 900 (`final/editor-dark-1440.png`) follows
[`editor-target-1440.svg`](./editor-target-1440.svg) in structure, measurements and
hierarchy: rail with count badges and role/connection footer, 56 px context bar with
breadcrumb, connection chip, save state, Save and "Test deck", pages column with key counts,
deck plate with dashed empty keys and an offset accent ring, collapsible inspector, and the
activity strip with recovery and review actions. At 1180 × 760 the rail collapses to icons.

Remaining deviations, deliberately kept:

1. Keys show the real deck renderer output (icon plus caption) instead of the comp's text-only
   placeholders, so the editor matches the hardware.
2. The connection chip shows the room id only while a relay room is live. The captures run
   without a network worker and show "Connected" alone.
3. The deck model is a labeled combo box ("Deck model") instead of a "Deck model: MK.2" button.
4. The inspector shows the type badge below the title, and delete is a quiet icon button instead
   of a danger-outlined one. The danger color is reserved for the confirmation dialog.
5. Text and background colors are compact swatches instead of wide color bars; the icon field is
   a combo box without a glyph preview.
6. The title position uses "Top / Middle / Bottom" (the existing data contract) instead of
   "Top / Center / Bottom".
7. The page list counts "used/total keys" so free space is visible.

## Acceptance questions

1. Role and connection: the rail footer shows the role and link status. The context bar chip
   repeats the link status on every screen.
2. Editor context: the breadcrumb names profile › page › key, and the page title shows the
   model, key count and grid.
3. Hierarchy: deck plate, then the inspector's Action section, then the result in the activity
   strip.
4. Roles: Clients and Users see only their screens (`client`, `user`); host-only actions are not
   offered.
5. Recovery: network failure offers Reconnect with the open connection settings, integration
   errors offer Retry, update errors keep Download/Check visible, and permission requests offer
   once, timed, permanent (confirmed) and deny.
6. 1180 × 760: every scenario stays usable; inspector and settings scroll instead of
   overlapping.
7. Without labels, the style still reads through the rail, plate, accent ring and status tones.
