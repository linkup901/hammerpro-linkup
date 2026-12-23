[Documentation](../README.md) > Features > Placement on real shapes | [Français](../../fr/features/real-shape-placement.md) | [Русский](../../ru/features/real-shape-placement.md)

# Placement on real shapes

Hammer Pro measures props, brushes, displacements and instances on their real geometry: the triangles of the `.mdl` mesh after its angles, `modelscale` and body groups, the brush planes, the displaced surfaces. Nothing uses a bounding box when the real shape is known. The same measures were already used by the AI tools of the [MCP server](../reference/mcp-server.md) (`place_object`, `check_placement`, `find_floating_objects`, `get_object_shape`, `render_shape`) and by **Move to floor**; this page describes how to use them by hand.

## Placement commands

They are in **Tools > Placement and props** (first group), in the right click menu of the views (**Place on real shapes** submenu, under **Move to floor**) and in the command palette (`Ctrl+P`).

| Command | Shortcut | What it does |
| --- | --- | --- |
| **Place on top of target** | `Alt+T` | Select the objects to move, then the target last (`Ctrl+click`). The objects keep their layout, are centered over the target and dropped onto it. |
| **Place against wall** | `Alt+L` | Slides each selected object until it touches the nearest surface in the direction of the view (see below), flush, without turning it. |
| **Place against wall, facing away** | `Alt+Shift+L` | The same, but first turns each prop so its front (the model's +X axis) faces away from the wall, like a shelf or a vending machine. |
| **Place next to target** | `Alt+X` | Puts the objects beside the target (selected last) on the side they come from, touching it without overlapping, then drops them onto the floor. |
| **Drop to ground** | `Alt+Shift+N` | The one command that puts things on the ground (upstream's **Settle floating objects** and CSEET's Drop to ground, merged; action `settle_floating`, the old id `drop_to_ground` still works). With a selection: the selected props (entities with a `.mdl` model) follow the **Drop to ground mode** (Flat, Upright or Lean, see [Smart ground](#smart-ground)), every other selected object (brushes, brush entities) is dropped flat when it floats or lifted when it sinks (16 units at most); what is within the grounding tolerance of the settings stays (the same tolerance as the live check); nothing outside the selection moves. With nothing selected it settles every floating or sunk prop of the map, except the props of the 3D skybox and the hanging props (see below). Stacks settle together: a crate on a floating crate follows it down. One undo step. |
| **Fit to ground (supports)** | `Alt+G` | For tables, chairs, vehicles: drops each object and tilts it (up to 30 degrees) so that its lowest points (legs, wheels) all touch the uneven ground. |
| **Shape preview** | `Alt+Shift+M` | Opens the shape preview window (see below). |

Direction of **Place against wall**, in this order:

1. the surface you right clicked in the 3D view, when the command comes from the right click menu;
2. a selected face (select the wall face with the texture tool, then the objects);
3. the view under the mouse: in the 3D view the direction the camera looks at (kept horizontal), in the front view toward -X, in the side view toward +Y;
4. in the top view or without a view, the nearest wall of the four horizontal directions.

Every command is one undo step and says what it did in a message at the bottom right, for example *Moved 3 objects, gap 0*. The gap is the distance left under the objects (0 means they touch). A warning follows when the result still overlaps another object or when an object landed on something else than the target.

## Real dimensions

**View > Display options > Real dimensions** (`Alt+M`, also in the menu of the entity properties panel) shows, for the selection:

- in the status bar: the real size **width × depth × height** of the object (the footprint is the smallest rectangle around the mesh seen from above, so a rotated prop gives its own length and width), then its gap to the floor (*floats 12 above the floor*, *sunk 3 into the floor*, *rests on the floor*) and the overlap depth with another object. Its tooltip lists every selected object; a click opens the shape preview;
- in the entity properties panel, the same line under the class name, with a **Shape preview** button;
- in the 2D and 3D views: the real footprint outline at the bottom of the object (cyan), its smallest rectangle, the lowest contact points (green crosses), a line from the bottom down to the floor when the object floats (orange) or up to the floor when it sinks (red), and a label above it.

Up to 16 objects are measured (the size covers the whole selection). The values follow edits a moment after the selection stops moving.

## Shape preview

**Tools > Placement and props > Shape preview** (`Alt+Shift+M`) draws the real shape of the selection from the top, the front, the side and in 3D, with the dimensions, the origin, the lowest point, the attachment points and the collision mesh (cyan wire) when the model has one. **Selection** draws the selected objects; in the [model browser](model-browser.md), the **Shape preview** button of a model draws that model before you place it (**Model:** tab). **Refresh** draws again.

## Check for problems

[Check for problems](check-problems.md) lists two more kinds of problems, found in the background like the others, and a third one when you turn it on:

| Problem | Severity | Found when | Fix |
| --- | --- | --- | --- |
| **floating object** | warning | a prop floats more than the grounding tolerance (0.5 unit by default) above the surface below it and touches nothing on its sides or above (lamps on a wall, signs under a ceiling are not floating) | drops it onto the surface |
| **sunk object** | information | a prop sinks more than the grounding tolerance into the surface it stands on | lifts it so it rests on the surface (when it sinks 16 units or less) |
| **overlapping objects** | information | only with **Also list props that overlap other objects** on: a prop goes more than 1 unit into another prop, a brush or a brush entity (the floor it stands on is the sunk case) | pushes it out by the shortest way (16 units at most); for two props the smaller one moves |
| **prop base off the slope** (`prop_base_overhang`) | information | a tall or wide-based prop (see [Smart ground](#smart-ground)) touches the ground on one side of its base and hangs more than the grounding tolerance above it on the other: it was dropped flat on a slope | none here: select it and use **Drop to ground** in the Upright or Lean mode |

Only props are checked (entities whose `model` key is a `.mdl`, without brushes and without a `parentname`), on their render mesh. The editor models of point entities (`info_node`, `info_player_start`...) are neither checked nor used as surfaces. **Go to** selects the object (and the other object of an overlap). **Fix** moves it by the measured distance, **Fix all** fixes every listed placement problem together with the others in one undo step, and stacked props move together. A problem whose object moved since the check is not fixed again (the next check lists it with its new distance).

Left out of the check (the MCP tools `find_floating_objects` and `check_placement` still report them):

- the props of the 3D skybox: the room around each `sky_camera`, found by looking from the camera in the six directions until a brush is hit (a camera in an open area excludes nothing);
- the props meant to hang, for floating: a model whose file name contains `lamp`, `light`, `chain`, `hanging`, `sign`, `wire` or `cable`, a model with an attachment point in the top 15% of its height (a hook), or a prop that comes within 1 unit of a wall or a ceiling.

The check runs on worker threads a moment after each change; the main thread only prepares it in slices of a few milliseconds. It is turned off by **Check for floating and sunk props** in **Settings > Map health** or **Settings > Prefabs** (`placement.problem_checks`, on by default). The overlaps are off by default because mappers often clip props into each other on purpose and the check is slower on big maps: turn on **Also list props that overlap other objects** under it (`placement.overlap_check`).

**Grounding tolerance (units)** under it (`placement.ground_tolerance`, 0.5 by default, 0 to 64) is the gap or depth a prop may have before it is reported as floating or sunk; changing it checks the map again. It is the one grounding tolerance: **Settle floating objects**, **Drop to ground**, Smart ground, the placement note an MCP edit returns, and the MCP tools `find_floating_objects`, `drop_to_ground`, `smart_ground` and `check_placement` all use it unless a `tolerance` is passed to the tool. The props' shapes come from the mounted content (loose files and VPKs): a prop whose model cannot be loaded is not checked. To review the results later, right click a floating or sunk problem and choose **Put every "floating object" in visgroup "MUST CHECK GROUND"** (see [Review visgroups](check-problems.md#review-visgroups)).

MCP: `smart_ground` (`ids`, default the selection; `mode` flat, upright or lean; `tolerance`) is **Drop to ground** for props; `mode` flat is the plain drop. `drop_to_ground` is the retired name of `smart_ground` with `mode` flat and still answers (its result says `renamed_to`). `find_floating_objects` takes `tolerance` too (default: this setting), and with `fix` settles any kind of object. `check_placement` reports floating, sunk and resting with this setting as well (`ground_tolerance` in its answer); its own `tolerance` is the distance counted as touching (0.05) and, when passed, decides both. **Move to floor** (`Alt+N`, `drop_to_surface`) is a different command: it always moves, has no tolerance, and lands on brushes and displacements only unless `selection.floor_on_props` is on, while **Drop to ground** always counts props as ground.

## Smart ground

A tree, a post or a big rock dropped flat on a slope shows its base in the air on the downhill side. **Drop to ground** has three modes (**Settings > Prefabs > Drop to ground mode**, `placement.drop_mode`):

| Mode | What it does |
| --- | --- |
| **Flat** (`flat`) | The plain drop: straight down until the mesh touches the surface. |
| **Upright** (`upright`) | Sinks the prop by the drop of the ground across its base, plus 6 units; no lean. |
| **Lean** (`lean`, default, "Smart ground") | Sinks it less and leans it downhill by a third of the slope angle, at most 6°, only on slopes steeper than 8°. |

How it measures, on the real meshes of the mounted content:

- **R**, the base radius of the model: the footprint radius, around the model origin, of the mesh vertices within 4 units of its lowest point (scaled by `modelscale`). Nothing is listed by hand: every model is measured.
- **Which props**: a prop is **tall** (trees, posts, poles) when its height is at least **Tall prop ratio** base diameters (`placement.smart_tall_ratio`, 2 by default), **wide-based** when R is 32 units or more (rocks, stumps). Other props are small and always get the flat drop.
- **The slope**: the ground is sampled straight down at the origin and at 16 points on a ring of radius R around it; the slope angle is atan(drop / R), the drop being the height between the origin's ground and the lowest ring point. The ground is any brush, displacement or model under the prop (other tall props are not ground, so neighbouring trunks and crowns do not count).
- **Lean**: lean = min(slope / 3, 6°) above 8° of slope, toward the lowest ring point, written as pitch and roll for the prop's own yaw; origin z = ground - R·tan(slope - lean) - 6. **Upright**: origin z = ground - drop - 6. The sink from the slope is 90 units at most.
- **Left alone**: props more than 60 units above or below the surface, props that already lean (a pitch or a roll is set) and props in the 3D skybox. Running it twice gives the same result.

It changes only the selected props, in one undo step, and puts the moved props in the visgroup **Smart grounded** (**Put smart grounded props in a visgroup**, `placement.smart_ground_visgroup`, on by default) so they can be reviewed or hidden.

### Suggestion in the background

Every **Suggest Smart ground** minutes (`placement.smart_ground_interval`: 5, 15, 30 or 60, or 0 for off; **15 by default**) the map is analysed in the background, only when it changed since the last analysis: the props are gathered in slices of a few milliseconds and the analysis runs on a low-priority worker pool, so the editor never freezes. When tall or wide-based props would move (in the mode of **Drop to ground mode**; nothing is suggested in the Flat mode), a small window in the bottom right corner says **N props could be smart grounded** with:

- **Preview**: selects them and draws, in the views, their base ring and up axis where they are (orange) and where they would go (green);
- **Smart ground**: seats them now, in one undo step;
- **Not now**: closes; asked again only after further edits;
- **Don't ask for this map**: never again for this map (kept in the map's sidecar file, like the budget popup's choice).

The **prop base off the slope** check above lists the same kind of props in **Check for problems**.

MCP: `smart_ground` (`ids`, default the selection; `mode` flat, upright or lean; `dry_run` returns the moves without changing the map; `visgroup`; `tolerance` for the flat drop of small props). Each move has `from`, `to`, `angles_from`, `angles_to`, `base_radius`, `slope`, `lean` and `kind` (tall, wide or small). Script: `smart_ground [flat|upright|lean] [dry_run]` on the selection.

MCP control of the suggestion: `smart_ground_prompt` returns its state (open, the props, previewing, `ask_for_this_map`, the interval and mode) and takes `answer` (`preview`, `apply`, `not_now`, `never`), `ask_for_this_map` (the per-map choice, true to ask again) and `check_now` (analyse on the next frame, whatever the interval). The settings `placement.drop_mode`, `placement.smart_ground_interval`, `placement.smart_ground_visgroup` and `placement.smart_tall_ratio` are read and set with `get_settings` and `set_setting`; **Drop to ground** is the action `settle_floating` (`run_action`; the old id `drop_to_ground` is an alias), in the mode of `placement.drop_mode`.

Differences from Hammer++: Hammer++ has no grounding on slopes; props are sunk and tilted by hand. Hammer Pro measures each model's base and the slope under it and seats tall and wide-based props in one step, and suggests it in the background.

Differences from Hammer++: Hammer++ has no live grounding check and no drop to ground for a selection; props are put on the floor by hand. Hammer Pro measures the real meshes, reports floating and sunk props live with a tolerance you choose, and **Drop to ground** changes only the selected objects (or, with nothing selected, settles the whole map).

## New props onto the surface

**Drop new props onto the surface below** (**Settings > Prefabs**, `placement.auto_settle_on_create`, off by default): a prop created with the entity tool, dropped from the model browser, or created by an AI through MCP (`create_entity`, `create_entity_fgd`) falls onto what is under it, measured on its real mesh. The drop belongs to the same undo step as the creation.

## For the AI (MCP)

- The commands are actions: `run_action` with `place_on_top`, `place_against_wall`, `place_against_wall_away`, `place_next_to`, `settle_floating`, `fit_to_ground`, `show_shape_preview`, `toggle_real_dimensions`.
- The settings are `placement.problem_checks`, `placement.overlap_check`, `placement.auto_settle_on_create` and `placement.show_real_dimensions` (`get_settings`, `set_setting`).
- `check_problems`, `get_problems` and `fix_problems` list and fix the codes `floating_object`, `sunk_object` and `overlapping_objects`.
- The tools that create or move objects (`create_entity`, `create_entity_fgd`, `move_objects`, `transform_objects`, `rotate_objects`, `resize_objects`, `flip_objects`, `align_objects`, `random_rotate_objects`, `snap_objects_to_grid`, `set_entity_keyvalues`, `set_keyvalue`, `paste_vmf_text`, `paste_clipboard`, `paste_special`, `duplicate_objects`, `array_duplicate`, `sprinkle`, `insert_prefab`, `import_models_batch`, `create_brush`, `create_primitive`) check the props and brushes they created or moved (32 at most) and add a `placement_note` to their result when one floats more than 0.5 unit, sinks into the floor or overlaps another object, naming the fix (`drop_to_surface`, `place_object`). When `placement.auto_settle_on_create` is on, `create_entity` and `create_entity_fgd` add `auto_settled` with the number of props dropped.

## Settings

| Setting | Key | Default |
| --- | --- | --- |
| Check for floating and sunk props | `placement.problem_checks` | on |
| Drop to ground mode (flat, upright, lean) | `placement.drop_mode` | lean |
| Put smart grounded props in a visgroup | `placement.smart_ground_visgroup` | on |
| Suggest Smart ground (minutes, 0 = off) | `placement.smart_ground_interval` | 15 |
| Tall prop ratio (height / base diameter) | `placement.smart_tall_ratio` | 2 |
| Also list props that overlap other objects | `placement.overlap_check` | off |
| Drop new props onto the surface below | `placement.auto_settle_on_create` | off |
| Show the real dimensions of the selection | `placement.show_real_dimensions` | off |
