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
The same menu has **Add mod...**, **Import from Hammer++ / Hammer**, **Find mods on this PC...** and
**Mod health...**. A `+3` after the name is the [new maps](#new-maps) count.

## Your first profile

The first time this version starts, the single **Settings > Game** configuration becomes the first profile. The
settings file is copied first, next to itself, as `settings.toml.pre-modprofiles-<number>.bak`. This happens once.

## Adding mods

| Way | What happens |
|---|---|
| **Import from Hammer++ / Hammer** | Reads `bin\hammerplusplus\hammerplusplus_gameconfig.txt` and `bin\GameConfig.txt` of every installed Source game. Each configuration becomes a profile: game folder, GameData FGDs in order, BSP / Vis / Light compilers, map and BSP folders, game exe. Folders that already have a profile are skipped. These files are only read, never written. |
| Drag and drop | Drop a mod folder or its `gameinfo.txt` on the window. |
| **File > Add mod...** | Pick the mod folder. |
| **Find mods on this PC...** | In the mod switcher and in **Settings > Game > Mods**. A background scan looks for `gameinfo.txt` in `steamapps\sourcemods`, the game folders of your Steam libraries, folders you used before and the Hammer configurations, and lists the mods without a profile with **Set up** and **Never for this folder**. It only runs when you ask. |
| Opening a map | A map that lies in a game folder without a profile (a `gameinfo.txt` is found walking up from the map, so also `mapsrc` and `maps`) shows a small prompt in the corner, once per session: **This map is in mod My Mod. Set it up?** with **Set up**, **Not now** and **Never for this folder** (saved). |

Mods are only added by you: nothing is looked for at start-up. The old start-up prompt (**New mod found**) comes
back when you turn on **Settings > Game > Mods > Look for mods at start-up and offer them**
(`mods.auto_find_at_startup`, off by default, also for a settings file made by an older version); the Checks and
automation task `mod_scan` must not be off either.

### Test copies are never offered

A game folder is hidden from **Find mods on this PC**, the start-up prompt and the map prompt when:

- its `gameinfo.txt` has the same game name and `SteamAppId` as a mod that has a profile **and** its search paths
  (`Game`, `GameBin`...) point into that profile's folder (a derived copy), or
- its `gameinfo.txt` has the same content as a profiled mod's (line endings aside), or
- it lies under one of the ignore patterns of **Settings > Game > Mods** (`mods.ignore_paths`). The patterns use
  `*` and `?`, ignore case and accept either slash; a plain folder also works. Defaults: `*\testgame\*`,
  `*-staging\*`, `*\review*\*`, `*\compile-*\*`, `*\AppData\Local\Temp\*`, `*\Temp\*`, `*\tmp\*`.

The find window says **Test copies hidden: N** with **Show them**; a hidden folder can still be set up from
there, and **Add mod...**, a drop and MCP `add_mod_profile` always work on any folder. Turn the copy detection off
with `mods.hide_test_copies`. New FGDs found in a test copy or an ignored folder are not offered by the
[new FGD detection](../features/fgd-detection.md) either.

## New maps

Each profile watches its map source folders (its map folders and `<game folder>\mapsrc`) for VMFs it has not seen
before. It is quiet: a count after the mod's name in the title bar (`+3`), **New maps in My Mod: 3** in the mod
switcher and at the top of **File > Recent maps**. Clicking it lists the maps with **Open** and **Mark all seen**.
There is no dialog, and a notification only if you turn on `mods.new_maps_toast`.

- What was seen is kept per profile in `%APPDATA%\HammerPro\mod_profiles\<profile>\seen_maps.json`, never in the
  mod folder.
- The first look at a folder counts everything in it as seen: after the update, or when you add a map folder,
  nothing floods. Maps you open, and the recent maps, are seen.
- Left out by default (`mods.new_maps_ignore`): `*_review*`, `*_ws_review*`, `compile-*\`, `autosave*`,
  `*.before-*`, `*.bak*`, `*_backup*`, `*-review*`. Transition sync uses the same list to never suggest a pair for a
  working copy. A pattern is tried on the file name and on every folder of the path; one
  ending with `\` names folders only. A mod can have its own list (the list window, or MCP `update_mod_profile`
  `new_maps_ignore`).
- A background thread at idle priority does the reading and sleeps on the folders' change notifications; the
  editor's start-up does not wait for it. Turn the indicator off with `mods.new_maps`.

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
`pick_mod_for_map`, `choose_mod_for_map`, `export_mod_profile`, `import_mod_profile`, `list_new_maps` and
`mark_maps_seen`.

- `find_mods` (`rescan: true`, `wait_secs`) is **Find mods on this PC**: it lists and never prompts. It returns
  `hidden_count`, and the hidden test copies with their reason with `include_test_copies: true`; `map_prompt` is
  the mod of the map just opened.
- `answer_mod_prompt` answers the map prompt, the start-up prompt or a mod `find_mods` listed: `set_up`,
  `not_now`, `ignore` (Never for this folder).
- The `[mods]` settings are read and changed with `get_settings` / `set_setting` (`mods.auto_find_at_startup`,
  `mods.ask_on_map_open`, `mods.hide_test_copies`, `mods.ignore_paths`, `mods.new_maps`, `mods.new_maps_toast`,
  `mods.new_maps_ignore`). The start-up scan also needs the Checks and automation task `mod_scan`
  (`get_automation` / `set_automation`).
