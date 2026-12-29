[Hammer Pro](../../README.md) > Documentation | [Français](../fr/README.md) | [Русский](../ru/README.md)

# Hammer Pro documentation

[Team Mapping: collaborative editing, security and limitations](features/team-mapping.md)

Welcome to the knowledge base of Hammer Pro 1.2.0, the level editor for Source engine maps built for Garry's Mod first. Every feature has its own page: what it is, how to open it, every option with its default, tips and a short FAQ. Pages link to each other, so start anywhere.

New to Hammer Pro? Read [Installation](getting-started/installation.md), [Game setup](getting-started/game-setup.md) and [Your first map](getting-started/first-map.md), in that order.

## Getting started

| Page | What you will find |
| --- | --- |
| [Installation](getting-started/installation.md) | Requirements, download, first start, updating, uninstalling. |
| [Game setup](getting-started/game-setup.md) | First run wizard, choosing the game, mounting content (VPKs, addons, Workshop, `mount.cfg`, downloads), FGDs. |
| [Interface tour](getting-started/interface-tour.md) | Title bar, menus, toolbar, tool strip, the four views, dock tabs, status bar, console. |
| [Your first map](getting-started/first-map.md) | A room, a light, a player start, compiled and played in Garry's Mod, step by step. |
| [VMF compatibility](getting-started/vmf-compatibility.md) | Opening and saving, working side by side with Hammer and Hammer++, the sidecar file, import and export. |

## Features

### Creating and editing geometry

| Page | What you will find |
| --- | --- |
| [Selection tool](features/selection-tool.md) | Click and box selection, selection modes, 2D handles, repeat any model instead of scaling it, 3D stretch handles, gizmo, modal transforms, nudging. |
| [Camera and navigation](features/camera-navigation.md) | Flying the 3D camera, keyboard layouts, mouselook, camera tool, 2D pan and zoom, control schemes. |
| [Trackpad](features/trackpad.md) | Trackpad mode, two finger scroll and pinch gestures, Space + drag instead of the middle button. |
| [Block tool](features/block-tool.md) | Brushes and every primitive with its options. |
| [Polygon tool](features/polygon-tool.md) | Convex brushes from an outline clicked point by point. |
| [Curve tool](features/curve-tool.md) | Curved walls and rails: box brushes with mitred joints along a stroke drawn in a 2D view. |
| [Road tool](features/road-tool.md) | Roads along a spline: lanes, shoulders, lines, banking, heights, terrain following, junctions with flares. |
| [Pipe tool](features/pipe-tool.md) | Pipes and ducts made of brushes: hollow or solid, square or round, 90 degree elbows, collars, routes on the grid. |
| [Catwalk tool](features/catwalk-tool.md) | Catwalks with posts and rails along a path, made of brushes. |
| [Spline tool](features/spline-tool.md) | Editable 3D paths that generate fences, rails, cables, brush pipes, curbs, trims and prop lines, kept in the map and regenerated on edit. |
| [Scatter by material](features/scatter-by-material.md) | Props placed only where a texture shows on blend materials and displacements, with count, spacing, rotation, scale and seed. |
| [Road details](features/road-details.md) | Sidewalks, curbs, V and U gutters with drain slots, rounded junction corners, and terrain blending to a road with texture fade. |
| [Clip tool](features/clip-tool.md) | Cutting brushes with a plane. |
| [Slice tool](features/slice-tool.md) | Cutting brushes into several equal blocks, left to right or top to bottom, from the 3D view (`Shift+Y`, mouse for the position, wheel for the segments). |
| [Extrude / carve tool](features/extrude-tool.md) | Outlines clicked on a face, carved into the brush (recess or opening) or extruded out of it. |
| [Bevel tool](features/bevel-tool.md) | Round or chamfer brush edges in the 3D view (`Ctrl+B`, mouse for the size, wheel for the segments), or bevel them inward: a cove, or a concave round filling an inner corner (arches). |
| [Edge loop and knife tools](features/mesh-tools.md) | Interactive loop cut (`Alt+Shift+R`: hover an edge, slide, wheel for the count) and knife (`Alt+Shift+K`: polyline on a face), always convex brushes; Extend face to plane |
| [Vertex tool](features/vertex-tool.md) | Moving, merging, splitting and scaling vertices. |
| [Displacement tool](features/displacement-tool.md) | Creating, sculpting, painting alpha, tags, sewing, noise. |
| [Terrain](features/terrain.md) | Import and export heightmaps (16 bit and 32 bit float), blend masks for WorldVertexTransition and 4-way blends, procedural terrain generation, erosion, automatic texturing. |
| [Brush operations](features/brush-operations.md) | Carve, hollow, merge, tie to entity, func_detail, nodraw, hint brushes, texture lock. |
| [func_detail](features/func-detail.md) | Make func_detail in one key (`Ctrl+Alt+D`) with a sealing check, select the func_detail candidates, create brushes as detail, tint detail in the views. |
| [Transform and align](features/transform-align.md) | Transform dialog, align, flip, snap, move to floor, physics placement. |
| [Measure tool](features/measure-tool.md) | Measure a distance in the 2D and 3D views without selecting anything. |
| [Placement on real shapes](features/real-shape-placement.md) | Place on top, against a wall, next to, settle floating props and fit legs to the ground, measured on the real meshes; real dimensions display, shape preview, floating, sunk and overlapping checks. |
| [Precision Placement](features/precision-placement.md) | Exact contact between models, brushes and terrain: signed distances, make contact, remove intersection, best seat on desks and shelves, extend beams to meet a surface without a gap, and a map-wide contact inspector. |
| [Physics simulator](features/physics-tool.md) | Play, pause, grab, shoot and explode brushes, props and ragdolls; keep their poses with one undo step. |
| [Clipboard](features/clipboard.md) | Cut, copy, paste, paste special, duplicate, between Hammer Pro windows. |
| [Grids](features/grids.md) | Global grid, one grid per view, custom grids, grids of objects, grid manager, 3D grid. |

### Entities and gameplay

| Page | What you will find |
| --- | --- |
| [Entity tool](features/entity-tool.md) | Placing point entities and prefabs on surfaces and models. |
| [Entity properties](features/entity-properties.md) | The entity panel, SmartEdit, flags, color editor, keyvalues, find and replace, entity report, map properties. |
| [I/O and logical view](features/io-logical-view.md) | Outputs and inputs, connection lines, the logical view window and the 2D logical view. |
| [Path tool](features/path-tool.md) | Chains of path_corner, path_track and other path entities. |
| [Decals and overlays](features/decals-overlays.md) | Decal tool and overlay tool. |
| [Sprinkle tool](features/sprinkle-tool.md) | Painting entities on surfaces. |
| [Foliage tool](features/foliage-tool.md) | Painting trees, rocks and grass props with palettes, and choosing where detail grass grows. |
| [Instances](features/instances.md) | func_instance: create, edit, collapse, parameters. |
| [Prefabs](features/prefabs.md) | The prefab library. |
| [Sky cameras](features/sky-cameras.md) | Several 3D skyboxes and the skybox switch entity. |
| [Soundscapes](features/soundscapes.md) | The soundscape editor, the soundscape view and hearing them in the player view. |
| [Navigation mesh](features/nav-mesh.md) | Generating and showing the `.nav` of the map. |

### Textures and materials

| Page | What you will find |
| --- | --- |
| [Texture browser](features/texture-browser.md) | Search syntax, filters, favorites, drag and drop. |
| [Texture tool](features/texture-tool.md) | Face Edit: apply, scale, shift, rotate, justify, align, lightmap scale. |
| [Find and replace textures](features/find-replace-textures.md) | Replacing materials in the selection or the whole map. |
| [Custom texture folders](features/custom-texture-folders.md) | Your own folders, plain images as materials, image import. |
| [Content index and scan](features/content-index.md) | The saved index of the game files, hard disk and SSD scanning, duplicate folders. |
| [UV editor](features/uv-editor.md) | Face, edge and vertex modes, layers, its own window. |
| [Material editor](features/material-editor.md) | Editing VMT files, one at a time or in batch. |
| [VTF editor](features/vtf-editor.md) | Edit textures in VTFEdit (or another installed VTF editor) or in the built in editor: channels, mips, frames, cubemaps, flags, formats, normal maps. |
| [Shader editor](features/shader-editor.md) | Node based image and material editor: noise, blur, color ramps, normal maps, tile blending, written as VTF and VMT. |

### Models, sounds and effects

| Page | What you will find |
| --- | --- |
| [Model browser](features/model-browser.md) | Model grid, 3D preview, model inspector and tools. |
| [Model import](features/model-import.md) | FBX, OBJ, glTF and GLB straight into the game. |
| [Blender link](features/blender.md) | Send brushes, displacements or a prop to Blender and get the edit back by itself. |
| [Deform mode](features/deform-mode.md) | Bend, twist, taper and scale a prop with a live preview and a triangle and collision budget readout; a background bake makes it a real static model and swaps the prop. |
| [Propper](features/propper.md) | Brushes to a static prop (LODs, collision, displacement bake) props back to brushes, and Combine props merges many props into one model. |
| [Sound browser](features/sound-browser.md) | Game sounds, soundscripts and the sound picker. |
| [Sound editor](features/sound-editor.md) | Trim, gain, loop markers and WAV output for any game sound. |
| [Color correction](features/color-correction.md) | Color lookup table editor (.raw) and 3D preview of color_correction entities. |
| [Particles](features/particles.md) | PCF system editor, operator library, live preview, browser and addon export. |

### Views and rendering

| Page | What you will find |
| --- | --- |
| [Detail props preview](features/detail-props-preview.md) | The grass and detail objects of `%detailtype` materials shown in the 3D view without compiling. |
| [Render modes and display options](features/render-modes-display.md) | 3D render modes, every display toggle, background images, frame rate. |
| [Lighting preview](features/lighting-preview.md) | Lit mode, baked lighting, shadows, normal maps, cubemap reflections, lightmap tools. |
| [Player view](features/player-view.md) | Walking the map like a player, with the compiled world, lightmaps and counters. |
| [Sequence Preview](features/sequence-preview.md) | Scripted scenes in the player view without the game: NPCs, their light, what they see. |

### Organizing the map

| Page | What you will find |
| --- | --- |
| [Groups](features/groups.md) | Grouping and selection modes. |
| [Visgroups](features/visgroups.md) | User visgroups and auto visgroups. |
| [Display colors](features/display-colors.md) | A color per brush or entity in the 2D views, saved in the map. |
| [Hide and isolate](features/hide-isolate.md) | Hiding objects, isolating the selection. |
| [Cordons](features/cordons.md) | Cordon tool, cordon list, compiling a part of the map. |
| [Outliner](features/outliner.md) | The map as a tree. |
| [Undo and history](features/undo-history.md) | Undo, redo, selection undo, the history panel. |

### Map health and compiled maps

| Page | What you will find |
| --- | --- |
| [Check for problems](features/check-problems.md) | Problems and fixes, live checks, limits, map information, func_detail suggestions. |
| [Budget panel and performance budget](features/budget.md) | Live engine limit bars, in-game cost of a view, performance heatmap. |
| [Cinematic Mode](features/cinematic-mode.md) | Camera shots with keyframed paths, clean captures, scouting, deterministic offline renders to PNG and MP4. |
| [3D skybox alignment](features/sky-alignment.md) | Does the 3D skybox carry the map on without a seam: gaps, steps, missing tiles, cliffs, floating trees, rivers, and their repairs, without compiling. |
| [Smart Seamless](features/smart-seamless.md) | Displacement joins vbsp will not link (survey, snap, re-patch, fillers, smart sew) and texture tiling with stock shaders (variants, road solver, overlays). |
| [Checks and automation](features/checks-automation.md) | Turn each check on or off, its severity and when it runs, background task intervals, Quiet mode, default tool levels. |
| [New FGD detection](features/fgd-detection.md) | At start-up, find new or changed FGD files around the game and mod and offer to use them. |
| [Transition sync](features/transition-sync.md) | Changelevel pairs, compare and copy the landmark area with the next map, mod map order, full fog visibility. |
| [Audio audit](features/audio-audit.md) | Audio QA, footstep surfaceprops, acoustic probes and dsp presets, sounds heard through walls, soundscape zoning, ambient sound suggestions, loudness. |
| [Lighting audit](features/lighting-audit.md) | Lightmap cost and budget, coarser lightmap scales, light consistency and usage, compile logs, tonemap, glow sprites, lightmap top-down, visgroup check. |
| [Sky alignment on screen](features/sky-alignment-view.md) | The 3D skybox drawn in its real place around the map, coloured marks on the map's edge (steps, gaps, floating trees), the Sky alignment window, walking the edge. |
| [Leaks and pointfiles](features/leaks-pointfiles.md) | Leak checks, leak path, portal files, visibility, areaportals. |
| [Cubemaps](features/cubemaps.md) | Cubemap placement assistant: reflective rooms, which face takes which env_cubemap, missing, misplaced and wasteful cubemaps, suggestions at eye height and sides fixes you accept, and a cubemap assignment view. |
| [BSP tools](features/bsp-tools.md) | The BSP Decompiler, archives (BSP, GMA, VPK), OBJ export, comparing maps. |
| [BSP Sniffer](features/bsp-sniffer.md) | Joining a Garry's Mod server and recovering the map as the game loaded it, as a VMF, a BSP and its content (Garry's Mod only, authorized use only). |

### Testing and releasing

| Page | What you will find |
| --- | --- |
| [Game launch](features/game-launch.md) | Running and reloading the map in game, fast start options, the bridge addon. |
| [Live link with Garry's Mod](features/live-link.md) | Entity edits shown in the running game without a recompile, light previews, fire inputs, teleport and camera sync. |
| [Map assets](features/map-assets.md) | Every file the map uses, where it comes from, collecting it. |
| [Build and save as content](features/build-content-release.md) | Release window, checklist, addon, Workshop publishing. |
| [Protect your BSP](features/bsp-protection.md) | Shipping a protected copy of the map, server lock. |
| [Prep for Workshop](features/workshop-prep.md) | Audit a mod or campaign for a Workshop (HL2 2024+, Garry's Mod, L4D2, Portal 2, TF2), release shape, staging fixes, checklist. |

### The application

| Page | What you will find |
| --- | --- |
| [Settings window](features/settings-dialog.md) | Every page of the settings window. |
| [Keyboard shortcuts](features/keyboard-shortcuts.md) | Shortcut sets, rebinding, conflicts, `F1` reference. |
| [Command palette](features/command-palette.md) | `Ctrl+P`: every command by name. |
| [Multiple maps](features/multiple-maps.md) | Tabs, switching maps, saved layouts. |
| [Themes and languages](features/themes-languages.md) | Dark and light themes, accent color, scale, background image, English, French and Russian. |
| [Window frames and separate windows](features/window-frames.md) | Hammer Pro frames, native frames, windows on other screens. |
| [Autosave and crash recovery](features/autosave-crash.md) | Autosaves, emergency saves, crash reports. |
| [Discord Rich Presence](features/discord.md) | What your Discord profile shows while you map. |
| [Updates](features/updates.md) | The startup check for a newer release, the update window and the automatic install. |
| [Storage](features/storage.md) | Disk space used by Hammer Pro, what uses the most, and cleaning caches and temporary files safely. |
| [Privacy and network](features/privacy-and-network.md) | Offline only mode, AI (MCP) permission modes and levels, allowed folders, the AI actions log and every network endpoint. |

## Compiler

| Page | What you will find |
| --- | --- |
| [The built in compiler](compiler/overview.md) | Geometry, visibility and lighting, and how they differ from VBSP, VVIS and VRAD. |
| [Compile and run window](compiler/compile-window.md) | Presets, steps, options, expert mode, batch compile, history and statistics. |
| [Compile workers](compiler/compile-workers.md) | Batch compiles on other PCs of the network. |
| [Auto (best for this PC)](compiler/lighting-auto.md) | The lighting compiler picked from the GPU of the PC that compiles. |
| [Compile options](compiler/compile-options.md) | Every compile flag with its effect and default. |
| [Choosing a compiler](compiler/compilers.md) | Valve's vbsp, vvis and vrad or your own programs instead of the built in compiler, with every option. |
| [Compiler command line](compiler/command-line.md) | `hammerpro --bspc` and `hammerpro --rad`, every argument. |
| [Worldspawn and light keys](compiler/worldspawn-keys.md) | `_lightsrad` and the other keys the compiler reads. |
| [Target games](compiler/target-games.md) | Supported Source games and engine branches. |
| [Cubemaps](compiler/cubemaps.md) | Building cubemaps, writing them into the map, parallax corrected cubemaps. |
| [Limits and logs](compiler/limits-and-logs.md) | Engine limits per game, reading the compile log and the statistics. |
| [Compile performance](compiler/performance.md) | Making compiles faster. |

## Reference

| Page | What you will find |
| --- | --- |
| [Settings reference](reference/settings.md) | Every key of `settings.toml` with its default. |
| [Actions and keyboard shortcuts](reference/actions-shortcuts.md) | Every command, its menu, its id and its shortcut in each shortcut set. |
| [Command line](reference/command-line.md) | Every argument of `hammerpro.exe`. |
| [Script commands](reference/script-commands.md) | The commands of `--script` files. |
| [MCP server](reference/mcp-server.md) | Connecting an AI assistant (Claude, Codex, Gemini). |
| [MCP tool reference](../MCP.md) | Every MCP tool (generated). |
| [Files and folders](reference/files-and-folders.md) | Every file Hammer Pro reads or writes. |

## Guides

| Guide | What you will do |
| --- | --- |
| [Coming from Hammer or Hammer++](guides/coming-from-hammerplusplus.md) | Layout presets, "Show only Hammer++ features" and where every Hammer++ command is. |
| [Compile and test in Garry's Mod](guides/compile-and-test-gmod.md) | The fastest loop from editing to playing. |
| [Make a prop with Propper](guides/make-a-prop-with-propper.md) | Turn brushes into a static prop with LODs and collision. |
| [Sculpt displacements](guides/sculpt-displacements.md) | Terrain from a brush to painted blends. |
| [World Machine and Gaea](guides/world-machine-gaea.md) | Float heightmaps and splat maps in, compile, and back out. |
| [Lighting](guides/lighting.md) | Lights, previews, LDR and HDR, static prop lighting. |
| [Tutorials, Show / hide and hints](guides/tutorials.md) | The guided tours, every view overlay and how to turn it off. |
| [External lighting compiler](guides/external-lighting-compiler.md) | Use any VRAD of your own, e.g. a GPU VRAD, as the Lighting step, and read the engine hunk line. |
| [Optimizing a map](guides/optimizing-a-map.md) | Visleaves, func_detail, hint brushes, areaportals and coherent lights, with the Optimize the map window and the MCP tools. |
| [Custom grids for stairs](guides/custom-grids-for-stairs.md) | A grid with a step per axis for regular stairs. |
| [Collect content for a release](guides/collect-content-for-release.md) | Gather every custom file the map needs. |
| [Port a map to another game](guides/port-to-another-game.md) | Change the target game and fix what differs. |
| [Use Hammer Pro with an AI assistant](guides/mcp-with-ai-assistant.md) | Set up MCP and work with an assistant. |

## AI control

Every CSEET feature can be driven by an AI app through MCP ([setup](guides/mcp-with-ai-assistant.md), full tool list in [MCP.md](../MCP.md)). An AI can read and change these features, run their actions (most edits have `dry_run`), answer their prompts and read their results. It can read its own permissions but never change them: Offline only, the AI permission mode, the levels and the allowed folders are changed by you, in Settings > Privacy and network.

| Feature | MCP tools |
| --- | --- |
| Engine hunk, edicts, limits | `get_map_limits`, `get_problems`, `recheck_map` |
| Budget near-limit popup | `budget_popup` (state, ok / snooze / never, unmute), `set_automation` |
| Auto nodraw (Safe / Smart / Aggressive) | `auto_nodraw` (dry run, apply), `get_automation` / `set_automation` (default level) |
| Nodraw slivers, View as player | `get_problems`, `review_visgroup`, `player_view`, `fix_problems` |
| Spline fence merge and corners | `generate_along_spline`, `combine_props` |
| Repeat any model (scale handles, Repeat instead of scale) | `repeat_model`, `reflow_repeat` (both with `dry_run`), `set_tool_options` (`scale_repeat`), `set_setting` (`selection.repeat_*`) |
| Mesh tools | `bridge_faces`, `insert_edge_loop`, `knife_cut`, `extend_face_to_plane` (all with `dry_run`), `get_tool_options`, `set_tool_options` |
| Grounding and Smart ground | `drop_to_ground`, `smart_ground`, `smart_ground_prompt` |
| Model inventory, review visgroups | `model_inventory`, `review_visgroup` |
| Integrity checks, Repair ids, terrain tiling | `get_problems`, `fix_problems`, `fix_terrain_tiling` |
| Transitions and map order | `transition_pairs`, `transition_compare`, `transition_copy_from_other`, `map_order` |
| 3D skybox alignment | `sky_alignment`, `sky_alignment_fix` |
| Smart Seamless | `seamless_survey`, `smart_sew`, `seamless_tiling`, `fix_terrain_tiling`, `seamless_settings` |
| Lighting audit | `lightmap_cost`, `suggest_lightmap_scales`, `light_consistency`, `light_usage`, `compile_log_report`, `tonemap_report`, `glow_sprites`, `lightmap_topdown`, `lighting_audit_settings`, `visgroup_check` |
| Model fixer, Hammer UV, edict optimizer | `model_fix_problems`, `model_fix_apply`, `fit_face_texture`, `continue_texture` |
| Checks and automation | `get_automation`, `set_automation` |
| View overlays, tours, hints | `list_view_overlays`, `set_view_overlay`, `apply_hammerpp_overlay_defaults`, `show_overlays_panel`, `list_tutorials`, `start_tutorial`, `step_tutorial`, `stop_tutorial`, `set_tutorial_options` |
| Layouts | `get_layout`, `set_layout`, `list_layout_groups`, `set_layout_group`, `set_hammerpp_only` |
| Parallel batch compile, LAN workers | `set_compile_options`, `dispatch_batch`, `get_batch_status`, `cancel_batch`, `list_workers`, `add_worker`, `remove_worker`, `set_workers`, `discover_workers`, `get_worker_status` |
| Prep for Workshop | `workshop_targets`, `workshop_audit`, `workshop_report`, `workshop_decide`, `workshop_apply_fixes` (dry run), `workshop_checklist`, `show_workshop` |
| Privacy, Offline only, AI permissions | `get_ai_permissions` (read only) |
| Any other setting or menu action | `get_settings` / `set_setting`, `list_actions` / `run_action` |
## Troubleshooting

| Page | What you will find |
| --- | --- |
| [FAQ](troubleshooting/faq.md) | The questions everyone asks. |
| [Common errors](troubleshooting/common-errors.md) | Leaks, missing textures, limits, failed compiles. |
| [Crashes and logs](troubleshooting/crashes-and-logs.md) | Crash reports, log file, GPU problems, native frames. |
| [Out of memory](troubleshooting/out-of-memory.md) | Graphics memory budget, many big maps open, computer memory. |
| [Graphics device lost](troubleshooting/graphics-device-lost.md) | Driver resets, what is saved, restarting with your tabs. |
| [Editor performance](troubleshooting/performance.md) | Keeping the editor smooth on huge maps. |
| [Discord presence not showing](troubleshooting/discord-presence.md) | Fixing Rich Presence. |
| [Live link](troubleshooting/live-link.md) | The game does not connect, an edit does not show, removing the addon. |
| [Reporting bugs](troubleshooting/reporting-bugs.md) | What to send so a bug can be fixed. |

## Development

| Page | What you will find |
| --- | --- |
| [Building from source](development/building.md) | Rust toolchain, build profiles, tests. |
| [Architecture](development/architecture.md) | The crates and how they depend on each other. |
| [Contributing](development/contributing.md) | Pull request rules. |
| [Extending Hammer Pro](development/extending.md) | The extension points of the code. |

---
[Back to the README](../../README.md)
