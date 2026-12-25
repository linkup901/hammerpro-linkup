# Transition sync

A `trigger_changelevel` names the next map and an `info_landmark`. The game keeps the player and the carried entities at the same position relative to that landmark, so the area around it has to look the same in both maps. Transition sync checks and compares that area for you.

Open it from **Map > Map information > Transitions**.

## The mod map order

Transition sync only runs for **confirmed pairs** of maps. The pairs come from the mod map order, a list stored per game configuration (the active game in **Settings > Game**), not in the map:

- **Ordered maps**: one map name per line, in play order. Maps next to each other in the list are a pair.
- **Explicit pairs**: extra pairs (branches, hubs, a secret map). Set them with the `map_order` MCP tool.
- **Answers**: what you answered for a guessed pair: **Yes** (sync it), **No** (not now) or **Never** (never offer it again). An answer always wins over the list.

Ways to fill the list:

- Type it in the **Transitions** tab and click **Save order**.
- Click **Import from folder**: the order is built from the `trigger_changelevel` targets found in the VMFs and BSPs of the open map's folder (chains are followed from the maps nothing leads to).
- With the `map_order` MCP tool (`maps`, `pairs`, `answer`, `import_folder`).

### Guessed neighbours

When there is no list, or the open map is not in it, Hammer Pro guesses likely neighbours from:

- numbered names: `hill01` then `hill02`, `hill09` then `hill10`;
- lettered names: `town_a` then `town_b`, `c1a` then `c1b`;
- mixed suffixes: `town_b1` then `town_b2`, `town_b3` then `town_c1` (or `town_c`), `town_b` then `town_b2`;
- `trigger_changelevel` targets in the open map and in the VMFs and BSPs of the same folder.

A small window at the bottom right then asks, for example, "hill02 looks like it follows hill01: turn on transition sync between them?" with **Yes**, **No** and **Never**. The answer is remembered for that pair. Answers are listed under the order, with **Forget** to ask again.

Working copies are never offered. No pair is suggested when either map looks like a working copy, and nothing at all is suggested while the open map is one:

- a name or a folder that matches the new maps ignore patterns (`mods.new_maps_ignore`, or the active mod profile's own list, plus the built-in ones): `*_review*`, `*-review*`, `*_ws_review*`, `*.before-*`, `*.bak*`, `*_backup*`, `autosave*`, and maps under a `compile-*` folder. `hill01_review`, `hill01.acoustic_probes-review` and `hill01.before-fix` are working copies; for folders, the three folders just above the map count;
- a map inside a test copy of a mod that has a profile, or under one of the `mods.ignore_paths` folders (see [Mod profiles](../getting-started/mod-profiles.md)).

You can still confirm such a pair by hand with **Turn on sync** in the Transitions tab or with `map_order`.

### Turning the question off

- **Don't ask again** in the prompt stops the suggestions for every map (it answers no pair). It is the same switch as **Settings > Transitions > Suggest map pairs**, where you turn it back on.
- **Settings > Transitions** has both switches: **Suggest map pairs** (`transitions.suggest_pairs`) and **Check confirmed pairs against the next map** (`transitions.live_pair_checks`, the live pair problems in **Check for problems**; it never opens a window), and the compare radius.
- The prompt also follows **Settings > Checks and automation**: the **Transition sync prompt** task (its interval, or **Off**) and **Quiet mode**. Turning either off takes a prompt that is on screen away at once. A choice made there for **This map** only counts for that map.
- Over MCP: `set_setting` with `transitions.suggest_pairs` or `transitions.live_pair_checks` and `false`.

A changed setting is written to the settings file within a few seconds, not only when Hammer Pro closes. Each running Hammer Pro keeps its own copy of the settings and writes the whole file when it saves, so with several windows open the last one to save wins: a window that still has the switch on puts it back on in the file the next time it saves anything. Change the switch in every open window, or close the others first.

## Changelevel pairs

The tab lists every `trigger_changelevel` with its next map and landmark. For a confirmed pair, the next map is read (never written) from the folder of the open map, and these problems are reported (also as live checks in **Check for problems**):

| Code | Severity | Meaning |
|---|---|---|
| `changelevel_target_missing` | Warning | There is no VMF of the next map in the folder. |
| `changelevel_target_no_landmark` | Warning | The next map has no `info_landmark` with that name. |
| `changelevel_no_reverse` | Info | The next map has no `trigger_changelevel` back with the same landmark (fine for a one-way transition). |
| `changelevel_landmark_angles` | Info | The landmark has other angles in the next map. |

The single-map checks (no next map, no landmark, landmark missing or used twice) still run for every changelevel. The live checks re-read a neighbour map only when its file changes.

## Compare and copy

Click **Compare** next to a confirmed changelevel. The other map is loaded in the background and the brushes, displacements, props and lights within the radius of the landmark (1024 units by default, `transitions.radius` in the settings) are matched in landmark-relative coordinates:

- **same**: at the same place with the same materials, model, angles, skin, scale, color or light values;
- **only here** / **only in the other map**;
- **changed**: at the same place but different (another material, model, displacement shape, light color...).

The list shows both maps side by side. Click a row to select the object in the open map. When much of the other map's content sits shifted by one amount, a warning gives that offset: the landmark is probably off in one of the maps.

Tick differences and click **Copy from other map**. In the open map only, as one undo step ("Copy from other map"): objects only here are deleted, objects only in the other map are copied here (moved by the landmark offset), changed objects are replaced by the other map's version. The other map is never written; open and save it yourself to change it.

Trigger brushes, area portals and `func_viscluster` are left out of the compare: they are usually meant to differ between the two maps.

## Full fog visibility

Fog does not cull anything. Past the end of an opaque fog (max density 1), objects are drawn in plain fog color at full cost; only **Far Z Clip** on the `env_fog_controller` and the prop fade distances stop drawing them. These checks extend the prop fade and sky fog checks:

| Code | Severity | Fix |
|---|---|---|
| `fog_farz_beyond_fog` | Info | Sets Far Z Clip of the controller the game uses (the last Master one, else the first) to the fog end. |
| `prop_fade_beyond_fog` | Info | Props that fade out farther than the fog end: fades them from the larger of the fog start and 75% of the fog end, to the fog end. The compiler's `-autofade` does not fix these: it does not know the fog and skips props that already have a fade distance, so run this fix first and leave `-autofade` for the props without a fade. |
| `fogged_out_drawn` | Info | Props (without fade) and brushes farther than the fog end from every player start and landmark. Fades the props; Far Z Clip culls the brushes. |
| `fog_controller_missing` | Warning | A `fog_volume` (FogName) or a `SetFogController` output names no `env_fog_controller`. |
| `fog_volume_sky_differs` | Info | A controller used by fog volumes or triggers differs from the 3D skybox fog (`sky_camera`) in color, start, end or enable: a seam at the horizon while it is active. |

Nothing is reported when the fog is not opaque (max density below 1) or when Far Z Clip already stops at the fog end.

## MCP

- `transition_pairs`: landmarks, changelevels, confirmed state, pair problems, the map order and pending guesses.
- `transition_compare`: the differences around a landmark (`landmark`, `map`, `radius`, `force` for an unconfirmed pair).
- `transition_copy_from_other`: copy chosen differences (`indices`, or `statuses` and `kinds`), one undo step.
- `map_order`: read or set the order, pairs and answers, or import it from the folder.
- `get_problems` / `fix_problems` cover the pair and fog codes above.

See the [MCP tool reference](../../MCP.md).

## Related pages

- [Check for problems](check-problems.md)
- [Multiple maps](multiple-maps.md)
- [Sky cameras](sky-cameras.md)

---
[Back to the documentation index](../README.md)

See [Black Stasis World Mode](world-mode.md) for cross-folder campaign checks and undoable exit edits.
