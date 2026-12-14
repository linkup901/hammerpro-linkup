# Deform mode (bend, taper and scale a prop)

Deform mode bends, tapers and scales one prop without touching its model file. The editor shows the result at once, and a background bake turns it into a real static model that the game loads.

Open it with **Tools > Props > Deform mode...** (action `deform_mode`). For handles in the views, use the **Deform** tool: its button in the tool palette next to Measure, or **Deform handles** in the command palette (action `tool_deform`).

## What it does

- **Scale per axis** (X, Y, Z of the model), then **taper** (the cross section grows or shrinks linearly over the range), then **bend** (the range is laid on a circular arc of the chosen angle). They are applied in that order, in the model's own axes, around a pivot that defaults to the middle of the model, at its bottom on Z, so scaling Z keeps the prop on the ground.
- **Axis** is the length of the prop (default its longest side). **Bend toward** is the side it bends to (default its thinnest side).
- **Range from / to** give the part that bends, as fractions of the model length along the axis. The parts outside the range stay straight and rigid: the end beyond the range carries on along the arc's end tangent, like a pipe bent in its middle.
- Normals follow the surface (inverse-transpose of the deform's Jacobian), so hard edges and smoothing stay as the modeller made them.

## Handles

With the Deform tool and one prop selected, every view shows the bent neutral line of the prop and three handles: two round ones for the start and end of the range (drag along the axis) and a square one for the bend (drag across; 0.5 degree per pixel, `Shift` snaps to 15 degrees). The drag previews live; releasing it stores the deform (one undo step) and starts the bake. `Escape` cancels a drag.

## Live preview

The prop is drawn from a sliced copy of its model, deformed by the vertex shader. The slices are made once per cut layout; dragging a slider or a handle only changes a few numbers sent to the GPU, until the number of cuts changes. Picking, the selection box, the 2D views and culling use the same math on the CPU. The math is written once in Rust and once in WGSL; a test runs both on thousands of random points and compares them.

## Cuts and the triangle budget

A model does not bend smoothly by itself: Deform mode adds cuts across the axis, only inside the range.

- **Tolerance** (default 7.5 degrees): the most bend per segment. A 90 degree bend makes 12 segments.
- **Chord error** (default 0.25 units): segments are added when a segment's chord would leave the arc by more than this at the outer radius.
- A cut close to one of the model's own edge loops snaps onto it (no slivers, the modeller's loops are reused).
- Every triangle crossing a cut is split along the whole cut, and the cut point of an edge is computed once and shared by the faces on both sides of a seam, so no cracks appear. UVs, normals and materials are interpolated per corner: seams and hard edges carry straight through the cut.
- **Budget**: the panel shows the triangles before and after. When the sliced model would pass the budget (10000 triangles, or twice the model when that is more; never more than studiomdl's 65536), the tolerance is raised and the panel shows a warning with the tolerance actually used.

## Bake and swap

When you release a slider or a handle, the deform is stored on the prop (one undo step) and a bake starts in the background:

1. the original model is read (mdl, vvd, vtx, phy, like Combine props), sliced and deformed in its own space,
2. the collision is cut into the same segments: each convex piece is cut per segment, deformed and wrapped in a new convex hull. When that makes more than 20 pieces (`$maxconvexpieces`), neighbouring segments of the same piece share a hull,
3. the model is written as SMD and QC and compiled with the model compiler (Settings > Compile > Model compiler, else the studiomdl of the engine the active mod profile runs on), no console window,
4. it is exported to `models/cseet_deform/<original>_<hash>.mdl` in the game folder (the hash covers the original model and the deform, so the same deform gives the same file),
5. the prop is swapped to the baked model, its own undo step.

The panel and the status bar show the progress. Changing the deform again cancels the running bake and starts a new one. The original model stays in `cseet_deform_model`, so the deform can always be edited again: editing puts the original model back (preview) and bakes again. **Clear deform** puts the original model back and removes the keys.

The keyvalues on the prop are `cseet_deform` (the parameters), `cseet_deform_model` (the original model) and `cseet_deform_baked` (the hash of the bake in use). The game ignores them.

## Limits

- Single-bone (static) models only. Animated or multi-bone models are refused with a message.
- The baked model is always `$staticprop`; a non-static original gets a warning.
- Body groups other than the prop's own are not baked; LODs are dropped.
- Twist, spline-follow, V-HACD collision and the simplification of straight parts are not part of this stage.

## Round-trip gate

`deform_roundtrip` reads a prop's model, writes it back undeformed and compiles it, then compares the compiled model with the original: vertex and triangle counts and bounds. Use it once per model family before trusting bakes.

## MCP

`set_deform` (bend, bend_axis, axis, range or lo/hi, taper, scale, center, tolerance, sagitta, preview_only, bake, destination), `get_deform` (stored deform, preview cuts and triangles, plan, bake status), `clear_deform`, `bake_deform`, `deform_roundtrip`, `show_deform`. The Deform tool's state is in `get_tool_options`.
