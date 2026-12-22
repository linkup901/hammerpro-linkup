//! Stage 5: exporting cinematic shots so the real game records them (real shaders, particles, NPCs,
//! lightmaps), and importing the recorded frames back as takes.
//!
//! Research summary (Source SDK 2013 SP, see docs/en/features/cinematic-mode.md, "In-game recording"):
//! - Game time moves in server ticks (`interval_per_tick`, 0.015 s in HL2 SP). With `host_framerate` set to
//!   the tick length, every host frame runs one tick and `startmovie` writes one image per tick, so frame N of
//!   the movie is tick N. Output frames at 24/30/60 fps are picked from that 66.67 Hz stream: each output frame
//!   gets its own tick and the camera is placed there at the frame's exact (nominal) time, so the camera is
//!   frame exact and only the world (NPCs, particles) is up to half a tick off.
//! - Runtime (default, no compile): a generated cfg schedules one `ent_fire cseet_cine_cc command
//!   "setpos_exact ..;setang_exact ..;fov .." <delay>` per output frame. All delays are counted from the one
//!   host frame the cfg runs in (chunk cfgs are exec'd back to back in that frame), so `wait` is never used.
//!   The camera is the player's own view: no entity interpolation lag. Needs sv_cheats.
//! - Instance (fallback, needs a map compile): a func_instance VMF with a point_viewcontrol, a look
//!   info_target (a viewcontrol without a target disables itself), an env_zoom and a logic_relay whose
//!   OnTrigger outputs move them per output frame, plus path_track nodes along the path (layout, decimated
//!   within a tolerance). No sv_cheats; the view entity is interpolated by the client (a constant small lag).
//! - Camera file (for the proposed client-DLL hook and demo playback): one CSV row per output frame.
//!
//! Conventions: CSEET pitch is positive looking up, Source pitch positive looking down; yaw and roll match.
//! CSEET FOV is the vertical FOV of the image area; Source `fov` is the horizontal FOV of a 4:3 view
//! (the engine widens it by aspect), so vertical = 2 atan(tan(fov/2) * 3/4) at any aspect. `setpos` places
//! the player's feet; the eye is `eye_height` (64) above them.

use std::fmt::Write as _;

use glam::{DQuat, DVec3};
use serde::{Deserialize, Serialize};

use crate::path::{Sampler, active_area};
use crate::pose::{angle_between, from_pyr, slerp, to_pyr};
use crate::{CineProject, CinematicClock};

/// HL2 SP server tick (s).
pub const DEFAULT_TICK: f64 = 0.015;
/// Standing (and noclip) eye height above the player origin.
pub const EYE_HEIGHT: f64 = 64.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    Runtime,
    Instance,
    CameraFile,
    /// BS2 client.dll camera hook: `cine_play <csv>` plays the camera CSV in the rendered view (no cheats, roll, exact fov).
    ClientHook,
}

impl Method {
    pub const IDS: [&'static str; 4] = ["runtime", "instance", "camera_file", "client_hook"];

    pub fn id(self) -> &'static str {
        match self {
            Method::Runtime => "runtime",
            Method::Instance => "instance",
            Method::CameraFile => "camera_file",
            Method::ClientHook => "client_hook",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        match s {
            "runtime" | "cfg" => Some(Method::Runtime),
            "instance" | "vmf" => Some(Method::Instance),
            "camera_file" | "csv" => Some(Method::CameraFile),
            "client_hook" | "hook" | "cine_play" => Some(Method::ClientHook),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportOptions {
    pub methods: Vec<Method>,
    pub fps: u32,
    pub width: u32,
    pub height: u32,
    /// Seconds of pre-roll after the cfg runs (camera held on frame 0) before frame 0 is recorded.
    pub start_delay: f64,
    /// Server tick length (s).
    pub tick: f64,
    pub eye_height: f64,
    /// Export name (file and entity names): letters, digits and `_`.
    pub name: String,
    /// Instance: one output per `stride` output frames (1 = every frame).
    pub instance_stride: u32,
    /// path_track layout nodes: largest position error (units) and angle error (degrees) between nodes.
    pub node_tolerance: f64,
    pub node_angle_tolerance: f64,
    /// Runtime: disable the map's point_viewcontrols first (intro cameras hold the view).
    pub disable_map_cameras: bool,
    /// Runtime: lines per chunk cfg.
    pub chunk_lines: usize,
    /// Map name for the run plan (informational).
    pub map: String,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            methods: vec![Method::Runtime, Method::Instance, Method::CameraFile, Method::ClientHook],
            fps: 24,
            width: 1920,
            height: 1080,
            start_delay: 2.0,
            tick: DEFAULT_TICK,
            eye_height: EYE_HEIGHT,
            name: "cine".into(),
            instance_stride: 1,
            node_tolerance: 2.0,
            node_angle_tolerance: 1.0,
            disable_map_cameras: true,
            chunk_lines: 40,
            map: String::new(),
        }
    }
}

/// `[pitch, yaw, roll]` in Source's convention (pitch down positive).
pub fn source_angles(q: DQuat) -> [f64; 3] {
    let [p, y, r] = to_pyr(q);
    [-p, y, r]
}

pub fn from_source_angles(a: [f64; 3]) -> DQuat {
    from_pyr(-a[0], a[1], a[2])
}

/// Source mathlib `AngleVectors`: forward, right, up.
pub fn source_vectors(a: [f64; 3]) -> (DVec3, DVec3, DVec3) {
    let (sp, cp) = a[0].to_radians().sin_cos();
    let (sy, cy) = a[1].to_radians().sin_cos();
    let (sr, cr) = a[2].to_radians().sin_cos();
    let f = DVec3::new(cp * cy, cp * sy, -sp);
    let r = DVec3::new(-sr * sp * cy + cr * sy, -sr * sp * sy - cr * cy, -sr * cp);
    let u = DVec3::new(cr * sp * cy + sr * sy, cr * sp * sy - sr * cy, cr * cp);
    (f, r, u)
}

/// Source `fov` (horizontal at 4:3) for a CSEET vertical image FOV, when the image area is `active_h` lines
/// of a `frame_h` line frame (letterbox).
pub fn source_fov(image_vfov: f64, frame_h: u32, active_h: u32) -> f64 {
    let tv = (image_vfov.to_radians() / 2.0).tan() * f64::from(frame_h.max(1)) / f64::from(active_h.max(1));
    2.0 * (tv * 4.0 / 3.0).atan().to_degrees()
}

/// Inverse of [`source_fov`].
pub fn image_vfov(source_fov: f64, frame_h: u32, active_h: u32) -> f64 {
    let tv = (source_fov.to_radians() / 2.0).tan() * 3.0 / 4.0 * f64::from(active_h.max(1)) / f64::from(frame_h.max(1));
    2.0 * tv.atan().to_degrees()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FrameSample {
    /// Output frame (sequence).
    pub frame: u64,
    pub shot: String,
    pub shot_time: f64,
    /// Tick after the schedule start at which this frame is shown.
    pub tick: u64,
    pub eye: DVec3,
    /// Source angles.
    pub angles: [f64; 3],
    /// Source fov (4:3 horizontal), exact.
    pub fov: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShotRange {
    pub shot: String,
    pub name: String,
    pub first: u64,
    pub frames: u64,
    pub duration: f64,
    /// Image area inside the recorded frame `[x, y, w, h]`.
    pub active_area: [u32; 4],
}

/// Samples the shots (ids in order; empty = the project's sequence) at the output frame rate. In a sequence
/// every shot but the last drops its end frame (the cut), like the edit-sequence export.
pub fn sample_sequence(p: &CineProject, ids: &[String], o: &ExportOptions) -> Result<(Vec<FrameSample>, Vec<ShotRange>), String> {
    if o.fps == 0 || o.tick <= 0.0 {
        return Err("fps and tick must be positive".into());
    }
    if f64::from(o.fps) * o.tick > 1.0 + 1e-9 {
        return Err(format!("{} fps is faster than the game's tick rate ({:.2} Hz)", o.fps, 1.0 / o.tick));
    }
    let shots: Vec<&crate::Shot> = if ids.is_empty() {
        p.ordered()
    } else {
        ids.iter().map(|id| p.shot(id).ok_or(format!("no shot {id}"))).collect::<Result<_, _>>()?
    };
    if shots.is_empty() {
        return Err("no shots to export".into());
    }
    let clock = CinematicClock::new(o.fps);
    let mut out: Vec<FrameSample> = Vec::new();
    let mut ranges = Vec::new();
    for (si, s) in shots.iter().enumerate() {
        if s.keyframes.is_empty() {
            return Err(format!("shot {} has no keyframes", s.id));
        }
        let dur = s.duration();
        let mut n = clock.frames_for(dur);
        if si + 1 < shots.len() && n > 1 {
            n -= 1;
        }
        let area = active_area(o.width, o.height, s.lens.ratio());
        let sampler = Sampler::new(s);
        let first = out.len() as u64;
        for i in 0..n {
            let t = clock.time_of(i).min(dur.max(0.0));
            let pose = sampler.pose(t);
            let f = out.len() as u64;
            let tick = ((f as f64 / f64::from(o.fps)) / o.tick).round() as u64;
            out.push(FrameSample {
                frame: f,
                shot: s.id.clone(),
                shot_time: t,
                tick,
                eye: pose.pos,
                angles: source_angles(pose.rot),
                fov: source_fov(pose.fov, o.height, area[3]),
            });
        }
        ranges.push(ShotRange { shot: s.id.clone(), name: s.name.clone(), first, frames: n, duration: dur, active_area: area });
    }
    for w in out.windows(2) {
        if w[1].tick <= w[0].tick {
            return Err("two frames fall on one tick: lower the fps".into());
        }
    }
    Ok((out, ranges))
}

/// Greedy decimation for path_track nodes: keeps the fewest samples such that linear position and slerped
/// rotation between kept samples stay within `pos_tol` units and `ang_tol` degrees of every dropped sample.
/// Returns the kept indices (first and last always) and the largest errors.
pub fn decimate(points: &[(DVec3, DQuat)], pos_tol: f64, ang_tol: f64) -> (Vec<usize>, f64, f64) {
    if points.len() <= 2 {
        return ((0..points.len()).collect(), 0.0, 0.0);
    }
    let err = |a: usize, b: usize| -> (f64, f64) {
        let (mut ep, mut ea) = (0.0f64, 0.0f64);
        for i in a + 1..b {
            let t = (i - a) as f64 / (b - a) as f64;
            let p = points[a].0.lerp(points[b].0, t);
            let q = slerp(points[a].1, points[b].1, t);
            ep = ep.max(p.distance(points[i].0));
            ea = ea.max(angle_between(q, points[i].1));
        }
        (ep, ea)
    };
    let mut kept = vec![0];
    let (mut mp, mut ma) = (0.0f64, 0.0f64);
    let mut a = 0;
    while a < points.len() - 1 {
        let mut b = a + 1;
        let mut best = (0.0, 0.0);
        while b + 1 < points.len() {
            let e = err(a, b + 1);
            if e.0 > pos_tol || e.1 > ang_tol {
                break;
            }
            best = e;
            b += 1;
        }
        mp = mp.max(best.0);
        ma = ma.max(best.1);
        kept.push(b);
        a = b;
    }
    (kept, mp, ma)
}

/// A file the export writes, relative to the output folder.
#[derive(Clone, Debug, PartialEq)]
pub struct GeneratedFile {
    pub rel: String,
    pub text: String,
}

fn f3(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_owned() } else { s };
    if s == "-0" { "0".into() } else { s }
}

/// Ticks recorded after the last output frame before endmovie.
pub const END_TICKS: u64 = 45;

/// Ticks of pre-roll before output frame 0.
pub fn preroll_ticks(o: &ExportOptions) -> u64 {
    (o.start_delay / o.tick).round().max(1.0) as u64
}

/// Event delay that lands on schedule tick `tick` (half a tick early, so float rounding never slips a tick).
fn delay_of(o: &ExportOptions, tick: u64) -> f64 {
    (preroll_ticks(o) as f64 + tick as f64 - 0.5) * o.tick
}

pub fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 48 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Runtime cfgs: `cfg/cine/<name>.cfg` (exec this) and its chunk cfgs.
pub fn runtime_cfgs(samples: &[FrameSample], o: &ExportOptions) -> Vec<GeneratedFile> {
    let n = &o.name;
    let mut lines = Vec::new();
    let feet = |s: &FrameSample| s.eye - DVec3::Z * o.eye_height;
    if let Some(s0) = samples.first() {
        let p = feet(s0);
        lines.push(format!(
            "ent_fire cseet_cine_cc command \"setpos_exact {} {} {};setang_exact {} {} {};fov {}\" {}",
            f3(p.x),
            f3(p.y),
            f3(p.z),
            f3(s0.angles[0]),
            f3(s0.angles[1]),
            f3(s0.angles[2]),
            s0.fov.round() as i64,
            f3(o.tick * 0.5)
        ));
    }
    let mut last_fov = i64::MIN;
    for s in samples {
        let p = feet(s);
        let fov = s.fov.round() as i64;
        let fov_cmd = if fov != last_fov { format!(";fov {fov}") } else { String::new() };
        last_fov = fov;
        lines.push(format!(
            "ent_fire cseet_cine_cc command \"setpos_exact {} {} {};setang_exact {} {} {}{}\" {}",
            f3(p.x),
            f3(p.y),
            f3(p.z),
            f3(s.angles[0]),
            f3(s.angles[1]),
            f3(s.angles[2]),
            fov_cmd,
            f3(delay_of(o, s.tick))
        ));
    }
    // endmovie well after the last frame: the movie can start ~12 ticks after the cfg runs (22 Dec 2026 game test),
    // and a tight end cut the last frame off.
    let end = samples.last().map(|s| delay_of(o, s.tick + END_TICKS)).unwrap_or(1.0);
    lines.push(format!(
        "ent_fire cseet_cine_cc command \"endmovie;host_framerate 0;cl_drawhud 1;r_drawviewmodel 1;crosshair 1;echo CSEET_CINE_DONE {n}\" {}",
        f3(end)
    ));
    let chunk = o.chunk_lines.max(1);
    let mut files = Vec::new();
    let mut master = String::new();
    let _ = writeln!(master, "// CSEET in-game camera export '{n}' (generated; do not edit). {} output frames at {} fps.", samples.len(), o.fps);
    let _ = writeln!(master, "// Run in a loaded map: exec cine/{n}. Records cine_{n}_####.tga + cine_{n}_.wav in the game folder.");
    master.push_str("sv_cheats 1\nhost_framerate 0\n");
    master.push_str("ent_create point_clientcommand targetname cseet_cine_cc\n");
    if o.disable_map_cameras {
        master.push_str("ent_fire point_viewcontrol disable\n");
    }
    master.push_str("noclip\nnotarget\ncl_drawhud 0\nr_drawviewmodel 0\ncrosshair 0\ndeveloper 0\ncon_drawnotify 0\n");
    for (i, c) in lines.chunks(chunk).enumerate() {
        let rel = format!("cfg/cine/{n}_c{i:03}.cfg");
        let _ = writeln!(master, "exec cine/{n}_c{i:03}");
        files.push(GeneratedFile { rel, text: c.join("\n") + "\n" });
    }
    let _ = writeln!(master, "host_framerate {}", f3(o.tick));
    let _ = writeln!(master, "startmovie cine_{n}_");
    files.insert(0, GeneratedFile { rel: format!("cfg/cine/{n}.cfg"), text: master });
    files
}

/// Number of ent_fire lines a runtime export schedules (one per frame plus hold and end).
pub fn runtime_line_count(samples: &[FrameSample]) -> usize {
    samples.len() + 2
}

struct VmfOut {
    s: String,
    id: u64,
}

impl VmfOut {
    fn ent(&mut self, kv: &[(&str, String)], conns: &[String]) {
        self.id += 1;
        let _ = writeln!(self.s, "entity\n{{\n\t\"id\" \"{}\"", self.id);
        for (k, v) in kv {
            let _ = writeln!(self.s, "\t\"{k}\" \"{v}\"");
        }
        if !conns.is_empty() {
            self.s.push_str("\tconnections\n\t{\n");
            for c in conns {
                let _ = writeln!(self.s, "\t\t{c}");
            }
            self.s.push_str("\t}\n");
        }
        self.s.push_str("\teditor\n\t{\n\t\t\"color\" \"220 30 220\"\n\t\t\"visgroupshown\" \"1\"\n\t\t\"visgroupautoshown\" \"1\"\n\t\t\"logicalpos\" \"[0 0]\"\n\t}\n}\n");
    }
}

fn v3s(v: DVec3) -> String {
    format!("{} {} {}", f3(v.x), f3(v.y), f3(v.z))
}

fn a3s(a: [f64; 3]) -> String {
    format!("{} {} {}", f3(a[0]), f3(a[1]), f3(a[2]))
}

/// Report of an instance export.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InstanceReport {
    pub outputs: usize,
    pub nodes: usize,
    pub node_pos_error: f64,
    pub node_angle_error: f64,
    /// Rough size the instance adds to the BSP entity lump (bytes).
    pub entity_bytes: usize,
}

/// The func_instance VMF (method A). Entity names are `<name>_cam`, `_look`, `_zoom`, `_play`, `_n###`; place
/// the instance with fixup style None.
pub fn instance_vmf(samples: &[FrameSample], o: &ExportOptions) -> (String, InstanceReport) {
    let n = &o.name;
    let mut v = VmfOut { s: String::new(), id: 1 };
    v.s.push_str("versioninfo\n{\n\t\"editorversion\" \"400\"\n\t\"editorbuild\" \"8000\"\n\t\"mapversion\" \"1\"\n\t\"formatversion\" \"100\"\n\t\"prefab\" \"0\"\n}\n");
    v.s.push_str("visgroups\n{\n}\nviewsettings\n{\n}\n");
    v.s.push_str("world\n{\n\t\"id\" \"1\"\n\t\"mapversion\" \"1\"\n\t\"classname\" \"worldspawn\"\n\t\"skyname\" \"sky_day01_01\"\n}\n");
    let mut rep = InstanceReport::default();
    let Some(s0) = samples.first() else {
        return (v.s, rep);
    };
    let fwd = |s: &FrameSample| source_vectors(s.angles).0;
    let look_dist = 256.0;
    v.ent(
        &[
            ("classname", "point_viewcontrol".into()),
            ("targetname", format!("{n}_cam")),
            ("target", format!("{n}_look")),
            ("origin", v3s(s0.eye)),
            ("angles", a3s(s0.angles)),
            ("spawnflags", "12".into()),
            ("wait", "10".into()),
        ],
        &[],
    );
    v.ent(&[("classname", "info_target".into()), ("targetname", format!("{n}_look")), ("origin", v3s(s0.eye + fwd(s0) * look_dist))], &[]);
    v.ent(
        &[
            ("classname", "env_zoom".into()),
            ("targetname", format!("{n}_zoom")),
            ("origin", v3s(s0.eye)),
            ("FOV", format!("{}", s0.fov.round() as i64)),
            ("Rate", "0".into()),
        ],
        &[],
    );
    let mut conns = Vec::new();
    let c = |conns: &mut Vec<String>, target: String, input: &str, param: String, d: f64| {
        conns.push(format!("\"OnTrigger\" \"{target},{input},{param},{},1\"", f3(d)));
    };
    c(&mut conns, format!("{n}_zoom"), "Zoom", String::new(), 0.0);
    c(&mut conns, format!("{n}_cam"), "Enable", String::new(), 0.0);
    let stride = o.instance_stride.max(1) as usize;
    let mut last_fov = s0.fov.round() as i64;
    for (i, s) in samples.iter().enumerate() {
        if i % stride != 0 && i + 1 != samples.len() {
            continue;
        }
        let d = delay_of(o, s.tick);
        c(&mut conns, format!("{n}_look"), "AddOutput", format!("origin {}", v3s(s.eye + fwd(s) * look_dist)), d);
        c(&mut conns, format!("{n}_cam"), "AddOutput", format!("origin {}", v3s(s.eye)), d);
        c(&mut conns, format!("{n}_cam"), "AddOutput", format!("angles {}", a3s(s.angles)), d);
        let fov = s.fov.round() as i64;
        if fov != last_fov {
            c(&mut conns, format!("{n}_zoom"), "AddOutput", format!("FOV {fov}"), d);
            c(&mut conns, format!("{n}_zoom"), "Zoom", String::new(), d);
            last_fov = fov;
        }
    }
    // endmovie well after the last frame: the movie can start ~12 ticks after the cfg runs (22 Dec 2026 game test),
    // and a tight end cut the last frame off.
    let end = samples.last().map(|s| delay_of(o, s.tick + END_TICKS)).unwrap_or(1.0);
    c(&mut conns, format!("{n}_cam"), "Disable", String::new(), end);
    c(&mut conns, format!("{n}_zoom"), "UnZoom", String::new(), end);
    rep.outputs = conns.len();
    v.ent(
        &[("classname", "logic_relay".into()), ("targetname", format!("{n}_play")), ("origin", v3s(s0.eye + DVec3::Z * 16.0)), ("spawnflags", "0".into())],
        &conns,
    );
    let pts: Vec<(DVec3, DQuat)> = samples.iter().map(|s| (s.eye, from_source_angles(s.angles))).collect();
    let (kept, ep, ea) = decimate(&pts, o.node_tolerance, o.node_angle_tolerance);
    rep.nodes = kept.len();
    rep.node_pos_error = ep;
    rep.node_angle_error = ea;
    for (j, &i) in kept.iter().enumerate() {
        let s = &samples[i];
        let mut kv = vec![
            ("classname", "path_track".to_owned()),
            ("targetname", format!("{n}_n{j:03}")),
            ("origin", v3s(s.eye)),
            ("angles", a3s(s.angles)),
            ("orientationtype", "1".into()),
        ];
        if j + 1 < kept.len() {
            let nx = &samples[kept[j + 1]];
            let dt = (nx.tick - s.tick) as f64 * o.tick;
            kv.push(("target", format!("{n}_n{:03}", j + 1)));
            kv.push(("speed", f3(if dt > 0.0 { s.eye.distance(nx.eye) / dt } else { 0.0 })));
        }
        v.ent(&kv, &[]);
    }
    rep.entity_bytes = v.s.len();
    (v.s, rep)
}

/// One CSV row per output frame: frame, sequence time, shot, shot time, eye xyz, Source pitch yaw roll, fov.
pub fn camera_csv(samples: &[FrameSample], fps: u32) -> String {
    let mut s = String::from("frame,time,shot,shot_time,x,y,z,pitch,yaw,roll,fov\n");
    for f in samples {
        let _ = writeln!(
            s,
            "{},{},{},{},{},{},{},{},{},{},{}",
            f.frame,
            f3(f.frame as f64 / f64::from(fps.max(1))),
            f.shot,
            f3(f.shot_time),
            f3(f.eye.x),
            f3(f.eye.y),
            f3(f.eye.z),
            f3(f.angles[0]),
            f3(f.angles[1]),
            f3(f.angles[2]),
            f3(f.fov)
        );
    }
    s
}

/// What an export wrote and how to map the recording back (saved as `export.json`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportInfo {
    pub format: u32,
    pub name: String,
    pub project: String,
    pub map: String,
    pub fps: u32,
    pub tick: f64,
    pub resolution: [u32; 2],
    pub start_delay: f64,
    pub preroll_ticks: u64,
    /// The movie prefix the game writes (`<prefix>0000.tga`, `<prefix>.wav`).
    pub movie_prefix: String,
    pub frames: u64,
    pub ranges: Vec<ShotRange>,
    /// Movie frame (tick) of each output frame, before the recording's own offset.
    pub recorded_index: Vec<u64>,
    pub music_offset: Option<f64>,
    pub methods: Vec<Method>,
    pub files: Vec<String>,
    /// Largest FOV error from the integer `fov` command (degrees, vertical image FOV).
    pub fov_quantization_deg: f64,
    pub instance: Option<InstanceReport>,
    pub warnings: Vec<String>,
}

pub fn export_info(p: &CineProject, samples: &[FrameSample], ranges: &[ShotRange], o: &ExportOptions) -> ExportInfo {
    let pre = preroll_ticks(o);
    let mut q = 0.0f64;
    for s in samples {
        if let Some(r) = ranges.iter().find(|r| r.shot == s.shot) {
            let a = image_vfov(s.fov, o.height, r.active_area[3]);
            let b = image_vfov(s.fov.round(), o.height, r.active_area[3]);
            q = q.max((a - b).abs());
        }
    }
    let mut warnings = Vec::new();
    if q > 0.3 {
        warnings.push(format!("the game's fov command takes whole degrees: up to {q:.2} deg off in the runtime method"));
    }
    ExportInfo {
        format: crate::FORMAT_VERSION,
        name: o.name.clone(),
        project: p.name.clone(),
        map: o.map.clone(),
        fps: o.fps,
        tick: o.tick,
        resolution: [o.width, o.height],
        start_delay: o.start_delay,
        preroll_ticks: pre,
        movie_prefix: format!("cine_{}_", o.name),
        frames: samples.len() as u64,
        ranges: ranges.to_vec(),
        recorded_index: samples.iter().map(|s| pre + s.tick).collect(),
        music_offset: p.music.as_ref().map(|m| m.offset),
        methods: o.methods.clone(),
        files: Vec::new(),
        fov_quantization_deg: q,
        instance: None,
        warnings,
    }
}

/// Finds the recording's frame offset from the cuts: `diffs[i]` is the image difference between recorded
/// frames i and i+1. Each cut makes a jump right before the cut frame's recorded index. Returns the offset in
/// `-max..=max` whose weakest cut stands out most (at least 3x the median difference), or None.
pub fn estimate_offset(diffs: &[f64], info: &ExportInfo, max: i64) -> Option<i64> {
    let cuts: Vec<i64> = info.ranges.iter().skip(1).filter_map(|r| info.recorded_index.get(r.first as usize)).map(|&i| i as i64 - 1).collect();
    if cuts.is_empty() || diffs.is_empty() {
        return None;
    }
    let mut sorted: Vec<f64> = diffs.iter().copied().filter(|d| d.is_finite()).collect();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0).max(1e-6);
    let mut best: Option<(i64, f64)> = None;
    for off in -max..=max {
        let mut lo = f64::INFINITY;
        for &c in &cuts {
            let i = c + off;
            let d = if i >= 0 { diffs.get(i as usize).copied().unwrap_or(0.0) } else { 0.0 };
            lo = lo.min(d);
        }
        if best.is_none_or(|b| lo > b.1) {
            best = Some((off, lo));
        }
    }
    best.filter(|b| b.1 >= 3.0 * median).map(|b| b.0)
}

/// Frames at the very end of a recording that may be missing (held from the last recorded frame).
pub const END_SLACK: usize = 3;

/// Recorded frame numbers for each shot range, given the recording's offset. The last [`END_SLACK`] frames may be
/// missing (endmovie can land early when the movie started late): they hold the last recorded frame. Errors when
/// the recording is shorter than that.
pub fn select_frames(info: &ExportInfo, recorded: usize, offset: i64) -> Result<Vec<(ShotRange, Vec<usize>)>, String> {
    let mut out = Vec::new();
    for r in &info.ranges {
        let mut v = Vec::with_capacity(r.frames as usize);
        for f in r.first..r.first + r.frames {
            let base = *info.recorded_index.get(f as usize).ok_or("export.json is inconsistent")? as i64 + offset;
            if base >= 0 && recorded > 0 && (base as usize) >= recorded && (base as usize) < recorded + END_SLACK {
                v.push(recorded - 1);
                continue;
            }
            if base < 0 || base as usize >= recorded {
                return Err(format!("the recording has {recorded} frames but shot {} needs frame {base}", r.shot));
            }
            v.push(base as usize);
        }
        out.push((r.clone(), v));
    }
    Ok(out)
}

/// The recorded movie frames in a folder: `<prefix><digits>.<tga|jpg|png>` sorted by number.
pub fn list_movie_frames(dir: &std::path::Path, prefix: &str) -> Vec<std::path::PathBuf> {
    let mut v: Vec<(u64, std::path::PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let ext = p.extension()?.to_string_lossy().to_ascii_lowercase();
            if !["tga", "jpg", "jpeg", "png"].contains(&ext.as_str()) {
                return None;
            }
            let stem = p.file_stem()?.to_string_lossy().into_owned();
            let num: u64 = stem.strip_prefix(prefix)?.parse().ok()?;
            Some((num, p))
        })
        .collect();
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}

/// The ready-to-run test plan (`RUN-PLAN.md`). Nothing in it runs by itself.
pub fn run_plan(info: &ExportInfo, out_dir: &str, game_dir: &str, game_exe: &str) -> String {
    let n = &info.name;
    let secs = info.frames as f64 / f64::from(info.fps.max(1));
    let ticks = info.recorded_index.last().copied().unwrap_or(0) + 4;
    let map = if info.map.is_empty() { "<map>".to_owned() } else { info.map.clone() };
    let gb = ticks as f64 * f64::from(info.resolution[0]) * f64::from(info.resolution[1]) * 3.0 / 1e9;
    let mut s = String::new();
    let _ = writeln!(s, "# In-game recording run plan: {n}\n");
    let _ = writeln!(s, "Generated by CSEET Cinematic Mode (stage 5). **Nothing here runs by itself: ask before any game run.**\n");
    let _ = writeln!(s, "- Project: {}  Map: `{map}`", info.project);
    let _ = writeln!(s, "- {} output frames at {} fps ({} shots): {secs:.2} s of camera after {:.1} s pre-roll.", info.frames, info.fps, info.ranges.len(), info.start_delay);
    let _ = writeln!(
        s,
        "- The game writes one TGA per tick ({} s): about {ticks} images of {}x{} (~{gb:.1} GB uncompressed) plus `{}.wav`, in the game folder.",
        info.tick, info.resolution[0], info.resolution[1], info.movie_prefix
    );
    let _ = writeln!(s, "- Wall time: recording runs slower than real time (every frame is written); expect a few minutes plus the map load.\n");
    let _ = writeln!(s, "## Method B, runtime cfg (default, no compile)\n");
    let _ = writeln!(s, "1. Take the engine lock (tools\\engine-lock\\engine_lock.ps1); the owner's runs go first.");
    let _ = writeln!(s, "2. Copy `{out_dir}\\cfg\\cine\\{n}*.cfg` to `{game_dir}\\cfg\\cine\\` (new files only).");
    let _ = writeln!(s, "3. Launch minimized with the project's usual args, windowed at the export resolution:\n");
    let _ = writeln!(
        s,
        "```powershell\nStart-Process -WindowStyle Minimized -FilePath \"{game_exe}\" -ArgumentList '-game \"{game_dir}\" -windowed -w {} -h {} -novid -condebug +map {map}'\n```\n",
        info.resolution[0], info.resolution[1]
    );
    let _ = writeln!(s, "4. When the map has loaded and any intro camera is over (~50 s), send the cfg into the running game:\n");
    let _ = writeln!(s, "```powershell\nStart-Process -WindowStyle Minimized -FilePath \"{game_exe}\" -ArgumentList '-hijack -game \"{game_dir}\" +exec cine/{n}'\n```\n");
    let _ = writeln!(s, "5. Wait for `CSEET_CINE_DONE {n}` in console.log (copy it right away), quit the game, release the lock.");
    let _ = writeln!(s, "6. Move `{game_dir}\\{}*.tga` and `{}.wav` to `{out_dir}\\recorded\\`; delete `{game_dir}\\cfg\\cine\\{n}*.cfg`.", info.movie_prefix, info.movie_prefix);
    let _ = writeln!(s, "7. Import in CSEET: MCP `cinematic_import_ingame` with export `{out_dir}\\{n}_export.json` (or the workspace's Import game take). The offset is found from the cuts; compare frame 0 with the CSEET storyboard.\n");
    let _ = writeln!(s, "Checks: console says `noclip ON` (if OFF, the player was already noclipping: run `noclip` once more); no `Unknown command`; at least {ticks} images.\n");
    let _ = writeln!(s, "## Method A, instance (fallback, needs a compile)\n");
    let _ = writeln!(s, "1. In a REVIEW COPY of the map, add a func_instance of `{out_dir}\\{n}_camera.vmf` at 0 0 0 with Fix Up Style = None.");
    let _ = writeln!(s, "2. Compile the review copy (Quick + old VRAD). Compiling takes no engine lock.");
    let _ = writeln!(s, "3. Run as in B with `+map <review map>`, then `-hijack ... +exec cine/{n}_instance` (`cfg\\cine\\{n}_instance.cfg`: host_framerate, startmovie, `ent_fire {n}_play trigger`).");
    if let Some(r) = &info.instance {
        let _ = writeln!(
            s,
            "\nInstance: {} outputs, {} path_track nodes (max {:.2} u / {:.2} deg between nodes), ~{} KB of entity data.",
            r.outputs,
            r.nodes,
            r.node_pos_error,
            r.node_angle_error,
            r.entity_bytes / 1024
        );
    }
    if info.methods.contains(&Method::ClientHook) {
        let _ = writeln!(s, "\n## Method C, client hook (BS2 client.dll with `cine_play`, no cheats, no compile)\n");
        let _ = writeln!(
            s,
            "1. Only with a client.dll that has `cine_play` (bs2_cinepath.cpp, branch `cinepath` in bs2-combined); otherwise the console says `Unknown command \"cine_play\"`."
        );
        let _ = writeln!(
            s,
            "2. Copy `{out_dir}\\cfg\\cine\\{n}_hook.cfg` and `{n}_camera.csv` to `{game_dir}\\cfg\\cine\\`, launch as in B, then `-hijack ... +exec cine/{n}_hook`."
        );
        let _ = writeln!(
            s,
            "3. Wait for `CSEET_CINE_DONE {n}`, then continue with B steps 5 to 7 (same movie prefix, same import). Roll and the exact fov are kept; the player is not moved, so far-away dynamic entities may not be networked."
        );
    }
    if !info.warnings.is_empty() {
        let _ = writeln!(s, "\n## Warnings\n");
        for w in &info.warnings {
            let _ = writeln!(s, "- {w}");
        }
    }
    s
}

/// The cfg that plays the camera CSV through the BS2 client.dll hook (`cine_play`, method C): no sv_cheats, roll and
/// fractional fov kept, every tick interpolated. The CSV goes next to it as `cfg/cine/<name>_camera.csv`.
pub fn hook_cfg(info: &ExportInfo) -> String {
    let n = &info.name;
    format!(
        "// CSEET client-hook playback '{n}' (generated). Needs the BS2 client.dll with cine_play (bs2_cinepath.cpp).\n\
         // Run in a loaded map: exec cine/{n}_hook. Records {p}####.tga + {p}.wav in the game folder.\n\
         host_framerate 0\ncl_drawhud 0\nr_drawviewmodel 0\ncrosshair 0\ndeveloper 0\ncon_drawnotify 0\n\
         cine_done_cmd \"endmovie;host_framerate 0;cl_drawhud 1;r_drawviewmodel 1;crosshair 1\"\n\
         host_framerate {t}\nstartmovie {p}\ncine_play cfg/cine/{n}_camera.csv {d}\n",
        p = info.movie_prefix,
        t = f3(info.tick),
        // The pre-roll in whole ticks, as the export schedules frame 0 (2 s is 133 ticks = 1.995 s), so the hook's cuts land
        // on the same movie frames as recorded_index.
        d = f3(info.preroll_ticks as f64 * info.tick),
    )
}

/// The cfg that plays the instance (method A) once the map is loaded.
pub fn instance_cfg(info: &ExportInfo) -> String {
    format!(
        "// CSEET instance playback '{n}' (generated)\ncl_drawhud 0\nr_drawviewmodel 0\ncrosshair 0\nent_fire point_viewcontrol disable\nent_fire {n}_play trigger\nhost_framerate {}\nstartmovie {}\n",
        f3(info.tick),
        info.movie_prefix,
        n = info.name
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path::{Interp, Keyframe, Shot};

    fn demo() -> CineProject {
        let mut p = CineProject { name: "t".into(), ..CineProject::default() };
        for (i, yaw) in [(1, 0.0), (2, 90.0)] {
            let mut s = Shot::new(format!("shot{i}"), format!("S{i}"));
            s.interpolation = Interp::CatmullRom;
            s.keyframes.push(Keyframe { time: 0.0, position: DVec3::new(0.0, 0.0, 100.0), rotation: Some([10.0, yaw]), fov: Some(50.0), ..Keyframe::default() });
            s.keyframes.push(Keyframe { time: 1.0, position: DVec3::new(300.0, 100.0, 140.0), rotation: Some([-5.0, yaw + 40.0]), fov: Some(60.0), ..Keyframe::default() });
            s.keyframes.push(Keyframe { time: 2.0, position: DVec3::new(500.0, 400.0, 120.0), rotation: Some([0.0, yaw + 60.0]), roll: Some(8.0), ..Keyframe::default() });
            p.shots.push(s);
        }
        p
    }

    #[test]
    fn angles_match_source_mathlib_and_round_trip() {
        for (p, y, r) in [(0.0, 0.0, 0.0), (30.0, 45.0, 0.0), (-20.0, -170.0, 12.0), (80.0, 90.0, -45.0), (5.0, 300.0, 30.0)] {
            let q = from_pyr(p, y, r);
            let a = source_angles(q);
            assert!((a[0] + p).abs() < 1e-6, "pitch flips sign");
            let (f, rt, u) = source_vectors(a);
            assert!((f - q * DVec3::X).length() < 1e-9);
            assert!((rt + q * DVec3::Y).length() < 1e-9, "Source right = -left");
            assert!((u - q * DVec3::Z).length() < 1e-9);
            assert!(angle_between(from_source_angles(a), q) < 1e-4);
        }
    }

    #[test]
    fn fov_conversion_round_trips_and_matches_engine() {
        // 60 deg vertical, 16:9 full frame: the engine's widened horizontal FOV must give back 60 deg vertical.
        let f = source_fov(60.0, 1080, 1080);
        let aspect = 16.0 / 9.0;
        let h = 2.0 * ((f.to_radians() / 2.0).tan() * aspect * 0.75).atan();
        let v = 2.0 * ((h / 2.0).tan() / aspect).atan();
        assert!((v.to_degrees() - 60.0).abs() < 1e-9);
        assert!((f - 75.1785).abs() < 1e-3, "{f}");
        for (fov, ah) in [(40.0, 1080), (60.0, 804), (90.0, 1080), (25.0, 600)] {
            assert!((image_vfov(source_fov(fov, 1080, ah), 1080, ah) - fov).abs() < 1e-9);
        }
        assert!(source_fov(60.0, 1080, 804) > source_fov(60.0, 1080, 1080), "letterbox widens the full frame");
    }

    #[test]
    fn sequence_sampling_frames_ticks_and_cut() {
        let p = demo();
        let o = ExportOptions::default();
        let (s, r) = sample_sequence(&p, &[], &o).unwrap();
        assert_eq!(r[0].frames, 48, "the first shot drops its end frame at the cut");
        assert_eq!(r[1].frames, 49);
        assert_eq!(s.len(), 97);
        assert_eq!(s[48].shot, "shot2");
        for w in s.windows(2) {
            assert!(w[1].tick > w[0].tick);
            let t = w[1].frame as f64 / 24.0;
            assert!((w[1].tick as f64 * o.tick - t).abs() <= o.tick / 2.0 + 1e-9, "a frame's tick is within half a tick");
        }
        assert!((s[0].eye - DVec3::new(0.0, 0.0, 100.0)).length() < 1e-6, "camera exact at the key");
        assert!((s[0].angles[0] + 10.0).abs() < 1e-6);
        assert!(sample_sequence(&p, &[], &ExportOptions { fps: 120, ..o.clone() }).is_err());
        assert!(sample_sequence(&p, &["nope".into()], &o).is_err());
    }

    #[test]
    fn decimation_respects_error_bounds() {
        let line: Vec<(DVec3, DQuat)> = (0..50).map(|i| (DVec3::new(i as f64 * 10.0, 0.0, 0.0), DQuat::IDENTITY)).collect();
        let (k, e, _) = decimate(&line, 1.0, 1.0);
        assert_eq!(k, vec![0, 49], "a straight line needs two nodes");
        assert!(e < 1e-9);
        let curve: Vec<(DVec3, DQuat)> = (0..200)
            .map(|i| {
                let a = i as f64 * 0.03;
                (DVec3::new(a.cos() * 500.0, a.sin() * 500.0, 0.0), from_pyr(0.0, a.to_degrees(), 0.0))
            })
            .collect();
        for tol in [0.5, 2.0, 8.0] {
            let (k, ep, ea) = decimate(&curve, tol, 2.0);
            assert!(ep <= tol + 1e-9 && ea <= 2.0 + 1e-9);
            assert_eq!(*k.last().unwrap(), 199);
            for w in k.windows(2) {
                for i in w[0]..=w[1] {
                    let t = (i - w[0]) as f64 / (w[1] - w[0]) as f64;
                    assert!(curve[w[0]].0.lerp(curve[w[1]].0, t).distance(curve[i].0) <= tol + 1e-9);
                }
            }
        }
        assert!(decimate(&curve, 0.5, 2.0).0.len() > decimate(&curve, 8.0, 2.0).0.len());
    }

    #[test]
    fn runtime_cfg_is_tick_scheduled_without_wait() {
        let p = demo();
        let o = ExportOptions { name: "demo".into(), chunk_lines: 30, ..ExportOptions::default() };
        let (s, _) = sample_sequence(&p, &[], &o).unwrap();
        let files = runtime_cfgs(&s, &o);
        assert_eq!(files[0].rel, "cfg/cine/demo.cfg");
        let master = &files[0].text;
        assert!(!master.lines().any(|l| l.starts_with("wait")));
        assert!(master.contains("startmovie cine_demo_") && master.contains("host_framerate 0.015"));
        let execs = master.lines().filter(|l| l.starts_with("exec cine/demo_c")).count();
        assert_eq!(execs, files.len() - 1);
        assert!(master.find("exec cine/demo_c").unwrap() < master.find("startmovie").unwrap(), "every event is queued before the movie starts");
        let all: Vec<&str> = files[1..].iter().flat_map(|f| f.text.lines()).collect();
        assert_eq!(all.len(), runtime_line_count(&s));
        assert!(files[1..].iter().all(|f| f.text.lines().count() <= 30));
        let delays: Vec<f64> = all.iter().map(|l| l.rsplit(' ').next().unwrap().parse().unwrap()).collect();
        assert!(delays.windows(2).all(|w| w[1] > w[0]));
        let pre = preroll_ticks(&o) as f64;
        assert!((delays[1] - (pre - 0.5) * o.tick).abs() < 1e-4);
        assert!(all[1].contains("setpos_exact 0 0 36;setang_exact -10 0 "), "CSEET pitch up 10 is Source -10: {}", all[1]);
        assert!(all.last().unwrap().contains("endmovie"));
        assert!(all.iter().all(|l| l.len() < 250 && l.matches('"').count() == 2));
    }

    #[test]
    fn instance_vmf_parses_and_has_the_timeline() {
        let p = demo();
        let o = ExportOptions { name: "demo".into(), ..ExportOptions::default() };
        let (s, _) = sample_sequence(&p, &[], &o).unwrap();
        let (text, rep) = instance_vmf(&s, &o);
        let map = hp_vmf::parse(&text).expect("generated VMF parses");
        let classes: Vec<String> = map.entities.iter().map(|e| e.classname.clone()).collect();
        for c in ["point_viewcontrol", "info_target", "env_zoom", "logic_relay", "path_track"] {
            assert!(classes.iter().any(|x| x == c), "{c} missing");
        }
        let relay = map.entities.iter().find(|e| e.classname == "logic_relay").unwrap();
        assert_eq!(relay.connections.len(), rep.outputs);
        assert!(rep.outputs >= s.len() * 3);
        let cam = map.entities.iter().find(|e| e.classname == "point_viewcontrol").unwrap();
        assert_eq!(cam.get("target"), Some("demo_look"), "a viewcontrol without a target disables itself");
        let nodes = classes.iter().filter(|c| *c == "path_track").count();
        assert_eq!(nodes, rep.nodes);
        assert!(rep.node_pos_error <= o.node_tolerance + 1e-9);
        let (_, rep2) = instance_vmf(&s, &ExportOptions { instance_stride: 4, ..o.clone() });
        assert!(rep2.outputs < rep.outputs / 3);
    }

    #[test]
    fn client_hook_cfg_plays_the_csv_without_cheats() {
        let p = demo();
        let o = ExportOptions { name: "majx".into(), ..ExportOptions::default() };
        let (s, r) = sample_sequence(&p, &[], &o).unwrap();
        let info = export_info(&p, &s, &r, &o);
        assert_eq!(Method::from_id("hook"), Some(Method::ClientHook));
        assert_eq!(Method::ClientHook.id(), "client_hook");
        let c = hook_cfg(&info);
        assert!(c.contains(&format!("cine_play cfg/cine/majx_camera.csv {}", f3(info.preroll_ticks as f64 * info.tick))), "{c}");
        assert!(c.contains(&format!("startmovie {}", info.movie_prefix)));
        assert!(c.contains("cine_done_cmd \"endmovie"));
        assert!(!c.contains("sv_cheats") && !c.contains("setpos"), "the hook needs no cheats");
        let csv = camera_csv(&s, o.fps);
        assert!(csv.starts_with("frame,time,shot,shot_time,x,y,z,pitch,yaw,roll,fov"));
        let plan = run_plan(&info, "C:\\out", "C:\\game", "hl2.exe");
        assert!(plan.contains("Method C, client hook"));
        // The runtime cfg fires only its own point_clientcommand (maps can have their own).
        let cfgs = runtime_cfgs(&s, &o);
        assert!(cfgs.iter().all(|f| !f.text.contains("ent_fire point_clientcommand")));
        assert!(cfgs[0].text.contains("ent_create point_clientcommand targetname cseet_cine_cc"));
    }

    #[test]
    fn short_recording_end_holds_the_last_frame() {
        let p = demo();
        let o = ExportOptions::default();
        let (s, r) = sample_sequence(&p, &[], &o).unwrap();
        let info = export_info(&p, &s, &r, &o);
        let last = *info.recorded_index.last().unwrap() as usize;
        let sel = select_frames(&info, last, 0).unwrap();
        assert_eq!(*sel.last().unwrap().1.last().unwrap(), last - 1, "one frame short: held");
        assert!(select_frames(&info, last + 1 - END_SLACK - 1, 0).is_err(), "too short: error");
    }
    #[test]
    fn offset_from_cuts_and_frame_selection() {
        let p = demo();
        let o = ExportOptions::default();
        let (s, r) = sample_sequence(&p, &[], &o).unwrap();
        let info = export_info(&p, &s, &r, &o);
        let total = (*info.recorded_index.last().unwrap() + 10) as usize;
        for true_off in [-1i64, 0, 2] {
            let mut diffs = vec![1.0; total];
            let cut = info.recorded_index[r[1].first as usize] as i64 - 1 + true_off;
            diffs[cut as usize] = 50.0;
            assert_eq!(estimate_offset(&diffs, &info, 4), Some(true_off));
        }
        assert_eq!(estimate_offset(&vec![1.0; total], &info, 4), None, "no cut stands out");
        let sel = select_frames(&info, total, 1).unwrap();
        assert_eq!(sel.len(), 2);
        assert_eq!(sel[1].1.len() as u64, r[1].frames);
        assert_eq!(sel[0].1[0] as u64, info.preroll_ticks + 1);
        assert!(select_frames(&info, 10, 0).is_err());
        let dir = std::env::temp_dir().join(format!("hp-cine-ingame-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for i in [10, 2, 0] {
            std::fs::write(dir.join(format!("cine_x_{i:04}.tga")), b"x").unwrap();
        }
        std::fs::write(dir.join("other_0001.tga"), b"x").unwrap();
        let l = list_movie_frames(&dir, "cine_x_");
        assert_eq!(l.len(), 3);
        assert!(l[2].ends_with("cine_x_0010.tga"));
        let _ = std::fs::remove_dir_all(dir);
        let plan = run_plan(&info, "C:\\p\\ingame", "C:\\game\\mod", "C:\\game\\hl2.exe");
        assert!(plan.contains("-WindowStyle Minimized") && plan.contains("engine lock") && plan.contains("exec cine/"));
        assert_eq!(camera_csv(&s, 24).lines().count(), s.len() + 1);
    }
}
