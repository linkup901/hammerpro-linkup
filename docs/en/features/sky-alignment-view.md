[Documentation](../README.md) > Features > Sky alignment on screen

# Sky alignment on screen

What the check finds and how the repairs work: [3D skybox alignment](sky-alignment.md). This page is about seeing it.

Does the 3D skybox continue the map? A sky ground that is too high, missing sky tiles and trees that float above
the sky ground are easy to see in the game and hard to see in the editor, because the sky room is 16 times smaller
and stands somewhere else. These views put both in one place.

## 3D skybox in place

**View > 3D skybox in place (around the map)** (action `toggle_sky_in_place`) draws the 3D skybox at its real size
where the player sees it, as real geometry: the map hides it and it hides the map. Fly to the seam and look at it
from any side, also from above and below. The sky part has a blue tint so that you can tell it from the map;
opacity and tint are in the Sky alignment window. Below full opacity the sky is drawn as a dot pattern.

- A click takes what is in front. On a sky object it selects the **real** object in the sky room, so its handles
  and its properties are those of the small one. Tools other than Select work on the map only.
- Where the sky ground lies under the map it is hidden by the map. That is how it must be: sky ground higher than
  the map there makes the compiler bake the map black.
- It is the same picture as in the game from every eye point, with one difference: the game always draws the map over
  the sky, also where sky ground stands in front of the map. To judge how the seam will look, use **As in the game**;
  to find out why, use the sky in place.
- The player view (F6), water reflections and cubemaps keep the game's own look.
- The view draws at least 262144 units far while this is on.

## The window

**Map > Lighting > Sky alignment...** (action `sky_alignment`, MCP `show_sky_alignment`). The first line says in one
sentence what is wrong. Below it:

| Control | What it does |
|---|---|
| **Refresh** | Checks again now. |
| **Keep checking while I edit** | Checks again half a second after each change, in the background. |
| **Allowed step** | A height difference up to this many world units counts as seamless. |
| **As in the game** | The 3D views as a player sees them, to judge the seam: no tool brushes, helpers or marks, the 3D skybox behind the world, the fog of the map and of the `sky_camera`. |
| **Repair everything...** | Runs every repair and shows the result, to compare with **Before**. Nothing is kept until **Apply**. **Plant new ground** also covers new sky ground with copies of the trees around it; **Plant it now...** does that for tiles added earlier. |
| **Extend the map's river...** | Only on a finding that says the map's own river stops short of the edge. Adds water brushes to the **playable map**, not to the sky room; preview first, never part of **Repair everything**. |
| **3D skybox in place**, **Opacity**, **Blue tint** | The view above. |
| **Keep the marks when this window is closed** | The same switch as **View > Show / hide > Sky alignment marks**. |
| **Walk the edge** | Steps the camera round the map's edge at player height, looking out; play goes on by itself. |
| **Previous**, **Next** | The findings, one after the other. |
| **Close-up** | Flies close to the finding with the 3D skybox in place. |

The findings are grouped by kind, the worst first. Three dots: clearly visible to the player; one dot: hard to see.
A click stands you at the edge of the map at player height, looking at the spot. **Select** selects the objects in
the sky room. The buttons beside a kind repair it: they show what would change first (green lines). **Before** / **With the fix**
then shows the same view without and with the repair; nothing is kept until **Apply** (one undo step), and Cancel or
closing the window puts the map back exactly as it was. If you edit the map while the fix is shown, the fix stays as
an undo step of its own.

## The marks

They are on while the window is open. Each colour also has a shape or a number.

| Mark | Meaning |
|---|---|
| Green line | The sky fits here. |
| Yellow line, short bar | A small step (up to four times the allowed step). |
| Orange-red line, bar, number | A big step: `▲ +210` the sky ground is 210 units too high, `▼ -96` too low. |
| Pink dashes, crosses, hatching | No sky ground here. |
| Orange triangle up, line to the ground | A sky prop floats, with its height. |
| Blue triangle down | A sky prop is sunk. |
| Pink box | A sky prop stands inside the map, in water, across the rim or on a cliff. |
| Orange-red cross | A steep sky cliff, or an open join between sky tiles. |
| Pink cross | Sky shows below the horizon here. |
| Blue box | A river breaks off or changes height here. |
| Thin grey line | A wall closes the map here; not compared. |

They are drawn in the 3D and the Top view, and never in the player view.

## Settings

Table `sky_align`: `in_place`, `in_place_opacity`, `in_place_tint`, `overlay`, `tolerance`, `live`, `walk_seconds`, `plant`.

## For AI tools and scripts

`show_sky_alignment` opens the window, sets the marks and the sky in place, and flies to finding N or stop N of the
walk; `screenshot_view` then shows the same picture (marks included, numbers not) and `screenshot_window` the numbers
too. In a script file: `sky_align check`, `sky_align finding N`, `sky_align closeup N`, `sky_align edge N`.

## Related pages

- [Lighting audit](lighting-audit.md)
- [MCP server](../reference/mcp-server.md)

---
[Back to the documentation index](../README.md)
