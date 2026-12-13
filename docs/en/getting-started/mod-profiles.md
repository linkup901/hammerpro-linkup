[Documentation](../README.md) > Getting started > Mod profiles

# Mod profiles (CSEET)

A **mod profile** holds everything that changes from one Source mod to another, so you can switch mods without
editing the settings by hand:

- the game folder (the one with `gameinfo.txt`) and its base game,
- the FGDs, in load order, and a generated include-only main FGD,
- extra content folders and Steam AppID mounts,
- the compilers and the named compile presets (with the lighting compiler **Auto** order),
- the per-mod **Checks and automation** overrides,
- the map folders, where compiled maps go, the game exe and its launch arguments,
- the recent maps of the mod.

Each mod has one profile. The live settings are always those of the active profile: switching keeps what you
changed in the profile you leave.

## The mod switcher

The dropdown at the right of the menus in the title bar shows the active profile (`◆ Black Stasis 2`). Pick another
profile: the content, the entity definitions (FGDs) and the compile settings reload at once, without a restart.
The same menu has **Add mod...**, **Import from Hammer++ / Hammer** and **Mod health...**.

## Your first profile

The first time this version starts, the single **Settings > Game** configuration becomes the first profile. The
settings file is copied first, next to itself, as `settings.toml.pre-modprofiles-<number>.bak`. This happens once.

## Adding mods

| Way | What happens |
|---|---|
| **Import from Hammer++ / Hammer** | Reads `bin\hammerplusplus\hammerplusplus_gameconfig.txt` and `bin\GameConfig.txt` of every installed Source game. Each configuration becomes a profile: game folder, GameData FGDs in order, BSP / Vis / Light compilers, map and BSP folders, game exe. Folders that already have a profile are skipped. These files are only read, never written. |
| **New mod found** | At start-up a background scan looks for `gameinfo.txt` in `steamapps\sourcemods`, the game folders of your Steam libraries, folders you used before and the Hammer configurations. A mod without a profile shows a small prompt in the corner: **Set up**, **Not now** (asked again at the next start) or **Ignore** (never asked again). Turn it off in **Settings > Checks and automation** ("Look for new mods at start-up"). |
| Drag and drop | Drop a mod folder or its `gameinfo.txt` on the window. |
| **File > Add mod...** | Pick the mod folder. |

**Set up**, a drop and **Add mod...** read the mod and show one confirmation screen: game folder, base game, BSP
format and static prop lump, the FGDs in load order, compilers, exe, map folders and any warning (missing VPKs or
folders, missing `@include` files). **Add and switch** adds the profile.

## What is read from gameinfo.txt

`SteamAppId` gives the base game. Every `SearchPaths` line is resolved (`|gameinfo_path|`,
`|all_source_engine_paths|`, absolute paths, VPKs, `custom/*`): the folders mounted, the VPKs (a `name.vpk` line
also matches `name_dir.vpk`) and the ones that are missing. The base game's engine gives the BSP version, the
static prop lump version, the limits and the game exe.

## Automatic FGD setup

The FGDs come from the base game (its `bin` folder), from the Hammer / Hammer++ configuration of the same mod and
from the mod itself (the mod folder, `fgd\` and `bin\`). They are put in order:

1. the base game's FGD (for Half-Life 2 mods `halflife2.fgd`, which includes `base.fgd`),
2. the mod files that add new classes,
3. the mod files that redefine base game classes, last, so they win.

A file loaded through an `@include` of another file is not listed twice; two files of the same name keep the
mod's own copy (and say if they differ). The confirmation and the health page list the classes defined more than
once and which file wins, and the `@include` files that are missing.

The **main FGD** is a new file made only of `@include` lines (absolute paths), like a hand-made main FGD. It is
written in `%APPDATA%\HammerPro\mod_profiles\<profile>\` and set as the profile's Main FGD. An existing file is
never overwritten: an identical one is reused, a different one gets a new name (`Mod-2.fgd`). FGD files of the
game or the mod are only read.

## Which profile a map opens with

Opening a VMF picks its profile: the profile kept with the map (in its sidecar file) first, else the profile whose
map folders, maps folder or game folder hold it (the deepest folder wins). When two profiles match equally, a
question asks which one; **Don't ask again** keeps the active profile from then on.

## Mod health

**Mod health...** checks a profile: gameinfo status, FGDs (missing files and includes, clashes, main FGD), missing
content (VPKs, search path folders, extra folders, Steam games not installed), compilers found, the static prop
lump version (Source SDK Base 2013 Singleplayer reads v6), the game exe and the map folders. Each problem has a
**Fix** button: choose the game folder, rebuild the FGD list, generate the main FGD, use the base game's stock
compilers or exe, remove missing mounts or map folders, or show `gameinfo.txt` (CSEET never changes it).

## Export and import

A profile can be saved to a file and imported on another PC. Paths are stored relative to the mod folder
(`$mod`), a Steam library (`$steam`), `%APPDATA%` (`$appdata`) or your user folder (`$home`) and found again on the
other PC. Paths that are not found there are listed on the health page.

## MCP

Everything here can be done through MCP: `list_mod_profiles`, `get_mod_profile`, `switch_mod_profile`,
`read_gameinfo`, `analyse_mod`, `add_mod_profile`, `confirm_add_mod`, `update_mod_profile`, `remove_mod_profile`,
`import_hammer_configs`, `build_mod_fgds`, `mod_health`, `fix_mod_problem`, `find_mods`, `answer_mod_prompt`,
`pick_mod_for_map`, `choose_mod_for_map`, `export_mod_profile` and `import_mod_profile`. The start-up scan is the
Checks and automation task `mod_scan` (`get_automation` / `set_automation`).
