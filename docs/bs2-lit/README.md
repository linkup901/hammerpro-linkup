# BS2 Lit preview controls

Use the HammerPro executable beside this archive with BS2 content and HDR. Pin the intended editor with use_instance and check get_map_info. Each JSON file lists ordered MCP tool calls. Apply one map profile at a time. Settings follow the editor across tabs. Record your settings with get_settings before applying a profile if you want to restore your usual editor view. These profiles hide helpers, tool textures and icons. Survey's jeep drop changes the displayed pose of jeeps. Reset render.lit_jeep_drop to 0 for normal editing.

Use the quick profile for ordinary adjustments and the recommended profile to compare with the game. Both request surface refinement. The quick profile still computes lightmaps. For responsive movement using indirect probes alone, set render.lit_surface_refine to false and leave render.lit_indirect true. Turn refinement back on for settled comparisons.

## New Lit settings

Use set_setting with path and value, then read get_lighting_status.realtime. These settings are also in the rendering settings panel.

* render.lit_final_rad (false) uses Final quality, static prop lighting, polygon and texture shadows, and full ambient sampling during Lit refinement when enabled. The first pass remains Draft. Prop geometry preparation can take minutes on large maps. It respects the map's bounce settings and preview lightmap budget. It does not generate cubemaps, run a game compile, or write light_plus settings to the VMF.
* render.lit_fast_props (false) gives the next Lit prop bake the full preview worker allowance. Other programs may compete for CPU. Set it before opening the map.
* render.lit_meter_trim (false) adjusts Auto HDR exposure by up to 0.12 EV either way from the manual bias. Inspect get_lighting_status.tone.meter_trim_ev. A manual render.lit_exposure_ev adjustment remains available. Fixed exposure and LDR ignore the trim.
* render.lit_leaf_fill (0 to 2, default 0) sets an ambient lower bound for shaded alpha-tested model textures. It can affect fences too.
* render.lit_sst_saturation (0 to 2, default 1) changes saturation of SST terrain materials before reflections. render.lit_sst_light separately controls brightness.
* render.lit_probe_gain (0 to 2, default 1) scales indirect irradiance for surfaces using probes. Refined lightmaps and prelit prop vertices retain their baked values.

## Readiness

Use Python 3 on Windows with the MCP server enabled. Extract lit-ready.py alongside hammerpro.exe or pass --exe with the full executable path.

    python lit-ready.py PID filename.vmf --timeout 600 --output shot.png

Supply the actual PID, current VMF filename and a new output file. Omit --output for status only. The helper is for populated, refined HDR maps with vertex-lit props. Wait for surface completion, no stale bake, actual vertex-lit props, pending false and steady camera and exposure. The helper intentionally times out for probe-only mode or maps without vertex lighting.

## Exposure and foliage calibration


* render.lit_leaf_rolloff (0 to 1, default 0) softens bright cutout model highlights. It affects alpha-tested model materials, including some fences. Use it with lit_leaf_fill for leaves in mixed light.
* render.lit_meter_trim now uses both the median and the brightest tenth of the HDR histogram. It can lift dim interiors while protecting bright backgrounds. Read the resulting adjustment from get_lighting_status.tone.meter_trim_ev. The manual bias is still applied.
* Geometry updates reuse texture transparency classifications within each shadow scene. No quality switch is required. The cache is rebuilt from current model and material data whenever the shadow scene is constructed.

Recommended files use one configuration per map. Auto files test the meter with zero manual bias. Previous files restore the prior recommended map settings. Quick files omit Final RAD. The optional Estate tree settings favor the tree view over the entry. HammerPro may request approval before set_setting is applied.

## Incremental prop lighting and map color correction

* With Lit surface refinement active, call set_setting with {"path":"render.lit_incremental_props","value":true} before the first bake. The next eligible light edit can reuse vertex colors in that same scene. Changing geometry, reopening a map or replacing the worker invalidates vertex-lighting reuse. The geometry rebuild can still reuse decoded models as described below. Set false before an edit to force fresh prop computation. This switch applies to the preview and leaves the game compiler alone.
* Read get_lighting_status.preview.models after pending becomes false. reused_vertex_props gives the count reused from vertex_lit_props. Zero means no hits. Null means the cache was unavailable or disabled. Ambient occlusion and estimated cache data above 96 MiB fall back to regular lighting. Wait for the model pass as well as the surface pass.
* For a partial map grade, enable lab.color_correction_preview and use set_setting with {"path":"render.lit_grade_weight","value":0.5}. Zero removes the map grade and one preserves the authored strength. Inspect get_lighting_status.realtime.lit_grade_weight and color_correction_zones. The slider scales active map weights only in Lit. LUT editing previews keep their original strength.
* Read get_lighting_status.realtime.lit_incremental_props to confirm the setting. The supplied profiles leave reuse off by default. Enable it after applying the profile and before baking to test edits.

## Foliage and geometry rebuilds

* With Lit and render.lit_indirect active, use set_setting with {"path":"render.lit_leaf_indirect","value":0.5} to blend local two-sided irradiance into the existing cutout fill. This requires render.lit_leaf_fill above zero. Values run from 0 to 1. Thin alpha-tested model surfaces such as fences can also respond. Missing probes fall back to the original ambient fill.
* Set render.lit_probe_confidence between 0 and 1 to require more neighboring probe coverage before indirect light replaces ambient light. This applies to probe-lit surfaces. Settled lightmapped surfaces retain baked shading. Both new controls default to zero. Read get_lighting_status.realtime.lit_leaf_indirect and lit_probe_confidence.
* Set render.lit_incremental_props true before the initial Lit bake to cache decoded model meshes and collision shapes for subsequent geometry edits. The preview checks the current MDL, VVD, VTX, PHY and collision requirement before reuse. Shadow texture indices, placement, visibility and bounce lighting are rebuilt independently. The cache belongs to one worker and has a 96 MiB estimated data budget separate from vertex lighting.
* Read get_lighting_status.preview.models.reused_geometry_models after pending clears. This counts decoded model definitions reused when the current scene was built. It can stay unchanged on subsequent light edits. Null means the scene did not use this cache. Zero means no matches. The separate reused_vertex_props counter tracks reuse of final vertex lighting.

## BS2 prop vertex lighting and ambient cubes

All four options are local to Lit. Use set_setting with path and value. Check the same field names without the render prefix in get_lighting_status.realtime. In a shared session, use use_instance and check get_map_info first. Leave automatic refinement active and wait for both the surfaces and preview.models.pending to settle.

* render.lit_prop_falloff defaults to false. With this enabled, reflected light hitting static prop vertices falls to half at 128 units and one fifth at 256 units, with the cosine normalization used by the local BS2 VRAD source. This requires bounced lighting and vertex-lit props.
* render.lit_ambient_luxels defaults to false. It selects the integer part of each lightmap coordinate when sampling baked leaf ambient cubes. Here a leaf is a BSP space partition. These cubes light models without baked vertex colors.
* Both switches affect a refined bake. Apply them before opening a map for timing comparisons. Their values do not change the command-line compiler.
* render.lit_leaf_vertex ranges from 0 to 1. It blends from the existing cutout adjustments to the shaded result with original baked per-vertex lighting.
* render.lit_leaf_ambient ranges from 0 to 1. It provides the same blend for models using baked ambient cubes and local lights. The sliders default to zero and update without a bake. Both apply to alpha-tested model surfaces, including non-foliage cutouts. These controls do not force vertex lighting on a model that disables it.

The recommended Estate profile retains both BS2 bake switches. It uses visibility 0.9, threshold -0.11, fill 1.85, saturation 0.8, cutout light 0.45, rolloff 0.55 and four local lights. The optional tree profile favors the side canopy region with visibility 0.55, threshold -0.12, contrast 1.1, fill 1.8 and saturation 0.85. It scores slightly worse across the whole tree view. The previous profile restores the preceding release's recommendation. Factory and Survey retain their existing recommendations. The bs2-bake profiles exercise both bake switches with the older material settings.

## Ambient-lit cutout controls

Use set_setting with these paths. Check the returned values through get_lighting_status.realtime. Neutral values preserve the earlier rendering. These controls affect other alpha-tested model textures too, such as grilles.

* render.lit_leaf_light_limit selects the first 0 to 4 ranked local lights, rounded to the nearest integer. The default is 4. Lower values discard contributions for diagnosis without changing the baked cube.
* render.lit_leaf_visibility blends from 0 to 1. It applies the sun visibility map to matching directional light and scales the leaf fill using the two sides of the baked ambient cube. At 0 both adjustments are off.
* render.lit_leaf_threshold offsets the alpha test by up to 0.35 in either direction. Negative values retain more coverage. The default is 0.
* render.lit_leaf_contrast ranges from 0.5 to 2 with a default of 1. It adjusts linear brightness around 0.055 before highlight compression. Use render.lit_cutout_saturation separately for chroma.

## Material sampling, model detail and reflection probes

The following settings work in Lit. Use set_setting with the complete path, then get_lighting_status.realtime for the four numeric values. Check render.cubemaps and render.model_lods with get_settings.

* render.lit_mip_bias adjusts the primary and blended base texture mip levels from -2 to +2. Negative values sharpen. Positive values soften. Default 0.
* render.lit_leaf_mip_bias adds -2 to +2 on alpha-tested model materials, including their shadow alpha tests when rendered with the Lit settings. Default 0. The setting affects fences as well as vegetation.
* render.lit_lod_scale multiplies the projected LOD switching distance from 0.25 to 4. Default 1. Enable render.model_lods. A value of 2 retains more detailed models twice as far away. This uses the existing model LODs and does not create missing meshes.
* render.lit_probe_rays blends from 0 to 1. Default 0. Enable render.cubemaps and use full viewport quality. Each probe without an authored box uses three parallel brush rays per axis direction. The median hit within 2048 units estimates each boundary. An open side falls back to normal sampling. Surfaces inside an estimated enclosure use the reflected ray exit to look up the editor's six-face capture. This approximates a room and cannot reproduce arbitrary geometry, moving props or all occlusion. No engine compile, BSP write or game launch is needed for editor probes.

The three probe-rays profiles exercise this approximation. Give the editor time to capture the faces. The recommended profiles leave reflections off because the trials did not show a consistent benefit. Factory and Survey use +0.75 material bias. Estate uses +1.5 material bias and -1.5 additional cutout bias so leaf coverage stays at the original sampling level. All three retain the usual LOD distance. Restore the previous profiles to turn off all four adjustments.
