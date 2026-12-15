# Deform mode (bend, twist, taper and scale a prop)

Deform mode bends, twists, tapers and scales one prop without touching its model file. The editor shows the result at once, and a background bake turns it into a real static model that the game loads.

Open it with **Tools > Props > Deform mode...** (action `deform_mode`). For handles in the views, use the **Deform** tool: its button in the tool palette next to Measure, or **Deform handles** in the command palette (action `tool_deform`).

## What it does

- **Scale per axis** (X, Y, Z of the model), then **taper** (the cross section grows or shrinks linearly over the range), then **twist** (the cross section turns about the axis, spread evenly over the range), then **bend** (the range is laid on a circular arc of the chosen angle). They are applied in that order, in the model's own axes, around a pivot that defaults to the middle of the model, at its bottom on Z, so scaling Z keeps the prop on the ground. The bend's neutral line always runs through the middle of the model along the bend direction (a flat plank bent up or down turns about its own middle, not about its bottom face); picking another axis or bend side re-centres it.

### Placement

The part before the range never moves: it stays exactly where the original prop was placed, and the bend and twist happen about a line inside the model. The live preview and the baked model are the same mesh in world space (tests compare them vertex by vertex at an arbitrary origin and yaw, and compare studiomdl output with the CPU deform). The SMD writer turns points by -90 degrees about Z to cancel the +90 degree turn studiomdl gives `$staticprop` SMDs, so the baked model needs no other correction. A prop that floats in game floats in the editor too: check its origin (the bend test map of 14 Dec had the pipe at z 32 and the board at z 48).
- **Axis** is the length of the prop (default its longest side). **Bend toward** is the side it bends to (default its thinnest side).
- **Range from / to** give the part that bends, as fractions of the model length along the axis. The parts outside the range stay straight and rigid: the end beyond the range carries on along the arc's end tangent, like a pipe bent in its middle.
- **Twist** (degrees, -1440 to 1440) turns the cross section about the axis, right-handed about the axis's + direction whatever the bend side. It uses the same range as the bend: nothing turns before the range, and the part beyond it turns rigidly by the whole angle. A plank twisted 180 degrees over its whole length turns over once.
- **Cross-section cuts** (twist only, off by default): a wide, flat face that is twisted turns into a warped surface. Cuts along the axis alone leave long thin quads that are no longer flat and shade badly; this option also cuts the model along its widest cross axis into strips about as wide as a segment is long, so every cell stays close to flat. It adds triangles (the budget readout shows how many).
- Normals follow the surface (inverse-transpose of the deform's Jacobian), so hard edges and smoothing stay as the modeller made them.

## Handles

With the Deform tool and one prop selected, every view shows the bent neutral line of the prop and four handles: two round ones for the start and end of the range (drag along the axis), a square one for the bend (drag across; 0.5 degree per pixel, `Shift` snaps to 15 degrees) and a diamond knob on a ring around the end of the range for the twist. The ring is drawn deformed, so the knob turns with the twist; drag it around the ring (a full lap of the ring is 360 degrees, `Shift` snaps to 15 degrees). Where the ring is seen edge-on, dragging sideways twists 0.5 degree per pixel. The drag previews live; releasing it stores the deform (one undo step) and starts the bake. `Escape` cancels a drag.

## Live preview

The prop is drawn from a sliced copy of its model, deformed by the vertex shader. The slices are made once per cut layout; dragging a slider or a handle only changes a few numbers sent to the GPU, until the number of cuts changes. Picking, the selection box, the 2D views and culling use the same math on the CPU. The math is written once in Rust and once in WGSL; a test runs both on thousands of random points and compares them.

## Cuts and the triangle budget

A model does not bend smoothly by itself: Deform mode adds cuts across the axis, only inside the range.

- **Tolerance** (default 7.5 degrees): the most bend or twist per segment. A 90 degree bend makes 12 segments, a 180 degree twist 24. When both are set they share the cuts and the larger count wins.
- **Chord error** (default 0.25 units): segments are added when a segment's chord would leave the arc by more than this at the outer radius (bend), or at the point farthest from the axis (twist).
- A cut close to one of the model's own edge loops snaps onto it (no slivers, the modeller's loops are reused).
- Every triangle crossing a cut is split along the whole cut, and the cut point of an edge is computed once and shared by the faces on both sides of a seam, so no cracks appear. UVs, normals and materials are interpolated per corner: seams and hard edges carry straight through the cut.
- **Budget**: when the sliced model would pass the budget (10000 triangles, or twice the model when that is more; never more than studiomdl's 65536), the tolerance is raised and the panel shows a warning with the tolerance actually used.

### Budget readout

Under the settings, the panel shows a **Budget** readout that updates live while you drag:

- a bar of the **projected triangles** against the budget, with the triangles before and after,
- the **cuts**: planes along the axis (and across, with cross-section cuts), segments and the model's own loops reused (hover it for why the count is what it is: angle, twist, sagitta or budget),
- the **degrees per segment** actually used; when the budget raised the tolerance it shows the tolerance you asked for next to it,
- the **collision pieces** the bake will make (each convex piece cut per segment), against the 20 of `$maxconvexpieces`.

Colours: green while under 80 % of the budget, yellow from 80 % or when the collision passes 20 pieces (neighbouring segments will then share hulls), red when over the budget (the tolerance was raised) or over studiomdl's 65536 triangles. `get_deform` gives the same readout in `budget` (level `ok`, `near` or `over`, with the warnings in plain text).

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
- Spline-follow, V-HACD collision and the simplification of straight parts are not part of this stage.

## Round-trip gate

`deform_roundtrip` reads a prop's model, writes it back undeformed and compiles it, then compares the compiled model with the original: vertex and triangle counts and bounds. Use it once per model family before trusting bakes.

## MCP

`set_deform` (bend, twist, cross_cuts, bend_axis, axis, range or lo/hi, taper, scale, center, tolerance, sagitta, preview_only, bake, destination), `get_deform` (stored deform, preview cuts and triangles, plan with collision pieces, budget readout, bake status), `clear_deform`, `bake_deform`, `deform_roundtrip`, `show_deform`. The Deform tool's state is in `get_tool_options`.
