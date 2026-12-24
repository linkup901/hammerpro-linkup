[Documentation](../README.md) > Features > Checks and automation

# Checks and automation

**Settings > Checks and automation** lists every problem check and every background or automatic task of Hammer Pro in one place, with a search box. Everything is on by default with the recommended settings; **Reset to recommended** goes back to them at any time.

## Quiet mode

**Quiet mode** pauses every background check, timer check and automatic prompt (the budget near-limit popup, the transition sync prompt, and later smart ground). **Check for problems** and **Check the map again** still run every enabled check by hand.

## All maps or this map

**Settings for: All maps / This map** chooses where a change is kept. All maps is stored in `settings.toml` (section `[automation]`); this map is stored beside the map, in its sidecar file, and wins over the choice for all maps. A row changed in the scope you look at is marked **(changed here)**.

## Problem checks

Each check has:

| Setting | Choices |
| --- | --- |
| On | A turned off check is not run at all, so it costs no time. |
| Severity | **As found**, or force **Error**, **Warning** or **Info**, or **Hidden** (still checked, never listed). |
| When | **Live while editing** (recommended), **On save**, **On a timer** (every 5, 15, 30 or 60 minutes), **Manual only** (Check for problems). |

A check that does not run in a background pass keeps its last result in the list, so an on-save check still shows what it found at the last save.

### Safety checks

Three checks protect the map and can be hidden but never turned off or set to manual only, with the reason shown next to them:

- **Duplicate ids**: they break the map in Hammer and the compiler.
- **Solids**: invalid solids are dropped by the compiler or crash it.
- **Engine limits exceeded at compile**: a map over an engine limit fails to compile.

## Background tasks and prompts

Each task has an interval: **Off**, **5**, **15**, **30** or **60 min**. The interval is the least time between two runs or prompts.

| Task | Recommended | Notes |
| --- | --- | --- |
| Budget near-limit popup | 15 min | The popup that tells when an edit raised a limit close to its maximum. Its per-map **Don't show again** and **Snooze** stay. |
| Smart ground | 15 min | Kept for the smart ground feature; marked **Not in this build yet** until it is merged. |
| Transition sync prompt | 5 min | The "map B looks like it follows map A: turn on transition sync?" prompt (Map information > Transitions). A pending question waits until the interval passed; **Off** or Quiet mode also takes a prompt that is on screen away. **Don't ask again** in the prompt and **Settings > Transitions** turn the suggestions off for good. |
| Look for new FGDs at start-up | on (60 min) | A start-up task, not a timer: any interval means the [new FGD detection](fgd-detection.md) scan runs once in the background when Hammer Pro starts; **Off** turns it off. |

## Default levels of tools

Tools with levels open with your default level; the recommended level is marked **(recommended)**.

| Tool | Levels | Recommended |
| --- | --- | --- |
| Auto nodraw | Safe, Smart, Aggressive | Smart |
| Smart ground | Flat, Upright, Lean | Lean |

## MCP and scripts

- MCP `get_automation` returns Quiet mode, every check, task and level with its effective value, the global and the map choice. `set_automation` changes one: `{ "scope": "map", "id": "check_texture_seams", "key": "timing", "value": "on_save" }`, `{ "quiet": true }`, `{ "reset": true }`. The value `inherit` clears a choice.
- Script command: `automation [global|map] quiet on|off`, `automation [global|map] reset`, `automation [global|map] <id> <key> <value>` (keys `enabled`, `severity`, `timing`, `every`, `interval`, `level`).

## For developers

The registry is `hp_app::automation`. A feature adds itself with `automation::register(Entry::task("my_task", Interval::Min15))` (or an entry in the built-in list), then calls `automation::task_due(state, "my_task")` before it runs or prompts and `automation::task_ran(state, "my_task")` after; `automation::level(state, "my_tool")` gives the default level of a tool listed in `LEVEL_TOOLS`. Problem check groups come from `hp_editor::limits::checks::CHECK_GROUPS` and run through `check_groups` with a `CheckPlan`.

See also: [Check for problems](check-problems.md), [Settings window](settings-dialog.md).
