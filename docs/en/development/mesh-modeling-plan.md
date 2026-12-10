[Documentation](../README.md) > Development > Mesh modeling plan

# Mesh modeling plan (Source 2 Hammer style editing on Source 1 brushes)

Source 2 Hammer edits meshes directly: you select faces, edges or vertices and extrude, bevel, inset, cut loops, bridge and knife them. A Source 1 map still has to be made of **convex brushes** (or static props), so every operation in Hammer Pro must end as one of:

1. **Convex brushes**: the operation changes or adds brushes that are each convex (cut by planes, hull of points, prisms).
2. **A set of convex brushes**: a non-convex result split into convex pieces (the extrude / carve tool already decomposes concave outlines).
3. **A static prop** through the existing [Propper](../features/propper.md) pipeline, when the result is a free-form mesh that brushes cannot express well (smooth subdivided shapes, organic knife cuts).

This page lists what Hammer Pro already covers, what is missing, and how each missing operation maps to convex output.

## Survey: what Hammer Pro already has

| Source 2 Hammer operation | Hammer Pro | Where | Output |
|---|---|---|---|
| Select vertices / edges / faces | Yes | Selection tool **Pick: Edge / Face**, vertex tool, texture tool face selection | n/a |
| Edge loop / edge ring selection | Yes | Vertex tool `Alt+click` / `Ctrl+Alt+click`, across several brushes | n/a |
| Move vertices / edges, keep convex | Yes | [Vertex tool](../features/vertex-tool.md): a move that breaks convexity is refused | one brush |
| Split face (connect two vertices) | Yes | Vertex tool `Ctrl+F` | one brush (two faces) |
| Weld / merge vertices, scale vertices | Yes | Vertex tool welding commands | one brush |
| Face extrude along normal (new brush per face, side walls between neighbours) | Yes | Interactive extrude `E`, **Extrude along normal** `Alt+Shift+E`, MCP `extrude_faces` | convex prisms, merged when convex |
| Face extrude growing the brush | Yes | Same, **Extrude grows the brush** | grown brush when convex, else new brush |
| Carve / extrude a drawn outline on a face (closest to Source 2 knife + extrude) | Yes | [Extrude / carve tool](../features/extrude-tool.md) `Shift+I` | concave outline split into convex pieces |
| Inset (single, region, individual), with depth | Yes | **Inset face...**, interactive `I`, MCP `inset_face` | frame of convex quads + inner block |
| Bevel edges (round, chamfer, inverse cove / fill) | Yes | [Bevel tool](../features/bevel-tool.md) `Shift+J`, MCP `bevel_edges` | convex brushes |
| Bridge two edges | Yes | **Bridge two edges** `Ctrl+Alt+B` | one convex slab |
| Slice by evenly spaced planes | Yes | [Slice tool](../features/slice-tool.md) `Shift+Y` | convex pieces |
| Clip by a plane | Yes | [Clip tool](../features/clip-tool.md) | convex pieces |
| Merge into one convex solid / union / intersect / carve | Yes | [Brush operations](../features/brush-operations.md) | convex brushes |
| Hollow | Yes | **Make hollow** | convex walls |
| Multi-brush editing | Yes | Vertex tool, extrude, inset, bevel and slice all work on several brushes in one undo step | convex brushes |
| Mesh to prop | Yes | Propper (brushes to model), Unpropper (model back to brushes) | static prop |
| **Bridge two faces** | **Added in this phase** | **Bridge two faces**, MCP `bridge_faces` | one convex brush (hull) |
| **Insert edge loop (loop cut)** | **Added in phase 1, interactive in phase 2** | [Edge loop tool](../features/mesh-tools.md) `Alt+Shift+R`, **Insert edge loop**, MCP `insert_edge_loop` | convex pieces |
| Knife (cut line on a face) | **Added in phase 2** | [Knife tool](../features/mesh-tools.md#knife-tool-altshiftk) `Alt+Shift+K` | convex pieces |
| Face "pull" that keeps the brush convex by re-planing neighbours | Partial | Vertex tool refuses non-convex moves instead of fixing them | see below |
| Extend face to plane | **Added in phase 2** | **Extend face to plane** (two selected faces) | one convex brush |
| Fill hole / cap | Not meaningful on closed brushes | | see below |
| Subdivide / smooth (Catmull-Clark) | Missing (displacements have their own) | | prop only |
| Edge slide | Partial | Vertex tool slides edge loops | one brush |
| Merge faces / dissolve edge | Partial | Coplanar faces merge on their own; no explicit dissolve | one brush |
| Flip normals | Not meaningful | Brush faces always point outward | n/a |

## Gap list and convex mapping

### 1. Bridge two faces (done, phase 1)

Two faces that look at each other (each one in front of the other plane) are joined by **one brush: the convex hull of both outlines**. A hull of points is always convex, so the result always compiles. Source 2 Hammer's bridge makes only the side quads between the two loops and deletes the two faces; with brushes the volume itself is the bridge, and the two original faces stay (they are now hidden against the bridge, use **Nodraw on hidden faces**).

Limits: faces with different vertex counts or twisted outlines give the hull, not a lofted twisted tube. A lofted tube would need one convex brush per side quad, which is phase 2.

### 2. Insert edge loop (done, phase 1)

Pick an edge (Selection tool **Pick: Edge**); its **edge ring** is found with the existing loop/ring code (across brushes that share edges). Every brush of the ring is cut by `cuts` planes evenly spaced along its ring edges. The plane normal is the average direction of the ring edges, through the average of the points at the same fraction on each edge. Cutting a convex brush by a plane gives two convex brushes, so the result is always valid, and the faces keep their textures (the cut faces are interior faces between the pieces).

Difference from Source 2: the loop is a real cut between brushes, not extra vertices on one mesh. On a brush whose ring edges are not coplanar at the same fraction (a twisted ring), the plane is a best fit, so the loop is flat. Interactive placement (slide the loop with the mouse, wheel for the count) is phase 2; the action inserts one loop in the middle, MCP takes `cuts`.

### 3. Knife on a face

A knife line across one face: cut the brush by the plane that contains the line and is perpendicular to the face (the clip tool with two points on a face already does this). A knife line across several faces of one brush (polyline): one plane per segment, only valid while each segment's plane cuts the brush in a way that keeps the pieces convex; general polylines give concave regions, decomposed with the extrude/carve tool's convex decomposition. **Mapping**: planes cut (convex pieces); a face-only knife (new edge without splitting the volume) cannot exist on a Source 1 brush because a face is one plane; it is the vertex tool's **Split face** when the new faces are then moved.

### 4. Face pull that keeps the brush convex

Source 2 lets a face move freely; Hammer Pro's vertex tool refuses non-convex results. Plan: when a face moves along its normal past the point where a neighbour face would turn concave, rebuild the brush as the **intersection of the moved face's half-space and the other planes** (plane-based editing, always convex), instead of moving vertices. Outward pulls beyond the neighbour planes become an extrude (new prism brush, already implemented).

### 5. Extend / fill hole / cap

Bridging an open boundary has no meaning on closed brushes. The useful Source 1 equivalent is "extend face to plane": push a face until it meets a picked plane (another brush's face), a plane intersection that stays convex. Phase 2.

### 6. Subdivide / smooth, free-form sculpting

No convex-brush mapping: route through Propper (brushes to model with collision from the original convex pieces) or displacements for terrain-like surfaces.

### 7. Multi-brush selection editing

Covered: vertex, extrude, inset, bevel, slice and the new loop insert all take several brushes in one undo step. Missing piece: a single "mesh mode" that hides brush boundaries between coplanar touching brushes so a face selection spans them; the region inset already does this for insets.

## Hammer Pro vs Hammer / Hammer++

- Hammer has none of these mesh operations (only vertex edit and clip). Hammer++ adds vertex tool improvements, a polygon tool and some face tools, but no edge loop insert, bridge, inset or bevel.
- Hammer Pro already has extrude along normal, inset (region and individual), bevel (including inverse), bridge edges, slice and outline carve, all with convex output.
- Phase 1 adds bridge two faces and insert edge loop.

## Phase 2 (done)

Interactive edge loop tool (`Alt+Shift+R`, mouse slides the loop, wheel sets the count, `Document::insert_edge_loops_at`), knife tool (`Alt+Shift+K`, `Document::knife_cut`) and extend face to plane (`Document::extend_face_to_plane`). See [Edge loop and knife tools](../features/mesh-tools.md).

## Next phase suggestions

1. Interactive loop insert: hover an edge to preview the ring, mouse slides the loop, wheel sets the count (reuse the bevel tool's live preview).
2. Knife tool: polyline on faces, planes per segment, convex decomposition for concave regions.
3. Plane-based face pull (item 4).
4. Lofted bridge (one convex brush per side quad) for faces of different shape, with an optional twist.
5. Extend face to plane.
6. "Mesh mode" selection that treats touching coplanar brushes as one surface for every face operation.