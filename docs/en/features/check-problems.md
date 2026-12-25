[Documentation](../README.md) > Features > Check for problems | [Français](../../fr/features/check-problems.md) | [Русский](../../ru/features/check-problems.md)

# Check for problems

Hammer Pro checks the map in the background while you edit: invalid brushes, broken entity links, missing content, engine limits, edicts and leaks. The results show in the status bar and in the **Check for problems** window, where most problems can be fixed in one click. The **Map information** window shows the statistics and limits of the map, and a few more tools help you find your way: func_detail suggestions, **Go to** and **Compare with another map**.

## Live checks and the status bar

Once you stop editing for a moment (setting **Check after the edits pause for**, 1500 ms; never while you drag), the map is checked on worker threads (setting **Check the map as I edit**, on by default). The checks run at the lowest priority of the system on a third of the cores, always leaving at least two cores free, so they never slow down the editor or other programs; after an edit, only the props near it are checked again for floating, sunk and overlapping props, the others keep their result. The first check of a big map is never thrown away by your edits: it finishes, then only what you changed meanwhile is checked again, so the cores are not kept busy check after check while you map. With **Pause the checks while the window is minimized** (on) a minimized window stops them and they run again when it comes back. The status bar shows two segments on the right:

| Segment | What it shows | Click |
| --- | --- | --- |
| Problem counts | Red cross and number of errors, warning sign and number of warnings, a check mark when there is nothing. `...` while a check runs. The tooltip also gives the number of notes. | Opens **Check for problems**. |
| Leak badge | **Leak** (red), only when the instant leak check found a way from an entity to the void. | Goes to the leak and draws its path (see [Leaks and pointfiles](leaks-pointfiles.md)). |
| Limit gauge | The engine limit closest to its maximum, in percent: green, yellow from 80%, red over 100%. The tooltip names the limit and the edicts used and left. | Opens **Map information**. |

## The Check for problems window

Open it with **Map > Check for problems** (`Alt+P`) or by clicking the problem counts. While it is open the list follows the live checks.

| Control | What it does |
| --- | --- |
| Error, warning and information buttons | Each shows its count and hides or shows that severity (**Show errors**, **Show warnings**, **Show information**). |
| **Ignored (N)** | Shown when you ignore problems: lists them again (dimmed) so you can stop ignoring them. |
| **Visible objects only** | Lists only the problems of objects shown in the views, like Hammer's "Check visible objects only". Saved as `health.visible_only` (off by default). Hidden objects stay counted in the status bar. |
| **Check again** | Runs the checks now. |
| **Fix all (N)** | Fixes every fixable problem that is not ignored, in one undo step. |
| **Fixed checks visgroup** | CSEET: **Fix** and **Fix all** also put the objects they changed into the visgroup **Fixed checks** (created when missing), in the same undo step, so you can isolate and review what the automatic fixes did. Objects a fix deleted are not added. Saved as `health.fixed_visgroup` (off by default). |

Each row shows the severity icon, the description (full text in the tooltip), the number of objects or faces involved, and the buttons **Go to** (selects the objects and centers the views on them) and **Fix** when the problem can be fixed automatically (the tooltip says what the fix does). A click or double click on the row also goes to it. Right click a row for **Go to**, **Fix**, **Ignore** (hide this problem for this map, remembered with the map), **Ignore every "kind"**, **Stop ignoring**, **Put every "kind" in visgroup "NAME"** (see [Review visgroups](#review-visgroups)) and **Copy text**.

### Review visgroups

CSEET (from the Map Audit Tool): the right click menu of a row puts every problem of that kind (ignored ones left out) into a named visgroup, in one undo step, so you can isolate, hide or walk through them later in Hammer Pro or in Hammer. Objects go in as they are; faces put their brush in the visgroup (a visgroup holds objects, not faces). The visgroup is created at the top level when no visgroup of that name exists (case ignored), otherwise the objects are added to it. Type a name in the **Visgroup:** field of the menu, or leave it empty for the default of the check:

| Check | Default visgroup |
| --- | --- |
| nodraw sliver (`nodraw_sliver`) | `MUST CHECK GAP` |
| texture seam, displacement power seam | `MUST CHECK SEAM` |
| floating object, sunk object | `MUST CHECK GROUND` |
| overlapping objects | `MUST CHECK OVERLAP` |
| any other check | `MUST CHECK` and the code in capitals, for example `MUST CHECK MISSING MODEL` |

The same command is the MCP tool `review_visgroup` (`code`, a pattern like `*_seam` works, optional `name` and `include_ignored`) and the script command `review_visgroup CODE [NAME]`. `fix_problems` takes `fixed_visgroup` to record what it changed, like the **Fixed checks visgroup** option.

Differences from Hammer++: Hammer++ has no review visgroups and no record of automatic fixes; its Check for problems only selects the object of one problem at a time.

Messages at the top tell you when the map is being checked, when the leak check runs and when the game content is still loading (missing materials and models may not be listed yet).

### What is checked

| Area | Problems |
| --- | --- |
| Brushes | invalid solid, tiny brush (smaller than 1 cubic unit), duplicate plane, too many sides (more than 128), mixed contents (water and solid faces on one brush), invalid texture axes, solid out of bounds, origin brush in the world, tool texture on the world (textures that only work on brush entities) |
| Ids and references | duplicate object id, duplicate face id, ids renumbered when the map was loaded, missing group, missing visgroup |
| Entities | unknown class, missing target, missing output target, unknown input, entity in a brush, entity out of bounds, entity outside of the map (may leak), empty brush entity, duplicate unique entity, key too long (31 and 1023 characters), bad content path (spaces or special characters), no player spawn, empty map |
| Content | missing material, missing model, missing sound, missing particle system, bad material name |
| Displacements and overlays | broken displacement (face without exactly 4 corners, or a power outside 1 to 4, or a dispinfo block Hammer Pro cannot read and keeps as it is for Hammer, so the compiled brush stays whole; the fix removes it: the compiler and the game drop the whole brush, so the player view hides it and lets you walk through it too), displacement on a brush entity, overlay faces missing, overlay on too many faces (64 at most) |
| Lighting and sky | sky without sun (sky faces but no `light_environment`), too many named lights, several sky cameras, bad sky camera scale, skybox switch without sky camera, per player skybox |
| Areaportals | areaportal brushes (exactly one allowed), areaportal without a door, areaportal and door out of step, areaportal across water, areaportal across an occluder |
| Breakable glass | breakable glass with several faces, breakable glass not a quad, breakable glass too small, glass without crack material (see [Breakable glass](#breakable-glass)) |
| Redundant objects | duplicate brush, brush inside a brush, stacked duplicate entity (see [Redundant brushwork](#redundant-brushwork)) |
| Placement | floating object, sunk object, overlapping objects (opt in), prop base off the slope (`prop_base_overhang`: a tall or wide-based prop dropped flat on a slope; fixed with [Smart ground](real-shape-placement.md#smart-ground)), measured on the real meshes of the props (see [Placement on real shapes](real-shape-placement.md#check-for-problems)) |
| Limits and leaks | limit close, limit exceeded (the compile will fail), edict budget, leak, leak check incomplete, func_detail candidate |
| Map integrity (CSEET) | unused solid plane (a face whose plane lies outside its solid and builds no polygon: the solid is not the convex shape its planes describe), broken dispinfo (a row array without `(2^power + 1)^2` values, or values that are not numbers), displacement start off corner (`startposition` more than 1 unit from every corner of its face), parent loop (entities parented to each other in a circle), ambiguous parent (a `parentname` that several entities share). See [Map integrity](#map-integrity) |
| Terrain (CSEET) | visible terrain tiling (Info): see [Terrain tiling](#terrain-tiling) |

### Automatic fixes

| Problem | Fix |
| --- | --- |
| invalid solid | Delete the invalid solids |
| duplicate object id, duplicate face id | **Repair ids** (CSEET): give new ids to the duplicates and move the overlay and cubemap face references with them, in one undo step (see [Map integrity](#map-integrity)) |
| missing output target | Remove the broken outputs |
| empty brush entity | Delete the empty brush entities |
| broken displacement | Turn the broken displacements back into plain faces |
| missing group, missing visgroup | Remove the references to missing groups |
| invalid texture axes | Realign the textures to the world |
| duplicate plane | Remove the duplicate faces |
| overlay faces missing | Remove the faces that do not exist from the lists (an overlay left on no face is deleted) |
| overlay on too many faces | Trim the faces the overlay does not touch and split an overlay that really covers more than 64 faces into several overlays (`info_overlay` only), like **Fix** in **Map > Optimize the map...** |
| displacement on a brush entity | Move the solids to the world |
| tiny brush | Delete the tiny solids |
| origin brush in the world | Delete the origin brushes of the world |
| func_detail candidate | Tie them to one func_detail (one undo step) |
| areaportal and door out of step | Start the areaportal like its door |
| breakable glass with several faces | Put nodraw on every face but the glass one (the largest) |
| glass without crack material | Use the stock breakable glass material `glass/glasswindowbreak070b` |
| duplicate brush, brush inside a brush, stacked duplicate entity | Delete the redundant copies and keep the originals |
| floating object | Drop the prop onto the surface below (stacked props move together with **Fix all**); see also **Drop to ground** in [Placement on real shapes](real-shape-placement.md) |
| sunk object | Lift the prop so it rests on the surface (16 units at most) |
| overlapping objects | Push the prop out of the other object by the shortest way (16 units at most) |
| unused solid plane (CSEET) | Remove the faces that build no polygon (only when the solid keeps 4 faces and stays valid) |
| displacement start off corner (CSEET) | Move the start position to the nearest corner of the face |
| parent loop (CSEET) | Clear the `parentname` of the first entity of the loop |
| visible terrain tiling (CSEET) | A chooser: variant tiling, road solver, overlays (see [Smart Seamless](smart-seamless.md)) or the quick random rotate and offset (see [Terrain tiling](#terrain-tiling)); left out of **Fix all** |
| 3D skybox alignment (CSEET, `sky_align_*`, one row per kind) | Not fixed here: use the repairs of [3D skybox alignment](sky-alignment.md) |
| unlinked displacement join (CSEET) | Smart sew of those displacements (see [Smart Seamless](smart-seamless.md)); left out of **Fix all** |

Every fix is an undo step: `Ctrl+Z` brings the map back.

## Map integrity

CSEET (from the Map Audit Tool). Hammer Pro already reported duplicate object and face ids, invalid solids (fewer than 4 faces, no volume, planes that are not numbers or do not close), broken displacements and outputs or parents aimed at names that do not exist; these checks were not doubled. CSEET adds the unused solid plane, broken dispinfo, displacement start off corner, parent loop and ambiguous parent checks listed above, and the **Repair ids** fix.

**Repair ids** is the fix of **duplicate face id** and **duplicate object id** (both run the same repair, one undo step named "Repair ids"). It keeps the first face, entity or group of each id in file order and gives the others unused ids. Faces are referenced by id from the `sides` lists of `info_overlay`, `info_overlay_transition` and `env_cubemap`, so a reference to a duplicated face id now has two candidates: Hammer Pro keeps the one whose face is nearest to the entity (its `BasisOrigin`, else its `origin`) and rewrites the list when that is a renumbered face. Brush entities and groups keep their members. Solids with duplicate ids are already renumbered when the map is loaded (the **ids renumbered** information).

## Terrain tiling

CSEET (from the Map Audit Tool). An Info problem for a large stretch of world displacements (at least 8 neighbouring faces sharing corners, and at least 2048 x 2048 units of face area) that use the same material with the same texture axes, scale and offset, with the texture lined up on the displacement grid (its U axis along a face edge). The texture then repeats in step with the grid and the tiling reads as a pattern. Tool, water and missing materials are left out. Rotate or offset the texture, or paint blend variation with a blend material.

The fix rotates the texture 15 to 75 degrees (either way) about the common centre of the faces and offsets it at random. Faces with the same material and alignment get the same change, so the texture stays continuous across the seams they share. It is one undo step ("Vary terrain texture"), a new one each time you press **Fix**, and **Fix all** leaves it out (as does the MCP `fix_problems` with `all`; name the code `terrain_tiling` to fix it there).

## Breakable glass

A `func_breakable_surf` shatters into small pieces and keeps holes only when the game knows the four corners of its glass face. Like Hammer, Hammer Pro writes them for you: every time the map is saved, autosaved, exported or compiled, the keys `upperleft`, `upperright`, `lowerleft`, `lowerright` and `error` are computed from the brush (the one face that is not `tools/toolsnodraw`, corners ordered by its texture axes), so a moved, resized or pasted window always gets the right corners, with the Hammer Pro compiler as with the Valve or Hammer++ compilers. The quadbounds outline drawn in the views follows the brush live. Maps saved by older versions get the keys at their next save.

The checks report what still makes the glass break in one piece:

| Problem | Why | Fix |
| --- | --- | --- |
| **breakable glass with several faces** (error) | More than one face is not nodraw (or none is): the game removes the entity (error 1, like Hammer) or cannot build its panels. | Puts nodraw on every face but the largest glass face |
| **breakable glass not a quad** (error) | The glass face does not have exactly four corners (error 2). | None: reshape the brush |
| **breakable glass too small** (warning) | A side of the glass face is shorter than one 12 unit panel: the whole pane breaks at the first shot. | None: make the window larger |
| **glass without crack material** (warning) | The glass material has no `$crackmaterial` and is not a shattered glass material (`ShatteredGlass` shader or `BreakableSurface` proxy, like `glass/glasswindowbreak070b`), so the game cannot draw the broken pane. Tile surfaces are not checked. | Uses `glass/glasswindowbreak070b` on the glass face |

## Redundant brushwork

The checks also find what you made twice by accident:

| Problem | What is found | Fix |
| --- | --- | --- |
| **duplicate brush** (warning) | A brush that is an exact copy of another brush of the same entity: same vertices within 1/16 unit, whatever the order of its faces and its textures. Displacement copies must also have the same surface. The world counts as one entity, and so do all the `func_detail` entities (they are merged when compiling). | Deletes the copies and keeps the oldest brush (lowest id) |
| **brush inside a brush** (information) | A solid brush fully inside another solid brush of the same entity (both made of opaque materials, nodraw and sky included, or both of the same clip texture). Brushes with displacements, hint, skip, trigger, areaportal or water faces are never reported. | Deletes the inner brushes |
| **stacked duplicate entity** (warning) | A point entity on another one at the same origin with the same class, model, skin, scale, angles, name, parent and outputs (entities without a model must have all their keyvalues equal, so two lights of different colors are kept), or a brush entity identical to another one with the same brushes. | Deletes the copies and keeps the oldest entity |

**Fix** (or **Fix all**) deletes the copies in one undo step, checking again first that each one is still redundant. **Go to** selects the copies so you can look at them before.

The search hashes the rounded sorted vertices of every brush once (the result is kept until the brush changes) and looks for brushes inside others with a grid, so it stays fast on big maps.

**Live warning**: when a new brush or entity (created, pasted, duplicated, cloned, made by an MCP tool) lies exactly on an identical one, a message says so at once, for example "Brush 812 is an exact copy of brush 640 at the same place". The setting **Warn when a new brush or entity is an exact copy of another** (`health.warn_duplicates`, on by default) turns it off.

MCP: `check_problems` with `category` `redundant` lists only these problems, and `find_duplicate_brushes` lists every copy with the object it duplicates (`kinds`: `brushes`, `contained`, `entities`), with `select` to select the copies or `delete` to delete them in one undo step.

## func_detail suggestions

**Map > Leaks and visibility > func_detail suggestions...** lists the world brushes that could be `func_detail`: small or complex brushes away from the hull of the map, verified to keep the map sealed. The visibility ignores detail brushes, so the map compiles faster. The suggestions come from the instant leak check, so the map must be sealed (*The map leaks: suggestions need a sealed map*, with **Show the leak**).

Each row (**Solid N**, its number of faces, *small* or *complex*) selects the brush and centers the views on it. Use **Check all**, **Check none**, **Select checked**, and **Convert N to func_detail** to tie the checked brushes to one `func_detail` in one undo step. The **List** button of the "func_detail candidate" problem opens the same window.

## Map information

**Map > Map information** opens a window with three tabs.

**Overview**: numbers of solids, world solids, faces, entities (point and brush), displacements, unique materials, groups, visgroups and invalid solids; the bounds (min, max, size); the navigation mesh (areas, areas cut off); the submaps of the map when it has some; and **Used materials (N)**, sortable **By use** or **By name** with a filter. Double click a material to select the objects using it; right click for **Select the objects using it**, **Use as the current texture** and **Copy text**.

**Engine limits** (the tab label turns yellow or red when a limit is close): every engine limit (brushes, brush sides, planes, vertices, edges, surface edges, faces, BSP nodes, texture infos, materials, brush models, entities, overlays, displacements, cubemaps, world lights, lightmaps and HDR lightmaps) with its **Limit**, the **Estimate** measured from the map as you edit, and the exact count of the **Last compile** read from the compiled map. It also shows the areas and visibility clusters, the largest users of a limit (click to select), and three sections:

- **Edicts (Garry's Mod)**: entities that still exist when the map runs, against the 8192 Garry's Mod networks, with advice (keep about 2000 free for what players spawn, unused `prop_dynamic`, named lights, unnamed `func_brush`/`func_wall`/`func_illusionary`). The count is the one edict estimator shared by the gauge, the Budget panel, Map information, the near-limit popup, the edict optimizer and `get_map_limits` (see Budget > Edicts): entities left after compile and spawn, without unnamed lights and infodecals, `info_node` and server-only logical entities.
- **Lightmaps**: the estimated lighting data against the engine limit, the most expensive faces, faces with a very fine lightmap scale, faces VBSP has to split and displacements too wide for VBSP.
- **Texture memory**: click **Compute** to add up the texture files of the used materials (needs the game content).

Two buttons link this tab to the tools that show the same data another way (CSEET):

- **Open the Budget panel** (next to the profile) shows the [Budget panel](budget.md): the same limits docked beside the views while you edit, with pins, history and the biggest users. The panel's **Map information: Limits** button comes back here. MCP: `set_budget_panel` with `show` or `open_limits`.
- **Show fixes (N)** under the edict advice opens **Check for problems** listing only the [edict optimizer](#model-fixer-edict-optimizer-and-hammer-uv)'s suggestions (codes `edict_*`), where each one can be fixed. The advice lines and the suggestions describe the same entities: the advice as text, the optimizer as fixes with the edicts saved. A chip in the header of Check for problems (**Only edict_\* (show all)**) lists every problem again. The button is greyed out when the optimizer has no fix to offer (the entities are referenced, or its checks are off). MCP: `model_fix_problems` with `kind` `edicts` and `show` true.

**Models** (CSEET, model inventory from the Map Audit Tool): every studio model (`.mdl`) the map's entities use in their `model` key, most used first, with:

- the number of entities using it, and how many are `prop_static` (*× 12 (8 static)*); the tooltip gives the count per class;
- whether the mounted game content has it: ✔ found (in a loose folder, a VPK or another mounted source), ❌ **missing** (content is mounted and no source has the file), **?** **not checked** (no game content is mounted, so nothing was looked up: a model is never called missing without a look-up);
- ⚠ when it is placed as `prop_static` but the model was not compiled with `$staticprop`: the compiler leaves such props out of the map. Use `prop_dynamic` or `prop_physics` for that model.

The top lines give the totals: models and entities, `prop_static` used against the static prop limit of the active limit profile (`MAX_STATIC_PROPS`: 65535 for Source SDK 2013, 16384 for the Garry's Mod and VBSP++ profiles) and the number of models placed as `prop_static`, the missing models and the rejected static props. **All**, **Missing** and **prop_static** filter the list, the field filters by path. Double click a row (or right click, **Select its entities**) to select the entities using the model. **Copy CSV** copies the whole inventory (`model, count, prop_static, status, source, staticprop_flag, limit_share, classes`). The inventory is read on a worker thread again when the map, the mounted content or the limit profile changes.

The **Models** tab and the **Models** group of the [Map assets](map-assets.md) tab list the same models with different columns: counts, limits and flags here; files, sources, missing parts and the pack tick there. Right click a model and choose **Show files in Map assets** to open it there; **Show in Models** in the menu of a model in Map assets comes back.

MCP: `model_inventory` (`only`: `all`, `missing`, `not_checked`, `static`, `static_rejected`; `entities` to list the ids; `show_in` `models` or `map_assets` with `model` to open one model in either list) returns the same rows and totals. It is the tool for "which models does this map use" (the older `list_used_models` returns a subset of its columns); `list_map_assets` and `get_dependency_report` answer which files the map needs and ships. Script: `model_inventory [PATH]` prints the totals and writes the CSV to `PATH`.

Differences from Hammer++: Hammer++ has no model inventory; missing models only show as errors one entity at a time, and nothing warns about a `prop_static` whose model lacks `$staticprop` before the compile.

### Limit profiles

Limits differ between Source builds. **Limits of:** (in the Map information window, and in **Settings > Map health**) chooses the maxima:

| Profile | Use it for |
| --- | --- |
| **Automatic** | Default (`auto`): Garry's Mod 64-bit for Garry's Mod maps, Valve's limits for the other games. |
| **Source SDK 2013** | Stock Valve limits. |
| **Garry's Mod 32-bit** | The 32-bit build of Garry's Mod. |
| **Garry's Mod 64-bit** | The 64-bit build of Garry's Mod. |
| **VBSP++ (Tools++)** | Maps compiled with the Hammer++ tools. |

### Near-limit warning popup (CSEET)

When an edit raises an engine limit that is already at 85% or more of its maximum, a **Near a map limit** popup names each limit and how much the edit added, for example `Displacements: +7 (now 1947 of 2048, 95%)`. It compares the limit estimate after the edit with the one before it, so it covers every limit in **Map information**: displacements, texinfo, lightmaps (raising a displacement's power from 3 to 4 shows here as lightmap and vertex growth), edicts, the hunk estimate and the others. The maximums come from the active limit profile, so the popup works the same for any game or map.

| Option | What it does |
| --- | --- |
| **Don't show again for this map** | Never shows the popup again for this map. |
| **Snooze for 1 hour** | Hides it for one hour, for this map. |

Both choices are saved in the map's sidecar (section `budget_popup`), not in the global settings, so other maps still warn. To get the popup back, delete that section from the sidecar. Edits that lower a limit, and the first check after opening a map, never show it.

### Budget panel and performance budget (CSEET)

**View > Budget** keeps every engine limit of the active profile on screen with live bars, the last compile's exact counts, pins, a percent filter and each limit's biggest users. The same panel estimates the in-game cost of the 3D camera's view (triangles, props, draw calls, texture memory, lights, particles) and samples a heatmap of the whole map. See [Budget panel and performance budget](budget.md).

## Go to an id or a position

**Map > Go to brush or entity id...** (`Ctrl+Shift+G`) opens **Go to**. Type an object id (`1234`, `#1234`, `id 1234`) or three coordinates (`0 0 512`, `(1, 2, 3)`, `[1 2 3]`) and press **Go**. A line pasted from a compile log works too: the brush it names, else the first coordinates in parentheses, else its last three numbers. An id selects the solid or entity and centers the views on it (a hidden object is only centered); coordinates center the views.

## Compare with another map

**Map > Compare with another map...** asks for a `.vmf` or `.vmx` (an older version, an autosave, a copy) and lists the differences in the **Compare maps** window, values read as *other map > this map*:

- counters that also filter: **Only in this map**, **Only in the other map**, **Changed**;
- a filter box (class, id or change);
- each row: **Entity** or **Brush**, its id and what changed (class, keys, outputs, brushes of an entity, materials, faces moved, texture alignment, displacement, editor data), with **Go to** and **Select**;
- **Select the listed objects** (objects that are only in the other map cannot be selected).

## Map health settings

**Settings > Map health** (`[health]` in settings.toml):

| Option | Default |
| --- | --- |
| **Check the map as I edit** | on |
| **Look for leaks as I edit** | on |
| **Draw the path of the leak found** | on |
| **Check for problems lists visible objects only** | off |
| **Warn when a new brush or entity is an exact copy of another** | on |
| **Pause the checks while the window is minimized** (`pause_minimized`) | on |
| **Check after the edits pause for** (`check_delay_ms`, 0 to 10000 ms) | 1500 |
| **Check for floating and sunk props** (`placement.problem_checks`) | on |
| **Also list props that overlap other objects** (`placement.overlap_check`) | off |
| **Limits of:** | Automatic |
| Portal options | see [Leaks and pointfiles](leaks-pointfiles.md) |

## Optimize the map

**Map > Optimize the map...** is an advisor that compiles the visibility of the map in the background and lists, sorted by impact, what is not optimized (visleaves, func_detail, hint brushes, areaportals, lights) with what to do and a **Go to** button. It never changes the map itself. See [Optimizing a map](../guides/optimizing-a-map.md).

## Model fixer, edict optimizer and Hammer UV

These checks come from the Map Audit Tool. They read the models of the mounted game content, so they appear once the content is loaded.

**Model fixer.** Each fix is one undo step and puts the changed props in the visgroup **Model fixer**.

| Check | What it means | Fix |
|---|---|---|
| Physics model as prop_static | The model has `prop_data` without `allowstatic`: the compiler deletes the prop | Makes it `prop_physics` (or `prop_dynamic` when the model has no collision model) |
| prop_static without $staticprop | The model was not compiled with `$staticprop`: lighting and placement can be wrong | Makes it `prop_dynamic`. To keep it static, recompile the model; **Put in visgroup** puts every such prop in **MUST RECOMPILE MODEL** |
| Physics prop without collision | A `prop_physics` whose model has no `.phy`: the game removes it | Makes it `prop_dynamic` |
| Bad skin index / bad body index | The skin or body (`body`, `SetBodyGroup`) is past what the model has | Sets it to 0 |
| Missing model | The model is not in the mounted content | The problem lists the closest mounted models (same file name first). The fix uses the first one, one problem at a time only |

**Edict optimizer.** Info problems that lower the edict count, each saying how many edicts it saves and the count before and after (the same estimate as the live edict gauge). They are never part of **Fix all**: fix them one by one. Every entity is checked again when you fix, and none is changed if its `targetname` is used anywhere (an output, a parent, any key value, an instance, a wildcard such as `name*`), if it has outputs, a parent or a child. Changed entities go into the visgroup **Edict optimizer**, in one undo step.

- **prop_dynamic to prop_static**: props with a `$staticprop` model, no animation (`DefaultAnim`), no body group, no scale or render mode, and not disabled.
- **prop_physics to prop_static**: the same for physics props. They no longer move or break, so review them first.
- **func_brush to func_detail**: `func_brush` and `func_wall` that are always solid (Solidity not "Never"), opaque, not disabled and not filtered.
- **Unused light names**: named `light` and `light_spot` whose name nothing uses. Without a name the compiler takes them out of the game.
- **Merge logic_auto**: unnamed `logic_auto` with the same flags and global state become one, which keeps every output in order.

**Hammer UV.** The texture seam check (side-by-side faces with the same material whose texture does not continue) can now be fixed: the largest face of each group keeps its texture and the others continue it across their shared edges, folding the texture over corners. It is one undo step and not part of **Fix all**. For tools and AI apps, the editing core also has *Fit texture* (put three points of a face at three texture coordinates) and *Continue texture* (continue one face's texture onto its neighbours).

## MCP

`check_problems`, `get_problems`, `fix_problems`, `recheck_map`, `get_map_limits`, `get_map_stats` and `find_hidden_faces` give AI apps the same checks. See the [MCP tool reference](../../MCP.md).

`analyze_visibility`, `suggest_func_detail`, `suggest_hint_brushes`, `show_visleaves`, `check_areaportals`, `suggest_areaportals`, `audit_lights` and `optimize_map` analyze and optimize the map (see [Optimizing a map](../guides/optimizing-a-map.md)).

## Tips

- Leave the live checks on: the status bar tells you about a broken output or a missing model as soon as you make it.
- Ignore a problem you know about (a test entity) rather than switching the checks off: ignored problems are kept with the map.
- Before a big compile, look at the limit gauge; the exact numbers after a compile are in the **Last compile** column.

## FAQ

**Why does the estimate differ from the compiled count?** The compiler splits faces and adds vertices and nodes. Some numbers are only known after a compile; the **Last compile** column has them.

**Where are ignored problems stored?** With the map, in its sidecar file next to the VMF (see [VMF compatibility](../getting-started/vmf-compatibility.md)).

**The check takes time on a huge map. Can I turn it off?** Yes, untick **Check the map as I edit** in **Settings > Map health**. **Check again** still runs it on demand.

## Transitions and fog visibility

The changelevel pair checks (next map missing, landmark missing in it, no changelevel back, landmark angles) and the full fog visibility checks (`fog_farz_beyond_fog`, `prop_fade_beyond_fog`, `fogged_out_drawn`, `fog_controller_missing`, `fog_volume_sky_differs`) are described in [Transition sync](transition-sync.md). They extend the prop fade and sky fog checks above.

## Related pages

- [Budget panel and performance budget](budget.md)
- [Transition sync](transition-sync.md)
- [Leaks and pointfiles](leaks-pointfiles.md)
- [Placement on real shapes](real-shape-placement.md)
- [Limits and logs](../compiler/limits-and-logs.md)
- [Common errors](../troubleshooting/common-errors.md)
- [Settings reference](../reference/settings.md)

---
[Back to the documentation index](../README.md)
