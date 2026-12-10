# Tutorials, the Show / hide panel and hints

Hammer Pro's views draw more than Hammer++ does: I/O arrows, path lines, radii, problem highlights and more.
This page explains how to see what each one is, turn it off, and take the guided tours.

## View > Show / hide ("What's on screen")

**View > Show / hide...** opens a window that lists every overlay and helper the 2D and 3D views can draw.
Each row has a checkbox, a one-line explanation and its shortcut when it has one. Rows tagged **Hammer Pro** do
not exist in Hammer++. Type in **Filter** to find a row.

| Group | Overlays |
| --- | --- |
| Entities and I/O | I/O lines (selected entity, or every entity), target and parent lines, path lines, point entities, entity labels in 2D, ropes |
| Helpers and gizmos | Helpers (master switch), helpers of every entity, sprites and editor icons, entity icons, light / sound / fade radii, cubemap gizmos, model and selection bounds, brush centers in 2D |
| Geometry and textures | Models, tool textures, overlays (decals), displacements, nodraw faces, detail brush tint, collision hulls |
| Grid and view info | 2D grid, 1024 grid lines, 3D grid, FPS display, view info, real-world dimensions |
| Diagnostics | Problem-face highlight, invalid brushes, nav mesh, walkable slopes, visibility (PVS), cubemap assignment, compiled triangles |
| Environment and effects | 3D skybox, sky texture, fog preview, entity effects, particles, contour lines, soundscape areas |

New switches added for this window: **path lines** (they used to be drawn for every path all the time),
**target and parent lines**, **light / sound / fade radii** and the **problem-face highlight**. FPS and the 1024
grid lines, which were only in Settings, are here too.

**Hammer++ defaults** shows what Hammer++ shows when it starts (models, helpers for the selection, sprites,
tool textures, path lines, the 1024 grid) and hides the Hammer Pro extras (I/O lines, problem highlight, nav
mesh, FPS, effects...). Overlays Hammer++ has no opinion on are left as they are.

Shortcuts follow Hammer++ where Hammer++ has one (for example **P** for the 3D grid, **Shift+G** for the 2D
grid); the others have none by default and can be bound in **Settings > Keyboard**.

**Show only Hammer++ features** is enabled by the Hammer / Hammer++ layout presets; with it on, the window lists
only the overlays Hammer++ has.

## First-open hints

The first time an overlay appears (for example the first time you select an entity with outputs), a small note
says what it is and where to switch it off: *These show arrows from the selected entity to the entities its
outputs fire at. Toggle: View > Show / hide > I/O lines.* **Got it** closes it, **Hide it** turns the overlay
off, **Show / hide...** opens the window. Each hint shows once.

**No hints** (in the hint or in the Show / hide window) turns them all off. **Show hints again** brings them
back.

## Guided tours

After the setup assistant, Hammer Pro offers a short tour. Later, open them from **Help > Tutorials**:

- **Coming from Hammer++**: where everything is, the extra lines and how to hide them, collapsing buttons,
  compiling, and where your Hammer++ shortcuts went.
- **What's new: Hammer Pro and the Map Audit Tool features**: Problems window, live checks, auto-nodraw,
  player view, smart ground, transitions, budget meter, mesh tools, spline.
- **Turning things off**: quiet mode, offline-only mode, the checks settings and hints.

Each step darkens the window and outlines the real widget it talks about. **Next**, **Back** and **Skip** move
(Escape skips). **Don't show again** stops the offer after setup. A step whose widget is not on screen is
skipped. Skipping keeps your place: Help > Tutorials shows **Resume** for an unfinished tour.

### Editing or translating the tours

The tours are data: `crates/hp-app/data/tours.toml`. Each step has an id, an optional `target` widget id, an
optional `open` hook, and its `title` and `body` in `en`, `fr` and `ru` (a missing language falls back to
English). `{key:action_id}` is replaced by the current shortcut of that action. To try changes without
rebuilding, copy the file as `tours.toml` into the Hammer Pro settings folder (`%APPDATA%\HammerPro`).

Widget ids are listed in `crates/hp-app/src/anchors.rs` (viewports, toolbar, tool_palette, status_bar,
menu.file ... menu.help, overlays.*). Steps can also `require` a feature hook (`quiet_mode`, `offline_mode`):
until that feature is installed, the step shows its `missing` text instead.

## MCP

Everything here can be driven by an AI assistant: `list_view_overlays`, `set_view_overlay`,
`apply_hammerpp_overlay_defaults`, `show_overlays_panel`, `list_tutorials`, `start_tutorial`, `step_tutorial`,
`stop_tutorial` and `set_tutorial_options` (hints on or off). See [the MCP reference](../../MCP.md).
