# Budget panel and performance budget (CSEET)

Two live views of what a map costs: the **Budget panel** watches every engine limit while you edit, and the
**performance budget** estimates what the engine would draw from a camera position, for one view or for the
whole map as a heatmap. Both are generic: the limits come from the active [limit profile](check-problems.md#limit-profiles),
the costs from the map and the mounted content. Nothing is specific to one game.

## Budget panel

Open it with **View > Budget** or the command palette (`Budget`). It is a dock tab like the texture browser: drag
it out with the float button to make it a window. Whether it is shown, docked or floating is kept in the settings.

The panel, the status bar gauge and **Map information > Limits** are three sizes of the same numbers (one limit
estimator). **Map information: Limits** at the top of the panel opens that tab, which adds the full list with the
compiled counts, the edict advice, the lightmaps and the texture memory; its **Open the Budget panel** button
comes back here.

Each row is one engine limit of the active limit profile (limits with no maximum in that profile, such as the
hunk in Garry's Mod, are left out), plus the edicts, the hunk and the lightmap bytes:

| Column | What it shows |
| --- | --- |
| Pin | Pinned limits stay at the top, whatever the sort and filter. |
| Bar and percent | The live estimate against the maximum. Green, yellow from 80%, red over 100%: the same colours as the status bar gauge. |
| value / max | The estimate (MB for byte limits). |
| (BSP n) | The exact count of the last compiled BSP, when the map was compiled. |
| +n / -n | Change since the map was opened. |
| Sparkline | The recent history of the estimate (one point per live check that changed it). |

**Sort by percent** orders the rows by share used (off: the engine's order). **Only above** hides the rows below
a percent (pins always show). Clicking a row lists its biggest users (brushes with the most sides or lightmap
luxels, ...); clicking one selects it and centers the views on it.

The panel reads the live checks' results: it adds no work of its own, and like the live checks it waits while you
drag. The numbers are the same as **Map information > Engine limits** and `get_map_limits`.

**Edicts.** One estimator (`hp-editor` `edicts.rs`, `edicts_used` / `edict_free`) gives the edict number everywhere: the
status bar gauge, this panel, **Map information**, the near-limit popup, the edict optimizer, the repeat label and
`get_map_limits` (`estimated.limits` edicts and `estimated.edicts.used` are the same number). It counts worldspawn plus
every entity that keeps an edict once the map has spawned: compile-only classes (`func_detail`, `prop_static`,
overlays, `env_cubemap`, instances...) are left out, unnamed `light`/`light_spot`/`light_environment` and
`infodecal` are removed at spawn, `info_node` goes into the node graph, and server-only logical entities
(`logic_*` except `logic_auto` and `logic_choreographed_scene`, `math_*`, `filter_*`, `point_template`, `env_global`,
`env_fade`, `sky_camera`) never get one. Unknown classes count, so the estimate errs high. Checked against the compiled
entity lumps of `bs2_power_station` and `bs2_majestic_forest`: the editor estimate equals the same rules applied to
the BSP's entity lump (no class is compiled away that the estimator keeps). The edicts held for a moment while the
map loads are higher by the unnamed lights and infodecals (removed in the first frame).

**Displacements.** There is one displacement maximum, and it comes from the limit profile (**Map information >
Engine limits**, `health.limit_profile`). On **Automatic** it follows the game: 2048 for Source SDK 2013 and the other
games, 16384 for Garry's Mod, 32768 for Counter-Strike: Source, Day of Defeat: Source and Half-Life 2: Deathmatch. A
profile picked by hand keeps its own number (2048 for Valve's limits, 16384 for the Garry's Mod and VBSP++ profiles)
but never more than the game loads, so VBSP++ on an SDK 2013 game still shows 2048. This panel, the status bar gauge,
**Map information**, `get_map_limits`, `get_budget_panel`, the near-limit popup and the warning of **Mesh to
displacement** (its dialog line, its toast and the `warnings` of `mesh_to_displacement`) all show that number.
The warning is given once: after **Mesh to displacement** or **Tile displacements from selection** the dialog's own
toast speaks, and the near-limit popup stays closed for the displacements of that step (it still opens for another
limit the same step raised, and for every other edit that adds displacements).
## Performance budget (estimates)

The lower part of the panel, and the overlay in the 3D views (**View > Diagnostics > Performance budget overlay**),
show the estimated in-game cost of the 3D camera's view:

| Metric | How it is estimated |
| --- | --- |
| World triangles | Brush and displacement faces in front of the eye (Source skips back faces of brushes), inside the view cone, nearer than the far plane (`farz` of an `env_fog_controller`), and in the eye's PVS when the compiled BSP is known. Displacements count 2 x (2^power)^2 triangles. Tool textures are left out. |
| Static props | `prop_static` in view, within their `fademaxdist`. |
| Prop triangles | LOD 0 triangles of each visible prop's model, then one LOD step per doubling of distance beyond 8 model radii, each LOD half the one before. |
| Dynamic props | Every other entity with a `.mdl` model (`prop_dynamic`, `prop_physics`, NPCs, items...). |
| Draw calls | One per unique world material in view, plus one per mesh of each visible prop (Source 2013 does not instance props). |
| Texture memory | Base textures of the unique visible materials: DXT1 (half a byte per pixel), DXT5 for materials with alpha, plus a third for mipmaps. Normal maps and other layers are not counted. |
| Lights | Named (switchable) `light`/`light_spot` and `light_dynamic`/`env_projectedtexture` whose range reaches the view. |
| Particles | `info_particle_system` in view within 2048 units. |

**Visibility.** When the map has been compiled with VVIS, the panel says *compiled visibility (PVS)*: faces and props
outside the eye's potentially visible set are not counted. Otherwise (no BSP, or the eye is outside the world) it
uses the view cone and distance only, which counts more than the game draws. Areaportals and occluders are not
applied.

Each metric is green, yellow or red against thresholds you can change in the settings (`budget.*_warn`,
`budget.*_max`) or with `set_perf_thresholds`.

### Default thresholds

The defaults are rules of thumb for a Source SDK 2013 singleplayer game on DirectX 9, meant to flag spots worth a
look, not hard limits:

| Metric | Yellow | Red | Where it comes from |
| --- | --- | --- | --- |
| World triangles | 40 000 | 80 000 | Valve Developer Community "Optimization (level design)": keep `r_speeds` world polygons in the low thousands for Half-Life 2-era hardware; modern GPUs take far more, so the defaults allow about 20 times a stock HL2 view. |
| Static props | 250 | 500 | Each prop is its own draw: HL2's busiest stock views show 100 to 200 props. |
| Prop triangles | 150 000 | 300 000 | About 300 props of 500 to 1000 triangles at LOD 0. |
| Dynamic props | 60 | 120 | Dynamic props are animated and networked: HL2 views rarely show more than a few dozen. |
| Draw calls | 1 500 | 3 000 | The DirectX 9 rule of thumb of a few thousand batches per frame for 60 fps on the CPU side. |
| Texture memory | 256 MB | 512 MB | The 32-bit Source 2013 engine shares about 2 GB of address space with everything else; HL2 maps load 150 to 300 MB of textures. |
| Lights | 8 | 16 | Switchable lights re-upload lightmap pages when they change, dynamic lights re-render the faces they touch. |
| Particles | 8 | 16 | Overdraw from particle systems is the usual frame-rate cost in Source. |

### Heatmap

**Map > Performance heatmap** (or **Sample the map** in the panel) samples the map in the background, at low
priority and with the live checks' rules (it waits while you drag and stops while the window is minimized): one
eye at standing height (64 units) above every floor face, on a grid (512 units by default, `budget.heat_cell`,
grown until there are at most `budget.heat_samples` samples). Each sample takes the worst of four views (north, east,
south, west, 75 degrees). The 2D top view is coloured from green to red by the worst metric's share of its red
threshold, the five worst spots numbered; the panel lists the worst spots, and clicking one moves the 3D camera
there, looking along its worst view.

### How close is the estimate?

It was checked offline against compiled Black Stasis 2 BSPs (no game run): `get_view_cost` returns `compiled_pvs`, everything
in the eye's PVS of the BSP in every direction. On `bs2_power_station` and `bs2_majestic_forest`, the editor's brush
faces in front of the eye are about half the BSP faces in the PVS (the other half face away), and VBSP's splits and
T-junction fixes give compiled faces about 1.5 times the triangles of the editor polygons, which the estimate applies.
Displacements are not in the BSP leaf face lists, so compare `world_tris - displacement_tris` with `compiled_pvs`.
Static props in the PVS match within the fade and far-plane culls. Draw calls, texture memory, lights and particles are
not checked against the game yet: the game adds lightmap pages, normal maps, the HUD, the viewmodel and decals. Use the
numbers to compare spots and versions of a map, not as a frame-rate prediction.
## MCP

| Tool | What it does |
| --- | --- |
| `get_budget_panel` | The panel's rows (estimate, exact, max, share, colour, pin, change since open, history, biggest users) and state. |
| `set_budget_panel` | Show or hide the panel, pin or unpin limits, the only-above percent, the sort, expand rows, select a limit's biggest users. `open_limits` opens Map information on its Limits tab. |
| `get_view_cost` | The estimate from the 3D camera or a given point and direction (or all directions). |
| `get_cost_heatmap` | Run the heatmap, list the worst spots or every sample, jump to a spot, show it in the top view. |
| `set_perf_thresholds` | Change or reset the thresholds, switch the 3D overlay. |

The actions `show_budget`, `toggle_perf_overlay` and `sample_budget_heatmap` also run with `run_action`.

## Related pages

- [Check for problems](check-problems.md)
- [Limits and logs](../compiler/limits-and-logs.md)

---
[Back to the documentation index](../README.md)
