[Documentation](../README.md) > Guides > External lighting compiler

# Use an external lighting compiler

Hammer Pro can run any lighting compiler of your own as the **Lighting (RAD)** step: a VRAD build of your own, a GPU VRAD, or a script that drives one. This guide makes a compiler (a profile) with your geometry and visibility tools and your lighting program, so F9 runs them and the rest of the pipeline (packing, copy to the maps folder, starting the game) stays the same. See [Choosing a compiler](../compiler/compilers.md) for every field.

## 1. Make the compiler

1. Open the compile window (Ctrl+F9), then **Edit compilers...** (or **Settings > Compile > Compiler**).
2. Click **New** and give it a name, or **Duplicate** a detected one (for example **Hammer++ (...)**) to keep its geometry and visibility steps.
3. Fill in **Geometry (BSP)** and **Visibility (VIS)** with your vbsp and vvis (map arguments `-game $gamedir $path\$file`).
4. Pick the **Lighting (RAD)** step and set:
   - **Program**: your lighting program. For a script, the interpreter (for example `python.exe`), with the script as the first argument.
   - **Map arguments**: whatever the program expects. The BSP is `$path\$file.bsp` (there is no separate `$bsp` variable).
5. If the program does not read Valve's switches (`-fast`, `-final`, `-hdr`, `-ldr`, `-both`, `-threads`), uncheck **Pass the modes of the compile window** so they are not added to it.
6. Click **Use for <game>**.

### Variables

Replaced in programs, arguments, option values and working folders. A value with spaces stays one argument; use quotes only to group words of your own, for example `"--vrad-args=-final -StaticPropLighting"`.

| Variable | Value |
|---|---|
| `$path` | Folder of the compiled VMF (the build folder) |
| `$file` | Map name without extension |
| `$ext` | Map extension |
| `$bspdir` | Folder compiled maps are copied to |
| `$gamedir` | Game folder (with `gameinfo.txt`) |
| `$gameexe`, `$exedir` | Game executable and its folder |
| `$bsp_exe`, `$vis_exe`, `$light_exe` | Programs of this compiler's geometry, visibility and lighting steps |

## 2. A lighting program that writes its BSP somewhere else

Some lighting compilers write the lit map into their own output folder instead of updating `$path\$file.bsp`. Add steps around the lighting step:

| Step | Program | Arguments | Notes |
|---|---|---|---|
| **Custom command** (before lighting) | `cmd.exe` | `/D /C if exist "$path\light-out" rmdir /S /Q "$path\light-out"` | Optional: start from an empty output folder. Check **Keep going on failure**. |
| **Lighting (RAD)** | your program | `... $path\$file.bsp --output $path\light-out` | |
| **Copy a file** (after lighting) | | `$path\light-out\$file.bsp $path\$file.bsp` | Brings the lit BSP back before packing and the copy to the game. |

Use **▲ ▼** to put the steps in this order. **Command lines** at the bottom shows what will run for the open map.

## 3. The engine hunk line

After lighting, the log shows how much of the 32-bit Source SDK 2013 engine hunk the lit map needs, for example:

```
Engine hunk (32-bit SDK 2013 SP): 24.7 MB of 27.7 MB (89%): lighting 19.0 MB, other loaded lumps 5.7 MB
```

When the lighting step updates `$path\$file.bsp` itself, the line follows that step. When it writes elsewhere (section 2), the line follows the step that brings the lit BSP back (the copy). It is a warning from 80% and an error from 100% ("Engine hunk overflow!" at load: raise lightmap scales). It is not shown for Garry's Mod or 64-bit tool folders.

## 4. Share or restore a compiler

Compilers are kept in the settings file, `%APPDATA%\HammerPro\settings.toml`, as `[[compile.compilers]]` tables with their `[[compile.compilers.steps]]`. To add one by hand, close Hammer Pro, paste the tables at the end of the file, give it an unused `id` such as `user:42`, and start Hammer Pro again. With an AI assistant connected through MCP, `create_compiler` takes the same steps as JSON (`name`, `mode_flags`, `steps` with `kind`, `exe`, `args`, `extra`, `workdir`, `enabled`, `continue_on_error`, and `confirm: true`, `select: true`).

## Differences from Hammer and Hammer++

- Hammer's Expert compile runs one list of commands; Hammer Pro keeps one compiler per game and adds a step kind (geometry, visibility, lighting) so it can check leaks, missing BSPs and engine limits after the right step.
- Valve's switches from the compile window are added to the step unless **Pass the modes of the compile window** is unchecked; Hammer's Expert mode never adds anything.
- Variables: Hammer's `$path`, `$file`, `$ext`, `$bspdir`, `$gamedir`, `$exedir`, `$bsp_exe`, `$vis_exe`, `$light_exe`, `$game_exe` all work, and `$$` writes a `$`. Hammer's `$light_exe` points at Hammer's own tool; here it is this compiler's lighting program.
- Hammer's `Copy File` is a special command; here it is the **Copy a file** step with two full paths.