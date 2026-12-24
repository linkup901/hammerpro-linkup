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

Recommended files use one configuration per map. Auto files test the meter with zero manual bias. Previous files restore the prior calibration with highlight rolloff disabled. Quick files omit Final RAD. The optional Estate tree settings favor the tree view over the entry. HammerPro may request approval before set_setting is applied.
