[Documentation](../README.md) > Compiler > Auto lighting (best for this PC)

# Auto (best for this PC)

**Auto (best for this PC)** is a lighting compiler choice that is decided when the compile starts, from the
graphics card of the PC that compiles. Choose it in the **Compiler** row of the compile window, in
**Settings > Compile > Compiler**, in a named compile preset (compiler `auto`, or the built-in preset
**Auto (best for this PC)**), with `hammerpro --batch-compile --compiler auto`, or with the MCP tools
`select_compiler` (`auto`) and `set_lighting_auto` (`select: true`).

## What it picks

The choices are tried in the ranking order (default below); the first one that is possible is used:

1. **profile**: a compiler profile marked with `requires_gpu_vendor` for this PC's GPU vendor, when every program
   it runs is found (each step's program, and the absolute script or program paths in its arguments). If a named
   compile preset names that profile, the preset is applied as is (its steps, quality and options), so a profile
   that wraps its lighting in extra steps (swap and restore files, fix the BSP afterwards) runs exactly as its
   preset says. Example: an external GPU lighting profile that requires an NVIDIA GPU.
2. **ray_traced**: Hammer Pro's built-in compiler with Ray Tracing, final quality, when a GPU usable by wgpu exists
   (AMD, Intel, or NVIDIA without a marked profile).
3. **classic**: Hammer Pro's built-in compiler, classic radiosity, final quality. Always possible.

The GPU is the one Hammer Pro's ray tracer would trace on (the high performance wgpu adapter; software adapters do
not count). Its PCI vendor id tells the vendor: `0x10DE` NVIDIA, `0x1002` AMD, `0x8086` Intel.

The compile log always says what happened, for example:

```
Lighting Auto: GPU found: NVIDIA GeForce RTX 4070 (NVIDIA). Choice: My GPU lighting (preset "My GPU preset").
Reason: NVIDIA GPU and the profile My GPU lighting requires nvidia with its programs found.
```

Your setting stays **Auto**: only the compile uses the resolved compiler.

## Marking a profile for a GPU vendor

Add one line to the profile in `settings.toml` (Hammer Pro's own settings file), under its `[[compile.compilers]]`
entry:

```toml
[[compile.compilers]]
id = "user:3"
name = "My GPU lighting"
mode_flags = false
requires_gpu_vendor = "nvidia"   # nvidia, amd, intel, or a hex vendor id such as "0x10de"
```

or, from an AI app, `set_lighting_auto` with `profile`, `requires_gpu_vendor` and `confirm: true`. A profile without
the line is never picked by Auto (it can still be chosen by hand). Profiles without the field read and write as
before.

## Ranking

Under the **Compiler** row, while Auto is chosen, the ranking is listed with buttons to move a choice up, and
**What would Auto pick here?** shows the choice and the reason without compiling. It is kept in settings.toml as
`compile.lighting_auto_order` (for example `["ray_traced", "profile", "classic"]`). Missing choices follow in the
default order; choices ranked after `classic` are never used. On the command line: `--auto-order
profile,ray_traced,classic`; over MCP: `set_lighting_auto` `order`.

## Batch compiles and compile workers

Each map of a batch compile decides on the PC that prepares it. A map sent to a LAN compile worker is sent with the
ray traced lighting step (a worker only runs Hammer Pro's own compiler) and the worker decides again with its own
GPU: with one it traces, without one it drops the Ray Tracing flags and lights with the classic radiosity. The
worker's log line says which. Offline mode and the AI permission levels apply as for any compile.

## Testing

`HAMMERPRO_FAKE_GPU_VENDOR=amd|intel|nvidia|none` makes Hammer Pro (and a worker started with it) act as if it had
that GPU. The log marks the GPU as faked.

## MCP

- `get_lighting_auto`: what Auto would pick on this PC and why (GPU, choice, preset, reason, log line, ranking,
  marked profiles).
- `set_lighting_auto`: `order`, `select`, and `profile` + `requires_gpu_vendor` (needs `confirm: true`).
