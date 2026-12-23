# Cinematic Mode

CSEET Cinematic Mode makes camera shots of a map in the editor and renders them to PNG sequences and
video, without launching the game and without changing the map. Open it with **View > Cinematic**.
Everything in it can also be driven over MCP (the `cinematic_*` tools).

This page covers stages 1 to 4 (clean capture, scouting, camera paths, the offline render) and 6 to 8 (the Cinematic
workspace, music and production, the advanced camera). Recording in the game (stage 5) comes later.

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
| Animated materials and texture scroll | Particle previews (wall-time simulation, no seek): left out of takes unless `render.particles` is on, and then not repeatable |
| Water animation | Rope simulation (ropes render at rest) |
| Detail sprite and foliage sway | Auto exposure (replaced by fixed exposure) |
| Model animation (prop_dynamic idle and sway loops, every model posed every frame, starting at 0) | Screen fades and the player view (not used) |
| Light styles (flickering and pulsing lights) | |
| The sky time; camera paths, look targets, FOV, roll, handheld noise | |
| Environment keys: wind strength, speed and direction, water speed, fog density and colour | |
| Depth of field focus pulls and autofocus | |
| Motion blur sub-frames | |

Two renders of the same take give identical frames; compare the `frame_sha256` lists of their manifests.

## The Cinematic workspace

**View > Cinematic workspace** (Ctrl+Alt+K, or type "Cinematic workspace" in the command palette) replaces the
editor views with a workspace made for shots. The dock layout, the console and the Hammer / Hammer++ layout
presets are not changed: leave the workspace (the same command, or **Leave the workspace**) and the normal layout
is back as it was.

| Part | What it does |
| --- | --- |
| Shot library (left) | Shots in sequence order with a thumbnail, duration and take count. Move up/down, rename, duplicate, delete, new shot at the 3D camera or from a preset. The selected shot lists its takes: pick the one the sequence uses, rate it (0 to 5 stars), add notes. |
| Cinematic viewport (centre) | Exactly the capture: the clean render policy, the letterbox of the shot's aspect and every effect (depth of field, environment keys; motion blur when **Motion blur in preview** is on). Safe-frame guides (action 93%, title 90%) and thirds are drawn over the picture, never into renders. The bottom line shows the FOV, the focal length and the focus. |
| Path view (right of the viewport) | The shot's path from the top or the side. Drag a keyframe (white) to move it; with Bezier interpolation drag its tangent handle (blue). The red dot is the camera at the playhead. |
| Camera inspector (right) | Motion (interpolation, timing, rotation, ease in/out, handheld), lens (FOV, focal length, aspect, near clip), depth of field (aperture, focus, autofocus, quality, largest blur, **Key focus here**), motion blur (shutter angle, sub-frames), the selected keyframe (time, position, pitch/yaw, roll, FOV, focus; set it to the editor camera or aim it at the editor camera), look targets, environment keys and path collisions (check, nudge). |
| Timeline (bottom) | A sequence strip (click a shot to select it), a ruler, and tracks for position, rotation, FOV, focus, environment and music. Keyframe diamonds are dragged in time (several when selected with Shift or Ctrl), snapped to frames or to music markers; Add key puts a key on the path at the playhead, Delete removes the selected keys. Click or drag the ruler to scrub; the wheel pans, Ctrl + wheel zooms. Space plays and pauses. The top bar has Play/Pause, Loop, the timecode (HH:MM:SS:FF), the frame number and the frame rate. |
| Music track | The waveform of the music, its markers (white: beats/onsets, yellow: cues and bars), drag a marker to move it, right-click to delete it, **Add marker** at the playhead, **Cuts to markers** retimes the shots so each cut lands on the nearest marker. |
| Render queue (bottom right) | Render the shot or every shot (one take each), export the sequence, the storyboard and the manifest; each job's progress, Cancel, Resume and a button that opens its folder. |

**Undo:** every cinematic edit (shots, keys, drags, markers, takes, effects) is a step in the cinematic undo history.
While the workspace is open, Ctrl+Z / Ctrl+Y (and Edit > Undo / Redo) act on it, and Delete deletes the selected
keyframes; the map's undo and selection are not touched. A drag is one step. The history starts again when a project
is made or opened.

## Music and production

**Music:** `cinematic_import_audio` copies an MP3, WAV or OGG into `<project folder>/audio/`, decodes it (the
editor's own decoder, symphonia through rodio) and stores its waveform peaks next to it (`<file>.peaks.json`, 200
peaks per second, rebuilt when the audio file's size or date changes). The music has an **offset** (seconds into the
audio where the sequence starts) and a volume. With **Play music** on, preview playback plays it in sync from the
playhead (and again from the start when playback loops); renders are silent and the music is added by the sequence
export.

**Markers** are seconds of the audio. Import CSV (`time[,label[,kind]]`, a header row is skipped, `;` also works,
timecodes like `01:02.5` too), JSON (numbers, objects with time/label/kind, or `{"markers": [...]}`) or an Audacity
label file; add, move and delete them by hand. **Detect beats** (`cinematic_detect_beats`) is a simple energy-flux
onset detector: it finds clicks, drums and strong attacks well and reports an approximate BPM, but it is not a tempo
tracker. With snapping set to **markers**, dragged keyframes snap to the nearest marker within the tolerance (else to
whole frames).

**Takes:** every render is a take. A shot's first finished take is selected automatically; pick another, rate it and
write notes in the shot library or with `cinematic_update_take`. Each take keeps its manifest (as before).

**Project manifest:** `cinematic_export_project_manifest` writes `export_manifest.json`: the sequence with each
shot's start, length, timecodes in and out and its selected take, the music and its markers, and warnings (shots
without a take, music shorter than the picture).

**Storyboard:** `cinematic_export_storyboard` (or **Storyboard** in the render queue) writes a self-contained
`storyboard.html` plus a `storyboard/` folder in the project folder: every shot's first, middle and last frames
(captured with their effects), the take video when rendered, the keyframe table with timecodes, the music markers,
and validation warnings. Each shot's **Open in CSEET** button copies a `cinematic_select_shot` call to paste to an AI
client connected over MCP.

**Edit sequence:** `cinematic_export_sequence` concatenates the selected takes in sequence order (re-encoded, so every
cut is frame exact) and muxes the music in from its offset, cut to the picture, into `final/sequence.mp4`. It needs
ffmpeg (the project's `render.ffmpeg` or PATH); ffmpeg is never downloaded.

## Advanced camera

**Depth of field** (per shot): aperture as an f-number, focus distance in units, sensor height (24 mm, full frame);
the focal length comes from the FOV (`f = sensor / 2 / tan(fov / 2)`), so zooming changes the depth of field like a
lens. After a frame renders, its depth buffer is read back from the GPU, turned into distances, then into a thin-lens
circle of confusion per pixel (`c = A |S2 - S1| / S2 * f / (S1 - f)`, `A = f / N`, 1 unit = 19.05 mm), and a
gather blur (16, 32 or 64 samples per pixel, golden-angle pattern, so it is deterministic) blurs the image. Background
never smears over sharp foreground; blurred foreground spreads over the background. **Focus pulls** are keys on the
Focus track (Key focus here, or `cinematic_set_focus_key`), interpolated like FOV. **Autofocus** focuses every frame
on the look target (or a point). The blur runs on the CPU on all cores (about 0.1 to 0.4 s per 1280 x 720 frame).

**Motion blur** (per shot): a shutter angle (180 degrees is the film look) and N sub-frames. Each frame is rendered at
N times spread over the open shutter, centred on the frame time, on the cinematic clock (the camera, animation, water,
sway and light styles all move), and averaged with integer maths. Two renders give the same bytes.

**Environment keys** (per shot, Environment track): wind strength, wind speed and wind direction (detail sprites
sway, and with a direction they sway and lean along it), water animation speed, fog density (times the map's fog;
denser fog also starts and ends closer) and fog colour. Speeds are integrated over time, so changing them never makes
grass or water jump. They only change the capture, never the map. The editor has no time of day, so the sky only
follows the clock with its own scroll.

**Particles** stay off by default: the map's particle preview simulates on wall time on its own thread, with no way to
seek or reset it to a time, so it cannot be stepped on the cinematic clock. (The particle simulator itself is seeded
and steps by a given dt; stepping it from the clock would mean simulating each system from 0 for every take.)

**Collisions:** `cinematic_check_path` can now test props by their real model triangles (`mesh`, default true when
`props` is on), so a path can pass between branches; the inspector's **Check the path** does this. **Nudge out of
collisions** (`cinematic_nudge_path`) samples the path and moves the keyframes around each spot that is closer than
the clearance (16 units by default) along the surface normal, repeating up to 8 times, never more than `max_move` per
key. It reports what moved and what is still close.

**Presets:** Landscape (slow wide drift, motion blur), Exploration (walking-height move, light handheld), Discovery
(push in with a tilt and a focus pull), Environmental detail (close slide, f/1.4), Aerial (high crane), Tension (slow
creep, nervous handheld). A preset is a move relative to an anchor (forward, left, up offsets and yaw turns), a lens
and effects. New from preset puts it at the 3D camera; `cinematic_apply_preset` takes any anchor. Presets are
editable starting points: `cinematic_save_preset` stores edited ones in the project.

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

| `cinematic_workspace`, `cinematic_select_shot`, `cinematic_reorder_shots`, `cinematic_duplicate_shot`, `cinematic_rename_shot` | The workspace and the shot library. |
| `cinematic_set_timeline_view`, `cinematic_select_keyframes`, `cinematic_move_keyframes`, `cinematic_delete_keyframes`, `cinematic_retime_shot` | The timeline. |
| `cinematic_undo`, `cinematic_redo`, `cinematic_history` | Cinematic undo (separate from the map's). |
| `cinematic_import_audio`, `cinematic_set_music`, `cinematic_get_waveform`, `cinematic_import_markers`, `cinematic_set_markers`, `cinematic_detect_beats`, `cinematic_fit_cuts_to_markers` | Music and markers. |
| `cinematic_list_takes`, `cinematic_update_take`, `cinematic_export_project_manifest`, `cinematic_export_storyboard`, `cinematic_export_sequence` | Takes and production. |
| `cinematic_set_dof`, `cinematic_set_focus_key`, `cinematic_set_motion_blur`, `cinematic_set_environment`, `cinematic_list_presets`, `cinematic_apply_preset`, `cinematic_save_preset`, `cinematic_nudge_path` | The advanced camera. |

Keyframes take a `focus` field (`cinematic_create_shot`, `cinematic_add_keyframe`, `cinematic_update_keyframe`), and `cinematic_render_preview` / `cinematic_capture` render a shot with its effects unless `effects` is false.
The actions `show_cinematic` and `cinematic_workspace` also run with `run_action`.

## In-game recording (stage 5)

The editor's render is a preview. For the real look (the game's shaders, particles, NPCs, compiled lightmaps), **Export
to game** in the workspace's render queue (MCP `cinematic_export_ingame`) writes files that make the game itself play the
selected shots and record them. CSEET never starts the game: the export writes a `RUN-PLAN.md` with the exact steps,
and **Import game take** (`cinematic_import_ingame`) brings the recording back as takes.

Output goes to `<project folder>\ingame\` (or `output`). An output folder inside the game's mod folder is refused; the
run plan copies the cfgs in and deletes them afterwards.

| File | What it is |
|---|---|
| `cfg\cine\<name>.cfg` + `<name>_c###.cfg` | Runtime method (default): `exec cine/<name>` in a loaded map. |
| `<name>_camera.vmf` + `cfg\cine\<name>_instance.cfg` | Instance method: a func_instance for a map compile. |
| `<name>_camera.csv` | Camera file: one row per output frame (eye, Source angles, Source fov). |
| `<name>_export.json` (+ `export.json`, the latest) | Frames, ticks, shot ranges and options; the importer reads it. |
| `<name>_RUN-PLAN.md` (+ `RUN-PLAN.md`, the latest) | Exact game steps (engine lock, minimized launch, `-hijack` exec, where the frames land, import). |

### How the timing works

Source SDK 2013 game time moves in server ticks (0.015 s in HL2 single player). With `host_framerate` equal to the tick,
each host frame runs one tick and `startmovie` writes one TGA per tick, so movie frame N is tick N. Every output frame
(24, 30 or 60 fps, at most the tick rate) is given its own tick, and the camera is placed there at the frame's exact time:
the camera is frame exact and only the world is up to half a tick early or late. The importer keeps only those ticks.

The runtime cfg queues one `ent_fire cseet_cine_cc command "setpos_exact x y z;setang_exact p y r;fov n" <delay>`
per output frame. All delays count from the single host frame in which the cfg (and its chunk cfgs, exec'd back to back)
runs, half a tick early so rounding never slips a tick; `wait` is never used (it is skipped when run from the menu or a
map's point_clientcommand). The movie starts in that same frame, after a pre-roll (`start_delay`, default 2 s) with the
camera held on frame 0. It needs `sv_cheats 1` (the cfg sets it), turns on noclip, hides the HUD, viewmodel and crosshair,
disables the map's point_viewcontrols (intro cameras hold the view) and ends with `endmovie` and `echo CSEET_CINE_DONE`.

The importer finds the recording's offset from the cuts (the frame difference jumps where shot 2 starts) and falls back
to 0 with a warning for a single shot; `offset` sets it by hand. Each shot becomes a take (`renders\ingame_<name>_<shot>_<time>`,
PNG frames, manifest, mp4 when ffmpeg is there) and shows up in the shot library and the edit sequence. The game's
`<prefix>.wav` holds the game sound; the music is muxed by the edit-sequence export as for editor takes.

### Coordinates and lens

- Positions are Hammer units in both. `setpos` places the feet: the cfg uses eye - 64 (`eye_height`).
- Source pitch is positive looking down (CSEET: up), yaw and roll are the same. Unit tests check every angle against
  Source's `AngleVectors`.
- CSEET's FOV is the vertical FOV of the image area; Source's `fov` is the horizontal FOV of a 4:3 view that the engine
  widens by the aspect (`ScaleFOVByWidthRatio`). So `fov = 2 atan(tan(v/2) * 4/3 * H/h)` where `h/H` is the image area's
  share of the frame height (letterbox). 60 deg vertical is `fov 75.18`. The `fov` command takes whole degrees: the export
  reports the largest error (`fov_quantization_deg`), and letterboxed shots are recorded full frame and cropped on import
  by their `active_area`.
- Roll: `setang_exact` and point_viewcontrol `angles` both carry it; the game test checks the player view keeps it.

### Methods compared

| Method | Compile | Pros | Cons |
|---|---|---|---|
| Runtime cfg (default) | none | Exact per frame, player view (no interpolation lag), any map, no map change | sv_cheats; whole-degree FOV; the cfg must be copied into the game's cfg folder |
| Instance VMF (fallback) | yes (review copy) | Works without cheats, can ship as a real in-game camera; path_track layout for mappers | point_viewcontrol is drawn through client interpolation (small constant lag); ~3 outputs per frame of entity data (`instance_stride`, warning above 120 KB) |
| Camera file (CSV) | none | Input for the client hook below and demo playback | Needs the client change |
| Demo (.dem) + camera | none | Re-film recorded gameplay | SDK 2013 has no demo camera override: needs the client hook |

The instance's point_viewcontrol targets a moving `<name>_look` info_target: a viewcontrol without a target disables
itself (`CTriggerCamera::FollowTarget`). Per frame the relay moves the look target and sets the camera's origin and angles
(so roll survives), and an env_zoom sets the FOV. path_track nodes (`<name>_n###`, angles keyed, speeds for the timing)
are decimated so linear motion between them stays within `node_tolerance` units and 1 degree; they show the path in
CSEET and Hammer and can drive a func_tracktrain if wanted. Place the instance with Fix Up Style None.

### Client hook (`cine_play`, method C)

Built 22 Dec 2026 on branch `cinepath` of the BS2 engine source (`game/client/bs2_cinepath.cpp/.h`, hooked at the end of
`ClientModeShared::OverrideView`). Not installed in the mod: the test client.dll is only in the test game folder.

- `cine_play <file.csv> [pre-roll s]` plays the export's camera CSV (path relative to the game search paths), `cine_stop`,
  `cine_status`, cvars `cine_time_offset` and `cine_done_cmd` (run at the end, e.g. `endmovie`). Prints
  `CSEET_CINE_START` / `CSEET_CINE_DONE <name>`.
- Sets the rendered view only (origin, angles with roll, the 4:3 fov, fractional): no sv_cheats, no setpos, no entities.
  The player is not moved, so entities are still networked from the player's position.
- Clock: rendered frames x `host_framerate` while it is set (startmovie), else `curtime`. The client's `curtime` ran about
  1.8x ahead of the written frames in the first game test, so it is not used while recording. Rows are interpolated
  every tick; a cut lands on the frame nearest its time (as the export schedules it).
- Export method `client_hook` writes `cfg\cine\<name>_hook.cfg` + `cfg\cine\<name>_camera.csv`; run plan section "Method C".

Game tests 22 Dec 2026 (bs2_majestic_forest, 1280x720, test game folder, live mod read-only; 2 runs per method plus a
failed first hook run that showed the curtime problem):

| | Runtime cfg (2nd run) | Client hook (3rd run, final build) |
|---|---|---|
| Frames written / needed | 1866 / 1867 after the offset: the movie starts ~14 ticks late and still stops at about the last needed frame although `endmovie` now comes 45 ticks later (cause not found; the importer holds the 1 missing end frame) | 1884 / 1881 |
| Import offset (auto) | -14 (-12 in the 1st run) | 0, cuts on the exact scheduled frames, no warnings |
| Roll | `setang_exact 2 -145 30` keeps the roll (getpos and screenshot) | 30 deg probe kept (screenshot) |
| sv_cheats | needed | not needed |
| Frames per output frame | camera moves only on output ticks (by design) | every tick moves (0 duplicate frames) |
| Framing vs CSEET render | matches; lighting and shaders differ | matches; lighting and shaders differ |

The hook cfg passes the pre-roll in whole ticks (133 ticks = 1.995 s for 2 s), so its cuts land on `recorded_index`.
Results: `cseet-tests\cinematic\cine-ingame-test-20261222.jpg` (CSEET | cfg | hook), `ingame-cfg.mp4`, `ingame-hook.mp4`.
Fixes from the test: the runtime cfg now creates its own `point_clientcommand` named `cseet_cine_cc` (maps can have their
own: bs2_majestic_forest ran every command 4 times), `endmovie` comes 45 ticks after the last frame, the importer searches
offsets up to +-40 and holds up to 3 missing end frames (with a warning).
### MCP

`cinematic_export_ingame`: `shots` / `shot`, `method` (all, runtime, instance, camera_file), `fps`, `width`, `height`,
`output`, `start_delay`, `name`, `tick`, `eye_height`, `instance_stride`, `node_tolerance`, `disable_map_cameras`.
`cinematic_import_ingame`: `export`, `recorded`, `offset` (+ `offset_negative`), `encode`.

## Limits

- Particle previews are not on the cinematic clock (they are left out by default; see Advanced camera).
- The depth of field blur runs on the CPU (the depth readback is on the GPU); motion blur multiplies the render time by its
  sub-frames, and depth of field with motion blur blurs every sub-frame.
- Renders are silent: the music is only in the edit sequence export and in preview playback.
- Keyframes and tangents are dragged in the workspace's path view; the editor's 2D and 3D views draw the paths but do
  not drag them.
- Wind direction changes the sway of detail sprites (grass, foliage sprites); models sway with their own animation.
- Settling renders each frame at least four times: takes render slower than real time (about 0.7 s per
  1280 x 720 frame on the demo map).
- The editor camera has no roll: preview playback in the 3D view shows the path without roll; captures have it.
- Props block rays by their bounds, not their shape.
- Captures use the editor's lighting preview, not compiled lightmaps (Export to game records the real game).
- In-game recording was game tested on 22 Dec 2026 (see In-game recording). The runtime cfg's recording can end one frame short (held on import).
