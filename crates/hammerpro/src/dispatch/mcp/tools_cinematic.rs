//! CSEET Cinematic Mode over MCP: projects and shots, keyframes, interpolation, look targets, lenses,
//! preview playback, clean captures, scouting (overview, landmarks, ground, rays, visibility, 8-direction
//! grid, panorama, path collisions), validation and the offline render queue.

use std::path::{Path, PathBuf};

use glam::DVec3;
use hp_app::AppState;
use hp_cine::{Aspect, CineProject, Ease, Handheld, Interp, Keyframe, LookKey, Orbit, RotInterp, Shot, Timing};
use hp_mcp::protocol::ToolResult;
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, R};
use crate::dispatch::cinematic::{self, jobs, render, scout};

fn keyframes_schema(description: &str) -> Value {
    json!({
        "type": "array",
        "maxItems": 512,
        "description": description,
        "items": {
            "type": "object",
            "properties": {
                "time": { "type": "number", "minimum": 0 },
                "position": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                "rotation": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2, "description": "[pitch, yaw] degrees, pitch up positive" },
                "look_at": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                "fov": { "type": "number" },
                "roll": { "type": "number" },
                "focus": { "type": "number", "description": "Focus distance (units, depth of field)" },
            },
            "required": ["time", "position"],
        },
    })
}

fn targets_schema() -> Value {
    json!({
        "type": "array",
        "maxItems": 64,
        "description": "Look targets: from time (s) the camera turns to point over blend seconds (0: cut).",
        "items": {
            "type": "object",
            "properties": {
                "time": { "type": "number", "minimum": 0 },
                "point": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                "blend": { "type": "number", "minimum": 0 },
            },
            "required": ["time", "point"],
        },
    })
}

const INTERPS: &[&str] = &["linear", "catmull_rom", "bezier", "orbit", "dolly", "crane", "locked", "handheld"];

domain! { "cinematic";
    cinematic_create_project: Editor, "Create a cinematic project",
        "Starts a Cinematic Mode project (shots live in a .cine.json file next to the map, or at path; never in \
        the VMF). The free camera starts at the 3D camera. Saved at once when the path is known.",
        {
            "name": string("Project name (default: the map name)."),
            "path": string("Project file (default: <map>.cine.json next to the map)."),
        }, [];
    cinematic_open_project: Editor, "Open a cinematic project",
        "Opens a .cine.json project (opening it never opens or changes a map).",
        { "path": string("The .cine.json file.") }, ["path"];
    cinematic_save_project: Editor, "Save the cinematic project",
        "Saves the open project (to path when given, which becomes its file).",
        { "path": string("Save to this file instead.") }, [];
    cinematic_get_project: Read, "Cinematic project",
        "The open project as JSON: shots with every keyframe, render settings, free camera, sequence; plus the \
        file, unsaved state, selected shot, playhead, playback, the render queue and ffmpeg.",
        {}, [];
    cinematic_list_shots: Read, "List shots",
        "Every shot: id, name, interpolation, duration, keyframe count, look targets, problems.",
        {}, [];
    cinematic_create_shot: Editor, "Create a shot",
        "Adds a shot. Give keyframes (time, position and optional rotation [pitch, yaw], look_at, fov, roll), or \
        from_camera for one keyframe at the 3D camera. Selects it.",
        {
            "name": string("Shot name."),
            "interpolation": choice("Path interpolation (default catmull_rom).", INTERPS),
            "keyframes": keyframes_schema("Keyframes."),
            "from_camera": boolean("Add a keyframe at the 3D camera at time 0."),
            "fov": number("Lens vertical FOV in degrees (default 60).", 5.0, 150.0),
        }, [];
    cinematic_delete_shot: Editor, "Delete a shot",
        "Removes a shot from the project.",
        { "shot": string("Shot id.") }, ["shot"];
    cinematic_set_sequence: Editor, "Set the shot order",
        "The order of shots for sequence renders and contact sheets (ids).",
        { "shots": strings("Shot ids in order.", 256) }, ["shots"];
    cinematic_set_camera: Editor, "Set the cinematic camera",
        "The free cinematic camera used by captures without a shot: position, pitch/yaw/roll (or look_at), \
        FOV, near clip, aspect (16:9, 2.35:1, 2.39:1, custom letterbox) and fixed exposure. from_editor copies \
        the 3D camera first; to_editor moves the 3D camera to it.",
        {
            "position": vec3("Camera position."),
            "pitch": number("Pitch in degrees (up positive).", -89.0, 89.0),
            "yaw": number("Yaw in degrees.", -360.0, 360.0),
            "roll": number("Roll in degrees.", -180.0, 180.0),
            "look_at": vec3("Aim at this point (sets pitch and yaw)."),
            "fov": number("Vertical FOV of the image area, degrees.", 5.0, 150.0),
            "near": number("Near clip in units.", 0.1, 1024.0),
            "aspect": choice("Aspect preset.", &Aspect::IDS),
            "custom_aspect": number("Width / height when aspect is custom.", 0.2, 5.0),
            "exposure": number("Fixed exposure (1 = neutral).", 0.01, 64.0),
            "from_editor": boolean("Copy the 3D camera first."),
            "to_editor": boolean("Move the 3D camera to the cinematic camera."),
        }, [];
    cinematic_add_keyframe: Editor, "Add a keyframe",
        "Adds a keyframe to a shot at time (seconds). position defaults to the 3D camera (with its rotation \
        when from_camera). Returns the shot.",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "time": number("Seconds from the start of the shot.", 0.0, 3600.0),
            "position": vec3("Camera position."),
            "rotation": vec2("[pitch, yaw] in degrees."),
            "look_at": vec3("Aim at this point from this keyframe."),
            "fov": number("FOV at this keyframe.", 5.0, 150.0),
            "roll": number("Roll at this keyframe.", -180.0, 180.0),
            "from_camera": boolean("Use the 3D camera's position and rotation."),
        }, ["time"];
    cinematic_update_keyframe: Editor, "Change a keyframe",
        "Changes a keyframe (index in time order). clear removes rotation, look_at, fov or roll.",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "index": integer("Keyframe index (0 = first).", 0, 511),
            "time": number("Seconds.", 0.0, 3600.0),
            "position": vec3("Camera position."),
            "rotation": vec2("[pitch, yaw] in degrees."),
            "look_at": vec3("Aim at this point."),
            "fov": number("FOV.", 5.0, 150.0),
            "roll": number("Roll.", -180.0, 180.0),
            "focus": number("Focus distance (units, depth of field).", 1.0, 65536.0),
            "clear": strings("Fields to remove: rotation, look_at, fov, roll, focus.", 5),
        }, ["index"];
    cinematic_remove_keyframe: Editor, "Remove a keyframe",
        "Removes a keyframe (index in time order).",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "index": integer("Keyframe index.", 0, 511),
        }, ["index"];
    cinematic_set_interpolation: Editor, "Set a shot's motion",
        "Interpolation (linear, centripetal catmull_rom, bezier, orbit, dolly, crane, locked, handheld), timing \
        (constant_speed along the arc, or keyframes: reach each key on time), rotation (squad or slerp, both \
        without flips), ease in/out fractions, the orbit block and the handheld block (seeded, deterministic).",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "interpolation": choice("Interpolation.", INTERPS),
            "timing": choice("Timing.", &["constant_speed", "keyframes"]),
            "rotation": choice("Rotation interpolation.", &["squad", "slerp"]),
            "ease_in": number("Ease in, fraction of the shot.", 0.0, 0.5),
            "ease_out": number("Ease out, fraction of the shot.", 0.0, 0.5),
            "orbit_center": vec3("Orbit center (orbit)."),
            "orbit_degrees": number("Orbit sweep in degrees.", -1440.0, 1440.0),
            "orbit_radius": number("Orbit radius (default: from the first keyframe).", 1.0, 65536.0),
            "handheld": boolean("Add (true) or remove (false) handheld shake."),
            "seed": integer("Handheld seed.", 0, i64::from(u32::MAX)),
            "amplitude": number("Handheld position shake in units.", 0.0, 64.0),
            "angle": number("Handheld rotation shake in degrees.", 0.0, 10.0),
            "frequency": number("Handheld frequency in Hz.", 0.01, 20.0),
        }, [];
    cinematic_set_look_target: Editor, "Set look targets",
        "Independent look targets of a shot: the camera aims at the first point and blends to each next one \
        from its time over its blend seconds, whatever the path does. clear removes them.",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "targets": targets_schema(),
            "clear": boolean("Remove every look target."),
        }, [];
    cinematic_set_lens: Editor, "Set a shot's lens",
        "FOV (vertical, of the image area), near clip, aspect (16:9, 2.35:1, 2.39:1, custom with letterbox \
        bars) and fixed exposure of a shot.",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "fov": number("Vertical FOV in degrees.", 5.0, 150.0),
            "near": number("Near clip in units.", 0.1, 1024.0),
            "aspect": choice("Aspect preset.", &Aspect::IDS),
            "custom_aspect": number("Width / height when aspect is custom.", 0.2, 5.0),
            "exposure": number("Fixed exposure (1 = neutral).", 0.01, 64.0),
        }, [];
    cinematic_seek: Editor, "Seek",
        "Selects a shot and moves the playhead (seconds). drive_camera also moves the 3D view to the shot \
        camera. Returns the camera at that time.",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "time": number("Seconds.", 0.0, 3600.0),
            "drive_camera": boolean("Move the 3D view with the shot (stays on)."),
        }, ["time"];
    cinematic_play: Editor, "Play a shot",
        "Plays the shot in the 3D view (preview, wall time; renders use the cinematic clock).",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "from": number("Start time.", 0.0, 3600.0),
            "loop": boolean("Loop."),
        }, [];
    cinematic_pause: Editor, "Pause", "Pauses preview playback.", {}, [];
    cinematic_render_preview: Read, "Preview a shot frame",
        "Clean capture of a shot at a time (default: the playhead) or of the free camera, returned as a PNG \
        (at most 1920 wide).",
        {
            "shot": string("Shot id (default: the selected shot; none: the free camera)."),
            "time": number("Seconds (default: the playhead).", 0.0, 3600.0),
            "width": integer("Width in pixels (default 1280).", 64, 1920),
            "height": integer("Height in pixels (default 720).", 64, 1920),
            "free_camera": boolean("Use the free cinematic camera even if a shot is selected."),
            "effects": boolean("Shot effects: depth of field, motion blur, environment keys (default true)."),
        }, [];
    cinematic_capture: Editor, "Capture a PNG",
        "Exact clean capture to a PNG file at any resolution (up to 8192), from a shot at a time or from the \
        free camera, through the persistent offscreen cinematic view. Returns the file and its SHA-256.",
        {
            "path": string("Output .png file."),
            "shot": string("Shot id (default: the free camera)."),
            "time": number("Seconds.", 0.0, 3600.0),
            "width": integer("Width (default: the project's).", 16, 8192),
            "height": integer("Height (default: the project's).", 16, 8192),
            "effects": boolean("Shot effects: depth of field, motion blur, environment keys (default true)."),
        }, ["path"];
    cinematic_render_contact_sheet: Editor, "Contact sheet",
        "Frames spread evenly over one shot or every shot in sequence, tiled into one sheet; saved to path \
        (.jpg or .png) when given and returned as a PNG.",
        {
            "shot": string("Shot id (default: every shot in sequence order)."),
            "count": integer("Frames per shot (default 6).", 1, 24),
            "thumb_width": integer("Thumbnail width (default 320).", 64, 960),
            "columns": integer("Columns (default 6).", 1, 12),
            "path": string("Save the sheet here (.jpg or .png)."),
        }, [];
    cinematic_validate_shot: Read, "Validate a shot",
        "Problems of a shot (keyframes, orbit), camera collisions along its path, and the clean-capture scene \
        report (missing materials and models, unresolved instances, visible helper objects).",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "radius": number("Camera clearance radius in units (default 8).", 0.0, 256.0),
        }, [];
    cinematic_validate_scene: Read, "Validate the capture",
        "The clean-capture report: missing materials and models, unresolved func_instance files, brush entities \
        the game never draws but that would show (triggers with real textures), hidden objects, and the \
        hide/keep policy.",
        {}, [];
    cinematic_map_overview: Editor, "Map overview",
        "Top-down clean capture of the whole map (or a region), returned as a PNG and saved to path when given, \
        with the bounds and scale.",
        {
            "width": integer("Width (default 1024).", 128, 1920),
            "height": integer("Height (default 1024).", 128, 1920),
            "min": vec3("Region minimum (default: the map)."),
            "max": vec3("Region maximum."),
            "path": string("Save the PNG here."),
        }, [];
    cinematic_get_landmarks: Read, "Landmarks",
        "Large props, visible brush entities and named entities (with info_player_start and landmarks), biggest \
        first, with centers and bounds, for planning shots.",
        {
            "limit": integer("Most landmarks (default 40).", 1, 500),
            "min_size": number("Smallest diagonal for props and brush entities (default 128).", 0.0, 65536.0),
        }, [];
    cinematic_find_ground: Read, "Find the ground",
        "Ground height under x, y (first upward-facing visible surface casting down) and the eye position \
        (ground + eye_height, default 64).",
        {
            "x": number("X.", -131072.0, 131072.0),
            "y": number("Y.", -131072.0, 131072.0),
            "from_z": number("Cast down from this height (default: above the map), to start under a roof.", -131072.0, 131072.0),
            "eye_height": number("Eye height (default 64).", 0.0, 4096.0),
        }, ["x", "y"];
    cinematic_raycast: Read, "Raycast",
        "First visible surface along a ray (tool faces and triggers skipped; props by their bounds when props \
        is true): point, distance, normal, object, material.",
        {
            "origin": vec3("Ray start."),
            "direction": vec3("Direction (or give target)."),
            "target": vec3("Point to cast toward."),
            "max": number("Longest distance (default 65536).", 1.0, 262144.0),
            "props": boolean("Hit props by their bounds (default false)."),
        }, ["origin"];
    cinematic_check_visibility: Read, "Is a subject visible?",
        "Rays from the eye to a subject point (and the corners of an entity's bounds): blocked rays, the visible \
        fraction, the first blocker.",
        {
            "eye": vec3("Camera position."),
            "subject": vec3("Subject point."),
            "entity": integer("Subject entity id (its bounds are tested).", 1, i64::from(u32::MAX)),
            "props": boolean("Props block by their bounds (default false)."),
        }, ["eye"];
    cinematic_capture_grid: Editor, "8-direction capture",
        "Clean captures in 8 directions (every 45 degrees of yaw) from a point, tiled 4 x 2 (N/E/S/W order is \
        yaw 0, 45, ... 315), returned as a PNG and saved to path when given.",
        {
            "position": vec3("Camera position (or x, y on the ground with eye_height)."),
            "pitch": number("Pitch (default 0).", -89.0, 89.0),
            "fov": number("Vertical FOV (default 60).", 10.0, 120.0),
            "width": integer("Width of each view (default 384).", 64, 960),
            "height": integer("Height of each view (default 216).", 64, 960),
            "ground": boolean("Put the camera at eye height above the ground under position."),
            "path": string("Save the sheet here (.png or .jpg)."),
        }, ["position"];
    cinematic_capture_panorama: Editor, "Panorama",
        "A 360 degree strip of 8 clean captures (45 degree horizontal FOV each) from a point, returned as a PNG \
        and saved to path when given.",
        {
            "position": vec3("Camera position."),
            "pitch": number("Pitch (default 0).", -60.0, 60.0),
            "height": integer("Strip height (default 360).", 64, 1080),
            "ground": boolean("Put the camera at eye height above the ground under position."),
            "path": string("Save the strip here (.png or .jpg)."),
        }, ["position"];
    cinematic_check_path: Read, "Camera collisions",
        "Samples a shot's camera (or a list of points) and reports segments passing through surfaces and \
        positions closer than radius to one.",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "points": json!({ "type": "array", "items": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 }, "maxItems": 4096, "description": "Points instead of a shot." }),
            "radius": number("Clearance radius (default 8).", 0.0, 256.0),
            "fps": integer("Samples per second of the shot (default 24).", 1, 120),
            "props": boolean("Props collide (default false)."),
            "mesh": boolean("With props: test their real model triangles instead of their bounds, so paths can pass through gaps in foliage (default true)."),
        }, [];
    cinematic_set_render_settings: Editor, "Render settings",
        "Project render settings: resolution, fps (24, 30, 60), lit or textured, x264 crf, ffmpeg path (default: \
        PATH; never downloaded), output folder, asset wait per frame, delete frames after encoding.",
        {
            "width": integer("Width.", 16, 8192),
            "height": integer("Height.", 16, 8192),
            "fps": integer("Frames per second (24, 30 or 60).", 1, 120),
            "lit": boolean("Render with the lighting preview (default true)."),
            "particles": boolean("Draw particle previews (wall-time simulation: takes then do not repeat exactly; default false)."),
            "crf": integer("x264 quality (lower is better, default 18).", 0, 51),
            "ffmpeg": string("ffmpeg executable."),
            "output_dir": string("Folder for takes (default: renders next to the project)."),
            "asset_wait_seconds": number("Longest wait for models/materials before a frame.", 0.0, 600.0),
            "settle_tries": integer("Renders of a frame at most until two match (1: no settling; default 8).", 1, 32),
            "delete_frames_after_encode": boolean("Delete the PNG frames after a successful encode."),
        }, [];
    cinematic_show: Editor, "Show Cinematic Mode",
        "Shows or hides the Cinematic panel (View > Cinematic) and the path layer in the views.",
        {
            "panel": boolean("Show the panel."),
            "layer": boolean("Draw shot paths in the 2D and 3D views."),
        }, [];
    cinematic_render_shot: Editor, "Render shots",
        "Queues an offline render: frame by frame on the cinematic clock (frame / fps), waiting for assets, \
        PNG sequence, then MP4 with ffmpeg when found, and a manifest. One shot, several (a sequence) or every \
        shot. Frames render from the editor's frame loop, each one rendered on successive editor frames until two \
        renders match (settling), so the call returns at once: poll cinematic_get_progress.",
        {
            "shot": string("One shot id."),
            "shots": strings("Several shot ids in order (default: every shot in sequence order).", 256),
            "take": string("Take name (folder and MP4 name)."),
            "width": integer("Width (default: the project's).", 16, 8192),
            "height": integer("Height (default: the project's).", 16, 8192),
            "fps": integer("24, 30 or 60 (default: the project's).", 1, 120),
            "encode": boolean("Encode an MP4 when ffmpeg is found (default true)."),
            "output_dir": string("Folder for this take (default: the project's)."),
        }, [];
    cinematic_render_queue: Read, "Render queue",
        "Every render job: id, take, status, frames done and total, folder, outputs, warnings.",
        {}, [];
    cinematic_get_progress: Read, "Render progress",
        "Progress of a job (default: the newest): status, frames done, settling and asset waits, outputs.",
        { "job": string("Job id.") }, [];
    cinematic_cancel_render: Editor, "Cancel a render", "Cancels a queued or running job (frames on disk are kept).",
        { "job": string("Job id.") }, ["job"];
    cinematic_resume_render: Editor, "Resume a render",
        "Queues a cancelled or failed job again from its first missing frame.",
        { "job": string("Job id.") }, ["job"];
    cinematic_get_frame: Read, "Get a rendered frame",
        "A frame of a job: its file and SHA-256, and the image (downscaled to at most 1280 wide) unless inline is \
        false.",
        {
            "job": string("Job id."),
            "frame": integer("Frame number (0 = first).", 0, 10_000_000),
            "inline": boolean("Return the image (default true)."),
        }, ["job", "frame"];
    cinematic_export_manifest: Editor, "Export a take manifest",
        "Writes the manifest of a job (map path and SHA-256, CSEET version, shots and keyframes, settings, \
        resolution, frames and their SHA-256, outputs, what follows the cinematic clock) to its folder or to \
        path, and returns it.",
        {
            "job": string("Job id."),
            "path": string("Write here instead of <take folder>/manifest.json."),
        }, ["job"];
}

pub(super) fn proj(state: &AppState) -> R<&CineProject> {
    state.runtime.cine.project.as_ref().ok_or_else(|| "no cinematic project is open (cinematic_create_project)".to_owned())
}

pub(super) fn proj_mut(state: &mut AppState) -> R<&mut CineProject> {
    state.runtime.cine.project.as_mut().ok_or_else(|| "no cinematic project is open (cinematic_create_project)".to_owned())
}

pub(super) fn shot_id(state: &AppState, a: &Args<'_>) -> R<String> {
    if let Some(s) = a.opt_str("shot", 128)? {
        proj(state)?.shot(s).ok_or(format!("no shot {s}"))?;
        return Ok(s.to_owned());
    }
    let sel = state.runtime.cine.selected.clone().ok_or("give shot (no shot is selected)")?;
    proj(state)?.shot(&sel).ok_or(format!("no shot {sel}"))?;
    Ok(sel)
}

pub(super) fn shot_mut<'a>(state: &'a mut AppState, id: &str) -> R<&'a mut Shot> {
    state.runtime.cine.dirty = true;
    proj_mut(state)?.shot_mut(id).ok_or(format!("no shot {id}"))
}

fn v3(v: DVec3) -> Value {
    json!([(v.x * 100.0).round() / 100.0, (v.y * 100.0).round() / 100.0, (v.z * 100.0).round() / 100.0])
}

pub(super) fn vec_of(v: &Value) -> Option<DVec3> {
    let a = v.as_array().filter(|a| a.len() == 3)?;
    let x = [a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?];
    x.iter().all(|c| c.is_finite() && c.abs() <= 131_072.0).then(|| DVec3::from_array(x))
}

fn opt_vec2(a: &Args<'_>, key: &str) -> R<Option<[f64; 2]>> {
    let Some(v) = a.get(key) else { return Ok(None) };
    let arr = v.as_array().filter(|x| x.len() == 2).ok_or(format!("{key} must be [pitch, yaw]"))?;
    let p = arr[0].as_f64().filter(|f| f.is_finite()).ok_or(format!("{key} must be numbers"))?;
    let y = arr[1].as_f64().filter(|f| f.is_finite()).ok_or(format!("{key} must be numbers"))?;
    Ok(Some([p.clamp(-89.0, 89.0), y]))
}

fn parse_key(v: &Value) -> R<Keyframe> {
    let o = v.as_object().ok_or("each keyframe must be an object")?;
    let time = o.get("time").and_then(Value::as_f64).filter(|t| t.is_finite() && *t >= 0.0).ok_or("keyframe time must be a number >= 0")?;
    let position = o.get("position").and_then(vec_of).ok_or("keyframe position must be [x, y, z]")?;
    let rotation = match o.get("rotation") {
        Some(r) => {
            let a = r.as_array().filter(|a| a.len() == 2).ok_or("rotation must be [pitch, yaw]")?;
            Some([a[0].as_f64().ok_or("rotation must be numbers")?.clamp(-89.0, 89.0), a[1].as_f64().ok_or("rotation must be numbers")?])
        }
        None => None,
    };
    let look_at = match o.get("look_at") {
        Some(l) => Some(vec_of(l).ok_or("look_at must be [x, y, z]")?),
        None => None,
    };
    let num = |k: &str| o.get(k).and_then(Value::as_f64).filter(|f| f.is_finite());
    for k in o.keys() {
        if !["time", "position", "rotation", "look_at", "fov", "roll", "focus"].contains(&k.as_str()) {
            return Err(format!("unknown keyframe field \"{k}\""));
        }
    }
    Ok(Keyframe { time, position, rotation, look_at, fov: num("fov").map(|f| f.clamp(5.0, 150.0)), roll: num("roll"), focus: num("focus").map(|f| f.clamp(1.0, 65536.0)), ..Keyframe::default() })
}

fn key_json(k: &Keyframe) -> Value {
    json!({ "time": k.time, "position": v3(k.position), "rotation": k.rotation, "look_at": k.look_at.map(v3), "fov": k.fov, "roll": k.roll, "focus": k.focus })
}

pub(super) fn shot_json(s: &Shot) -> Value {
    json!({
        "id": s.id,
        "name": s.name,
        "interpolation": s.interpolation.id(),
        "timing": s.timing,
        "rotation_interp": s.rotation_interp,
        "ease": s.ease,
        "duration": s.duration(),
        "keyframes": s.keyframes.iter().map(key_json).collect::<Vec<_>>(),
        "look": s.look,
        "orbit": s.orbit,
        "handheld": s.handheld,
        "lens": s.lens,
        "dof": s.dof,
        "motion_blur": s.motion_blur,
        "env": s.env,
        "selected_take": s.selected_take,
        "preset": s.preset,
        "notes": s.notes,
        "problems": s.problems(),
    })
}

fn pose_json(p: &hp_cine::Pose) -> Value {
    let [pitch, yaw, roll] = p.angles();
    json!({ "position": v3(p.pos), "pitch": (pitch * 100.0).round() / 100.0, "yaw": (yaw * 100.0).round() / 100.0, "roll": (roll * 100.0).round() / 100.0, "fov": p.fov })
}

fn job_json(j: &hp_cine::queue::Job) -> Value {
    json!({
        "job": j.id,
        "take": j.take,
        "status": j.status.id(),
        "error": match &j.status { hp_cine::queue::JobStatus::Failed(e) => Some(e.clone()), _ => None },
        "frame": j.next_frame,
        "frames": j.total_frames,
        "progress": (j.progress() * 1000.0).round() / 1000.0,
        "fps": j.fps,
        "resolution": [j.width, j.height],
        "folder": j.out_dir.display().to_string(),
        "segments": j.segments,
        "outputs": j.outputs,
        "frames_waited_for_assets": j.frames_waited_for_assets,
        "frames_rendered_while_loading": j.frames_rendered_while_loading,
        "frames_unsettled": j.frames_unsettled,
        "settling": j.settle.as_ref().map(|(f, _)| json!({ "frame": f, "renders": j.settle_tries })),
        "warnings": j.warnings,
    })
}

pub(super) fn path_arg(a: &Args<'_>, key: &str) -> R<Option<PathBuf>> {
    Ok(a.opt_str(key, 1024)?.map(PathBuf::from))
}

fn save_image(img: &image::RgbaImage, path: &Path) -> R<String> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("creating {}: {e}", d.display()))?;
    }
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let bytes = match ext.as_str() {
        "jpg" | "jpeg" => render::jpg_bytes(img, 90)?,
        "png" => render::png_bytes(img)?,
        _ => return Err(format!("{}: use .png or .jpg", path.display())),
    };
    std::fs::write(path, &bytes).map_err(|e| format!("writing {}: {e}", path.display()))?;
    Ok(hp_cine::manifest::sha256_hex(&bytes))
}

fn inline(img: &image::RgbaImage, max_w: u32) -> R<Vec<u8>> {
    if img.width() <= max_w {
        return render::png_bytes(img);
    }
    let h = (f64::from(img.height()) * f64::from(max_w) / f64::from(img.width())).round().max(1.0) as u32;
    render::png_bytes(&image::imageops::resize(img, max_w, h, image::imageops::FilterType::Triangle))
}

/// Runs renders with the capture policy on (and off again after, unless a render job runs).
pub(super) fn captured<T>(state: &mut AppState, time: f64, f: impl FnOnce(&mut AppState) -> R<T>) -> R<T> {
    if state.gfx.is_none() {
        return Err("the 3D renderer is not ready yet".into());
    }
    render::begin(state);
    let wait = state.runtime.cine.project.as_ref().map_or(30.0, |p| p.render.asset_wait_seconds).min(60.0);
    render::wait_ready(state, wait, Some(time));
    let r = f(state);
    render::end(state);
    r
}

fn ground_pos(state: &AppState, p: DVec3, ground: bool) -> R<DVec3> {
    if !ground {
        return Ok(p);
    }
    let (z, _) = scout::ground_at(state, p.x, p.y, None).ok_or("no ground under the position")?;
    Ok(DVec3::new(p.x, p.y, z + scout::EYE_HEIGHT))
}

// ---- projects and shots ----

fn cinematic_create_project(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    cinematic::new_project(state, a.opt_str("name", 255)?);
    if let Some(p) = path_arg(a, "path")? {
        state.runtime.cine.path = Some(p);
    }
    let rt = &mut state.runtime.cine;
    let mut saved = false;
    if let (Some(p), Some(path)) = (rt.project.as_ref(), rt.path.as_ref()) {
        p.save(path)?;
        rt.dirty = false;
        saved = true;
    }
    cinematic::show_panel(state, Some(true));
    let mut out = project_json(state);
    out["saved"] = json!(saved);
    Ok(ToolResult::json(out))
}

fn cinematic_open_project(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let path = PathBuf::from(a.str("path", 1024)?);
    let p = CineProject::load(&path)?;
    let rt = &mut state.runtime.cine;
    rt.selected = p.shots.first().map(|s| s.id.clone());
    rt.project = Some(p);
    rt.path = Some(path);
    rt.dirty = false;
    rt.playhead = 0.0;
    rt.playing = None;
    rt.reset_history();
    cinematic::show_panel(state, Some(true));
    Ok(ToolResult::json(project_json(state)))
}

fn cinematic_save_project(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    if let Some(p) = path_arg(a, "path")? {
        state.runtime.cine.path = Some(p);
    }
    let rt = &mut state.runtime.cine;
    let path = rt.path.clone().ok_or("give path (the map is not saved, so there is no default)")?;
    rt.project.as_ref().ok_or("no cinematic project is open")?.save(&path)?;
    rt.dirty = false;
    Ok(ToolResult::json(json!({ "saved": path.display().to_string() })))
}

fn project_json(state: &AppState) -> Value {
    let rt = &state.runtime.cine;
    let ff = jobs::find_ffmpeg(rt.project.as_ref().and_then(|p| p.render.ffmpeg.as_deref()));
    json!({
        "project": rt.project.as_ref().map(|p| serde_json::to_value(p).unwrap_or(Value::Null)),
        "path": rt.path.as_ref().map(|p| p.display().to_string()),
        "unsaved": rt.dirty,
        "selected_shot": rt.selected,
        "playhead": rt.playhead,
        "playing": rt.playing.is_some(),
        "drive_camera": rt.drive_camera,
        "layer": rt.layer,
        "panel": rt.show_panel,
        "jobs": rt.queue.jobs.iter().map(job_json).collect::<Vec<_>>(),
        "ffmpeg": ff.map(|p| p.display().to_string()),
    })
}

fn cinematic_get_project(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    Ok(ToolResult::json(project_json(state)))
}

fn cinematic_list_shots(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    let p = proj(state)?;
    let shots: Vec<Value> = p
        .ordered()
        .iter()
        .map(|s| json!({ "id": s.id, "name": s.name, "interpolation": s.interpolation.id(), "duration": s.duration(), "keyframes": s.keyframes.len(), "look_targets": s.look.len(), "problems": s.problems() }))
        .collect();
    Ok(ToolResult::json(json!({ "shots": shots, "selected": state.runtime.cine.selected })))
}

fn cinematic_create_shot(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let interp = a.opt_enum("interpolation", INTERPS)?.and_then(|s| Interp::from_id(&s)).unwrap_or_default();
    let mut keys = Vec::new();
    if let Some(list) = a.get("keyframes") {
        for k in list.as_array().ok_or("keyframes must be an array")? {
            keys.push(parse_key(k)?);
        }
    }
    if a.opt_bool("from_camera")?.unwrap_or(false) {
        keys.push(cinematic::key_from_camera(state, 0.0));
    }
    let fov = a.opt_f64("fov", 5.0, 150.0)?;
    let name = a.opt_str("name", 255)?.map(str::to_owned);
    let p = proj_mut(state)?;
    let id = p.new_shot_id();
    let mut s = Shot::new(id.clone(), name.unwrap_or_else(|| id.clone()));
    s.interpolation = interp;
    s.keyframes = keys;
    if let Some(f) = fov {
        s.lens.fov = f;
    }
    s.sort();
    let out = shot_json(&s);
    p.shots.push(s);
    let rt = &mut state.runtime.cine;
    rt.selected = Some(id);
    rt.playhead = 0.0;
    rt.dirty = true;
    Ok(ToolResult::json(out))
}

fn cinematic_delete_shot(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = a.str("shot", 128)?.to_owned();
    let p = proj_mut(state)?;
    let before = p.shots.len();
    p.shots.retain(|s| s.id != id);
    p.sequence.retain(|s| *s != id);
    if p.shots.len() == before {
        return Err(format!("no shot {id}"));
    }
    let rt = &mut state.runtime.cine;
    if rt.selected.as_deref() == Some(id.as_str()) {
        rt.selected = None;
    }
    rt.dirty = true;
    Ok(ToolResult::json(json!({ "deleted": id })))
}

fn cinematic_set_sequence(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let ids = a.strings("shots", 256)?;
    let p = proj_mut(state)?;
    for id in &ids {
        p.shot(id).ok_or(format!("no shot {id}"))?;
    }
    p.sequence = ids.clone();
    state.runtime.cine.dirty = true;
    Ok(ToolResult::json(json!({ "sequence": ids })))
}

fn aspect_arg(a: &Args<'_>) -> R<Option<Aspect>> {
    Ok(a.opt_str("aspect", 16)?.map(|s| Aspect::from_id(s).ok_or(format!("aspect must be one of {}", Aspect::IDS.join(", ")))).transpose()?)
}

fn cinematic_set_camera(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let from = a.opt_bool("from_editor")?.unwrap_or(false);
    let to = a.opt_bool("to_editor")?.unwrap_or(false);
    let position = a.opt_vec3("position")?;
    let pitch = a.opt_f64("pitch", -89.0, 89.0)?;
    let yaw = a.opt_f64("yaw", -360.0, 360.0)?;
    let roll = a.opt_f64("roll", -180.0, 180.0)?;
    let look_at = a.opt_vec3("look_at")?;
    let fov = a.opt_f64("fov", 5.0, 150.0)?;
    let near = a.opt_f64("near", 0.1, 1024.0)?;
    let aspect = aspect_arg(a)?;
    let custom = a.opt_f64("custom_aspect", 0.2, 5.0)?;
    let exposure = a.opt_f64("exposure", 0.01, 64.0)?;
    if look_at.is_some() && (pitch.is_some() || yaw.is_some()) {
        return Err("look_at sets pitch and yaw: give one or the other".into());
    }
    let ed = state.cameras.cam3d;
    let p = proj_mut(state)?;
    let c = &mut p.camera;
    if from {
        c.position = ed.pos;
        c.pitch = ed.pitch_deg;
        c.yaw = ed.yaw_deg;
        c.roll = 0.0;
    }
    if let Some(v) = position {
        c.position = v;
    }
    if let Some(v) = pitch {
        c.pitch = v;
    }
    if let Some(v) = yaw {
        c.yaw = v;
    }
    if let Some(v) = roll {
        c.roll = v;
    }
    if let Some(t) = look_at {
        let [pp, yy, _] = hp_cine::pose::to_pyr(hp_cine::pose::look_rotation(t - c.position, 0.0));
        c.pitch = pp;
        c.yaw = yy;
    }
    if let Some(v) = fov {
        c.lens.fov = v;
    }
    if let Some(v) = near {
        c.lens.near = v;
    }
    if let Some(v) = aspect {
        c.lens.aspect = v;
    }
    if let Some(v) = custom {
        c.lens.custom_aspect = v;
    }
    if exposure.is_some() {
        c.lens.exposure = exposure;
    }
    let cam = c.clone();
    state.runtime.cine.dirty = true;
    if to {
        hp_app::cinematic::drive_camera(state, &cam.pose());
    }
    Ok(ToolResult::json(json!({ "camera": cam, "pose": pose_json(&cam.pose()) })))
}

fn cinematic_add_keyframe(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = shot_id(state, a)?;
    let time = a.opt_f64("time", 0.0, 3600.0)?.ok_or("time is required")?;
    let cam = cinematic::key_from_camera(state, time);
    let from = a.opt_bool("from_camera")?.unwrap_or(false);
    let mut k = Keyframe { time, position: a.opt_vec3("position")?.unwrap_or(cam.position), ..Keyframe::default() };
    if from {
        k.rotation = cam.rotation;
    }
    if let Some(r) = opt_vec2(a, "rotation")? {
        k.rotation = Some(r);
    }
    k.look_at = a.opt_vec3("look_at")?;
    k.fov = a.opt_f64("fov", 5.0, 150.0)?;
    k.roll = a.opt_f64("roll", -180.0, 180.0)?;
    let s = shot_mut(state, &id)?;
    if s.keyframes.iter().any(|x| (x.time - time).abs() < 1e-6) {
        return Err(format!("shot {id} has a keyframe at {time} s already (cinematic_update_keyframe changes it)"));
    }
    s.keyframes.push(k);
    s.sort();
    Ok(ToolResult::json(shot_json(s)))
}

fn cinematic_update_keyframe(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = shot_id(state, a)?;
    let i = a.opt_u64("index", 0, 511)?.ok_or("index is required")? as usize;
    let time = a.opt_f64("time", 0.0, 3600.0)?;
    let pos = a.opt_vec3("position")?;
    let rot = opt_vec2(a, "rotation")?;
    let look = a.opt_vec3("look_at")?;
    let fov = a.opt_f64("fov", 5.0, 150.0)?;
    let roll = a.opt_f64("roll", -180.0, 180.0)?;
    let focus = a.opt_f64("focus", 1.0, 65536.0)?;
    let clear = a.strings("clear", 5)?;
    let s = shot_mut(state, &id)?;
    let n = s.keyframes.len();
    let k = s.keyframes.get_mut(i).ok_or(format!("shot {id} has {n} keyframes"))?;
    for c in &clear {
        match c.as_str() {
            "rotation" => k.rotation = None,
            "focus" => k.focus = None,
            "look_at" => k.look_at = None,
            "fov" => k.fov = None,
            "roll" => k.roll = None,
            other => return Err(format!("clear: unknown field {other}")),
        }
    }
    if let Some(t) = time {
        k.time = t;
    }
    if let Some(p) = pos {
        k.position = p;
    }
    if rot.is_some() {
        k.rotation = rot;
    }
    if look.is_some() {
        k.look_at = look;
    }
    if fov.is_some() {
        k.fov = fov;
    }
    if roll.is_some() {
        k.roll = roll;
    }
    if focus.is_some() {
        k.focus = focus;
    }
    s.sort();
    Ok(ToolResult::json(shot_json(s)))
}

fn cinematic_remove_keyframe(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = shot_id(state, a)?;
    let i = a.opt_u64("index", 0, 511)?.ok_or("index is required")? as usize;
    let s = shot_mut(state, &id)?;
    if i >= s.keyframes.len() {
        return Err(format!("shot {id} has {} keyframes", s.keyframes.len()));
    }
    s.keyframes.remove(i);
    Ok(ToolResult::json(shot_json(s)))
}

fn cinematic_set_interpolation(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = shot_id(state, a)?;
    let interp = a.opt_enum("interpolation", INTERPS)?.and_then(|s| Interp::from_id(&s));
    let timing = a.opt_enum("timing", &["constant_speed", "keyframes"])?;
    let rot = a.opt_enum("rotation", &["squad", "slerp"])?;
    let ein = a.opt_f64("ease_in", 0.0, 0.5)?;
    let eout = a.opt_f64("ease_out", 0.0, 0.5)?;
    let oc = a.opt_vec3("orbit_center")?;
    let od = a.opt_f64("orbit_degrees", -1440.0, 1440.0)?;
    let or = a.opt_f64("orbit_radius", 1.0, 65536.0)?;
    let hand = a.opt_bool("handheld")?;
    let seed = a.opt_u64("seed", 0, u64::from(u32::MAX))?;
    let amp = a.opt_f64("amplitude", 0.0, 64.0)?;
    let ang = a.opt_f64("angle", 0.0, 10.0)?;
    let freq = a.opt_f64("frequency", 0.01, 20.0)?;
    let s = shot_mut(state, &id)?;
    if let Some(i) = interp {
        s.interpolation = i;
    }
    if let Some(t) = timing {
        s.timing = if t == "keyframes" { Timing::Keyframes } else { Timing::ConstantSpeed };
    }
    if let Some(r) = rot {
        s.rotation_interp = if r == "slerp" { RotInterp::Slerp } else { RotInterp::Squad };
    }
    s.ease = Ease { ease_in: ein.unwrap_or(s.ease.ease_in), ease_out: eout.unwrap_or(s.ease.ease_out) };
    if oc.is_some() || od.is_some() || or.is_some() {
        let o = s.orbit.get_or_insert_with(Orbit::default);
        if let Some(c) = oc {
            o.center = c;
        }
        if let Some(d) = od {
            o.degrees = d;
        }
        if or.is_some() {
            o.radius = or;
        }
    }
    match hand {
        Some(false) => s.handheld = None,
        Some(true) => {
            s.handheld.get_or_insert_with(Handheld::default);
        }
        None => {}
    }
    if seed.is_some() || amp.is_some() || ang.is_some() || freq.is_some() {
        let h = s.handheld.get_or_insert_with(Handheld::default);
        if let Some(v) = seed {
            h.seed = v;
        }
        if let Some(v) = amp {
            h.amplitude = v;
        }
        if let Some(v) = ang {
            h.angle = v;
        }
        if let Some(v) = freq {
            h.frequency = v;
        }
    }
    Ok(ToolResult::json(shot_json(s)))
}

fn cinematic_set_look_target(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = shot_id(state, a)?;
    let clear = a.opt_bool("clear")?.unwrap_or(false);
    let mut list = Vec::new();
    if let Some(v) = a.get("targets") {
        for t in v.as_array().ok_or("targets must be an array")? {
            let o = t.as_object().ok_or("each target must be an object")?;
            let time = o.get("time").and_then(Value::as_f64).filter(|t| t.is_finite() && *t >= 0.0).ok_or("target time must be >= 0")?;
            let point = o.get("point").and_then(vec_of).ok_or("target point must be [x, y, z]")?;
            let blend = o.get("blend").and_then(Value::as_f64).filter(|b| b.is_finite() && *b >= 0.0).unwrap_or(1.0);
            list.push(LookKey { time, point, blend });
        }
    }
    if !clear && list.is_empty() {
        return Err("give targets, or clear".into());
    }
    let s = shot_mut(state, &id)?;
    s.look = list;
    s.sort();
    Ok(ToolResult::json(shot_json(s)))
}

fn cinematic_set_lens(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = shot_id(state, a)?;
    let fov = a.opt_f64("fov", 5.0, 150.0)?;
    let near = a.opt_f64("near", 0.1, 1024.0)?;
    let aspect = aspect_arg(a)?;
    let custom = a.opt_f64("custom_aspect", 0.2, 5.0)?;
    let exposure = a.opt_f64("exposure", 0.01, 64.0)?;
    let s = shot_mut(state, &id)?;
    let l = &mut s.lens;
    if let Some(v) = fov {
        l.fov = v;
    }
    if let Some(v) = near {
        l.near = v;
    }
    if let Some(v) = aspect {
        l.aspect = v;
    }
    if let Some(v) = custom {
        l.custom_aspect = v;
    }
    if exposure.is_some() {
        l.exposure = exposure;
    }
    Ok(ToolResult::json(shot_json(s)))
}

fn cinematic_seek(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = shot_id(state, a)?;
    let t = a.opt_f64("time", 0.0, 3600.0)?.ok_or("time is required")?;
    let drive = a.opt_bool("drive_camera")?;
    let rt = &mut state.runtime.cine;
    rt.selected = Some(id);
    rt.playing = None;
    rt.playhead = t;
    if let Some(d) = drive {
        rt.drive_camera = d;
    }
    let pose = rt.pose().ok_or("the shot has no keyframes")?;
    if rt.drive_camera {
        hp_app::cinematic::drive_camera(state, &pose);
    }
    Ok(ToolResult::json(json!({ "time": t, "camera": pose_json(&pose) })))
}

fn cinematic_play(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = shot_id(state, a)?;
    let from = a.opt_f64("from", 0.0, 3600.0)?;
    let looping = a.opt_bool("loop")?.unwrap_or(false);
    let now = state.frame.time;
    let rt = &mut state.runtime.cine;
    rt.selected = Some(id);
    let from = from.unwrap_or(rt.playhead);
    rt.playhead = from;
    rt.playing = Some(hp_app::cinematic::Playback { started: now, from, looping });
    rt.drive_camera = true;
    Ok(ToolResult::json(json!({ "playing": true, "from": from, "loop": looping, "duration": rt.shot().map(Shot::duration) })))
}

fn cinematic_pause(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    let rt = &mut state.runtime.cine;
    rt.playing = None;
    Ok(ToolResult::json(json!({ "playing": false, "playhead": rt.playhead })))
}

/// The pose and lens for a shot at a time, or the free camera.
fn subject(state: &AppState, shot: Option<&str>, time: Option<f64>) -> R<(hp_cine::Pose, hp_cine::Lens, String)> {
    let p = proj(state)?;
    match shot {
        Some(id) => {
            let s = p.shot(id).ok_or(format!("no shot {id}"))?;
            if s.keyframes.is_empty() {
                return Err(format!("shot {id} has no keyframes"));
            }
            let t = time.unwrap_or(state.runtime.cine.playhead).min(s.duration());
            Ok((s.sample(t), s.lens.clone(), format!("shot {id} at {t:.3} s")))
        }
        None => Ok((p.camera.pose(), p.camera.lens.clone(), "free camera".into())),
    }
}

/// A capture of a shot with its effects (depth of field, motion blur, environment keys), or a plain capture.
#[allow(clippy::too_many_arguments)]
fn render_subject(state: &mut AppState, shot: Option<&str>, time: Option<f64>, pose: &hp_cine::Pose, lens: &hp_cine::Lens, size: [u32; 2], effects: bool) -> R<image::RgbaImage> {
    let t = time.unwrap_or(0.0);
    let s = shot.filter(|_| effects).and_then(|id| state.runtime.cine.project.as_ref().and_then(|p| p.shot(id)).cloned());
    match s {
        Some(s) => {
            let fps = state.runtime.cine.project.as_ref().map_or(24, |p| p.render.fps);
            let t = time.unwrap_or(state.runtime.cine.playhead).min(s.duration());
            crate::dispatch::cinematic::effects::render_shot_frame(state, render::CINE_VIEW, &s, t, t, fps, size, true)
        }
        None => render::render_pose(state, render::CINE_VIEW, pose, lens, size, t),
    }
}
fn cinematic_render_preview(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let free = a.opt_bool("free_camera")?.unwrap_or(false);
    let shot = if free { None } else { a.opt_str("shot", 128)?.map(str::to_owned).or_else(|| state.runtime.cine.selected.clone()) };
    let time = a.opt_f64("time", 0.0, 3600.0)?;
    let w = a.opt_u64("width", 64, 1920)?.unwrap_or(1280) as u32;
    let h = a.opt_u64("height", 64, 1920)?.unwrap_or(720) as u32;
    let (pose, lens, what) = subject(state, shot.as_deref(), time)?;
    let img = captured(state, time.unwrap_or(0.0), |s| render_subject(s, shot.as_deref(), time, &pose, &lens, [w, h], a.opt_bool("effects")?.unwrap_or(true)))?;
    Ok(ToolResult::png(&render::png_bytes(&img)?, format!("{what}, {w}x{h}, clean capture")))
}

fn cinematic_capture(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let path = PathBuf::from(a.str("path", 1024)?);
    let shot = a.opt_str("shot", 128)?.map(str::to_owned);
    let time = a.opt_f64("time", 0.0, 3600.0)?;
    let (dw, dh) = state.runtime.cine.project.as_ref().map_or((1920, 1080), |p| (p.render.width, p.render.height));
    let w = a.opt_u64("width", 16, 8192)?.map_or(dw, |v| v as u32);
    let h = a.opt_u64("height", 16, 8192)?.map_or(dh, |v| v as u32);
    let (pose, lens, what) = subject(state, shot.as_deref(), time)?;
    let img = captured(state, time.unwrap_or(0.0), |s| render_subject(s, shot.as_deref(), time, &pose, &lens, [w, h], a.opt_bool("effects")?.unwrap_or(true)))?;
    let sha = save_image(&img, &path)?;
    Ok(ToolResult::json(json!({
        "path": path.display().to_string(),
        "sha256": sha,
        "width": img.width(),
        "height": img.height(),
        "active_area": hp_cine::path::active_area(w, h, lens.ratio()),
        "camera": pose_json(&pose),
        "what": what,
    })))
}

fn cinematic_render_contact_sheet(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let count = a.opt_u64("count", 1, 24)?.unwrap_or(6) as usize;
    let tw = a.opt_u64("thumb_width", 64, 960)?.unwrap_or(320) as u32;
    let cols = a.opt_u64("columns", 1, 12)?.unwrap_or(6) as usize;
    let path = path_arg(a, "path")?;
    let p = proj(state)?;
    let shots: Vec<Shot> = match a.opt_str("shot", 128)? {
        Some(id) => vec![p.shot(id).ok_or(format!("no shot {id}"))?.clone()],
        None => p.ordered().into_iter().cloned().collect(),
    };
    let shots: Vec<Shot> = shots.into_iter().filter(|s| !s.keyframes.is_empty()).collect();
    if shots.is_empty() {
        return Err("no shot with keyframes".into());
    }
    let th = (f64::from(tw) * 9.0 / 16.0).round() as u32;
    let mut frames = Vec::new();
    let mut index = Vec::new();
    let imgs = captured(state, 0.0, |st| {
        let mut out = Vec::new();
        for s in &shots {
            let d = s.duration();
            for i in 0..count {
                let t = if count == 1 { 0.0 } else { d * i as f64 / (count - 1) as f64 };
                out.push(render::render_pose(st, render::SCOUT_VIEW, &s.sample(t), &s.lens, [tw, th], t)?);
                index.push(json!({ "shot": s.id, "time": (t * 1000.0).round() / 1000.0 }));
            }
        }
        Ok(out)
    })?;
    frames.extend(imgs);
    let sheet = render::tile(&frames, cols, 4);
    let saved = match &path {
        Some(p) => Some(json!({ "path": p.display().to_string(), "sha256": save_image(&sheet, p)? })),
        None => None,
    };
    let mut r = ToolResult::png(&inline(&sheet, 1920)?, format!("contact sheet: {} frames", frames.len()));
    r.content.push(hp_mcp::protocol::Content::Text(json!({ "frames": index, "saved": saved, "size": [sheet.width(), sheet.height()] }).to_string()));
    Ok(r)
}

fn shot_samples(s: &Shot, fps: u32) -> Vec<(f64, DVec3)> {
    let clock = hp_cine::CinematicClock::new(fps);
    let n = clock.frames_for(s.duration()).min(20_000);
    let sampler = hp_cine::path::Sampler::new(s);
    (0..n).map(|f| (clock.time_of(f), sampler.pose(clock.time_of(f)).pos)).collect()
}

fn cinematic_validate_shot(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = shot_id(state, a)?;
    let radius = a.opt_f64("radius", 0.0, 256.0)?.unwrap_or(8.0);
    let s = proj(state)?.shot(&id).cloned().ok_or("no shot")?;
    let path = if s.keyframes.is_empty() { Value::Null } else { scout::check_path(state, &shot_samples(&s, 24), radius, false, false) };
    let scene = scout::validate_scene(state);
    let problems = s.problems();
    Ok(ToolResult::json(json!({
        "shot": id,
        "ok": problems.is_empty() && path["ok"].as_bool().unwrap_or(false) && scene["ok"].as_bool().unwrap_or(false),
        "problems": problems,
        "path": path,
        "scene": scene,
    })))
}

fn cinematic_validate_scene(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    Ok(ToolResult::json(scout::validate_scene(state)))
}

// ---- scouting ----

fn cinematic_map_overview(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let w = a.opt_u64("width", 128, 1920)?.unwrap_or(1024) as u32;
    let h = a.opt_u64("height", 128, 1920)?.unwrap_or(1024) as u32;
    let (min, max) = match (a.opt_vec3("min")?, a.opt_vec3("max")?) {
        (Some(a), Some(b)) => (a.min(b), a.max(b)),
        (None, None) => scout::map_bounds(state).ok_or("the map is empty")?,
        _ => return Err("give both min and max".into()),
    };
    let size = max - min;
    let center = (min + max) * 0.5;
    // A narrow perspective camera far above, looking straight down: a textured, lit view of the map.
    let fov = 40.0f64;
    let aspect = f64::from(w) / f64::from(h);
    let half_y = (size.y * 0.5).max(size.x * 0.5 / aspect) * 1.02;
    let dist = half_y / (fov.to_radians() * 0.5).tan();
    let eye = DVec3::new(center.x, center.y, max.z + dist);
    // Yaw 90 puts world +y at the top of the image.
    let pose = hp_cine::Pose { pos: eye, rot: hp_cine::pose::from_pyr(-90.0, 90.0, 0.0), fov };
    let lens = hp_cine::Lens { fov, near: 16.0, aspect: Aspect::Custom, custom_aspect: aspect, exposure: None };
    let ppu = f64::from(h) / (2.0 * half_y);
    let path = path_arg(a, "path")?;
    let img = captured(state, 0.0, |s| render::render_pose_with(s, render::SCOUT_VIEW, &pose, &lens, [w, h], 0.0, true, &crate::dispatch::cinematic::effects::FrameFx::default()))?;
    let saved = match &path {
        Some(p) => Some(save_image(&img, p)?),
        None => None,
    };
    let mut r = ToolResult::png(&render::png_bytes(&img)?, format!("top-down overview, {w}x{h}"));
    r.content.push(hp_mcp::protocol::Content::Text(
        json!({ "min": v3(min), "max": v3(max), "center": v3(center), "pixels_per_unit": ppu, "eye": v3(eye), "note": "a 40 degree perspective camera straight above the region; image right = world +x, image up = world +y; pixels_per_unit is at the top of the region", "saved": path.map(|p| p.display().to_string()), "sha256": saved }).to_string(),
    ));
    Ok(r)
}

fn cinematic_get_landmarks(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let limit = a.opt_u64("limit", 1, 500)?.unwrap_or(40) as usize;
    let min = a.opt_f64("min_size", 0.0, 65536.0)?.unwrap_or(128.0);
    Ok(ToolResult::json(scout::landmarks(state, limit, min)))
}

fn cinematic_find_ground(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let x = a.opt_f64("x", -131072.0, 131072.0)?.ok_or("x is required")?;
    let y = a.opt_f64("y", -131072.0, 131072.0)?.ok_or("y is required")?;
    let from = a.opt_f64("from_z", -131072.0, 131072.0)?;
    let eye = a.opt_f64("eye_height", 0.0, 4096.0)?.unwrap_or(scout::EYE_HEIGHT);
    match scout::ground_at(state, x, y, from) {
        Some((z, h)) => Ok(ToolResult::json(json!({
            "found": true,
            "ground_z": z,
            "eye": [x, y, z + eye],
            "normal": v3(h.normal),
            "object": scout::obj_json(h.obj),
            "material": scout::hit_material(state, &h),
        }))),
        None => Ok(ToolResult::json(json!({ "found": false }))),
    }
}

fn cinematic_raycast(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let o = a.vec3("origin")?;
    let dir = match (a.opt_vec3("direction")?, a.opt_vec3("target")?) {
        (Some(d), None) => d,
        (None, Some(t)) => t - o,
        _ => return Err("give direction or target".into()),
    };
    let max = a.opt_f64("max", 1.0, 262144.0)?.unwrap_or(65536.0);
    let props = a.opt_bool("props")?.unwrap_or(false);
    match scout::raycast(state, o, dir, max, props) {
        Some(h) => Ok(ToolResult::json(json!({
            "hit": true, "point": v3(h.point), "distance": h.t, "normal": v3(h.normal),
            "object": scout::obj_json(h.obj), "material": scout::hit_material(state, &h),
        }))),
        None => Ok(ToolResult::json(json!({ "hit": false }))),
    }
}

fn cinematic_check_visibility(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let eye = a.vec3("eye")?;
    let props = a.opt_bool("props")?.unwrap_or(false);
    let (subject, extent) = match (a.opt_vec3("subject")?, a.opt_u64("entity", 1, u64::from(u32::MAX))?) {
        (Some(p), None) => (p, None),
        (None, Some(id)) => {
            let n = state.doc.scene().entity(id as u32).ok_or(format!("no entity {id}"))?;
            let b = state.entity_bounds(&n.entity).ok_or(format!("entity {id} has no bounds"))?;
            ((b.min + b.max) * 0.5, Some((b.min, b.max)))
        }
        _ => return Err("give subject or entity".into()),
    };
    Ok(ToolResult::json(scout::visibility(state, eye, subject, extent, props)))
}

fn cinematic_capture_grid(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let pos = ground_pos(state, a.vec3("position")?, a.opt_bool("ground")?.unwrap_or(false))?;
    let pitch = a.opt_f64("pitch", -89.0, 89.0)?.unwrap_or(0.0);
    let fov = a.opt_f64("fov", 10.0, 120.0)?.unwrap_or(60.0);
    let w = a.opt_u64("width", 64, 960)?.unwrap_or(384) as u32;
    let h = a.opt_u64("height", 64, 960)?.unwrap_or(216) as u32;
    let path = path_arg(a, "path")?;
    let lens = hp_cine::Lens { fov, aspect: Aspect::Custom, custom_aspect: f64::from(w) / f64::from(h), ..hp_cine::Lens::default() };
    let imgs = captured(state, 0.0, |s| {
        (0..8)
            .map(|i| {
                let pose = hp_cine::Pose { pos, rot: hp_cine::pose::from_pyr(pitch, f64::from(i) * 45.0, 0.0), fov };
                render::render_pose(s, render::SCOUT_VIEW, &pose, &lens, [w, h], 0.0)
            })
            .collect::<R<Vec<_>>>()
    })?;
    let sheet = render::tile(&imgs, 4, 4);
    let saved = match &path {
        Some(p) => Some(save_image(&sheet, p)?),
        None => None,
    };
    let mut r = ToolResult::png(&inline(&sheet, 1920)?, format!("8 directions from {:.0}, {:.0}, {:.0}", pos.x, pos.y, pos.z));
    r.content.push(hp_mcp::protocol::Content::Text(
        json!({ "position": v3(pos), "yaws": [0, 45, 90, 135, 180, 225, 270, 315], "layout": "row 1: yaw 0-135, row 2: yaw 180-315", "saved": path.map(|p| p.display().to_string()), "sha256": saved }).to_string(),
    ));
    Ok(r)
}

fn cinematic_capture_panorama(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let pos = ground_pos(state, a.vec3("position")?, a.opt_bool("ground")?.unwrap_or(false))?;
    let pitch = a.opt_f64("pitch", -60.0, 60.0)?.unwrap_or(0.0);
    let h = a.opt_u64("height", 64, 1080)?.unwrap_or(360) as u32;
    let path = path_arg(a, "path")?;
    // 8 views of 45 degrees horizontal FOV; vertical FOV from the view's aspect.
    let w = h.max(64);
    let hfov = 45f64.to_radians();
    let vfov = (2.0 * ((hfov * 0.5).tan() * f64::from(h) / f64::from(w)).atan()).to_degrees();
    let lens = hp_cine::Lens { fov: vfov, aspect: Aspect::Custom, custom_aspect: f64::from(w) / f64::from(h), ..hp_cine::Lens::default() };
    let imgs = captured(state, 0.0, |s| {
        (0..8)
            .map(|i| {
                // Left to right = turning clockwise (yaw decreasing), like turning right on the spot.
                let pose = hp_cine::Pose { pos, rot: hp_cine::pose::from_pyr(pitch, -f64::from(i) * 45.0, 0.0), fov: vfov };
                render::render_pose(s, render::SCOUT_VIEW, &pose, &lens, [w, h], 0.0)
            })
            .collect::<R<Vec<_>>>()
    })?;
    let strip = render::tile(&imgs, 8, 0);
    let saved = match &path {
        Some(p) => Some(save_image(&strip, p)?),
        None => None,
    };
    let mut r = ToolResult::png(&inline(&strip, 1920)?, format!("panorama from {:.0}, {:.0}, {:.0}", pos.x, pos.y, pos.z));
    r.content.push(hp_mcp::protocol::Content::Text(
        json!({ "position": v3(pos), "segments": 8, "segment_hfov": 45, "left_to_right_yaw": [0, -45, -90, -135, -180, -225, -270, -315], "saved": path.map(|p| p.display().to_string()), "sha256": saved }).to_string(),
    ));
    Ok(r)
}

fn cinematic_check_path(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let radius = a.opt_f64("radius", 0.0, 256.0)?.unwrap_or(8.0);
    let fps = a.opt_u64("fps", 1, 120)?.unwrap_or(24) as u32;
    let props = a.opt_bool("props")?.unwrap_or(false);
    let samples = if let Some(v) = a.get("points") {
        let list = v.as_array().ok_or("points must be an array")?;
        list.iter().enumerate().map(|(i, p)| vec_of(p).map(|v| (i as f64, v)).ok_or("points must be [x, y, z]".to_owned())).collect::<R<Vec<_>>>()?
    } else {
        let id = shot_id(state, a)?;
        let s = proj(state)?.shot(&id).cloned().ok_or("no shot")?;
        shot_samples(&s, fps)
    };
    let mesh = a.opt_bool("mesh")?.unwrap_or(true);
    Ok(ToolResult::json(scout::check_path(state, &samples, radius, props, mesh)))
}

// ---- settings and panel ----

fn cinematic_set_render_settings(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let w = a.opt_u64("width", 16, 8192)?;
    let h = a.opt_u64("height", 16, 8192)?;
    let fps = a.opt_u64("fps", 1, 120)?;
    if let Some(f) = fps
        && ![24, 25, 30, 48, 50, 60].contains(&f)
    {
        return Err(format!("{f} fps: use 24, 30 or 60 (25, 48 and 50 also work)"));
    }
    let lit = a.opt_bool("lit")?;
    let particles = a.opt_bool("particles")?;
    let crf = a.opt_u64("crf", 0, 51)?;
    let ff = path_arg(a, "ffmpeg")?;
    let out = path_arg(a, "output_dir")?;
    let wait = a.opt_f64("asset_wait_seconds", 0.0, 600.0)?;
    let del = a.opt_bool("delete_frames_after_encode")?;
    let settle = a.opt_u64("settle_tries", 1, 32)?;
    let p = proj_mut(state)?;
    let r = &mut p.render;
    if let Some(v) = w {
        r.width = v as u32;
    }
    if let Some(v) = h {
        r.height = v as u32;
    }
    if let Some(v) = fps {
        r.fps = v as u32;
    }
    if let Some(v) = lit {
        r.lit = v;
    }
    if let Some(v) = particles {
        r.particles = v;
    }
    if let Some(v) = crf {
        r.crf = v as u32;
    }
    if ff.is_some() {
        r.ffmpeg = ff;
    }
    if out.is_some() {
        r.output_dir = out;
    }
    if let Some(v) = wait {
        r.asset_wait_seconds = v;
    }
    if let Some(v) = del {
        r.delete_frames_after_encode = v;
    }
    if let Some(v) = settle {
        r.settle_tries = v as u32;
    }
    let settings = r.clone();
    state.runtime.cine.dirty = true;
    let found = jobs::find_ffmpeg(settings.ffmpeg.as_deref());
    Ok(ToolResult::json(json!({ "render": settings, "ffmpeg_found": found.map(|p| p.display().to_string()) })))
}

fn cinematic_show(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    if let Some(p) = a.opt_bool("panel")? {
        cinematic::show_panel(state, Some(p));
    }
    if let Some(l) = a.opt_bool("layer")? {
        state.runtime.cine.layer = l;
    }
    let rt = &state.runtime.cine;
    Ok(ToolResult::json(json!({ "panel": rt.show_panel, "layer": rt.layer })))
}

// ---- render queue ----

fn cinematic_render_shot(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let mut shots = a.strings("shots", 256)?;
    if let Some(s) = a.opt_str("shot", 128)? {
        shots.insert(0, s.to_owned());
    }
    let take = a.opt_str("take", 64)?.map(str::to_owned).unwrap_or_else(|| shots.first().cloned().unwrap_or_else(|| "sequence".into()));
    let w = a.opt_u64("width", 16, 8192)?;
    let h = a.opt_u64("height", 16, 8192)?;
    let size = match (w, h) {
        (Some(w), Some(h)) => Some([w as u32, h as u32]),
        (None, None) => None,
        _ => return Err("give both width and height".into()),
    };
    let fps = a.opt_u64("fps", 1, 120)?.map(|f| f as u32);
    let encode = a.opt_bool("encode")?.unwrap_or(true);
    let out = path_arg(a, "output_dir")?;
    let id = jobs::submit(state, &shots, &take, size, fps, encode, out)?;
    let j = state.runtime.cine.queue.get(&id).ok_or("the job is gone")?;
    Ok(ToolResult::json(job_json(j)))
}

fn cinematic_render_queue(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    let q = &state.runtime.cine.queue;
    Ok(ToolResult::json(json!({ "busy": q.busy(), "jobs": q.jobs.iter().map(job_json).collect::<Vec<_>>() })))
}

fn job_id(state: &AppState, a: &Args<'_>) -> R<String> {
    match a.opt_str("job", 64)? {
        Some(j) => Ok(j.to_owned()),
        None => state.runtime.cine.queue.jobs.last().map(|j| j.id.clone()).ok_or_else(|| "no render jobs".to_owned()),
    }
}

fn cinematic_get_progress(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = job_id(state, a)?;
    let j = state.runtime.cine.queue.get(&id).ok_or(format!("no render job {id}"))?;
    let mut v = job_json(j);
    v["waiting_for"] = json!(state.runtime.cine.waiting_for);
    Ok(ToolResult::json(v))
}

fn cinematic_cancel_render(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = a.str("job", 64)?.to_owned();
    state.runtime.cine.queue.cancel(&id)?;
    render::end(state);
    let j = state.runtime.cine.queue.get(&id).ok_or("gone")?;
    Ok(ToolResult::json(job_json(j)))
}

fn cinematic_resume_render(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = a.str("job", 64)?.to_owned();
    let from = state.runtime.cine.queue.resume(&id)?;
    render::begin(state);
    let j = state.runtime.cine.queue.get(&id).ok_or("gone")?;
    let mut v = job_json(j);
    v["resumed_from"] = json!(from);
    Ok(ToolResult::json(v))
}

fn cinematic_get_frame(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = a.str("job", 64)?.to_owned();
    let f = a.opt_u64("frame", 0, 10_000_000)?.ok_or("frame is required")?;
    let inline_img = a.opt_bool("inline")?.unwrap_or(true);
    let j = state.runtime.cine.queue.get(&id).ok_or(format!("no render job {id}"))?;
    let path = j.frame_path(f);
    let info = json!({
        "job": id,
        "frame": f,
        "time": j.locate(f).map(|(s, t)| json!({ "shot": s, "time": t })),
        "path": path.display().to_string(),
        "exists": path.is_file(),
        "sha256": j.frame_sha256.get(f as usize),
    });
    if !inline_img || !path.is_file() {
        return Ok(ToolResult::json(info));
    }
    let img = image::open(&path).map_err(|e| format!("reading {}: {e}", path.display()))?.to_rgba8();
    let mut r = ToolResult::png(&inline(&img, 1280)?, format!("{id} frame {f}"));
    r.content.push(hp_mcp::protocol::Content::Text(info.to_string()));
    Ok(r)
}

fn cinematic_export_manifest(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = a.str("job", 64)?.to_owned();
    let m = jobs::manifest(state, &id).ok_or(format!("no render job {id}"))?;
    let path = match path_arg(a, "path")? {
        Some(p) => p,
        None => state.runtime.cine.queue.get(&id).ok_or("gone")?.out_dir.join("manifest.json"),
    };
    m.save(&path)?;
    let mut v = serde_json::to_value(&m).map_err(|e| e.to_string())?;
    v["written"] = json!(path.display().to_string());
    v["take_digest"] = json!(m.take_digest());
    Ok(ToolResult::json(v))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::semantic_tests::{err, ok};

    #[test]
    fn project_shots_keys_and_scouting_without_a_gpu() {
        let mut s = hp_app::testing::test_state();
        err(&mut s, "cinematic_list_shots", json!({}));
        let dir = std::env::temp_dir().join(format!("cine-mcp-{}", std::process::id()));
        let path = dir.join("t.cine.json");
        let p = ok(&mut s, "cinematic_create_project", json!({ "name": "t", "path": path.display().to_string() }));
        assert_eq!(p["saved"], true);
        let shot = ok(&mut s, "cinematic_create_shot", json!({
            "name": "dolly", "interpolation": "dolly",
            "keyframes": [{ "time": 0, "position": [0, 0, 64] }, { "time": 4, "position": [400, 0, 64], "fov": 50 }],
        }));
        assert_eq!(shot["duration"], 4.0);
        err(&mut s, "cinematic_create_shot", json!({ "keyframes": [{ "time": 0 }] }));
        ok(&mut s, "cinematic_add_keyframe", json!({ "shot": "shot1", "time": 2, "position": [200, 50, 64] }));
        err(&mut s, "cinematic_add_keyframe", json!({ "shot": "shot1", "time": 2 }));
        let u = ok(&mut s, "cinematic_update_keyframe", json!({ "shot": "shot1", "index": 1, "roll": 5, "rotation": [0, 90] }));
        assert_eq!(u["keyframes"][1]["roll"], 5.0);
        ok(&mut s, "cinematic_remove_keyframe", json!({ "shot": "shot1", "index": 1 }));
        let i = ok(&mut s, "cinematic_set_interpolation", json!({ "interpolation": "handheld", "seed": 7, "ease_in": 0.2, "timing": "keyframes" }));
        assert_eq!(i["handheld"]["seed"], 7);
        ok(&mut s, "cinematic_set_look_target", json!({ "targets": [{ "time": 0, "point": [100, 500, 0] }, { "time": 2, "point": [500, 0, 0], "blend": 1 }] }));
        let l = ok(&mut s, "cinematic_set_lens", json!({ "aspect": "2.39:1", "exposure": 1.5 }));
        assert_eq!(l["lens"]["aspect"], "2.39:1");
        let sk = ok(&mut s, "cinematic_seek", json!({ "time": 1.0 }));
        assert!(sk["camera"]["position"].is_array());
        ok(&mut s, "cinematic_play", json!({ "loop": true }));
        ok(&mut s, "cinematic_pause", json!({}));
        let c = ok(&mut s, "cinematic_set_camera", json!({ "position": [0, 0, 100], "look_at": [100, 0, 100], "aspect": "custom", "custom_aspect": 2.0 }));
        assert!((c["camera"]["yaw"].as_f64().unwrap()).abs() < 1e-6);
        let r = ok(&mut s, "cinematic_set_render_settings", json!({ "width": 1280, "height": 720, "fps": 24 }));
        assert_eq!(r["render"]["fps"], 24);
        err(&mut s, "cinematic_set_render_settings", json!({ "fps": 23 }));
        ok(&mut s, "cinematic_set_sequence", json!({ "shots": ["shot1"] }));
        err(&mut s, "cinematic_set_sequence", json!({ "shots": ["nope"] }));
        assert_eq!(ok(&mut s, "cinematic_list_shots", json!({}))["shots"].as_array().unwrap().len(), 1);
        ok(&mut s, "cinematic_save_project", json!({}));
        let reopened = ok(&mut s, "cinematic_open_project", json!({ "path": path.display().to_string() }));
        assert_eq!(reopened["project"]["shots"][0]["lens"]["aspect"], "2.39:1");
        assert!(ok(&mut s, "cinematic_get_project", json!({}))["project"]["render"]["width"] == 1280);
        ok(&mut s, "cinematic_get_landmarks", json!({}));
        ok(&mut s, "cinematic_find_ground", json!({ "x": 0, "y": 0 }));
        ok(&mut s, "cinematic_raycast", json!({ "origin": [0, 0, 64], "direction": [1, 0, 0] }));
        ok(&mut s, "cinematic_check_visibility", json!({ "eye": [0, 0, 64], "subject": [100, 0, 64] }));
        ok(&mut s, "cinematic_check_path", json!({ "shot": "shot1" }));
        ok(&mut s, "cinematic_validate_shot", json!({ "shot": "shot1" }));
        ok(&mut s, "cinematic_validate_scene", json!({}));
        ok(&mut s, "cinematic_render_queue", json!({}));
        ok(&mut s, "cinematic_show", json!({ "panel": true, "layer": true }));
        err(&mut s, "cinematic_render_preview", json!({}));
        err(&mut s, "cinematic_cancel_render", json!({ "job": "job9" }));
        ok(&mut s, "cinematic_delete_shot", json!({ "shot": "shot1" }));
        let _ = std::fs::remove_dir_all(dir);
    }
}
