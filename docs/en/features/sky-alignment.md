# 3D skybox alignment

The 3D skybox should carry the map on: its ground starts where the map's ground ends, at the same height, and its
trees stand on it. This check compares the two without compiling or starting the game, and repairs what does not fit.

A point `P` of the map shows in the sky room at `sky_camera + P / scale`. The check goes the other way: it maps the
geometry of the sky room back into the map and measures along the map's edge. All heights it reports are in map units.

## Two rules that pull against each other

- **Under the map** the sky ground must be *lower* than the playable ground. Otherwise VRAD's sky rays hit it and the
  map is baked black. Sunk ground there is right and is never reported.
- **At the edge and beyond** the sky ground must *meet* the map's ground. Otherwise there is a gap or a step.

## What it finds

| Finding | Meaning | Value |
| --- | --- | --- |
| `wrong_scale_or_camera` | the same height error along the whole edge | how much too high (negative: too low) |
| `gap` | no sky ground beyond the edge | width of the gap |
| `hole_in_sky` | a tile is missing in the sky ground | area |
| `step_up`, `step_down` | the sky ground is higher or lower than the edge | the step |
| `sky_cliff` | sky ground steeper than 60 degrees close to the map: sunk ground with no map above it, or a sky hill cut off. Where the edge of the map itself runs up a bank that steep it is listed as *low* with the note `continues_the_edge` | its height |
| `sky_above_world` | sky ground above the playable ground inside the outline, or (note `at_the_edge`) over the rim of the map, where it shows as a strip | how much |
| `unsewn_sky_seam` | two sky tiles are more than 2 units apart somewhere on their shared edge, also where a fine tile meets a coarse one | the opening |
| `floating_sky_prop` | a foot of a sky prop hangs above the ground | how far |
| `sunk_sky_prop` | a sky prop is almost wholly buried | how deep |
| `misplaced_sky_prop` | a sky prop stands in a river, across the rim of the map, or on ground steeper than 50 degrees | the slope (0: water or rim) |
| `sky_prop_inside_map` | a sky prop stands where the map is and shows through its sky | how far it rises above the ground |
| `water_break` | a river that leaves the map stops, goes on at another height, or (note `ground_over_water`) is crossed by sky ground. The river is followed round its bends | the height difference, the gap, or the height of the ground above the water. With the note `map_water_ends` the map's own water stops short of the edge: the sky room cannot hide that |
| `sky_below_horizon` | the 2D sky shows below the horizon through a slot in the ground, up to 12 degrees wide | its width in degrees |
| `sky_in_front_of_map` | a sky hill stands between the player and another part of the map. The game draws the map over the sky room, so that part shows through the hill. Right under the rim a bank cannot be avoided: listed as *low* with `continues_the_edge` | how much too high |
| `outside_room` | the sky room is not closed, `scale` is unusable, `angles` are set (Source ignores them), or a sky prop lies outside | - |

The sky ground may be up to 16 units above the edge or 32 below it: it is usually laid a little lower on purpose, and
the edge of the map hides that.

**Severity.** *High* and *medium* findings can probably be seen from the map's ground; *low* ones probably not. This
is an estimate: it looks from about 120 places at eye height and lets only terrain hide things. Buildings, props and
places a player cannot reach are not considered.

A map without any sky ground gets one finding that says it may be on purpose (cliffs, open water, a city).

## Repairs

Every repair can be previewed and is one undo step. All but `extend_map_water` change only the sky room.

| Repair | What it does |
| --- | --- |
| `all` | every repair below in a suitable order, again until nothing changes |
| `offset_ground`, `offset_camera` | removes a constant height error by moving the sky room's contents, or only the sky_camera |
| `fill_holes` | new sky tiles in holes and gaps, copied from the tile next to them (material, power, lightmap scale) and laid between their neighbours; they go into the visgroup *Sky alignment* |
| `match_water` | brings the sky water that carries on a river to the river's height, closes gaps in it, lowers bed and banks with it so that the shoreline stays as it was, lays a bed under new pieces, digs out low ground that crosses it. Where a hill closes the valley, the river ends behind the hill |
| `match_edge` | raises or lowers sky displacements to the map's edge, fades the change out, smooths cliffs near the map (`keep_cliffs` leaves them) and lowers what comes up through the map; props move with their ground. River beds stay under their water. Hills in front of another part of the map come down below the line of sight. Where the map paints steep ground differently (rock on a cliff), the blend follows the new slope |
| `remove_inside_props` | deletes the sky props inside the map's outline |
| `drop_props` | puts floating and sunk sky props on the sky ground, by their real shape. A cluster of trees on a slope goes down until its lowest tree stands; the uphill part goes into the hill. Nothing is put into a river, across the rim of the map or onto a cliff: it goes to the nearest dry, flatter ground beside it, or stays and is listed |
| `plant_props` | plants the new tiles in the visgroup *Sky alignment* with copies of the `prop_static` around them, as dense as there. Only on request: `all` does it with `plant` |
| `extend_map_water` | copies the last water brushes of the map to its edge, where its river stops short and the bed lies under the water. **This adds brushes to the playable map**, so it is never part of `all` and only runs when it is asked for by name |

What cannot be repaired for certain is left alone and listed with the reason: sky ground made of brushes or models,
objects inside instances (edit the instance file), models that cannot be read, holes between tiles of different powers.

## Where to find it

- [Check for problems](check-problems.md) shows one row per kind with the number of places and the worst of them. Kinds
  with only low findings are left out. The row *3D skybox alignment* in
  [Checks and automation](checks-automation.md) turns it off or sets when it runs.
- MCP: `sky_alignment` (report) and `sky_alignment_fix` (repairs; a preview unless `apply` is true).

## Limits

- A slot that is already cut into a sky hill is found, but not closed: undo the edit that cut it, or raise the tiles
  by hand.
- Textures are not projected anew: on steep sky ground they stay stretched.
- What a player can see is judged from places on foot (from the player starts, up slopes of 45 degrees). Ladders,
  lifts, vehicles and clip brushes are not known.
- Hidden objects are left out, like in a compile.
- Whether materials, blends, fog and light match across the seam is not judged. Look at it in the
  [3D skybox preview](sky-cameras.md) and in the game.
- The water of a river is recognised by its material. Only straight sheets (box brushes) are continued.
