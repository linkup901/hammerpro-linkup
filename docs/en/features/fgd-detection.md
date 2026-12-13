[Documentation](../README.md) > Features > New FGD detection

# New FGD detection

When Hammer Pro starts, it looks for FGD files (entity definitions) that you are not using yet, or that changed
since it last saw them, and asks whether to use them. It works for any game or mod: nothing is specific to one
game.

## Where it looks

The scan runs in the background (a low-priority thread; the editor never waits for it). It looks for `*.fgd` in:

- the game's bin folders: `bin`, `bin\win64`, `bin\x64`, and Hammer++'s `bin\hammerplusplus`
  (and `bin\win64\hammerplusplus`);
- the configured Game folder (the mod), its `bin` and `fgd` folders, and the folders its `gameinfo.txt`
  SearchPaths mount as `game` (VPK files and `addons/*` wildcards are skipped);
- the extra game folders of **Settings > Game** (and their `bin` folders);
- the Steam AppID mounts of **Settings > Game** (their `bin` and game folders);
- the FGDs listed for the same game (same GameDir) in Hammer's `GameConfig.txt` and Hammer++'s
  `hammerplusplus_gameconfig.txt`, and the folders they are in. These configuration files are only read, never
  written.

## What counts as new

Hammer Pro keeps a record of the FGDs it has seen for each game (path, size, modification time and a hash of
the content) in `[game.fgd_scan]` of `settings.toml`. A file is offered when it was never seen, or when its
content changed since it was seen. The FGDs already in use (the game's FGD, Hammer++'s, the override and the
extra FGDs) are recorded silently the first time; when one of them changes later it is offered as **updated**.

## The prompt

A small window opens in the bottom right corner when something is found. It does not block the editor. Each
file shows:

- where it was found (mod, gameinfo search path, game bin, Hammer++ folder, Hammer config, Hammer++ config,
  extra game folder, Steam AppID mount);
- how many entity classes it adds and how many it overrides (classes the FGDs in use already define), read with
  the editor's own FGD parser;
- the `@include` files and `base(...)` classes it needs that cannot be found.

Buttons:

- **Use** adds the file to the game's extra FGDs and reloads the entity definitions at once. With several files
  (**Use all**), `@include` files found only in another scanned folder are added first, then each file after
  the files it includes and the files that define its base classes. An updated FGD already in use is just
  reloaded.
- **Not now** closes the prompt for that file; it is offered again at the next start.
- **Ignore this file** never offers it again, even when it changes.

## Settings

- **Settings > Game > Entity definitions**: **Look for new FGDs** scans again now (in the background), with the
  result of the last scan beside it, **Show the prompt** when files are waiting, and **Forget ignored files**.
- **Settings > Checks and automation**: the task **Look for new FGDs at start-up** (`fgd_scan`) is on by
  default; set its interval to **Off** to stop the start-up scan. Any other interval means "on at start-up".

## MCP

- `list_detected_fgds`: the last scan (scanning or not, the files offered with their sources, classes and
  missing dependencies, ignored files found again, the record for this game; `all_found: true` lists every FGD
  found).
- `use_detected_fgds`: Use some (`paths`) or all (`all: true`) detected FGDs (`confirm: true`).
- `ignore_detected_fgds`: Ignore some files, or `not_now: true` to close the prompt (`confirm: true`).
- `rescan_fgds`: scan again in the background (`forget_ignored: true` forgets the ignored files first).
- `get_automation` / `set_automation`: turn the start-up task `fgd_scan` on or off.