//! Shots: keyframes, interpolation, arc-length timing, rotation and the independent look target.
//!
//! A shot's time runs from 0 to its last keyframe's time (seconds). Before the first keyframe the camera
//! holds the first pose. Position follows the chosen interpolation; with `Timing::ConstantSpeed` (default)
//! the camera moves at a constant speed along the whole path (arc-length parameterisation), with
//! `Timing::Keyframes` it reaches each keyframe at its time (constant speed inside each segment). Ease in /
//! out reshapes time first (trapezoidal speed profile: accelerate, cruise, decelerate).
//!
//! Rotation, in order of priority: look targets (the camera aims at a point that can blend between targets
//! over time, independently of the path), then keyframe rotations (pitch/yaw or a per-key look_at; quaternion
//! squad or slerp along the shortest arc, so no flips), else the camera looks along the path. Roll and FOV
//! are keyed separately and interpolated linearly. The handheld kind (or a handheld block on any shot) adds
//! seeded noise: the same seed always gives the same shake.

use glam::{DQuat, DVec3};
use serde::{Deserialize, Serialize};

use crate::noise;
use crate::pose::{self, Pose};

/// Samples per segment of the arc-length table.
const TABLE_STEPS: usize = 128;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Interp {
    Linear,
    #[default]
    CatmullRom,
    Bezier,
    Orbit,
    Dolly,
    Crane,
    Locked,
    Handheld,
}

impl Interp {
    pub const ALL: [Interp; 8] = [
        Interp::Linear,
        Interp::CatmullRom,
        Interp::Bezier,
        Interp::Orbit,
        Interp::Dolly,
        Interp::Crane,
        Interp::Locked,
        Interp::Handheld,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Interp::Linear => "linear",
            Interp::CatmullRom => "catmull_rom",
            Interp::Bezier => "bezier",
            Interp::Orbit => "orbit",
            Interp::Dolly => "dolly",
            Interp::Crane => "crane",
            Interp::Locked => "locked",
            Interp::Handheld => "handheld",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|i| i.id() == s)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Timing {
    #[default]
    ConstantSpeed,
    Keyframes,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RotInterp {
    #[default]
    Squad,
    Slerp,
}

/// Ease in / out as fractions of the shot (each 0 to 0.5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ease {
    pub ease_in: f64,
    pub ease_out: f64,
}

impl Ease {
    /// Maps a time fraction to a distance fraction (trapezoidal speed: linear ramp up, cruise, ramp down).
    pub fn apply(self, tau: f64) -> f64 {
        let t = if tau.is_finite() { tau.clamp(0.0, 1.0) } else { 0.0 };
        let a = fin(self.ease_in).clamp(0.0, 0.5);
        let b = fin(self.ease_out).clamp(0.0, 0.5);
        let v = 1.0 / (1.0 - (a + b) * 0.5);
        if a > 0.0 && t < a {
            v * t * t / (2.0 * a)
        } else if b > 0.0 && t > 1.0 - b {
            1.0 - v * (1.0 - t) * (1.0 - t) / (2.0 * b)
        } else {
            v * (t - a * 0.5)
        }
    }
}

fn fin(x: f64) -> f64 {
    if x.is_finite() { x } else { 0.0 }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keyframe {
    /// Seconds from the start of the shot.
    pub time: f64,
    pub position: DVec3,
    /// `[pitch, yaw]` in degrees (editor convention).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotation: Option<[f64; 2]>,
    /// Aim at this point from this keyframe (instead of rotation).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub look_at: Option<DVec3>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fov: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roll: Option<f64>,
    /// Focus distance in units (depth of field focus track).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<f64>,
    /// Bezier handles, relative to the position (default: automatic, smooth).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_handle: Option<DVec3>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub out_handle: Option<DVec3>,
}

/// An independent look target: from `time` the camera turns to `point` over `blend` seconds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LookKey {
    pub time: f64,
    pub point: DVec3,
    pub blend: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Orbit {
    pub center: DVec3,
    /// Sweep in degrees (positive turns counter-clockwise seen from above).
    pub degrees: f64,
    /// Default: the first keyframe's horizontal distance to the center.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Default: the first keyframe's angle around the center.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_deg: Option<f64>,
}

impl Default for Orbit {
    fn default() -> Self {
        Self { center: DVec3::ZERO, degrees: 90.0, radius: None, start_deg: None }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Handheld {
    pub seed: u64,
    /// Position shake in units.
    pub amplitude: f64,
    /// Rotation shake in degrees.
    pub angle: f64,
    /// Main shake frequency in Hz.
    pub frequency: f64,
}

impl Default for Handheld {
    fn default() -> Self {
        Self { seed: 1, amplitude: 1.5, angle: 0.6, frequency: 0.7 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Aspect {
    #[default]
    #[serde(rename = "16:9")]
    Wide,
    #[serde(rename = "2.35:1")]
    Scope235,
    #[serde(rename = "2.39:1")]
    Scope239,
    #[serde(rename = "custom")]
    Custom,
}

impl Aspect {
    pub const IDS: [&'static str; 4] = ["16:9", "2.35:1", "2.39:1", "custom"];

    pub fn id(self) -> &'static str {
        match self {
            Aspect::Wide => "16:9",
            Aspect::Scope235 => "2.35:1",
            Aspect::Scope239 => "2.39:1",
            Aspect::Custom => "custom",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        match s {
            "16:9" => Some(Aspect::Wide),
            "2.35:1" => Some(Aspect::Scope235),
            "2.39:1" => Some(Aspect::Scope239),
            "custom" => Some(Aspect::Custom),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lens {
    /// Vertical field of view of the image area, degrees.
    pub fov: f64,
    pub near: f64,
    pub aspect: Aspect,
    /// Width / height when `aspect` is custom.
    pub custom_aspect: f64,
    /// Fixed exposure (tone mapping scale). None: the renderer's fixed default of 1.0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exposure: Option<f64>,
}

impl Default for Lens {
    fn default() -> Self {
        Self { fov: 60.0, near: 4.0, aspect: Aspect::Wide, custom_aspect: 2.0, exposure: None }
    }
}

impl Lens {
    pub fn ratio(&self) -> f64 {
        match self.aspect {
            Aspect::Wide => 16.0 / 9.0,
            Aspect::Scope235 => 2.35,
            Aspect::Scope239 => 2.39,
            Aspect::Custom => {
                if self.custom_aspect.is_finite() {
                    self.custom_aspect.clamp(0.2, 5.0)
                } else {
                    16.0 / 9.0
                }
            }
        }
    }
}

/// The image area `[x, y, w, h]` inside a `w x h` frame for an aspect ratio (letterbox or pillarbox bars
/// around it). Sizes are even so video encoders accept them.
pub fn active_area(w: u32, h: u32, ratio: f64) -> [u32; 4] {
    let frame = f64::from(w) / f64::from(h.max(1));
    if !ratio.is_finite() || (ratio - frame).abs() < 1e-3 {
        return [0, 0, w, h];
    }
    if ratio > frame {
        let ah = (((f64::from(w) / ratio) / 2.0).round() as u32 * 2).clamp(2, h);
        [0, (h - ah) / 2, w, ah]
    } else {
        let aw = (((f64::from(h) * ratio) / 2.0).round() as u32 * 2).clamp(2, w);
        [(w - aw) / 2, 0, aw, h]
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shot {
    pub id: String,
    pub name: String,
    pub interpolation: Interp,
    pub timing: Timing,
    pub rotation_interp: RotInterp,
    pub ease: Ease,
    pub keyframes: Vec<Keyframe>,
    pub look: Vec<LookKey>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub orbit: Option<Orbit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handheld: Option<Handheld>,
    pub lens: Lens,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// Depth of field (stage 8).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dof: Option<crate::dof::DofSettings>,
    /// Motion blur (stage 8).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub motion_blur: Option<crate::motion::MotionBlur>,
    /// Environment keys on the clock (stage 8).
    #[serde(skip_serializing_if = "crate::env::EnvTrack::is_empty")]
    pub env: crate::env::EnvTrack,
    /// The take used in the sequence (a take id).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_take: Option<String>,
    /// The preset the shot was made from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
}

impl Shot {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self { id: id.into(), name: name.into(), ..Self::default() }
    }

    /// Seconds: the last keyframe's time (at least 0).
    pub fn duration(&self) -> f64 {
        self.keyframes.iter().map(|k| fin(k.time)).fold(0.0, f64::max)
    }

    pub fn sort(&mut self) {
        self.keyframes.sort_by(|a, b| a.time.total_cmp(&b.time));
        self.look.sort_by(|a, b| a.time.total_cmp(&b.time));
    }

    /// Problems that stop the shot from rendering.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.keyframes.is_empty() {
            out.push(format!("shot {}: no keyframes", self.id));
        }
        for (i, k) in self.keyframes.iter().enumerate() {
            if !k.time.is_finite() || k.time < 0.0 || !k.position.is_finite() {
                out.push(format!("shot {}: keyframe {i} has a bad time or position", self.id));
            }
        }
        for w in self.keyframes.windows(2) {
            if (w[1].time - w[0].time).abs() < 1e-6 {
                out.push(format!("shot {}: two keyframes at {:.3}s", self.id, w[0].time));
            }
        }
        if self.interpolation == Interp::Orbit && self.orbit.is_none() {
            out.push(format!("shot {}: orbit needs an orbit block (center, degrees)", self.id));
        }
        out
    }

    /// Focus distance at shot time `t`: autofocus on the look target (or the autofocus point), else the focus
    /// track, else the depth of field default. None without depth of field.
    pub fn focus_at(&self, t: f64) -> Option<f64> {
        let dof = self.dof.as_ref().filter(|d| d.enabled)?;
        let s = Sampler::new(self);
        let pose = s.pose(t);
        if dof.autofocus {
            let target = dof.autofocus_point.or_else(|| s.look_point(s.eased(t)));
            if let Some(p) = target {
                // Distance along the view axis (what the depth buffer measures).
                return Some((p - pose.pos).dot(pose.forward().normalize_or(DVec3::X)).max(1.0));
            }
        }
        Some(s.scalar(|k| k.focus, s.eased(t), dof.focus_distance).max(1.0))
    }

    /// The camera at shot time `t` (seconds).
    pub fn sample(&self, t: f64) -> Pose {
        Sampler::new(self).pose(t)
    }

    /// `n` positions along the path, evenly spaced in time (for drawing the path).
    pub fn path_points(&self, n: usize) -> Vec<DVec3> {
        let s = Sampler::new(self);
        let d = self.duration();
        (0..n.max(2)).map(|i| s.pose(d * i as f64 / (n.max(2) - 1) as f64).pos).collect()
    }
}

/// Precomputed curve for one shot (arc-length table and keyframe rotations).
pub struct Sampler<'a> {
    shot: &'a Shot,
    keys: Vec<&'a Keyframe>,
    pts: Vec<DVec3>,
    /// Cumulative length at each table step (`segments * TABLE_STEPS + 1` entries).
    table: Vec<f64>,
    rots: Option<Vec<DQuat>>,
    ctrl: Vec<DQuat>,
}

impl<'a> Sampler<'a> {
    pub fn new(shot: &'a Shot) -> Self {
        let mut keys: Vec<&Keyframe> = shot.keyframes.iter().filter(|k| k.time.is_finite() && k.position.is_finite()).collect();
        keys.sort_by(|a, b| a.time.total_cmp(&b.time));
        let pts: Vec<DVec3> = keys.iter().map(|k| k.position).collect();
        let mut s = Sampler { shot, keys, pts, table: Vec::new(), rots: None, ctrl: Vec::new() };
        let segs = s.segments();
        let mut table = Vec::with_capacity(segs * TABLE_STEPS + 1);
        table.push(0.0);
        let mut last = s.curve(0.0);
        let mut acc = 0.0;
        for k in 1..=segs * TABLE_STEPS {
            let p = s.curve(k as f64 / TABLE_STEPS as f64);
            acc += (p - last).length();
            table.push(acc);
            last = p;
        }
        s.table = table;
        s.build_rotations();
        s
    }

    fn segments(&self) -> usize {
        self.pts.len().saturating_sub(1).max(1)
    }

    pub fn length(&self) -> f64 {
        *self.table.last().unwrap_or(&0.0)
    }

    fn p(&self, i: isize) -> DVec3 {
        let n = self.pts.len() as isize;
        if n == 0 {
            return DVec3::ZERO;
        }
        if i < 0 {
            let a = self.pts[0];
            let b = self.pts[1.min(n as usize - 1)];
            return a * 2.0 - b;
        }
        if i >= n {
            let a = self.pts[n as usize - 1];
            let b = self.pts[(n - 2).max(0) as usize];
            return a * 2.0 - b;
        }
        self.pts[i as usize]
    }

    /// Point on the curve at global parameter `g` (0 to segments).
    fn curve(&self, g: f64) -> DVec3 {
        let n = self.pts.len();
        if n == 0 {
            return DVec3::ZERO;
        }
        if n == 1 {
            return if self.shot.interpolation == Interp::Orbit { self.orbit_point(g) } else { self.pts[0] };
        }
        let segs = n - 1;
        let g = g.clamp(0.0, segs as f64);
        let i = (g.floor() as usize).min(segs - 1);
        let u = g - i as f64;
        let ii = i as isize;
        match self.shot.interpolation {
            Interp::Locked => self.pts[0],
            Interp::Dolly => self.pts[0].lerp(self.pts[n - 1], g / segs as f64),
            Interp::Linear => self.pts[i].lerp(self.pts[i + 1], u),
            Interp::CatmullRom | Interp::Handheld => {
                centripetal(self.p(ii - 1), self.p(ii), self.p(ii + 1), self.p(ii + 2), u)
            }
            Interp::Crane => {
                let c = centripetal(self.p(ii - 1), self.p(ii), self.p(ii + 1), self.p(ii + 2), u);
                let s = u * u * u * (u * (u * 6.0 - 15.0) + 10.0);
                DVec3::new(c.x, c.y, self.pts[i].z + (self.pts[i + 1].z - self.pts[i].z) * s)
            }
            Interp::Bezier => {
                let (a, d) = (self.pts[i], self.pts[i + 1]);
                let ka = self.keys[i];
                let kd = self.keys[i + 1];
                let ta = (self.p(ii + 1) - self.p(ii - 1)) * 0.5 / 3.0;
                let td = (self.p(ii + 2) - self.p(ii)) * 0.5 / 3.0;
                let b = a + ka.out_handle.unwrap_or(ta);
                let c = d + kd.in_handle.unwrap_or(-td);
                let v = 1.0 - u;
                a * (v * v * v) + b * (3.0 * v * v * u) + c * (3.0 * v * u * u) + d * (u * u * u)
            }
            Interp::Orbit => self.orbit_point(g / segs as f64),
        }
    }

    fn orbit_point(&self, f: f64) -> DVec3 {
        let o = self.shot.orbit.clone().unwrap_or_default();
        let first = self.pts.first().copied().unwrap_or(o.center + DVec3::X * 256.0);
        let last = self.pts.last().copied().unwrap_or(first);
        let d = first - o.center;
        let radius = o.radius.filter(|r| r.is_finite() && *r > 0.0).unwrap_or_else(|| d.truncate().length().max(1.0));
        let start = o.start_deg.filter(|a| a.is_finite()).unwrap_or_else(|| d.y.atan2(d.x).to_degrees());
        let a = (start + fin(o.degrees) * f.clamp(0.0, 1.0)).to_radians();
        let z = first.z + (last.z - first.z) * f.clamp(0.0, 1.0);
        DVec3::new(o.center.x + radius * a.cos(), o.center.y + radius * a.sin(), z)
    }

    fn g_at_length(&self, s: f64) -> f64 {
        let t = &self.table;
        if t.len() < 2 {
            return 0.0;
        }
        let total = *t.last().unwrap_or(&0.0);
        if total <= 1e-9 {
            return 0.0;
        }
        let s = s.clamp(0.0, total);
        let k = t.partition_point(|&x| x < s).clamp(1, t.len() - 1);
        let (a, b) = (t[k - 1], t[k]);
        let f = if b - a > 1e-12 { (s - a) / (b - a) } else { 0.0 };
        ((k - 1) as f64 + f) / TABLE_STEPS as f64
    }

    fn span(&self) -> (f64, f64) {
        let t0 = self.keys.first().map_or(0.0, |k| k.time);
        let t1 = self.keys.last().map_or(0.0, |k| k.time);
        (t0, t1)
    }

    pub fn eased(&self, t: f64) -> f64 {
        self.eased_time(t)
    }

    /// Eased keyframe time for shot time `t`.
    fn eased_time(&self, t: f64) -> f64 {
        let (t0, t1) = self.span();
        if t1 - t0 <= 1e-9 {
            return t0;
        }
        let tau = (fin(t) - t0) / (t1 - t0);
        t0 + self.shot.ease.apply(tau) * (t1 - t0)
    }

    fn segment_at(&self, te: f64) -> (usize, f64) {
        let n = self.keys.len();
        if n < 2 {
            return (0, 0.0);
        }
        let i = self.keys.partition_point(|k| k.time <= te).clamp(1, n - 1) - 1;
        let (a, b) = (self.keys[i].time, self.keys[i + 1].time);
        let u = if b - a > 1e-9 { ((te - a) / (b - a)).clamp(0.0, 1.0) } else { 0.0 };
        (i, u)
    }

    fn g_at_time(&self, t: f64) -> f64 {
        let (t0, t1) = self.span();
        if self.keys.len() < 2 || t1 - t0 <= 1e-9 {
            return 0.0;
        }
        let te = self.eased_time(t);
        match self.shot.timing {
            Timing::ConstantSpeed => {
                let f = ((te - t0) / (t1 - t0)).clamp(0.0, 1.0);
                self.g_at_length(f * self.length())
            }
            Timing::Keyframes => {
                let (i, u) = self.segment_at(te);
                let a = self.table[i * TABLE_STEPS];
                let b = self.table[(i + 1) * TABLE_STEPS];
                self.g_at_length(a + (b - a) * u)
            }
        }
    }

    fn tangent(&self, g: f64) -> DVec3 {
        let s = self.g_to_length(g);
        let h = (self.length() * 0.002).max(0.5);
        let a = self.curve(self.g_at_length(s - h));
        let b = self.curve(self.g_at_length(s + h));
        (b - a).normalize_or(DVec3::X)
    }

    fn g_to_length(&self, g: f64) -> f64 {
        let x = (g * TABLE_STEPS as f64).clamp(0.0, (self.table.len() - 1) as f64);
        let k = (x.floor() as usize).min(self.table.len().saturating_sub(2));
        let f = x - k as f64;
        if self.table.len() < 2 {
            return 0.0;
        }
        self.table[k] + (self.table[k + 1] - self.table[k]) * f
    }

    fn scalar(&self, get: impl Fn(&Keyframe) -> Option<f64>, te: f64, default: f64) -> f64 {
        let keyed: Vec<(f64, f64)> =
            self.keys.iter().filter_map(|k| get(k).filter(|v| v.is_finite()).map(|v| (k.time, v))).collect();
        match keyed.len() {
            0 => default,
            1 => keyed[0].1,
            n => {
                if te <= keyed[0].0 {
                    return keyed[0].1;
                }
                if te >= keyed[n - 1].0 {
                    return keyed[n - 1].1;
                }
                let i = keyed.partition_point(|k| k.0 <= te).clamp(1, n - 1) - 1;
                let (a, b) = (keyed[i], keyed[i + 1]);
                let u = if b.0 - a.0 > 1e-9 { (te - a.0) / (b.0 - a.0) } else { 0.0 };
                a.1 + (b.1 - a.1) * u
            }
        }
    }

    fn build_rotations(&mut self) {
        let any = self.keys.iter().any(|k| k.rotation.is_some() || k.look_at.is_some());
        if !any || !self.shot.look.is_empty() {
            return;
        }
        let segs = self.segments() as f64;
        let n = self.keys.len();
        let mut qs: Vec<DQuat> = Vec::with_capacity(n);
        for (i, k) in self.keys.iter().enumerate() {
            let roll = self.scalar(|k| k.roll, k.time, 0.0);
            let q = if let Some([p, y]) = k.rotation {
                pose::from_pyr(p.clamp(-pose::MAX_PITCH, pose::MAX_PITCH), y, roll)
            } else if let Some(t) = k.look_at {
                pose::look_rotation(t - k.position, roll)
            } else {
                let g = if n > 1 { i as f64 * segs / (n - 1) as f64 } else { 0.0 };
                pose::look_rotation(self.tangent(g), roll)
            };
            qs.push(q);
        }
        pose::make_continuous(&mut qs);
        let ctrl = (0..n)
            .map(|i| {
                let prev = qs[i.saturating_sub(1)];
                let next = qs[(i + 1).min(n - 1)];
                pose::squad_control(prev, qs[i], next)
            })
            .collect();
        self.rots = Some(qs);
        self.ctrl = ctrl;
    }

    /// Look-target point at eased time `te`.
    pub fn look_point(&self, te: f64) -> Option<DVec3> {
        let mut look: Vec<&LookKey> = self.shot.look.iter().filter(|l| l.point.is_finite()).collect();
        look.sort_by(|a, b| a.time.total_cmp(&b.time));
        let first = look.first()?;
        let mut p = first.point;
        for l in &look[1..] {
            let w = if l.blend > 1e-6 {
                let x = ((te - l.time) / l.blend).clamp(0.0, 1.0);
                x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
            } else if te >= l.time {
                1.0
            } else {
                0.0
            };
            p = p.lerp(l.point, w);
        }
        Some(p)
    }

    pub fn pose(&self, t: f64) -> Pose {
        let te = self.eased_time(t);
        let g = self.g_at_time(t);
        let mut pos = self.curve(g);
        let roll = self.scalar(|k| k.roll, te, 0.0);
        let fov = self.scalar(|k| k.fov, te, self.shot.lens.fov).clamp(1.0, 170.0);
        let mut rot = if let Some(target) = self.look_point(te) {
            pose::look_rotation(target - pos, roll)
        } else if let Some(qs) = &self.rots {
            let (i, u) = self.segment_at(te);
            if qs.len() < 2 {
                qs[0]
            } else if te <= self.keys[0].time {
                qs[0]
            } else {
                match self.shot.rotation_interp {
                    RotInterp::Slerp => pose::slerp(qs[i], qs[i + 1], u),
                    RotInterp::Squad => pose::squad(qs[i], qs[i + 1], self.ctrl[i], self.ctrl[i + 1], u),
                }
            }
        } else if self.shot.interpolation == Interp::Orbit {
            let c = self.shot.orbit.as_ref().map_or(DVec3::ZERO, |o| o.center);
            pose::look_rotation(c - pos, roll)
        } else if self.pts.len() < 2 || self.shot.interpolation == Interp::Locked {
            pose::from_pyr(0.0, 0.0, roll)
        } else {
            pose::look_rotation(self.tangent(g), roll)
        };
        let hand = match (&self.shot.handheld, self.shot.interpolation) {
            (Some(h), _) => Some(h.clone()),
            (None, Interp::Handheld) => Some(Handheld::default()),
            _ => None,
        };
        if let Some(h) = hand {
            let x = fin(t) * fin(h.frequency).clamp(0.0, 50.0);
            let n = |c: u64| noise::fbm(h.seed, c, x);
            let amp = fin(h.amplitude).clamp(0.0, 1000.0);
            let ang = fin(h.angle).clamp(0.0, 45.0);
            let (left, up, fwd) = (rot * DVec3::Y, rot * DVec3::Z, rot * DVec3::X);
            pos += left * (amp * n(0)) + up * (amp * n(1)) + fwd * (amp * 0.3 * n(2));
            rot = (rot * pose::from_pyr(ang * n(3), ang * n(4), ang * 0.5 * n(5))).normalize();
        }
        Pose { pos, rot, fov }
    }
}

/// Centripetal Catmull-Rom (alpha 0.5, Barry-Goldman) between `p1` and `p2`.
fn centripetal(p0: DVec3, p1: DVec3, p2: DVec3, p3: DVec3, u: f64) -> DVec3 {
    let knot = |a: DVec3, b: DVec3| (a - b).length().sqrt().max(1e-4);
    let t0 = 0.0;
    let t1 = t0 + knot(p0, p1);
    let t2 = t1 + knot(p1, p2);
    let t3 = t2 + knot(p2, p3);
    let t = t1 + (t2 - t1) * u;
    let a1 = p0 * ((t1 - t) / (t1 - t0)) + p1 * ((t - t0) / (t1 - t0));
    let a2 = p1 * ((t2 - t) / (t2 - t1)) + p2 * ((t - t1) / (t2 - t1));
    let a3 = p2 * ((t3 - t) / (t3 - t2)) + p3 * ((t - t2) / (t3 - t2));
    let b1 = a1 * ((t2 - t) / (t2 - t0)) + a2 * ((t - t0) / (t2 - t0));
    let b2 = a2 * ((t3 - t) / (t3 - t1)) + a3 * ((t - t1) / (t3 - t1));
    b1 * ((t2 - t) / (t2 - t1)) + b2 * ((t - t1) / (t2 - t1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kf(time: f64, p: [f64; 3]) -> Keyframe {
        Keyframe { time, position: DVec3::from(p), ..Keyframe::default() }
    }

    fn uneven(interp: Interp) -> Shot {
        Shot {
            interpolation: interp,
            keyframes: vec![
                kf(0.0, [0.0, 0.0, 64.0]),
                kf(1.0, [50.0, 10.0, 64.0]),
                kf(2.0, [600.0, 200.0, 128.0]),
                kf(5.0, [700.0, 900.0, 64.0]),
            ],
            ..Shot::new("s", "s")
        }
    }

    #[test]
    fn constant_speed_along_the_arc() {
        for interp in [Interp::Linear, Interp::CatmullRom, Interp::Bezier, Interp::Crane, Interp::Dolly] {
            let shot = uneven(interp);
            let d = shot.duration();
            let n = 200;
            let pts: Vec<DVec3> = (0..=n).map(|i| shot.sample(d * i as f64 / n as f64).pos).collect();
            let steps: Vec<f64> = pts.windows(2).map(|w| (w[1] - w[0]).length()).collect();
            let mean = steps.iter().sum::<f64>() / steps.len() as f64;
            // A chord across a sharp corner (linear) is shorter than the arc it spans: one per inner key.
            let off = steps.iter().filter(|s| (*s - mean).abs() / mean >= 0.02).count();
            // (Bezier's automatic handles make a tight turn at the short first segment of this path.)
            let allowed = if matches!(interp, Interp::Linear | Interp::Bezier) { 2 } else { 0 };
            assert!(off <= allowed, "{interp:?}: {off} uneven steps (mean {mean})");
            assert!((pts[0] - DVec3::new(0.0, 0.0, 64.0)).length() < 1e-6);
            assert!((pts[n] - DVec3::new(700.0, 900.0, 64.0)).length() < 1e-3, "{interp:?}");
        }
    }

    #[test]
    fn keyframe_timing_hits_each_key_on_time() {
        let mut shot = uneven(Interp::CatmullRom);
        shot.timing = Timing::Keyframes;
        for k in shot.keyframes.clone() {
            assert!((shot.sample(k.time).pos - k.position).length() < 1e-3);
        }
    }

    #[test]
    fn ease_starts_and_ends_slow() {
        let e = Ease { ease_in: 0.25, ease_out: 0.25 };
        assert!(e.apply(0.0).abs() < 1e-12 && (e.apply(1.0) - 1.0).abs() < 1e-12);
        let mut last = 0.0;
        for i in 1..=100 {
            let v = e.apply(i as f64 / 100.0);
            assert!(v >= last);
            last = v;
        }
        assert!(e.apply(0.01) < 0.01 * 0.2);
        let mut shot = uneven(Interp::Linear);
        shot.ease = e;
        let a = (shot.sample(0.05).pos - shot.sample(0.0).pos).length();
        let b = (shot.sample(2.55).pos - shot.sample(2.5).pos).length();
        assert!(a < b * 0.2);
    }

    #[test]
    fn rotations_never_flip() {
        let mut shot = uneven(Interp::CatmullRom);
        let yaws = [170.0, -170.0, 160.0, -150.0];
        for (k, y) in shot.keyframes.iter_mut().zip(yaws) {
            k.rotation = Some([10.0, y]);
        }
        for ri in [RotInterp::Squad, RotInterp::Slerp] {
            shot.rotation_interp = ri;
            let d = shot.duration();
            let n = 1000;
            let qs: Vec<DQuat> = (0..=n).map(|i| shot.sample(d * i as f64 / n as f64).rot).collect();
            let worst = qs.windows(2).map(|w| pose::angle_between(w[0], w[1])).fold(0.0, f64::max);
            assert!(worst < 1.0, "{ri:?}: a step turned {worst} degrees");
            for q in &qs {
                let y = pose::to_pyr(*q)[1];
                assert!(y.abs() > 140.0, "{ri:?}: yaw {y} went the long way round");
            }
            for (k, y) in shot.keyframes.iter().zip(yaws) {
                let got = pose::to_pyr(shot.sample(k.time).rot);
                assert!((got[1] - y).abs() < 1e-6 && (got[0] - 10.0).abs() < 1e-6, "{got:?}");
            }
        }
    }

    #[test]
    fn handheld_is_deterministic_and_seeded() {
        let mut shot = uneven(Interp::Handheld);
        let a: Vec<Pose> = (0..100).map(|i| shot.sample(i as f64 * 0.05)).collect();
        let b: Vec<Pose> = (0..100).map(|i| shot.sample(i as f64 * 0.05)).collect();
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.pos.to_array().map(f64::to_bits), y.pos.to_array().map(f64::to_bits));
            assert_eq!(x.rot.to_array().map(f64::to_bits), y.rot.to_array().map(f64::to_bits));
        }
        let plain = { let mut s = shot.clone(); s.interpolation = Interp::CatmullRom; s };
        let off = (shot.sample(1.3).pos - plain.sample(1.3).pos).length();
        assert!(off > 0.0 && off < 4.0, "{off}");
        shot.handheld = Some(Handheld { seed: 99, ..Handheld::default() });
        assert_ne!(shot.sample(1.3).pos, a[26].pos);
    }

    #[test]
    fn look_target_blends_independently_of_the_path() {
        let mut shot = uneven(Interp::Linear);
        let a = DVec3::new(0.0, 2000.0, 0.0);
        let b = DVec3::new(2000.0, 0.0, 500.0);
        shot.look = vec![LookKey { time: 0.0, point: a, blend: 0.0 }, LookKey { time: 2.0, point: b, blend: 1.0 }];
        let p = shot.sample(1.0);
        assert!(p.forward().dot((a - p.pos).normalize()) > 0.999);
        let p = shot.sample(3.5);
        assert!(p.forward().dot((b - p.pos).normalize()) > 0.999);
        let mid = shot.sample(2.5);
        let fa = mid.forward().dot((a - mid.pos).normalize());
        let fb = mid.forward().dot((b - mid.pos).normalize());
        assert!(fa < 0.999 && fb < 0.999);
    }

    #[test]
    fn orbit_keeps_radius_and_looks_at_center() {
        let shot = Shot {
            interpolation: Interp::Orbit,
            keyframes: vec![kf(0.0, [512.0, 0.0, 100.0]), kf(4.0, [512.0, 0.0, 100.0])],
            orbit: Some(Orbit { center: DVec3::new(0.0, 0.0, 100.0), degrees: 180.0, ..Orbit::default() }),
            ..Shot::new("o", "o")
        };
        let p = shot.sample(4.0);
        assert!((p.pos - DVec3::new(-512.0, 0.0, 100.0)).length() < 0.5, "{:?}", p.pos);
        for i in 0..=8 {
            let p = shot.sample(i as f64 * 0.5);
            assert!(((p.pos.truncate()).length() - 512.0).abs() < 0.5);
            assert!(p.forward().dot((DVec3::new(0.0, 0.0, 100.0) - p.pos).normalize()) > 0.999);
        }
    }

    #[test]
    fn fov_roll_and_letterbox() {
        let mut shot = uneven(Interp::Linear);
        shot.keyframes[0].fov = Some(40.0);
        shot.keyframes[3].fov = Some(80.0);
        shot.keyframes[3].roll = Some(10.0);
        assert!((shot.sample(0.0).fov - 40.0).abs() < 1e-9 && (shot.sample(5.0).fov - 80.0).abs() < 1e-9);
        assert!((shot.sample(5.0).angles()[2] - 10.0).abs() < 1e-6);
        assert_eq!(active_area(1280, 720, 16.0 / 9.0), [0, 0, 1280, 720]);
        assert_eq!(active_area(1280, 720, 2.39), [0, 92, 1280, 536]);
        assert_eq!(active_area(1280, 720, 1.0), [280, 0, 720, 720]);
    }

    #[test]
    fn locked_and_single_key() {
        let mut shot = uneven(Interp::Locked);
        shot.keyframes[0].rotation = Some([5.0, 30.0]);
        shot.keyframes[3].rotation = Some([5.0, 30.0]);
        assert_eq!(shot.sample(3.0).pos, DVec3::new(0.0, 0.0, 64.0));
        let one = Shot { keyframes: vec![kf(0.0, [1.0, 2.0, 3.0])], ..Shot::new("a", "a") };
        assert_eq!(one.sample(10.0).pos, DVec3::new(1.0, 2.0, 3.0));
        assert!(one.problems().is_empty());
    }
}
