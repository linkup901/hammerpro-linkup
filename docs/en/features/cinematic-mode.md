# Cinematic Mode

CSEET Cinematic Mode makes camera shots of a map in the editor and renders them to PNG sequences and
video, without launching the game and without changing the map. Open it with **View > Cinematic**.
Everything in it can also be driven over MCP (the `cinematic_*` tools).

This page covers stages 1 to 4: clean capture, scouting, camera paths and the offline render. The full
cinematic workspace (timeline, music sync, in-game recording) comes later.

## Projects

Shots are kept in a project file, `<map>.cine.json` next to the map (or any file you pick). Shots are
never written into the VMF. Opening a project never opens or changes a map: the project only remembers
which map it was made for.

A project holds:

- the shots and their order (the sequence),
- the free cinematic camera (for captures without a shot),
- the render settings: resolution, frame rate (24, 30 or 60), lit or textured, x264 quality, the ffmpeg
  path, the output folder, how long to wait for assets before a frame.

## Clean capture

Cinematic captures go through the renderer's visibility rules, like the player view. The map is not touched.

| Hidden | Kept |
| --- | --- |
| Triggers and brush entities drawn only with tool textures | World brushes and visible brush entities |
| Tool textures (nodraw, clip, skip, hint, trigger, areaportal, occluder...) | Displacements |
| Entity icons and point entity boxes | Props (static, dynamic, physics) |
| Editor models (light, cubemap, sound, path markers) | Decals and overlays |
| Selection outlines and tint, the grid | Ropes and cables (at rest) |
| Health-check, budget and other editor overlays, debug text | Water, the 2D sky and the 3D skybox |
| Helper lines (connections, radii, cones) | Fog, game sprites and glows (env_sprite, env_sun) |

Captures render into a persistent offscreen cinematic view at exactly the size you ask for (up to
8192 x 8192), never from the desktop. Exposure is fixed (1 by default, or the lens exposure), so frames do
not drift with auto exposure.

**Lens:** vertical field of view of the image area, near clip, aspect (16:9, 2.35:1, 2.39:1 or custom).
When the aspect is wider or narrower than the frame, the image is letterboxed (or pillarboxed) with black bars.

**Validation** (`cinematic_validate_scene`, and part of `cinematic_validate_shot`) lists missing materials and
models, func_instance files that cannot be found, brush entities the game never draws but that would show
(a trigger with a real texture), hidden objects (they are not in captures) and unsaved changes.

## Scouting

| Tool | What it does |
| --- | --- |
| `cinematic_map_overview` | A top-down capture of the map or a region, with its bounds and scale. |
| `cinematic_get_landmarks` | Large props, visible brush entities and named entities, biggest first. |
| `cinematic_find_ground` | Ground height under x, y and the eye position (ground + 64). `from_z` starts under a roof. |
| `cinematic_raycast` | First visible surface along a ray (tool faces and triggers are skipped). |
| `cinematic_check_visibility` | Whether a point or an entity is hidden from a camera, the visible fraction, the first blocker. |
| `cinematic_capture_grid` | 8 captures from one point, every 45 degrees of yaw, tiled 4 x 2. |
| `cinematic_capture_panorama` | A 360 degree strip of 8 captures. |
| `cinematic_check_path` | Camera collisions along a shot or a list of points, and spots closer than a radius to a surface. |

Rays hit brushes and displacements. Props only block when `props` is true, and then by their bounds.

## Shots and camera paths

A shot is a list of keyframes. Each keyframe has a time (seconds from the start of the shot), a position, and
optionally a rotation (pitch and yaw, pitch up positive, like the editor camera), a look_at point, a FOV and a roll.

**Interpolation:**

| Kind | Path |
| --- | --- |
| `linear` | Straight lines between keyframes. |
| `catmull_rom` | Centripetal Catmull-Rom spline through every keyframe (no loops or cusps). The default. |
| `bezier` | Cubic Bezier through every keyframe, smooth automatic handles. |
| `orbit` | Circles a center (orbit block: center, degrees, radius); looks at the center unless told otherwise. |
| `dolly` | A straight move from the first keyframe to the last. |
| `crane` | Spline in plan, height eased between keyframes (rises and settles smoothly). |
| `locked` | Holds the first position. |
| `handheld` | Catmull-Rom with seeded handheld shake. A handheld block can also be added to any other kind. |

**Timing:** with `constant_speed` (default) the camera moves at a constant speed along the whole path
(arc-length parameterisation). With `keyframes` it reaches each keyframe at its time. **Ease in and out** (fractions
of the shot, 0 to 0.5) accelerate and decelerate the move.

**Rotation:** keyframe rotations are interpolated with quaternions (squad by default, or slerp), always along the
shortest arc, so the camera never flips. Without rotations the camera looks along the path.

**Look targets** are independent of the path: the camera aims at the first target and blends to each next
one from its time over its blend seconds. A crane can rise while the camera stays on a subject.

**Handheld** shake is seeded noise: the same seed always gives the same shake, so renders repeat exactly.

**Preview:** Play in the panel (or `cinematic_play`) moves the 3D view along the shot. Preview playback uses
wall time; renders never do. With **Show paths in the views** on, every shot's path, its keyframes, its look
targets and the camera frustum at the playhead are drawn in the 2D and 3D views (never in captures).

## Offline render

`cinematic_render_shot` (or **Render shot** / **Render all shots** in the panel) queues a take:

1. Each frame's time comes from the **cinematic clock** (frame / fps), never from wall time.
2. Before each frame the render waits until the scene is complete: models, materials and model animations
   loaded, texture streaming back at full resolution, editor cubemaps drawn, the lit preview's indirect light
   baked (up to `asset_wait_seconds`; frames rendered while something was still loading are counted in the
   manifest).
3. Each frame is rendered on successive editor frames until two renders match (**settling**, up to
   `settle_tries` renders, 8 by default), and each render is two passes, so nothing the editor is still
   finishing leaks into a frame. The first frame of a take must also stay unchanged for 3 seconds.
4. Frames are written as `frame_00000.png`, `frame_00001.png`... in `<project folder>/renders/<take>_<job>`.
5. When ffmpeg is found (the project's `ffmpeg` path, or PATH) the frames are encoded to `<take>.mp4`
   (x264, yuv420p). ffmpeg is never downloaded; without it the take stays a PNG sequence and the manifest says so.
6. A `manifest.json` is written: map path and SHA-256, CSEET version, the shots with every keyframe, the
   settings, resolution, frame count, the SHA-256 of every frame, the output files, and what follows the clock.

The queue renders from the editor's frame loop (one render per editor frame), so the editor stays usable and
keeps loading in between; it also runs while the window is minimized. `cinematic_get_progress` reports progress,
`cinematic_cancel_render` stops a job (frames stay on disk) and `cinematic_resume_render` restarts it from the first
missing frame. Captures use full-detail models (LOD 0) and full-resolution textures.

### What follows the cinematic clock

| Follows the clock | Does not (wall time) |
| --- | --- |
| Animated materials and texture scroll | Particle previews: left out of takes unless `render.particles` is on, and then not repeatable |
| Water animation | Rope simulation (ropes render at rest) |
| Detail sprite and foliage sway | Auto exposure (replaced by fixed exposure) |
| Model animation (prop_dynamic idle and sway loops, every model posed every frame, starting at 0) | Screen fades and the player view (not used) |
| Light styles (flickering and pulsing lights) | |
| The sky time; camera paths, look targets, FOV, roll, handheld noise | |

Two renders of the same take give identical frames; compare the `frame_sha256` lists of their manifests.

## MCP tools

| Tool | What it does |
| --- | --- |
| `cinematic_create_project`, `cinematic_open_project`, `cinematic_save_project`, `cinematic_get_project` | Projects. |
| `cinematic_list_shots`, `cinematic_create_shot`, `cinematic_delete_shot`, `cinematic_set_sequence` | Shots. |
| `cinematic_add_keyframe`, `cinematic_update_keyframe`, `cinematic_remove_keyframe` | Keyframes. |
| `cinematic_set_interpolation`, `cinematic_set_look_target`, `cinematic_set_lens`, `cinematic_set_camera` | Motion, aim, lens, the free camera. |
| `cinematic_seek`, `cinematic_play`, `cinematic_pause`, `cinematic_show` | Preview and the panel. |
| `cinematic_render_preview`, `cinematic_capture`, `cinematic_render_contact_sheet` | Captures. |
| `cinematic_validate_shot`, `cinematic_validate_scene` | Validation. |
| Scouting tools | See above. |
| `cinematic_set_render_settings`, `cinematic_render_shot`, `cinematic_render_queue`, `cinematic_get_progress`, `cinematic_cancel_render`, `cinematic_resume_render`, `cinematic_get_frame`, `cinematic_export_manifest` | Offline render. |

The action `show_cinematic` also runs with `run_action`.

## Limits

- Particle previews are not on the cinematic clock (they are left out by default).
- Settling renders each frame at least four times: takes render slower than real time (about 0.7 s per
  1280 x 720 frame on the demo map).
- The editor camera has no roll: preview playback in the 3D view shows the path without roll; captures have it.
- Props block rays by their bounds, not their shape.
- Captures use the editor's lighting preview, not compiled lightmaps.
