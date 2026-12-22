//! CSEET Cinematic Mode over MCP, stages 6 to 8: the workspace (selection, timeline view, reordering,
//! duplicating, renaming, keyframe moves, cinematic undo), music and production (audio import, waveform,
//! markers, beat detection, cuts on markers, takes, project manifest, storyboard, sequence export) and the
//! advanced camera (depth of field and focus pulls, motion blur, environment keys, presets, path nudging).

use std::path::PathBuf;

use glam::DVec3;
use hp_app::AppState;
use hp_cine::timeline::{SnapMode, Track};
use hp_mcp::protocol::ToolResult;
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, R};
use super::tools_cinematic::{captured, path_arg, proj, proj_mut, shot_id, shot_json, shot_mut, vec_of};
use crate::dispatch::cinematic::{produce, scout, workspace};

const SNAPS: &[&str] = &["off", "frames", "markers"];
const TRACKS: &[&str] = &["position", "rotation", "fov", "focus", "environment", "music"];
const PRESETS: &str = "landscape, exploration, discovery, environmental_detail, aerial, tension (or a project preset id)";

domain! { "cinematic";
    cinematic_workspace: Editor, "Cinematic workspace",
        "Opens (open true), closes (false) or toggles the Cinematic workspace: shot library, cinematic viewport \
        (exactly the capture, safe frames), camera inspector, timeline with music, render queue. The editor's dock \
        layout and layout presets are untouched; closing it shows the normal layout. Also: guides, preview_size, \
        preview motion blur, music playback during preview.",
        {
            "open": boolean("Open (true) or close (false); omit to toggle."),
            "guides": boolean("Safe-frame guides and thirds over the viewport."),
            "preview_size": integer("Long edge of the live preview in pixels.", 320, 3840),
            "preview_motion_blur": boolean("Motion blur in the live preview (slower)."),
            "music": boolean("Play the music in sync while previewing."),
        }, [];
    cinematic_select_shot: Editor, "Select a shot",
        "Selects a shot (the inspector, timeline and viewport follow) and optionally seeks to time.",
        {
            "shot": string("Shot id."),
            "time": number("Seconds into the shot.", 0.0, 3600.0),
        }, ["shot"];
    cinematic_reorder_shots: Editor, "Reorder shots",
        "Moves one shot to a new place in the sequence (to: 0 = first), or sets the whole order (order).",
        {
            "shot": string("Shot to move."),
            "to": integer("New index in the sequence.", 0, 255),
            "order": strings("Every shot id in the new order.", 256),
        }, [];
    cinematic_duplicate_shot: Editor, "Duplicate a shot",
        "Copies a shot (keyframes, lens, effects; no takes) right after it in the sequence. Returns the new id.",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "name": string("Name of the copy."),
        }, [];
    cinematic_rename_shot: Editor, "Rename a shot", "Changes a shot's name.",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "name": string("New name."),
        }, ["name"];
    cinematic_set_timeline_view: Editor, "Timeline view",
        "The timeline's visible range (start, end seconds, or fit), snapping (off, frames, markers within \
        snap_tolerance seconds) and loop playback.",
        {
            "start": number("Left edge (s).", -3600.0, 3600.0),
            "end": number("Right edge (s).", -3600.0, 7200.0),
            "fit": boolean("Fit the selected shot."),
            "snap": choice("Snapping.", SNAPS),
            "snap_tolerance": number("Marker snap distance (s).", 0.0, 5.0),
            "loop": boolean("Loop playback."),
        }, [];
    cinematic_select_keyframes: Editor, "Select keyframes",
        "Selects keyframes of a shot on the timeline (indices in time order), optionally on one track, or all \
        keys of a track (all true). The inspector edits the first one.",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "indices": json!({ "type": "array", "items": { "type": "integer", "minimum": 0 }, "maxItems": 512 }),
            "track": choice("Track.", TRACKS),
            "all": boolean("Every keyframe on the track."),
        }, [];
    cinematic_move_keyframes: Editor, "Move keyframes in time",
        "Moves keyframes by delta seconds (or one key to time) with the timeline's snapping (or snap). Keys never \
        go below 0 or onto another key. Returns the new indices.",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "indices": json!({ "type": "array", "items": { "type": "integer", "minimum": 0 }, "maxItems": 512, "description": "Keys (default: the selected keys)." }),
            "delta": number("Seconds to move by.", -3600.0, 3600.0),
            "time": number("New time of the single key.", 0.0, 3600.0),
            "snap": choice("Snapping for this move (default: the timeline's).", SNAPS),
        }, [];
    cinematic_delete_keyframes: Editor, "Delete keyframes",
        "Deletes keyframes (default: the selected ones), or clears one channel (track: rotation, fov, focus) of them.",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "indices": json!({ "type": "array", "items": { "type": "integer", "minimum": 0 }, "maxItems": 512 }),
            "track": choice("Only clear this channel.", &["rotation", "fov", "focus"]),
        }, [];
    cinematic_retime_shot: Editor, "Retime a shot",
        "Scales a shot's keyframes, look targets and environment keys so it lasts duration seconds.",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "duration": number("New length in seconds.", 0.05, 3600.0),
        }, ["duration"];
    cinematic_undo: Editor, "Cinematic undo",
        "Undoes the last cinematic edit (shots, keys, music, takes...). Separate from the map's undo.",
        {}, [];
    cinematic_redo: Editor, "Cinematic redo", "Redoes the last undone cinematic edit.", {}, [];
    cinematic_history: Read, "Cinematic history", "The cinematic undo and redo steps (labels, newest last).", {}, [];
    cinematic_import_audio: Editor, "Import music",
        "Imports an MP3, WAV or OGG into <project folder>/audio/ and makes it the project's music: decodes it, \
        caches the waveform peaks (<file>.peaks.json), keeps markers unless keep_markers is false.",
        {
            "path": string("Audio file."),
            "offset": number("Seconds into the audio where the sequence starts.", 0.0, 36000.0),
            "keep_markers": boolean("Keep the existing markers (default true)."),
        }, ["path"];
    cinematic_set_music: Editor, "Music settings",
        "The music's offset (seconds into the audio at sequence time 0) and volume, or remove it.",
        {
            "offset": number("Offset in seconds.", 0.0, 36000.0),
            "volume": number("Linear volume (1 = as is).", 0.0, 4.0),
            "remove": boolean("Remove the music (markers too)."),
        }, [];
    cinematic_get_waveform: Read, "Music waveform",
        "Waveform peaks of the music (min, max per column) between two times of the audio, from the cache.",
        {
            "from": number("Start (s of audio).", 0.0, 36000.0),
            "to": number("End (s of audio).", 0.0, 36000.0),
            "columns": integer("Columns.", 1, 4096),
        }, [];
    cinematic_import_markers: Editor, "Import markers",
        "Imports beat or cue markers: CSV (time[,label[,kind]], timecodes allowed), JSON (numbers or objects), or an \
        Audacity label file. Times are seconds of the audio.",
        {
            "path": string("Marker file."),
            "replace": boolean("Drop the existing markers first."),
        }, ["path"];
    cinematic_set_markers: Editor, "Edit markers",
        "Adds, moves, relabels or removes markers by hand. add: [{time, label, kind}] (time in seconds of audio, or \
        of the sequence with sequence_time); update: [{index, time, label, kind}]; remove: indices; clear.",
        {
            "add": json!({ "type": "array", "maxItems": 1024, "items": { "type": "object", "properties": { "time": { "type": "number" }, "label": { "type": "string" }, "kind": { "type": "string" } }, "required": ["time"] } }),
            "update": json!({ "type": "array", "maxItems": 1024, "items": { "type": "object", "properties": { "index": { "type": "integer" }, "time": { "type": "number" }, "label": { "type": "string" }, "kind": { "type": "string" } }, "required": ["index"] } }),
            "remove": json!({ "type": "array", "items": { "type": "integer", "minimum": 0 }, "maxItems": 1024 }),
            "clear": boolean("Remove every marker first."),
            "sequence_time": boolean("Times in add/update are sequence seconds (the offset is added)."),
        }, [];
    cinematic_detect_beats: Editor, "Detect beats",
        "Finds beats/onsets in the music with a simple energy detector (approximate: good on clicks, drums and \
        strong attacks; not a tempo tracker) and adds them as onset markers.",
        {
            "sensitivity": number("How far above the local average a rise must be (default 1.5).", 0.5, 20.0),
            "min_gap": number("Seconds between onsets at least (default 0.2).", 0.01, 10.0),
            "replace": boolean("Replace earlier onset markers (default true)."),
        }, [];
    cinematic_fit_cuts_to_markers: Editor, "Cuts on markers",
        "Retimes shots so each cut (shot end in sequence order) lands on the nearest marker within tolerance seconds.",
        { "tolerance": number("Seconds (default 0.6).", 0.01, 10.0) }, [];
    cinematic_list_takes: Read, "Takes",
        "Every take (one per render) of a shot or all shots: folder, video, manifest, frames, digest, rating, notes, \
        and which one is selected.",
        { "shot": string("Shot id (default: all).") }, [];
    cinematic_update_take: Editor, "Rate or select a take",
        "Sets a take's rating (0-5) and notes, and/or makes it the shot's selected take (used by the sequence).",
        {
            "take": string("Take (job) id."),
            "rating": integer("0 to 5.", 0, 5),
            "notes": string("Notes."),
            "select": boolean("Use this take for its shot."),
        }, ["take"];
    cinematic_export_ingame: Editor, "Export to game",
        "Stage 5: writes files so the real game plays a shot or the sequence and records it (real shaders, \
        particles, NPCs, lightmaps). Methods: runtime (cfg that drives the player view per frame with \
        setpos_exact/setang_exact/fov on a tick schedule; no compile, needs sv_cheats), instance (func_instance \
        VMF: point_viewcontrol + look target + env_zoom + a logic_relay timeline + path_track layout; needs a map \
        compile), camera_file (CSV per frame), client_hook (cfg/cine/<name>_hook.cfg + CSV for the BS2 client.dll cine_play hook: no cheats, roll, exact fov). Also export.json and RUN-PLAN.md with the exact game steps. \
        Never runs the game and never writes into the game's mod folder.",
        {
            "shots": strings("Shot ids in order (default: the sequence).", 256),
            "shot": string("One shot (instead of shots)."),
            "method": choice("Which files (default all).", &["all", "runtime", "instance", "camera_file", "client_hook"]),
            "fps": integer("Output frame rate (default the project's; at most the tick rate).", 1, 66),
            "width": integer("Recording width (default the project's).", 320, 7680),
            "height": integer("Recording height (default the project's).", 240, 4320),
            "output": string("Output folder (default <project folder>/ingame)."),
            "start_delay": number("Pre-roll seconds before frame 0 (default 2).", 0.05, 60.0),
            "name": string("Export name: letters, digits, _ (default the project name)."),
            "tick": number("Server tick length (default 0.015).", 0.001, 0.1),
            "eye_height": number("Eye above the player origin (default 64).", 0.0, 128.0),
            "instance_stride": integer("Instance: an output every N frames (default 1).", 1, 64),
            "node_tolerance": number("path_track layout: largest error in units (default 2).", 0.01, 256.0),
            "disable_map_cameras": boolean("Runtime: disable the map's point_viewcontrols first (default true)."),
        }, [];
    cinematic_import_ingame: Editor, "Import an in-game take",
        "Reads an export's export.json and the game's recording (<prefix>####.tga in recorded/ next to it, or \
        recorded), finds the frame offset from the cuts (or offset), picks each output frame and adds one take \
        per shot (PNG frames, manifest, mp4 when ffmpeg is there). The takes show in the shot library.",
        {
            "export": string("Path of export.json."),
            "recorded": string("Folder of the recorded frames (default <export folder>/recorded)."),
            "offset": integer("Recorded-frame offset (default: found from the cuts).", 0, 64),
            "offset_negative": boolean("Treat offset as negative."),
            "encode": boolean("Encode an mp4 per take (default true)."),
        }, ["export"];
    cinematic_export_project_manifest: Editor, "Export the project manifest",
        "Writes export_manifest.json: the sequence with each shot's timecodes and selected take, the music and its \
        markers, and warnings.",
        { "path": string("Write here instead.") }, [];
    cinematic_export_storyboard: Editor, "Export a storyboard",
        "Writes a self-contained HTML storyboard (storyboard.html and a storyboard/ folder of frames) in the project \
        folder: every shot's first, middle and last frames (captured now), its take video, keyframe table, music \
        timecodes and warnings. Its Open in CSEET buttons copy an MCP call.",
        {
            "width": integer("Frame width (default 480).", 160, 1920),
            "path": string("HTML file (default <project folder>/storyboard.html)."),
        }, [];
    cinematic_export_sequence: Editor, "Export the edit sequence",
        "Concatenates the selected takes in sequence order (frame exact re-encode) with the music muxed in, to \
        <project folder>/final/sequence.mp4. Needs ffmpeg (project setting or PATH); never downloads it.",
        { "music": boolean("Mux the music in (default true).") }, [];
    cinematic_set_dof: Editor, "Depth of field",
        "A shot's depth of field: aperture (f-stop), focus distance (units) when no focus keys, autofocus on the look \
        target or a point, sensor height (mm; focal length comes from the FOV), largest blur and quality. Rendered \
        as a circle-of-confusion blur from the frame's depth buffer.",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "enabled": boolean("On or off."),
            "f_stop": number("Aperture f-number.", 0.5, 64.0),
            "focus_distance": number("Focus distance (units).", 1.0, 65536.0),
            "autofocus": boolean("Focus on the look target every frame."),
            "autofocus_point": vec3("Focus on this point instead (with autofocus)."),
            "sensor_height_mm": number("Sensor height (24 = full frame).", 1.0, 100.0),
            "max_blur_px": number("Largest blur radius at 1080 lines.", 0.0, 128.0),
            "quality": choice("Samples per pixel.", &["low", "medium", "high"]),
        }, [];
    cinematic_set_focus_key: Editor, "Focus pull",
        "Keys the focus distance at time on the focus track (a key already there keeps its camera; else one is added \
        on the path). Two keys make a focus pull.",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "time": number("Seconds.", 0.0, 3600.0),
            "distance": number("Focus distance (units).", 1.0, 65536.0),
            "point": vec3("Focus on this point instead (distance along the view at that time)."),
        }, ["time"];
    cinematic_set_motion_blur: Editor, "Motion blur",
        "A shot's motion blur: shutter angle (180 = film) and sub-frames averaged per frame on the cinematic clock \
        (deterministic).",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "enabled": boolean("On or off."),
            "shutter_angle": number("Degrees.", 1.0, 360.0),
            "samples": integer("Sub-frames per frame.", 2, 64),
        }, [];
    cinematic_set_environment: Editor, "Environment keys",
        "Keys on the cinematic clock for one shot: wind_strength, wind_speed (sway), wind_dir (yaw degrees), \
        water_speed, fog_density (x the map's fog) and fog_color [r,g,b 0-255]. keys replaces the list, add appends.",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "keys": json!({ "type": "array", "maxItems": 256, "items": { "type": "object" }, "description": "Every key: {time, wind_strength, wind_speed, wind_dir, water_speed, fog_density, fog_color}." }),
            "add": json!({ "type": "object", "description": "One key to add." }),
            "clear": boolean("Remove every key."),
        }, [];
    cinematic_list_presets: Read, "Shot presets",
        "The shot presets (the project's, else the built-in Landscape, Exploration, Discovery, Environmental detail, \
        Aerial, Tension): id, name, description, motion, lens, effects, keys relative to an anchor.",
        {}, [];
    cinematic_apply_preset: Editor, "Apply a preset",
        "Makes a shot from a preset at an anchor position and yaw (default: the 3D camera). New shot unless shot is given.",
        {
            "preset": string(PRESETS),
            "shot": string("Fill this shot instead of making one."),
            "name": string("Name of the new shot."),
            "position": vec3("Anchor position."),
            "yaw": number("Anchor yaw (degrees).", -360.0, 360.0),
            "ground": boolean("Put the anchor at eye height above the ground."),
        }, ["preset"];
    cinematic_save_preset: Editor, "Save a preset",
        "Stores an edited preset in the project (presets are editable starting points): give the whole preset as \
        JSON, or remove an id. The first save copies the built-in presets into the project.",
        {
            "preset": json!({ "type": "object", "description": "A preset: {id, name, description, interpolation, ease, fov, keys:[{time, offset:[fwd,left,up], turn, pitch, fov, focus}], handheld, dof, motion_blur}." }),
            "remove": string("Remove this preset id."),
            "reset": boolean("Back to the built-in presets."),
        }, [];
    cinematic_nudge_path: Editor, "Nudge a path out of collisions",
        "Moves a shot's keyframes until the camera path keeps clearance units from surfaces (props by their model \
        triangles with mesh, else their bounds). Reports moved keys and spots still too close.",
        {
            "shot": string("Shot id (default: the selected shot)."),
            "clearance": number("Distance to keep (default 16).", 1.0, 256.0),
            "props": boolean("Props count (default true)."),
            "mesh": boolean("Props by their triangles (default true)."),
            "max_move": number("Largest move per key (default 128).", 1.0, 4096.0),
        }, [];
}

fn sel_shot(state: &mut AppState, a: &Args<'_>) -> R<String> {
    shot_id(state, a)
}

fn indices(a: &Args<'_>, key: &str) -> R<Option<Vec<usize>>> {
    let Some(v) = a.get(key) else { return Ok(None) };
    let arr = v.as_array().ok_or(format!("{key} must be an array of integers"))?;
    arr.iter().map(|x| x.as_u64().map(|u| u as usize).ok_or(format!("{key} must be integers"))).collect::<R<Vec<_>>>().map(Some)
}

fn label(state: &mut AppState, l: &str) {
    state.runtime.cine.edit_label = Some(l.to_owned());
    state.runtime.cine.dirty = true;
}

fn ws_json(state: &AppState) -> Value {
    let rt = &state.runtime.cine;
    json!({
        "open": rt.workspace,
        "selected_shot": rt.selected,
        "selected_keys": rt.selected_keys,
        "playhead": rt.playhead,
        "playing": rt.playing.is_some(),
        "timeline": rt.timeline,
        "guides": rt.guides,
        "preview_size": rt.preview_size,
        "preview_motion_blur": rt.preview_motion_blur,
        "music": rt.music_on,
        "can_undo": rt.history.can_undo(),
        "can_redo": rt.history.can_redo(),
    })
}

fn cinematic_workspace(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let open = a.opt_bool("open")?;
    workspace::open(state, open);
    let rt = &mut state.runtime.cine;
    if let Some(g) = a.opt_bool("guides")? {
        rt.guides = g;
    }
    if let Some(s) = a.opt_u64("preview_size", 320, 3840)? {
        rt.preview_size = s as u32;
    }
    if let Some(m) = a.opt_bool("preview_motion_blur")? {
        rt.preview_motion_blur = m;
    }
    if let Some(m) = a.opt_bool("music")? {
        rt.music_on = m;
    }
    Ok(ToolResult::json(ws_json(state)))
}

fn cinematic_select_shot(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = sel_shot(state, a)?;
    let rt = &mut state.runtime.cine;
    if rt.selected.as_deref() != Some(id.as_str()) {
        rt.selected = Some(id.clone());
        rt.selected_keys.clear();
        rt.playing = None;
        rt.playhead = 0.0;
    }
    if let Some(t) = a.opt_f64("time", 0.0, 3600.0)? {
        rt.playhead = t.min(rt.shot().map_or(0.0, hp_cine::Shot::duration));
    }
    workspace::fit_timeline(state);
    Ok(ToolResult::json(ws_json(state)))
}

fn order(state: &AppState) -> Vec<String> {
    state.runtime.cine.project.as_ref().map(|p| p.ordered().iter().map(|s| s.id.clone()).collect()).unwrap_or_default()
}

fn cinematic_reorder_shots(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let list = a.strings("order", 256)?;
    if !list.is_empty() {
        let p = proj_mut(state)?;
        for id in &list {
            p.shot(id).ok_or(format!("no shot {id}"))?;
        }
        p.sequence = list;
        label(state, "reorder shots");
    } else {
        let id = a.opt_str("shot", 128)?.ok_or("give shot and to, or order")?.to_owned();
        proj(state)?.shot(&id).ok_or(format!("no shot {id}"))?;
        let to = a.opt_u64("to", 0, 255)?.ok_or("to is required with shot")? as usize;
        workspace::reorder(state, &id, to);
    }
    Ok(ToolResult::json(json!({ "sequence": order(state) })))
}

fn cinematic_duplicate_shot(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = sel_shot(state, a)?;
    let new = workspace::duplicate(state, &id).ok_or("the shot could not be copied")?;
    if let Some(n) = a.opt_str("name", 255)? {
        if let Some(s) = proj_mut(state)?.shot_mut(&new) {
            s.name = n.to_owned();
        }
    }
    Ok(ToolResult::json(json!({ "shot": new, "sequence": order(state) })))
}

fn cinematic_rename_shot(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = sel_shot(state, a)?;
    let name = a.str("name", 255)?.to_owned();
    shot_mut(state, &id)?.name = name;
    label(state, "rename shot");
    Ok(ToolResult::json(json!({ "shot": id })))
}

fn snap_mode(a: &Args<'_>) -> R<Option<SnapMode>> {
    Ok(a.opt_enum("snap", SNAPS)?.and_then(|s| SnapMode::from_id(&s)))
}

fn cinematic_set_timeline_view(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    if a.opt_bool("fit")?.unwrap_or(false) {
        workspace::fit_timeline(state);
    }
    let start = a.opt_f64("start", -3600.0, 3600.0)?;
    let end = a.opt_f64("end", -3600.0, 7200.0)?;
    let snap = snap_mode(a)?;
    let tol = a.opt_f64("snap_tolerance", 0.0, 5.0)?;
    let lp = a.opt_bool("loop")?;
    let tv = &mut state.runtime.cine.timeline;
    if let Some(s) = start {
        tv.start = s;
    }
    if let Some(e) = end {
        tv.end = e;
    }
    if tv.end <= tv.start + 0.01 {
        return Err("end must be after start".into());
    }
    if let Some(s) = snap {
        tv.snap = s;
    }
    if let Some(t) = tol {
        tv.snap_tolerance = t;
    }
    if let Some(l) = lp {
        tv.looping = l;
    }
    Ok(ToolResult::json(ws_json(state)))
}

fn cinematic_select_keyframes(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = sel_shot(state, a)?;
    let track = a.opt_enum("track", TRACKS)?.and_then(|t| Track::from_id(&t));
    let all = a.opt_bool("all")?.unwrap_or(false);
    let list = indices(a, "indices")?.unwrap_or_default();
    let s = proj(state)?.shot(&id).cloned().ok_or("no shot")?;
    let n = s.keyframes.len();
    let keys: Vec<usize> = if all {
        (0..n).filter(|i| track.is_none_or(|t| t.keyed(&s.keyframes[*i]))).collect()
    } else {
        for i in &list {
            if *i >= n {
                return Err(format!("keyframe {i} does not exist ({n} keys)"));
            }
        }
        list
    };
    let rt = &mut state.runtime.cine;
    rt.selected = Some(id);
    rt.selected_key = keys.first().copied();
    rt.selected_keys = keys;
    rt.track = track;
    Ok(ToolResult::json(json!({ "selected_keys": rt.selected_keys, "track": track.map(Track::id) })))
}

fn cinematic_move_keyframes(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = sel_shot(state, a)?;
    let keys = indices(a, "indices")?.unwrap_or_else(|| state.runtime.cine.selected_keys.clone());
    if keys.is_empty() {
        return Err("give indices (or select keyframes first)".into());
    }
    let s = proj(state)?.shot(&id).cloned().ok_or("no shot")?;
    let delta = match (a.opt_f64("delta", -3600.0, 3600.0)?, a.opt_f64("time", 0.0, 3600.0)?) {
        (Some(d), None) => d,
        (None, Some(t)) if keys.len() == 1 => t - s.keyframes.get(keys[0]).ok_or("no such keyframe")?.time,
        (None, Some(_)) => return Err("time moves one key; use delta for several".into()),
        _ => return Err("give delta or time".into()),
    };
    let mode = snap_mode(a)?.unwrap_or(state.runtime.cine.timeline.snap);
    let fps = proj(state)?.render.fps;
    let rt = &state.runtime.cine;
    let prev = (rt.selected.clone(), rt.timeline.snap);
    // Snap in the shot's own time (markers shifted by the shot's start).
    state.runtime.cine.selected = Some(id.clone());
    state.runtime.cine.timeline.snap = mode;
    let mut shot = s.clone();
    let new = {
        let rt = &state.runtime.cine;
        let snap = |t: f64| rt.snap(t);
        hp_cine::timeline::move_keys(&mut shot, &keys, delta, &snap, 1.0 / f64::from(fps.max(1)))
    };
    state.runtime.cine.timeline.snap = prev.1;
    *shot_mut(state, &id)? = shot.clone();
    state.runtime.cine.selected_keys = new.clone();
    label(state, "move keys");
    Ok(ToolResult::json(json!({ "indices": new, "times": new.iter().map(|i| shot.keyframes[*i].time).collect::<Vec<_>>() })))
}

fn cinematic_delete_keyframes(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = sel_shot(state, a)?;
    let keys = indices(a, "indices")?.unwrap_or_else(|| state.runtime.cine.selected_keys.clone());
    if keys.is_empty() {
        return Err("give indices (or select keyframes first)".into());
    }
    let track = a.opt_enum("track", &["rotation", "fov", "focus"])?.and_then(|t| Track::from_id(&t));
    let s = shot_mut(state, &id)?;
    let n = match track {
        Some(t) => {
            hp_cine::timeline::clear_channel(s, &keys, t);
            keys.len()
        }
        None => hp_cine::timeline::delete_keys(s, &keys),
    };
    state.runtime.cine.selected_keys.clear();
    state.runtime.cine.fix_selection();
    label(state, "delete keys");
    Ok(ToolResult::json(json!({ "changed": n, "shot": shot_json(proj(state)?.shot(&id).ok_or("no shot")?) })))
}

fn cinematic_retime_shot(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = sel_shot(state, a)?;
    let d = a.opt_f64("duration", 0.05, 3600.0)?.ok_or("duration is required")?;
    if !hp_cine::timeline::retime(shot_mut(state, &id)?, d) {
        return Err("the shot has no length to scale (add a second keyframe)".into());
    }
    label(state, "retime shot");
    Ok(ToolResult::json(shot_json(proj(state)?.shot(&id).ok_or("no shot")?)))
}

fn cinematic_undo(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    let l = state.runtime.cine.undo().ok_or("nothing to undo")?;
    Ok(ToolResult::json(json!({ "undone": l, "can_undo": state.runtime.cine.history.can_undo(), "can_redo": state.runtime.cine.history.can_redo() })))
}

fn cinematic_redo(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    let l = state.runtime.cine.redo().ok_or("nothing to redo")?;
    Ok(ToolResult::json(json!({ "redone": l, "can_undo": state.runtime.cine.history.can_undo(), "can_redo": state.runtime.cine.history.can_redo() })))
}

fn cinematic_history(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    state.runtime.cine.commit_history(false);
    let (u, r) = state.runtime.cine.history.labels();
    Ok(ToolResult::json(json!({ "undo": u, "redo": r })))
}

// ---- music and production ----

fn cinematic_import_audio(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let path = PathBuf::from(a.str("path", 1024)?);
    let offset = a.opt_f64("offset", 0.0, 36000.0)?.unwrap_or(0.0);
    let keep = a.opt_bool("keep_markers")?.unwrap_or(true);
    let t = produce::import_audio(state, &path, offset, keep)?;
    let peaks = produce::peaks(state);
    Ok(ToolResult::json(json!({
        "music": t,
        "peaks_cache": hp_cine::music::peaks_cache_path(&t.file).display().to_string(),
        "peaks": peaks.map(|p| p.peaks.len()),
    })))
}

fn music_json(state: &AppState) -> Value {
    json!({ "music": state.runtime.cine.project.as_ref().and_then(|p| p.music.clone()) })
}

fn cinematic_set_music(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let off = a.opt_f64("offset", 0.0, 36000.0)?;
    let vol = a.opt_f64("volume", 0.0, 4.0)?;
    let remove = a.opt_bool("remove")?.unwrap_or(false);
    let p = proj_mut(state)?;
    if remove {
        p.music = None;
    } else {
        let m = p.music.as_mut().ok_or("the project has no music (cinematic_import_audio)")?;
        if let Some(o) = off {
            m.offset = o;
        }
        if let Some(v) = vol {
            m.volume = v;
        }
    }
    label(state, "music settings");
    Ok(ToolResult::json(music_json(state)))
}

fn cinematic_get_waveform(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let peaks = produce::peaks(state).ok_or("the project has no music")?;
    let from = a.opt_f64("from", 0.0, 36000.0)?.unwrap_or(0.0);
    let to = a.opt_f64("to", 0.0, 36000.0)?.unwrap_or(peaks.duration);
    let cols = a.opt_u64("columns", 1, 4096)?.unwrap_or(200) as usize;
    let r = peaks.range(from, to.max(from + 1e-3), cols);
    Ok(ToolResult::json(json!({ "from": from, "to": to, "duration": peaks.duration, "sample_rate": peaks.sample_rate, "peaks": r.iter().map(|(a, b)| [(*a * 1000.0).round() / 1000.0, (*b * 1000.0).round() / 1000.0]).collect::<Vec<_>>() })))
}

fn cinematic_import_markers(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let path = PathBuf::from(a.str("path", 1024)?);
    let n = produce::import_markers(state, &path, a.opt_bool("replace")?.unwrap_or(false))?;
    let mut out = music_json(state);
    out["imported"] = json!(n);
    Ok(ToolResult::json(out))
}

fn cinematic_set_markers(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let seq = a.opt_bool("sequence_time")?.unwrap_or(false);
    let clear = a.opt_bool("clear")?.unwrap_or(false);
    let remove = indices(a, "remove")?.unwrap_or_default();
    let add = a.get("add").cloned();
    let update = a.get("update").cloned();
    let p = proj_mut(state)?;
    let m = p.music.as_mut().ok_or("the project has no music (cinematic_import_audio)")?;
    let shift = if seq { m.offset } else { 0.0 };
    if clear {
        m.markers.clear();
    }
    if let Some(Value::Array(list)) = update {
        for u in list {
            let i = u["index"].as_u64().ok_or("update: index")? as usize;
            let mk = m.markers.get_mut(i).ok_or(format!("marker {i} does not exist"))?;
            if let Some(t) = u["time"].as_f64() {
                mk.time = t + shift;
            }
            if let Some(l) = u["label"].as_str() {
                mk.label = l.to_owned();
            }
            if let Some(k) = u["kind"].as_str() {
                mk.kind = k.to_owned();
            }
        }
    }
    let mut rm = remove;
    rm.sort_unstable();
    rm.dedup();
    for i in rm.iter().rev() {
        if *i < m.markers.len() {
            m.markers.remove(*i);
        }
    }
    if let Some(Value::Array(list)) = add {
        for x in list {
            let t = x["time"].as_f64().filter(|t| t.is_finite()).ok_or("add: time")?;
            m.markers.push(hp_cine::music::Marker {
                time: t + shift,
                label: x["label"].as_str().unwrap_or("").to_owned(),
                kind: x["kind"].as_str().unwrap_or("cue").to_owned(),
            });
        }
    }
    m.sort();
    label(state, "edit markers");
    Ok(ToolResult::json(music_json(state)))
}

fn cinematic_detect_beats(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let sens = a.opt_f64("sensitivity", 0.5, 20.0)?.unwrap_or(1.5);
    let gap = a.opt_f64("min_gap", 0.01, 10.0)?.unwrap_or(0.2);
    let replace = a.opt_bool("replace")?.unwrap_or(true);
    let onsets = produce::detect_beats(state, sens, gap, replace)?;
    let intervals: Vec<f64> = onsets.windows(2).map(|w| w[1] - w[0]).collect();
    let median = {
        let mut v = intervals.clone();
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied()
    };
    Ok(ToolResult::json(json!({
        "onsets": onsets.iter().map(|t| (t * 1000.0).round() / 1000.0).collect::<Vec<_>>(),
        "count": onsets.len(),
        "approx_bpm": median.filter(|m| *m > 0.0).map(|m| (60.0 / m * 10.0).round() / 10.0),
        "note": "approximate energy-based detection",
    })))
}

fn cinematic_fit_cuts_to_markers(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let tol = a.opt_f64("tolerance", 0.01, 10.0)?.unwrap_or(0.6);
    let p = proj_mut(state)?;
    let marks = p.music.as_ref().map(|m| m.marker_times()).ok_or("the project has no music markers")?;
    let moved = hp_cine::timeline::fit_cuts_to_markers(p, &marks, tol);
    let starts = hp_cine::timeline::sequence_starts(p);
    label(state, "fit cuts to markers");
    Ok(ToolResult::json(json!({
        "moved": moved.iter().map(|(id, a, b)| json!({ "shot": id, "from": a, "to": b })).collect::<Vec<_>>(),
        "starts": starts,
    })))
}

fn cinematic_list_takes(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let p = proj(state)?;
    let filter = a.opt_str("shot", 128)?;
    let list: Vec<Value> = p
        .takes
        .iter()
        .filter(|t| filter.is_none_or(|s| t.shot == s))
        .map(|t| {
            let selected = p.shot(&t.shot).and_then(|s| s.selected_take.as_ref()).is_some_and(|x| x == &t.id);
            let mut v = serde_json::to_value(t).unwrap_or(Value::Null);
            v["selected"] = json!(selected);
            v
        })
        .collect();
    Ok(ToolResult::json(json!({ "takes": list })))
}

fn cinematic_update_take(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = a.str("take", 128)?.to_owned();
    let rating = a.opt_u64("rating", 0, 5)?;
    let notes = a.opt_str("notes", 4096)?.map(str::to_owned);
    let select = a.opt_bool("select")?.unwrap_or(false);
    let p = proj_mut(state)?;
    let t = p.take_mut(&id).ok_or(format!("no take {id}"))?;
    if let Some(r) = rating {
        t.rating = r as u8;
    }
    if let Some(n) = notes {
        t.notes = n;
    }
    let shot = t.shot.clone();
    let out = serde_json::to_value(&*t).unwrap_or(Value::Null);
    if select {
        p.shot_mut(&shot).ok_or(format!("the take's shot {shot} is gone"))?.selected_take = Some(id);
    }
    label(state, "update take");
    Ok(ToolResult::json(out))
}

fn cinematic_export_project_manifest(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let (path, m) = produce::export_manifest(state, path_arg(a, "path")?)?;
    Ok(ToolResult::json(json!({ "path": path.display().to_string(), "manifest": m })))
}

fn cinematic_export_storyboard(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let w = a.opt_u64("width", 160, 1920)?.unwrap_or(480) as u32;
    let page = produce::export_storyboard(state, w, path_arg(a, "path")?)?;
    Ok(ToolResult::json(json!({ "path": page.display().to_string(), "frames_folder": page.with_extension("").display().to_string() })))
}

fn cinematic_export_sequence(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let out = produce::export_sequence(state, a.opt_bool("music")?.unwrap_or(true))?;
    let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    Ok(ToolResult::json(json!({ "path": out.display().to_string(), "bytes": size })))
}

fn cinematic_export_ingame(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    use hp_cine::ingame::{ExportOptions, Method};
    let p = proj(state)?;
    let mut ids = a.strings("shots", 256)?;
    if let Some(s) = a.opt_str("shot", 128)? {
        ids = vec![s.to_owned()];
    }
    let d = ExportOptions::default();
    let methods = match a.opt_enum("method", &["all", "runtime", "instance", "camera_file", "client_hook"])?.as_deref() {
        None | Some("all") => d.methods.clone(),
        Some(m) => vec![Method::from_id(m).ok_or("bad method")?],
    };
    let clean: String = p.name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).take(40).collect();
    let o = ExportOptions {
        methods,
        fps: a.opt_u64("fps", 1, 66)?.map_or(p.render.fps.min(66), |v| v as u32),
        width: a.opt_u64("width", 320, 7680)?.map_or(p.render.width, |v| v as u32),
        height: a.opt_u64("height", 240, 4320)?.map_or(p.render.height, |v| v as u32),
        start_delay: a.opt_f64("start_delay", 0.05, 60.0)?.unwrap_or(d.start_delay),
        tick: a.opt_f64("tick", 0.001, 0.1)?.unwrap_or(d.tick),
        eye_height: a.opt_f64("eye_height", 0.0, 128.0)?.unwrap_or(d.eye_height),
        name: a.opt_str("name", 48)?.map(str::to_owned).unwrap_or(if clean.is_empty() { d.name.clone() } else { clean }),
        instance_stride: a.opt_u64("instance_stride", 1, 64)?.map_or(1, |v| v as u32),
        node_tolerance: a.opt_f64("node_tolerance", 0.01, 256.0)?.unwrap_or(d.node_tolerance),
        disable_map_cameras: a.opt_bool("disable_map_cameras")?.unwrap_or(true),
        ..d
    };
    let out = path_arg(a, "output")?;
    let v = crate::dispatch::cinematic::ingame::export(state, &ids, o, out)?;
    Ok(ToolResult::json(v))
}

fn cinematic_import_ingame(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let export = path_arg(a, "export")?.ok_or("export is required")?;
    let recorded = path_arg(a, "recorded")?;
    let offset = a.opt_u64("offset", 0, 64)?.map(|o| if a.opt_bool("offset_negative").ok().flatten().unwrap_or(false) { -(o as i64) } else { o as i64 });
    let encode = a.opt_bool("encode")?.unwrap_or(true);
    let v = crate::dispatch::cinematic::ingame::import(state, &export, recorded, offset, encode)?;
    label(state, "import in-game take");
    Ok(ToolResult::json(v))
}

// ---- advanced camera ----

fn cinematic_set_dof(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = sel_shot(state, a)?;
    let enabled = a.opt_bool("enabled")?;
    let f = a.opt_f64("f_stop", 0.5, 64.0)?;
    let fd = a.opt_f64("focus_distance", 1.0, 65536.0)?;
    let af = a.opt_bool("autofocus")?;
    let ap = a.get("autofocus_point").map(|v| vec_of(v).ok_or("autofocus_point must be [x, y, z]")).transpose()?;
    let sensor = a.opt_f64("sensor_height_mm", 1.0, 100.0)?;
    let maxb = a.opt_f64("max_blur_px", 0.0, 128.0)?;
    let q = a.opt_enum("quality", &["low", "medium", "high"])?.and_then(|q| hp_cine::dof::DofQuality::from_id(&q));
    let s = shot_mut(state, &id)?;
    let d = s.dof.get_or_insert_with(Default::default);
    if let Some(v) = enabled {
        d.enabled = v;
    }
    if let Some(v) = f {
        d.f_stop = v;
    }
    if let Some(v) = fd {
        d.focus_distance = v;
    }
    if let Some(v) = af {
        d.autofocus = v;
    }
    if ap.is_some() {
        d.autofocus_point = ap;
    }
    if let Some(v) = sensor {
        d.sensor_height_mm = v;
    }
    if let Some(v) = maxb {
        d.max_blur_px = v;
    }
    if let Some(v) = q {
        d.quality = v;
    }
    let dof = d.clone();
    let focal = hp_cine::dof::focal_length_mm(s.lens.fov, dof.sensor_height_mm);
    label(state, "depth of field");
    Ok(ToolResult::json(json!({ "shot": id, "dof": dof, "focal_length_mm": (focal * 10.0).round() / 10.0, "hyperfocal_units": hp_cine::dof::hyperfocal_units(focal, dof.f_stop, 0.03).round() })))
}

fn cinematic_set_focus_key(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    use crate::dispatch::cinematic::workspace::ShotKeyExt;
    let id = sel_shot(state, a)?;
    let t = a.opt_f64("time", 0.0, 3600.0)?.ok_or("time is required")?;
    let point = a.get("point").map(|v| vec_of(v).ok_or("point must be [x, y, z]")).transpose()?;
    let s = shot_mut(state, &id)?;
    let dist = match (point, a.opt_f64("distance", 1.0, 65536.0)?) {
        (Some(p), _) => {
            let pose = s.sample(t);
            (p - pose.pos).dot(pose.forward().normalize_or(DVec3::X)).max(1.0)
        }
        (None, Some(d)) => d,
        (None, None) => return Err("give distance or point".into()),
    };
    if s.dof.is_none() {
        s.dof = Some(hp_cine::dof::DofSettings::default());
    }
    match s.keyframes.iter_mut().find(|k| (k.time - t).abs() < 1e-6) {
        Some(k) => k.focus = Some(dist),
        None => {
            let k = hp_cine::Keyframe { focus: Some(dist), ..s.sample_key(t) };
            hp_cine::timeline::add_key(s, k);
        }
    }
    label(state, "focus key");
    Ok(ToolResult::json(json!({ "time": t, "distance": dist, "shot": shot_json(proj(state)?.shot(&id).ok_or("no shot")?) })))
}

fn cinematic_set_motion_blur(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = sel_shot(state, a)?;
    let en = a.opt_bool("enabled")?;
    let ang = a.opt_f64("shutter_angle", 1.0, 360.0)?;
    let n = a.opt_u64("samples", 2, 64)?;
    let s = shot_mut(state, &id)?;
    let m = s.motion_blur.get_or_insert_with(Default::default);
    if let Some(v) = en {
        m.enabled = v;
    }
    if let Some(v) = ang {
        m.shutter_angle = v;
    }
    if let Some(v) = n {
        m.samples = v as u32;
    }
    let out = m.clone();
    label(state, "motion blur");
    Ok(ToolResult::json(json!({ "shot": id, "motion_blur": out })))
}

fn parse_env_key(v: &Value) -> R<hp_cine::env::EnvKey> {
    let o = v.as_object().ok_or("each environment key must be an object")?;
    for k in o.keys() {
        if !["time", "wind_strength", "wind_speed", "wind_dir", "water_speed", "fog_density", "fog_color"].contains(&k.as_str()) {
            return Err(format!("unknown environment key field \"{k}\""));
        }
    }
    let k: hp_cine::env::EnvKey = serde_json::from_value(v.clone()).map_err(|e| format!("environment key: {e}"))?;
    if !k.time.is_finite() || k.time < 0.0 {
        return Err("environment key time must be >= 0".into());
    }
    Ok(k)
}

fn cinematic_set_environment(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = sel_shot(state, a)?;
    let keys = match a.get("keys") {
        Some(Value::Array(list)) => Some(list.iter().map(parse_env_key).collect::<R<Vec<_>>>()?),
        Some(_) => return Err("keys must be an array".into()),
        None => None,
    };
    let add = a.get("add").map(parse_env_key).transpose()?;
    let clear = a.opt_bool("clear")?.unwrap_or(false);
    let s = shot_mut(state, &id)?;
    if clear {
        s.env.keys.clear();
    }
    if let Some(k) = keys {
        s.env.keys = k;
    }
    if let Some(k) = add {
        s.env.keys.push(k);
    }
    s.env.sort();
    let env = s.env.clone();
    let d = s.duration();
    let samples: Vec<Value> = (0..=4).map(|i| {
        let t = d * f64::from(i) / 4.0;
        let e = env.sample(t, t);
        json!({ "time": t, "wind_time": e.wind_time, "wind_strength": e.wind_strength, "wind_dir": e.wind_dir, "water_time": e.water_time, "fog_density": e.fog_density, "fog_color": e.fog_color })
    }).collect();
    label(state, "environment keys");
    Ok(ToolResult::json(json!({ "shot": id, "env": env, "preview": samples })))
}

fn cinematic_list_presets(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    let list = proj(state).map(hp_cine::presets::of).unwrap_or_else(|_| hp_cine::presets::builtin());
    Ok(ToolResult::json(json!({ "presets": list, "edited": proj(state).is_ok_and(|p| !p.presets.is_empty()) })))
}

fn cinematic_apply_preset(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let pid = a.str("preset", 128)?.to_owned();
    let pr = hp_cine::presets::of(proj(state)?).into_iter().find(|p| p.id == pid || p.name.eq_ignore_ascii_case(&pid)).ok_or(format!("no preset {pid}"))?;
    let c = &state.cameras.cam3d;
    let mut pos = a.get("position").map(|v| vec_of(v).ok_or("position must be [x, y, z]")).transpose()?.unwrap_or(c.pos);
    let yaw = a.opt_f64("yaw", -360.0, 360.0)?.unwrap_or(c.yaw_deg);
    if a.opt_bool("ground")?.unwrap_or(false) {
        let (z, _) = scout::ground_at(state, pos.x, pos.y, None).ok_or("no ground under the position")?;
        pos.z = z + scout::EYE_HEIGHT;
    }
    let target = a.opt_str("shot", 128)?.map(str::to_owned);
    let name = a.opt_str("name", 255)?.map(str::to_owned);
    let p = proj_mut(state)?;
    let id = match target {
        Some(id) => {
            let s = p.shot_mut(&id).ok_or(format!("no shot {id}"))?;
            pr.apply(s, pos, yaw);
            id
        }
        None => {
            let id = p.new_shot_id();
            let mut s = hp_cine::Shot::new(id.clone(), name.unwrap_or_else(|| pr.name.clone()));
            pr.apply(&mut s, pos, yaw);
            p.shots.push(s);
            if !p.sequence.is_empty() {
                p.sequence.push(id.clone());
            }
            id
        }
    };
    state.runtime.cine.selected = Some(id.clone());
    label(state, "apply preset");
    Ok(ToolResult::json(shot_json(proj(state)?.shot(&id).ok_or("no shot")?)))
}

fn cinematic_save_preset(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let reset = a.opt_bool("reset")?.unwrap_or(false);
    let remove = a.opt_str("remove", 128)?.map(str::to_owned);
    let preset = a.get("preset").map(|v| serde_json::from_value::<hp_cine::presets::ShotPreset>(v.clone()).map_err(|e| format!("preset: {e}"))).transpose()?;
    let p = proj_mut(state)?;
    if reset {
        p.presets.clear();
    } else {
        if p.presets.is_empty() {
            p.presets = hp_cine::presets::builtin();
        }
        if let Some(r) = remove {
            p.presets.retain(|x| x.id != r);
        }
        if let Some(pr) = preset {
            if pr.id.trim().is_empty() || pr.keys.is_empty() {
                return Err("a preset needs an id and at least one key".into());
            }
            match p.presets.iter_mut().find(|x| x.id == pr.id) {
                Some(x) => *x = pr,
                None => p.presets.push(pr),
            }
        }
    }
    let ids: Vec<String> = hp_cine::presets::of(p).into_iter().map(|x| x.id).collect();
    label(state, "presets");
    Ok(ToolResult::json(json!({ "presets": ids })))
}

fn cinematic_nudge_path(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = sel_shot(state, a)?;
    let clearance = a.opt_f64("clearance", 1.0, 256.0)?.unwrap_or(16.0);
    let props = a.opt_bool("props")?.unwrap_or(true);
    let mesh = a.opt_bool("mesh")?.unwrap_or(true);
    let max_move = a.opt_f64("max_move", 1.0, 4096.0)?.unwrap_or(128.0);
    let mut s = proj(state)?.shot(&id).cloned().ok_or("no shot")?;
    let rep = captured_free(state, |st| Ok(scout::nudge_shot(st, &mut s, clearance, props, mesh, max_move)))?;
    *shot_mut(state, &id)? = s.clone();
    label(state, "nudge path");
    Ok(ToolResult::json(json!({
        "moved": rep.moved.iter().map(|(i, d)| json!({ "index": i, "by": [d.x.round(), d.y.round(), d.z.round()] })).collect::<Vec<_>>(),
        "still_close": rep.still_close,
        "passes": rep.passes,
        "props": if !props { "ignored" } else if mesh { "model triangles" } else { "bounds" },
        "shot": shot_json(&s),
    })))
}

/// Collision queries need no renderer; models must be loaded for mesh tests, which `captured` waits for when
/// a renderer exists.
fn captured_free<T>(state: &mut AppState, f: impl FnOnce(&mut AppState) -> R<T>) -> R<T> {
    if state.gfx.is_some() { captured(state, 0.0, f) } else { f(state) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(state: &mut AppState, name: &str, args: Value) -> Value {
        super::super::semantic_tests::ok(state, name, args)
    }

    #[test]
    fn workspace_timeline_and_undo_over_mcp() {
        let mut s = hp_app::testing::test_state();
        let mut p = hp_cine::CineProject::default();
        for id in ["a", "b"] {
            let mut sh = hp_cine::Shot::new(id, id);
            sh.keyframes = vec![hp_cine::Keyframe::default(), hp_cine::Keyframe { time: 2.0, position: DVec3::X * 100.0, ..Default::default() }, hp_cine::Keyframe { time: 4.0, position: DVec3::X * 200.0, ..Default::default() }];
            p.shots.push(sh);
        }
        s.runtime.cine.project = Some(p);
        s.runtime.cine.reset_history();
        call(&mut s, "cinematic_select_shot", json!({ "shot": "a" }));
        let r = call(&mut s, "cinematic_reorder_shots", json!({ "shot": "b", "to": 0 }));
        assert_eq!(r["sequence"], json!(["b", "a"]));
        s.runtime.cine.commit_history(false);
        call(&mut s, "cinematic_set_timeline_view", json!({ "snap": "frames", "start": 0, "end": 5 }));
        call(&mut s, "cinematic_select_keyframes", json!({ "indices": [1] }));
        let r = call(&mut s, "cinematic_move_keyframes", json!({ "delta": 0.51 }));
        assert_eq!(r["times"], json!([2.5]));
        s.runtime.cine.commit_history(false);
        let r = call(&mut s, "cinematic_duplicate_shot", json!({ "shot": "a", "name": "copy" }));
        let copy = r["shot"].as_str().unwrap().to_owned();
        s.runtime.cine.commit_history(false);
        call(&mut s, "cinematic_rename_shot", json!({ "shot": copy, "name": "renamed" }));
        s.runtime.cine.commit_history(false);
        let h = call(&mut s, "cinematic_history", json!({}));
        assert_eq!(h["undo"], json!(["reorder shots", "move keys", "duplicate shot", "rename shot"]));
        call(&mut s, "cinematic_undo", json!({}));
        call(&mut s, "cinematic_undo", json!({}));
        let p = s.runtime.cine.project.as_ref().unwrap();
        assert_eq!(p.shots.len(), 2, "duplicate undone");
        assert_eq!(p.shot("a").unwrap().keyframes[1].time, 2.5, "the move stays");
        call(&mut s, "cinematic_undo", json!({}));
        assert_eq!(s.runtime.cine.project.as_ref().unwrap().shot("a").unwrap().keyframes[1].time, 2.0);
        call(&mut s, "cinematic_redo", json!({}));
        assert_eq!(s.runtime.cine.project.as_ref().unwrap().shot("a").unwrap().keyframes[1].time, 2.5);
        call(&mut s, "cinematic_delete_keyframes", json!({ "indices": [2] }));
        assert_eq!(s.runtime.cine.project.as_ref().unwrap().shot("a").unwrap().keyframes.len(), 2);
        let r = call(&mut s, "cinematic_retime_shot", json!({ "duration": 5.0 }));
        assert_eq!(r["duration"], json!(5.0));
        let w = call(&mut s, "cinematic_workspace", json!({ "open": true, "guides": true }));
        assert_eq!(w["open"], json!(true));
        let w = call(&mut s, "cinematic_workspace", json!({ "open": false }));
        assert_eq!(w["open"], json!(false));
        assert!(!s.doc.can_undo(), "the map's undo is untouched");
    }

    #[test]
    fn camera_effects_presets_and_markers_over_mcp() {
        let mut s = hp_app::testing::test_state();
        s.runtime.cine.project = Some(hp_cine::CineProject::default());
        let r = call(&mut s, "cinematic_apply_preset", json!({ "preset": "discovery", "position": [0, 0, 64], "yaw": 0 }));
        let id = r["id"].as_str().unwrap().to_owned();
        assert!(r["keyframes"].as_array().unwrap().len() >= 2);
        let r = call(&mut s, "cinematic_set_dof", json!({ "shot": id, "f_stop": 1.4, "quality": "high" }));
        assert_eq!(r["dof"]["f_stop"], json!(1.4));
        assert!(r["focal_length_mm"].as_f64().unwrap() > 20.0);
        call(&mut s, "cinematic_set_focus_key", json!({ "shot": id, "time": 0, "distance": 64 }));
        call(&mut s, "cinematic_set_focus_key", json!({ "shot": id, "time": 6, "distance": 512 }));
        let sh = s.runtime.cine.project.as_ref().unwrap().shot(&id).unwrap().clone();
        assert!((sh.focus_at(0.0).unwrap() - 64.0).abs() < 1e-6 && (sh.focus_at(6.0).unwrap() - 512.0).abs() < 1e-6, "focus pull");
        let r = call(&mut s, "cinematic_set_motion_blur", json!({ "shot": id, "shutter_angle": 180, "samples": 6 }));
        assert_eq!(r["motion_blur"]["samples"], json!(6));
        let r = call(&mut s, "cinematic_set_environment", json!({ "shot": id, "keys": [{ "time": 0, "wind_speed": 1 }, { "time": 2, "wind_speed": 3, "fog_density": 2 }] }));
        assert_eq!(r["env"]["keys"].as_array().unwrap().len(), 2);
        let presets = call(&mut s, "cinematic_list_presets", json!({}));
        assert_eq!(presets["presets"].as_array().unwrap().len(), 6);
        let mut pr = presets["presets"][0].clone();
        pr["id"] = json!("mine");
        pr["fov"] = json!(33.0);
        let r = call(&mut s, "cinematic_save_preset", json!({ "preset": pr }));
        assert_eq!(r["presets"].as_array().unwrap().len(), 7);
        let r = call(&mut s, "cinematic_apply_preset", json!({ "preset": "mine", "position": [0, 0, 0] }));
        assert_eq!(r["lens"]["fov"], json!(33.0));
        // Markers without music are refused; with music they edit.
        let e = super::super::semantic_tests::err(&mut s, "cinematic_set_markers", json!({ "add": [{ "time": 1 }] }));
        assert!(e.contains("no music"), "{e}");
        s.runtime.cine.project.as_mut().unwrap().music = Some(hp_cine::music::MusicTrack { offset: 1.0, ..Default::default() });
        let r = call(&mut s, "cinematic_set_markers", json!({ "add": [{ "time": 2, "label": "drop" }, { "time": 1 }], "sequence_time": true }));
        assert_eq!(r["music"]["markers"][0]["time"], json!(2.0));
        assert_eq!(r["music"]["markers"][1]["label"], json!("drop"));
        let r = call(&mut s, "cinematic_fit_cuts_to_markers", json!({ "tolerance": 5.0 }));
        assert!(r["moved"].is_array());
    }

    #[test]
    fn export_to_game_and_import_the_recording_over_mcp() {
        let mut s = hp_app::testing::test_state();
        let dir = std::env::temp_dir().join(format!("cine-ingame-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        call(&mut s, "cinematic_create_project", json!({ "name": "Demo 5", "path": dir.join("d.cine.json").display().to_string() }));
        for x in [0, 1000] {
            call(&mut s, "cinematic_create_shot", json!({
                "keyframes": [{ "time": 0, "position": [x, 0, 64], "rotation": [10, 0] }, { "time": 1, "position": [x + 200, 50, 80], "rotation": [-5, 30], "fov": 50 }],
            }));
        }
        let e = call(&mut s, "cinematic_export_ingame", json!({ "fps": 24, "width": 640, "height": 360 }));
        let folder = PathBuf::from(e["folder"].as_str().unwrap());
        assert!(folder.ends_with("ingame"));
        for f in ["cfg/cine/demo_5.cfg", "cfg/cine/demo_5_c000.cfg", "demo_5_camera.vmf", "demo_5_camera.csv", "RUN-PLAN.md", "export.json", "demo_5_export.json", "demo_5_RUN-PLAN.md", "cfg/cine/demo_5_instance.cfg"] {
            assert!(folder.join(f).is_file(), "{f}");
        }
        let vmf = hp_vmf::load(&folder.join("demo_5_camera.vmf")).expect("instance parses");
        assert!(vmf.entities.iter().any(|e| e.classname == "point_viewcontrol"));
        assert_eq!(e["frames"], 24 + 25);
        let only = call(&mut s, "cinematic_export_ingame", json!({ "shot": "shot2", "method": "runtime", "output": dir.join("o2").display().to_string(), "name": "one" }));
        assert_eq!(only["frames"], 25);
        assert!(!dir.join("o2").join("one_camera.vmf").exists());
        // A fake recording: one image per tick, the cut one tick late (offset 1).
        let info: hp_cine::ingame::ExportInfo = serde_json::from_str(&std::fs::read_to_string(folder.join("export.json")).unwrap()).unwrap();
        let rec = folder.join("recorded");
        std::fs::create_dir_all(&rec).unwrap();
        let cut = info.recorded_index[info.ranges[1].first as usize] as usize + 1;
        for i in 0..info.recorded_index.last().copied().unwrap() as usize + 6 {
            let v = if i >= cut { 200u8 } else { 40 };
            image::RgbImage::from_pixel(16, 9, image::Rgb([v, v, v])).save(rec.join(format!("{}{i:04}.png", info.movie_prefix))).unwrap();
        }
        let imp = call(&mut s, "cinematic_import_ingame", json!({ "export": folder.join("export.json").display().to_string(), "encode": false }));
        assert_eq!(imp["offset"], 1);
        let takes = imp["takes"].as_array().unwrap();
        assert_eq!(takes.len(), 2);
        assert_eq!(takes[0]["frames"], 24);
        assert_eq!(takes[1]["frames"], 25);
        let listed = call(&mut s, "cinematic_list_takes", json!({ "shot": "shot2" }));
        assert_eq!(listed["takes"][0]["selected"], true, "the first in-game take is selected for its shot");
        let d = PathBuf::from(takes[1]["dir"].as_str().unwrap());
        let first = image::open(d.join("frame_00000.png")).unwrap().to_luma8();
        assert_eq!(first.get_pixel(0, 0).0[0], 200, "shot 2 starts after the cut");
        let last0 = image::open(PathBuf::from(takes[0]["dir"].as_str().unwrap()).join("frame_00023.png")).unwrap().to_luma8();
        assert_eq!(last0.get_pixel(0, 0).0[0], 40, "shot 1 ends before the cut");
        let fixed = call(&mut s, "cinematic_import_ingame", json!({ "export": folder.join("export.json").display().to_string(), "encode": false, "offset": 1 }));
        assert_eq!(fixed["offset"], 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}