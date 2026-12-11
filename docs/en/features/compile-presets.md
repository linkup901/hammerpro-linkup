# Named compile presets

Besides Draft / Normal / Final, Hammer Pro keeps **named compile presets** that can also choose the compiler.
A preset holds:

- the compiler: `builtin`, `stock` (the game's own Valve vbsp/vvis/vrad, found next to the game), `vrad++`
  (a compiler profile whose name or RAD program is VRAD++), `auto` ([best for this PC](../compiler/lighting-auto.md)),
  any compiler profile by id or name, or empty to keep
  the one chosen in the compile window;
- the quality (Draft, Normal, Final) and which steps run (BSP, VIS, RAD);
- extra flags per step (VIS flags are used by external compilers; the built-in compiler runs visibility inside its
  BSP step);
- LDR, HDR or both; cubemaps (auto, on, off); copy the BSP to the game.

Built in: **Stock vbsp/vvis/vrad**, **VRAD++**, **Auto (best for this PC)** and **Custom profile** (your chosen compiler profile). Your own presets
are kept in settings.toml; changing a built-in one keeps your version until you delete it.

## In the compile window

The **Named preset** row: pick a preset, **Use** it, **For this map** (assign it to the open map; kept beside the map
in its sidecar), **Save current as preset**, **Import...** and **Export...** (`.hpcpreset` files, to share presets),
**Delete**. A compile of a map applies its assigned preset first.

## Batch compiles and workers

File > Run > Batch compile, `dispatch_batch` and `hammerpro --batch-compile` compile each map with its assigned
preset, on this PC and the LAN compile workers. `--preset NAME` / `--named NAME` on the command line and
`named_preset` in `dispatch_batch` choose one preset for every map.

## MCP

`list_compile_presets`, `get_compile_preset`, `set_compile_preset`, `delete_compile_preset`,
`apply_compile_preset`, `assign_compile_preset`, `export_compile_preset`, `import_compile_preset`.