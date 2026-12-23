# Smart Seamless

Smart Seamless does two jobs on terrain:

- **Sewing** finds displacement joins that are meant to meet but that the compiler (vbsp) will not link, and fixes them.
- **Tiling** breaks up visible texture repetition on hillsides and roads. It uses stock shaders only.

Open it from **Map > Smart Seamless...**. Everything it does is one undo step. Changed and new brushes can go into a visgroup (default "Smart Seamless").

## How vbsp decides neighbours

vbsp links two displacements only when their **base** edges share corners. It compares base corners per axis at 0.01 units and ignores the displaced surface. A linked pair gets smoothed lighting normals and no T-vertices across the seam. The survey sorts every join into a class:

| Class | Meaning | Linked? |
| --- | --- | --- |
| full / mixed_power | same two end corners, same or different power | yes |
| t_half | one edge is exactly half of the other (corner to midpoint) | yes |
| t_uneven | one edge lies inside another but not as a half (1:3, 1:4, off the midpoint) | no |
| partial | the edges overlap on one line without shared end corners (3 against 2 ...) | no |
| near_miss | the base edges miss by less than 1 unit | no |
| offset | parallel but apart: a gap, an overlap or a height step between the bases | no |
| rotated | not parallel | no |
| stacked | two sheets on the same side of the edge | - |

A join is **meant to meet** when its displaced edges are within 2 cells of each other. An **open** join is a linked join whose displaced edges are apart (a crack). Holes are 3- or 4-sided loops of edges that have no partner.

Geometry is always rebuilt from the brush **planes**, never from `vertices_plus`. A script that moved planes without rewriting `vertices_plus` leaves a stale copy, and the compiler and Hammer both use the planes. Smart sew rewrites stale `vertices_plus` from the planes.

## Live check

`disp_unlinked_join` (warning) lists each cluster of joins that are meant to meet but are not linked, and each open crack. **Fix** runs the smart sew on those solids only. **Fix all** leaves it out, because it changes geometry.

## Sewing

**Survey** counts joins without changing anything. **Smart sew** plans every stage on a copy of the displacement brushes. After each stage it re-parses the brushes, and it undoes the stage if it left stacked sheets or empty cells (triangles with two equal vertices). It then applies everything as one undo step.

Smart sew does not replace **Sew** of the [displacement tool](displacement-tool.md#sew-invert-alpha-and-nodraw-under-displacements) (MCP `sew_displacements`). That one stays the quick local tool for selected displacements whose edges already line up; Smart sew is for the joins it cannot close, and its last stage includes the same plain sew.

1. **Snap base corners.** Corners of joins whose surfaces already meet are merged. A field whose bases all face one axis goes onto one axial plane, because tilted planes are clipped inexactly by vbsp and then miss its 0.01 match. The displacement vectors are rewritten so the visible surface stays where it is. Plane, `vertices_plus` and `startposition` are kept consistent, and the brushes stay convex prisms. Any planned snap that would break an existing link is dropped. A snap that would raise or lower bases by more than **Ask above** (64 units by default) is not done without your answer: Smart Seamless shows how far the bases would move, and you choose **Allow**, **Sew without them** or **Cancel**.
2. **Re-patch.** On a straight strip, N patches are replaced by M so that every contact links (3 into 2, 4 into 3, a row of four against one long edge). Alternatively, a patch is split losslessly into four quadrants, cascading to coarse neighbours when needed. Each layout is checked with the survey itself before use, the fewest patches win, and the 2048 displacement limit is respected. Position, alpha and triangle tags are resampled from the old surface. Material, texture axes and lightmap scale come from the nearest old patch.
3. **Fill holes.** Four coplanar corners get one Coons patch. A 3-sided gap gets three quads through its centroid. A twisted 4-sided gap gets two triangles, which make six quads. A filler cannot tell whether a hole is deliberate, so check the result, or turn **Fill holes** off.
4. **Sew.**
   - **Plain** is the midpoint sew, used when the prediction is clean.
   - **Distributed** spreads the move over 2 to 6 rows (**Rows**) when a plain sew would spike, stretch, fold or steepen walkable ground. Interior vertices only move along the base normal.
   - **T-stitch** puts the fine in-between vertices of mixed and half-T joins on the coarse chord (vbsp does that anyway).
   - **Hold** keeps the selected solids still (**Hold the selection**).
   - Joins more than 6 cells apart are a ledge. They are flagged **unsewable**, and the report suggests how to hide them.

**Only the selection** limits the work to the joins of the selected solids. The flagged list shows each join that is left for you. Hover it for a suggestion, or use **Go to**.

## Tiling

Every fix is limited to the selection when **Only the selected faces** is on.

- **Variant tiling.** It uses your **variant table**, with one line per material:
  `material => variant, variant; size=1024x1024; band=16; mid; blend=blend_material`.
  The variants must share `band` texels at every border, so a switch on a tile line does not show. Displacements and brush faces whose edges all lie on tile lines get a variant. The choice is seeded, and a neighbour's version is avoided. With `blend=`, displacements become that WorldVertexTransition material instead. Their alpha comes from world noise kept between 35% and 65%, so the two versions mix at about tile size. This works without tile alignment, and the alpha matches on sewn vertices. No materials ship with Hammer Pro: make your own variants.
- **Road solver.** Faces whose material holds a **road word** (default ASPHALT, TARMAC, ROAD) and that face up are linked into chains along the route. Each face gets a rigid in-plane projection, with V along the centreline from the entry join to the exit join, so V is continuous through every join and bend. With variants in the table, variant changes are placed on anchors where V is a whole number of tiles: the V scale of a run stretches by at most 8%, and a seeded bag never repeats a variant twice in a row. Only `material`, `uaxis` and `vaxis` change. Faces longer than 1.5 tiles are reported as split candidates.
- **Overlays.** These are seeded `info_overlay`s on roads and slopes, of the **overlay types** you list:
  `name | road or ground | materials | size=MIN-MAX | aspect=MIN-MAX | align=along/across/fall/free | dist=N | slope=MIN-MAX | share=N | order=N`.
  Density follows low-frequency noise, so the overlays cluster instead of forming a new pattern. They respect the 512-overlay budget: **Budget share** sets how much of what is left one pass may spend. Each overlay stays on at most 6 faces, keeps the minimum distance for its type, and lies along the road or the fall line.

### Visible terrain tiling

The `terrain_tiling` check's **Fix** is a chooser offering **Variant tiling**, **Road solver**, **Overlays** or **Quick: rotate and offset** (the earlier fix). The chooser is applied to the faces of that problem.

A custom terrain shader (macro variation computed in the shader) is not part of Smart Seamless. A shader add-on can offer it as one more option of this chooser.

## MCP

| Tool | Use |
| --- | --- |
| `seamless_survey` | the join survey (counts, linkable, unlinked, open, holes, flagged joins) |
| `smart_sew` | every stage as an option (`snap`, `repatch`, `filler`, `sew`, `hold`, `only`, `band_max`, `max_base_move`, `allow_large_base_moves`), with `dry_run` |
| `sew_displacements` | not part of Smart Seamless: the plain Sew on the given displacements, for edges that already line up (see the [displacement tool](displacement-tool.md)) |
| `seamless_tiling` | `fix` variants / roads / overlays / quick on the map, faces or solids, with `dry_run` |
| `fix_terrain_tiling` | the chooser for one `terrain_tiling` problem, with `dry_run` |
| `seamless_settings` | reads or sets the options, the variant table, overlay types, road words, share and seed |
