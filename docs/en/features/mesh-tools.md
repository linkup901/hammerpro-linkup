[Documentation](../README.md) > Features > Edge loop and knife tools | [Français](../../fr/features/mesh-tools.md) | [Русский](../../ru/features/mesh-tools.md)

# Edge loop and knife tools

Two Source 2 Hammer style mesh tools that always leave valid convex brushes, plus **Extend face to plane**. See the [mesh modeling plan](../development/mesh-modeling-plan.md) for how each one maps to convex brushes.

## Edge loop tool (`Alt+Shift+R`)

**Tools > Vertices and edges > Edge loop tool**, the tool strip (square with a cut line, after the bevel tool) or `Shift+R`.

1. Hover an edge in any view (3D: the visible edge under the cursor; 2D: edges seen as lines, selected brushes first). Its **edge ring** is highlighted in yellow, across every brush that shares it, and the cut outline of each loop is drawn in green inside every brush it crosses.
2. Move the mouse **along the edge** to slide the loop. The position snaps to the grid along the edge; hold `Alt` for a free position and `Shift` to centre the loops. The label next to the cursor shows the number of loops and the position in percent.
3. Turn the **mouse wheel** over the edge to change the number of loops (1 to 32). Several loops keep an even spacing around the position, squeezed when they would leave the edge. Away from an edge the wheel zooms as usual.
4. Click (or `Enter`) to insert. Every brush of the ring is cut by planes through the ring: each piece is convex and keeps its textures. One undo step (**Insert edge loop**); the pieces are selected.

Options bar: **Loops** and **Evenly spaced** (loops always evenly spaced along the ring, ignoring the mouse position). Scripts: tool options `cuts` and `even`.

## Knife tool (`Alt+Shift+K`)

**Tools > Vertices and edges > Knife tool**, the tool strip (blade icon) or `Alt+Shift+K`.

1. Click on a brush face: the face is picked and the first point is placed.
2. Click more points. They stay on the plane of that face and snap to the face's **corners** (green marker), its **edges**, or the **grid**; hold `Alt` for a free point. The label shows the point count and the snap.
3. While you draw, the views show the cut each segment will make (green outlines).
4. `Enter`, a double click or **Cut** in the options bar cuts. `Backspace` or a right click removes the last point, `Escape` clears the line.

Each segment becomes a plane through the segment, perpendicular to the face. A segment cuts only the pieces it passes over, so a bent line (an L, a zigzag) gives several convex pieces instead of one concave cut. With **Cut all selected brushes** the line also cuts every selected brush under it (seen along the face normal). One undo step (**Knife**); the pieces are selected.

## Extend face to plane

**Tools > Face operations > Extend face to plane**, with exactly two faces selected (Face selection or texture tool). The first face is moved onto the plane of the second: the brush is extended (or trimmed) and stays the intersection of its planes, so it is always convex; sides left without a face are removed. Refused when the target plane is edge-on to the face, or when the face would vanish. One undo step.

## Differences from Hammer, Hammer++ and Source 2 Hammer

- Hammer and Hammer++ have no loop cut or knife; the closest is the clip tool (one plane) and Hammer++'s vertex editing.
- Source 2 Hammer adds edges to one mesh without splitting it. A Source 1 brush face is one plane, so here a loop or knife line is a real cut between convex brushes, and a knife plane runs through the whole piece the segment crosses (not only under the segment).
- Source 2's knife can cut across several faces of a mesh in one stroke; this knife draws on one face and cuts through the depth of the brush.