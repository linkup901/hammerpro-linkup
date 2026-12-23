[Documentation](../README.md) > Features > Lighting audit

# Lighting audit

The lighting audit tools look at the lights, the lightmaps and the compile logs of a map and say what costs
memory, what looks wrong and what can be fixed. They are ports of the Map Audit Tool's luxel audit and lighting
tools, made generic: nothing depends on a game or a mod, and every name, tag and path can be chosen. Reports
change nothing; every fix is one undo step.

All the tools are MCP tools (category **lighting audit**, see [MCP.md](../../MCP.md)). Three of the checks also
run live in [Check for problems](check-problems.md).

## The Lighting audit window

**Map > Lighting > Lighting audit...** (action `lighting_audit`, MCP `show_lighting_audit`) shows every lighting
check in one window, by section. Each line has a **Select** button for its lights, and the fixes are one undo
step each (staged for review when review staging is on).

| Section | Shows | Buttons |
|---|---|---|
| Lamps and wasted lights | How many light findings Optimize the map has, and the pairs of lights on top of each other | **Optimize the map...**, **Merge them** |
| Switch groups | Lights that differ from their switch group, lights with no falloff, never-fading, black, broken cones | **Harmonize switch groups**, **Write falloff** |
| Light usage | Switchable light names against the limit, dim lights, long-reach lights, places where 4 switch groups meet | |
| Lightmaps | Where the lightmap budget and the reports that need the compiled map are | **Map information**, **Select faces with a tiny lightmap scale** |
| Glow sprites | Lamp props with no glow, glows this tool added, the double-glow warning | **Add glow sprites**, **Remove them** |
| Tonemap | `env_tonemap_controller` findings | |

The window recounts when the map changes. `lighting_audit` returns the same numbers as one MCP report
(`sections` picks some of: `fixtures`, `switch_groups`, `usage`, `lightmaps`, `glow`, `tonemap`).

The Lights topic of **Map > Optimize the map** has a line that opens this window.

## What Optimize the map already covers

Optimize the map (`audit_lights`) works from **fixtures** (lamp props, light textures, sprites); the lighting
audit works from **switch groups** (lights sharing a targetname or a style). Three things used to exist on both
sides and now exist once:

| Topic | The one implementation | Who reads it |
|---|---|---|
| Lights on top of each other | Optimize the map's `light_redundant`: unnamed, unstyled `light` entities within 24 units with the same colour, visible lights only. CSEET offers a pair only when both lights have the same falloff (merging lights with different falloff would change the reach) | `audit_lights` (fix kind `merge`), `light_usage` (`mergeable`, as `[keep, remove]` pairs), the window's **Merge them** |
| Which props are lamps | Optimize the map's lamp words: light, lamp, lantern, bulb, fluor, chandelier, candle, torch, sconce, spotlight, neon, flare, beacon, fixture (not lighthouse or lightswitch). For glows only, CSEET adds monitor, screen, sign_lit and emergency | the fixtures of `audit_lights` (lamp words only), `glow_sprites` when the map has no `model_words` of its own (lamp words plus the four extras) |
| Switchable light count | The different targetnames among `light` and `light_spot` entities | see the thresholds below |

The switchable count has one counter and three readers:

| Reader | Reports |
|---|---|
| Check for problems, **Too many named lights** (`too_many_named_lights`) | an error above the limit |
| Optimize the map, `lights_switchable` (`audit_lights`) | medium above 75% of the limit, high above the limit |
| `light_usage`, `lighting_audit`, the window | `switchable_level`: `near` above 75% of the limit, `over` above it |

The limit is the active limit profile's (32 for the stock compiler, 96 for the extended ones). After a compile,
the compile statistics hint on their own from two thirds of the styles the compiler really assigned.

What stays separate, on purpose:

- **Harmonize** exists twice with two meanings. Optimize the map's `harmonize` matches lights of the same
  *lamp model*. The lighting audit's is **harmonize switch group**: lights of one *switch group* take the
  group's setup. The MCP values are still `harmonize` on both tools.
- Falloff: Optimize the map fixes a broken pair of distances; the lighting audit writes a falloff where none is
  set.
- A lamp with no light (Optimize the map adds a light) and a lamp with no glow (`glow_sprites` adds a sprite).
- Cubemaps are Optimize the map's only.

## Lightmap cost and budget

`lightmap_cost` estimates the lightmap memory of the map before you compile: every lit face, its bump pages
(4 for bumped materials) and its light styles, against the engine's lighting limit. It ranks the faces that cost
the most (solid, side, bytes, luxels, lightmap scale, size, displacement, owning entity class, share of the
total).

When the compiled BSP is found (the map's name with `.bsp` next to the VMF, or the `bsp` argument), the estimate
is **calibrated**: the tool reads the BSP's lighting lump and gives `ratio` (BSP bytes / estimated bytes) and the
calibrated estimate. A ratio near 1 means the estimate can be trusted for the next changes; a ratio far from 1
means the map changed a lot since that compile or the compiler split many big faces.

The live check **Large faces with a very fine lightmap scale** (`lightmap_fine_large`) still lists faces of
256x256 units or more with a scale finer than 8.

## Coarser lightmap scales

`suggest_lightmap_scales` suggests coarser scales for faces the player never gets close to: high ceilings, roof
undersides, far walls, the 3D skybox. It uses the same rules as the compiler's automatic lightmap scale
(`-autolightmapscale`): the distance from the face to the nearest walkable surface (16 within 256 units, 32
within 1024, 64 within 2048, 128 beyond), 32 in the 3D skybox, faces near lights kept fine. Faces with a scale
set by hand (anything but 16) are left alone, and only coarser scales are suggested.

Each suggestion gives the face, the scale now and the suggested one, its area and the bytes it saves.
`apply` sets them (all, or the `indices` you choose) in **one undo step**. `min_scale` (default 32) leaves out
the small steps.

## Light consistency

`light_consistency` checks that lights which switch together look alike. Lights sharing a targetname (or, when
unnamed, a custom style) form a switch group; the setup most of the group shares (colour within 0.12 per
channel, brightness within 25%, same falloff) is the reference, and the others are listed with how far they
are. It also lists:

- lights with **no falloff** set (no attenuation and no fifty/zero percent distances: the compiler assumes
  quadratic);
- **never-fading** lights (constant attenuation only: they light the whole map);
- **black** lights (zero brightness);
- `light_spot` with an inner cone wider than the outer one, or an outer cone of 90 degrees or more.

`fix` gives mismatched lights their group's `_light` and falloff (`harmonize`) and writes `_quadratic_attn 1`
on lights with no falloff (`falloff`), in one undo step.

Live checks: **Mismatched switch group** (`light_group_mismatch`, warning) and **Light without falloff**
(`light_no_falloff`, info), both fixable from the Problems window.

## Light usage

`light_usage` reports:

- lights per switch group;
- **switchable light names** against the limit of the active limit profile (32 for the stock compiler, 96 for
  the extended ones). Each *different targetname* takes one switchable style: ten lights named `hall` count once.
  The live check **Too many named lights** counts the same way;
- unnamed lights with a custom style (preset patterns, not counted against the limit);
- **expensive** lights: an estimated reach above 4096 units (never-fading, huge brightness or zero-percent
  distance), slow to compile and lighting far beyond their room;
- **dim** lights (effective brightness below 4) that bake almost nothing;
- **mergeable** lights: the `light_redundant` findings of Optimize the map (unnamed, unstyled lights of one
  colour and one falloff within 24 units), as `[keep, remove]` pairs. `merge_fix` names the call that merges them:
  `audit_lights {"fix": true, "kinds": ["merge"]}`;
- places where 4 or more switch groups meet within 512 units: a face keeps 4 light styles at most, so some may
  lose one.

## Compile log report

`compile_log_report` reads compile logs from a file or a folder (default the map's folder, every `.log` two
levels deep): Valve's vbsp, vvis and vrad, the ++ builds (`vbsp++`, `vvis++`, `vrad++`), wrappers that name the
tool they run (a baking script that prints `Running vrad.exe ...`), Hammer Pro's own compiler, and logs with
several runs appended, with or without the header Hammer writes before each run. For the last run of each tool
it lists the findings, each with what to do, and the limits at 75% or more. Findings new since the run before are
marked, findings that went away are listed as fixed, and the run times are compared ("... elapsed", or the sum of
the "... completed in N seconds" lines of a wrapper).

What a line means comes from the same rule table as the **Explanations** of the compile window and
`get_compile_log` (see [Limits and logs](../compiler/limits-and-logs.md)), so one message has one code, one
explanation and one fix everywhere. On top of that table, kept in one place (`hp-compile`'s
`knowledge_cseet.rs`):

- other wordings of known messages (`*** leaked ***`, "map has a leak", "can't load model", ".vmt not found"...),
  and **Too many light styles** (`light_styles`): these are explained in the compile window too;
- findings of the report only, too broad for the compile window: `limit_near` (a limit warning of Hammer Pro's
  compiler), `limit_overflow` (other "Too many ..." and overflow lines), `broken_brush`, `overlay`,
  `displacement`, `missing_file`, `error_line` and `warning_line` (an error or warning nothing else explains);
- lines known to be harmless ("Loaded alpha texture", "33 degenerate faces", "0 errors"...).

Each finding has `code`, `severity`, `count`, `new`, `example`, `advice`, and:

- `also`: the code this report used before it read the shared table, when it differs (`leak_entity` has
  `also: "leak"`, `limit_lighting` has `also: "limit_overflow"`, `surface_extents` has
  `also: "bad_surface_extents"`); null otherwise. A script that looked for the old codes can test `code` or `also`.
- `fix`: what to do, as in `get_compile_log` (`go_to_location`, `problems`, `load_leak`, `docs` with its `url`,
  each with the tools to call); null for the report-only findings.

The severity is the one the compile window gives the line; a known problem is at least a warning.
## Tonemap report

`tonemap_report` checks `env_tonemap_controller`: how many there are, the auto exposure min/max, bloom scale and
tonemap rate the map sets (from the controller's keys or from outputs such as `SetAutoExposureMax`), inputs sent
to a name no controller has, min above max, limits of 0 or below, max above 16, bloom scale outside 0-4, tonemap
rate outside 0-10. With the compiled BSP it reads the baked luminance (HDR when there is some) and compares its
10th, 50th and 90th percentiles with the exposure range: whole map darker than the max can lift, dark areas that
stay crushed, bright areas that can blow out.

The live check **Tonemap settings** (`tonemap_settings`) reports the problems that cannot work.

## Glow sprites

`glow_sprites` finds light-emitting props with no glow, sprite or light within `min_distance` (48 units), and
suggests a glow at the top of each model. A prop is a lamp by the same words Optimize the map uses for its
fixtures (light, lamp, lantern, bulb, fluor, chandelier, candle, torch, sconce, spotlight, neon, flare, beacon,
fixture; not lighthouse or lightswitch), or by your own `model_words` (a call's, else the map's in
`lighting_audit_settings`). Four CSEET extras also count for glows by default: `monitor`, `screen`, `sign_lit`
and `emergency`. Your own `model_words` replace the whole default list.

**Double glow.** The ray tracer's `-rtglow` (compile option `rt_glow`) also puts halos around strong lights.
With both, a lamp glows twice. When ray tracing and `rt_glow` are on, `glow_sprites` returns `rt_glow: true`
and a `warnings` entry, and the window shows the warning; use one of the two. Small baked lights (`kind: light`)
are not a second glow and give no warning.

`apply` adds them as `env_sprite` glows (or small baked `light` entities with `kind: light`) in **one undo
step**, puts them in a visgroup (default **Glow sprites**) and tags each with a keyvalue (`tag_key`, default
`hp_glow`, value 1). `strip` removes every entity carrying the tag. Running it again adds nothing where a glow
already is.

## Lightmap top-down

`lightmap_topdown` draws the compiled map's lightmaps from above: every upward face, highest on top, painted
with its mean baked brightness (`brightness`, log-tonemapped warm palette) or its lightmap density in units per
luxel (`density`: red 2 or finer, orange 4, yellow 8, green 16, cyan 32, blue 64, violet 128). `z_min` and
`z_max` leave out the 3D skybox or ceilings. The image comes back with the call, and `out` saves it as a PNG.

## Visgroup check

`visgroup_check` finds entities added by tools (carrying one of the `tags`, default `hp_glow`) that are in no
visgroup. `fix` puts them into a visgroup per tag (the glow visgroup for the glow tag, otherwise
`Tagged: <tag>`, or `name` for all) in one undo step.

## See also

- [Check for problems](check-problems.md)
- [MCP tools](../../MCP.md)
