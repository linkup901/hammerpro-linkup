# Review and approvals

Automatic fixes and AI edits can wait for a human decision instead of changing the map at once.

## Turning it on

Settings > Checks and automation > Review > **Stage automatic fixes for review** (off by default). It can be set
for all maps or for the open map only. From MCP: `set_review_settings { "enabled": true }` or
`set_automation { "id": "stage_for_review", "key": "enabled", "value": "on" }`.

While it is on, these become **proposals** instead of edits:

- Smart ground (the suggestion, Drop to ground, the `smart_ground` / `drop_to_ground` tools)
- Smart Seamless (Smart sew, seamless tiling, terrain tiling fixes)
- Auto nodraw (the nodraw prompt, `apply_nodraw`)
- the model fixer and edict optimizer (`model_fix_apply`, Problems > Fix for model and edict problems)
- Repair ids (duplicate id problems)
- lighting fixes (`audit_lights`, `light_consistency`, `suggest_lightmap_scales`, `glow_sprites`)
- other Problems > Fix / Fix all fixes
- AI map edits while the AI permission mode is **Ask** (Settings > Privacy and network): the edit runs staged and
  waits in the Review panel instead of asking before it runs. Saving, opening, undo and the review tools are never staged.

Any map-editing MCP tool can also be staged on demand with `stage_tool_call { "tool": ..., "arguments": {...} }`.

## The Review panel

Map > **Review and approvals** lists the proposals of the open map. Each one shows:

- its title, source and tool, and counts (changes added, removed, changed);
- an **evidence** picture of the 3D view, framed on what it changes with its ghost drawn (also saved as
  `review/<map>/proposal_<id>.png` in the Hammer Pro cache folder);
- **Preview**: selects the objects it changes and draws them in the views, orange before and green after;
- the list of changes, each with a tick box and, on hover, what changed (keys, geometry, materials, alignment...);
- **Approve** (or **Approve N ticked**): applies the ticked changes as **one undo step**; the changed objects go into
  the visgroup `Approved: <source>`. Changes not ticked are rejected. A change whose object was edited after the
  proposal was made is left out and reported;
- **Reject**: drops the proposal; the map is not changed;
- an optional note kept with the decision.

**History of this map** lists the decisions (approved, partial, rejected, dropped), kept in the map's sidecar.

## MCP

| Tool | What it does |
|---|---|
| `list_proposals` | Proposals of the open map and whether staging is on |
| `get_proposal` | Every change of a proposal, its bounds and the evidence picture |
| `preview_proposal` | Select its objects and draw its ghost |
| `set_proposal_items` | Tick or untick changes for a partial approval |
| `approve_proposal` | Approve all, the ticked or the given changes (`force` for edited objects) |
| `reject_proposal` | Reject |
| `review_history` | Decisions of the map |
| `stage_tool_call` | Run any map edit staged |
| `set_review_settings` | Turn staging on or off |

Proposals are kept while Hammer Pro runs; the decision history is kept with the map.