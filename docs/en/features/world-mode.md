# Black Stasis World Mode

Open **Map information → Transitions** on a saved VMF. Click **Scan campaign** to read the active map, the game's map order, explicit pairs, confirmed suggestions and any destinations reached through `trigger_changelevel` entities. A scan runs in the background. The active document includes unsaved changes. Other maps use their saved VMFs, including maps open in other tabs.

For a campaign spread across folders, expand **Campaign files** and paste one absolute local VMF path per line. Explicit paths take precedence over siblings of the active file. Include only one source per map name. The active map must match the open document. This list is temporary. Scan again after changing the paths or saving edits in another document. Up to 128 distinct maps are supported.

## Read the graph

The starting point is the first map in the game configuration's map order, or the active map if no order is set. Each usable transition aligns matching `info_landmark` positions. To place a point in the shared frame, add its map's displayed offset to its local coordinates. For example, an exit at X=100 aligned with an entrance at X=20 places the next map 80 units farther along X.

Expand **Aligned map origins** to see an XY overview. Select a dot to filter the list. Repeated clicks cycle through overlapping dots. Clear the filter using the map name above the list. Each exit row shows the trigger ID, destination and landmark. Use the warning filter to inspect missing files, duplicate landmarks, angle mismatches, missing return links and conflicting routes. A one-way exit can be intentional. The graph follows declared links and does not simulate game conditions.

A disconnected map has no aligned route from the start. In a cycle or branch with inconsistent positions, the first shortest aligned path wins. The graph flags other routes that disagree by over one unit. Unreadable files remain visible.

## Edit one exit safely

1. Confirm the pair using the existing mod map order controls. Scan the campaign again.
2. Select a linked exit in the active map. Enter the destination map name and a landmark present exactly once in both maps.
3. Choose **Validate and retarget**. The editor rereads the destination, checks landmark angles, and changes both keys on the active trigger as a single undo step. No sibling is changed. Save the active document normally when ready.

## MCP

`world_graph` accepts optional `start`, `include` (extra map names) and `files` (explicit paths). Each edge includes its trigger, confirmation status, offset and issues. Nodes include source path, map order, landmarks, shortest valid hop count and world offset. Null hops mean no aligned route.

```json
{"start":"hill01","files":["C:/campaign/forest/hill01.vmf","C:/campaign/mill/hill02.vmf"]}
```

Use `map_order` to confirm pairs. Call `world_retarget` with the active trigger ID, destination map, landmark and the same paths. Review the proposed values before setting `apply` to true. Refresh the graph after applying. The tool never saves a VMF.

```json
{"id":42,"map":"hill02","landmark":"mill_gate","files":["C:/campaign/mill/hill02.vmf"],"apply":false}
```

## Copy geometry and entities across live maps

Use **Copy selection across open maps** in the Transitions tab. Select source brushes and point entities, enter one landmark name shared by every destination, check the open destination tabs and preview the offsets. Confirm pairs in map order first. Copy uses each live landmark position, including unsaved edits, and preserves the source selection. Exclude transition triggers and landmarks themselves.

Use `list_tabs` for current IDs. With the source active, call `world_stamp` using `{"tabs":[2,3],"landmark":"mill_gate"}`. Add `"apply":true` to commit. Each destination receives a normal paste using its own landmark minus the source landmark. The destination selection becomes the new objects. No file is saved.

`world_stamp_undo` with `{}` reverses the most recent copy across all affected tabs. It refuses to undo anything if one recipient closed or has another edit on top. Normal undo still works within each tab. Collaboration sessions are excluded. Copying is additive and uses the editor's existing name handling. Review references and overlaps before saving. There is no continuous geometry synchronization or simulation of scripted level changes.
