//! The deform block of a prop: parameters, keyvalue text, hash, GPU packing.

use glam::DVec3;

/// Keyvalue holding the deform block (`v1 axis=y bend_axis=+x ...`).
pub const KEY: &str = "cseet_deform";
/// Keyvalue holding the original (undeformed) model path.
pub const KEY_MODEL: &str = "cseet_deform_model";
/// Keyvalue holding the hash of the baked model the prop currently uses ("" or absent: not baked).
pub const KEY_BAKED: &str = "cseet_deform_baked";
/// Folder of baked models under models/.
pub const BAKE_FOLDER: &str = "cseet_deform";

pub const DEFAULT_TOLERANCE: f64 = 7.5;
pub const DEFAULT_SAGITTA: f64 = 0.25;
/// Largest twist, degrees (four full turns).
pub const MAX_TWIST: f64 = 1440.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Axis {
    X,
    #[default]
    Y,
    Z,
}

impl Axis {
    pub const ALL: [Axis; 3] = [Axis::X, Axis::Y, Axis::Z];

    pub fn index(self) -> usize {
        match self {
            Axis::X => 0,
            Axis::Y => 1,
            Axis::Z => 2,
        }
    }

    pub fn from_index(i: usize) -> Option<Self> {
        Self::ALL.get(i).copied()
    }

    pub fn name(self) -> &'static str {
        ["x", "y", "z"][self.index()]
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "x" => Some(Axis::X),
            "y" => Some(Axis::Y),
            "z" => Some(Axis::Z),
            _ => None,
        }
    }

    pub fn unit(self) -> DVec3 {
        let mut v = DVec3::ZERO;
        v[self.index()] = 1.0;
        v
    }
}

/// One deform, in the model's local space. Order: per-axis scale, then taper, then twist, then bend.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeformParams {
    /// Deform axis (the length of the prop).
    pub axis: Axis,
    /// Axis the bend turns toward (never `axis`).
    pub bend_axis: Axis,
    /// Bend toward the negative side of `bend_axis`.
    pub bend_negative: bool,
    /// Origin of the deform frame (scale and taper pivot; the bend's neutral line runs through it).
    pub center: DVec3,
    /// Limits along `axis`, relative to `center`, in model units (before scale). lo < hi.
    pub lo: f64,
    pub hi: f64,
    /// Per model axis scale (x, y, z), each 0.01..100.
    pub scale: DVec3,
    /// Cross-section scale change over [lo, hi]: 1 + taper * u, u = 0 at lo .. 1 at hi. -0.99..10.
    pub taper: f64,
    /// Total bend angle over [lo, hi], degrees (-360..360).
    pub bend: f64,
    /// Total twist about the deform axis over [lo, hi], degrees (-1440..1440), right-handed about +axis.
    /// Before lo nothing turns; beyond hi the rest turns rigidly by the whole angle.
    pub twist: f64,
    /// Also cut along the widest cross-section axis when twisting (wide, flat faces stay planar).
    pub cross_cuts: bool,
    /// The twist turns about the line along the axis through `center + twist_pivot` (model units;
    /// the part along the axis is ignored). Default: the middle of the model's cross section, so a
    /// prop whose `center` sits at its bottom still twists about its own middle.
    pub twist_pivot: DVec3,
    /// Most degrees per bend segment (cut count), 0.5..90.
    pub tolerance: f64,
    /// Most chord error (sagitta) at the outer radius, units; 0 = off.
    pub sagitta: f64,
}

impl Default for DeformParams {
    fn default() -> Self {
        Self {
            axis: Axis::Y,
            bend_axis: Axis::X,
            bend_negative: false,
            center: DVec3::ZERO,
            lo: -1.0,
            hi: 1.0,
            scale: DVec3::ONE,
            taper: 0.0,
            bend: 0.0,
            twist: 0.0,
            cross_cuts: false,
            twist_pivot: DVec3::ZERO,
            tolerance: DEFAULT_TOLERANCE,
            sagitta: DEFAULT_SAGITTA,
        }
    }
}

fn finite_or(x: f64, d: f64) -> f64 {
    if x.is_finite() { x } else { d }
}

impl DeformParams {
    /// Neutral parameters for a model with these local bounds: axis along the longest side, bend
    /// toward the thinnest other side, limits over the whole length, pivot at the bounds center
    /// (on Z at the bottom, so scaling Z keeps the prop on the ground, unless the bend is along Z:
    /// the neutral line of a bend always runs through the middle of the model).
    pub fn for_bounds(min: DVec3, max: DVec3) -> Self {
        let size = (max - min).abs();
        let mut order = [0usize, 1, 2];
        order.sort_by(|&a, &b| size[b].total_cmp(&size[a]));
        let axis = order[0];
        let bend = order[2];
        let mut center = (min + max) * 0.5;
        center.z = min.z;
        let lo = min[axis] - center[axis];
        let hi = max[axis] - center[axis];
        let (lo, hi) = if hi - lo > 1e-6 { (lo, hi) } else { (-1.0, 1.0) };
        let mut p = Self {
            axis: Axis::from_index(axis).unwrap_or_default(),
            bend_axis: Axis::from_index(bend).unwrap_or(Axis::X),
            center,
            lo,
            hi,
            ..Self::default()
        };
        p.twist_pivot = p.middle_pivot(min, max);
        p.center_on_bend_axis(min, max);
        p
    }

    /// Puts the bend's neutral line through the middle of the model along the bend axis (it runs
    /// through `center`): the bend then turns about a line inside the model, not about its bottom
    /// face (a plank lying flat and bent up or down). Only `center` along the bend axis moves; the
    /// limits are along the deform axis and the twist pivot is kept where it was in the model.
    pub fn center_on_bend_axis(&mut self, min: DVec3, max: DVec3) {
        let b = self.bend_axis.index();
        if b == self.axis.index() || !(min[b].is_finite() && max[b].is_finite()) {
            return;
        }
        let mid = (min[b] + max[b]) * 0.5;
        let d = mid - self.center[b];
        self.center[b] = mid;
        if self.twist_pivot != DVec3::ZERO {
            self.twist_pivot[b] -= d;
        }
    }

    /// Offset from `center` to the middle of the cross section of bounds (min, max), across the axis.
    pub fn middle_pivot(&self, min: DVec3, max: DVec3) -> DVec3 {
        let mut o = (min + max) * 0.5 - self.center;
        o[self.axis.index()] = 0.0;
        o
    }

    /// Sets the twist pivot to the middle of the cross section when it is not set yet (a deform
    /// stored before it had a twist).
    pub fn ensure_twist_pivot(&mut self, min: DVec3, max: DVec3) {
        if self.twist_pivot == DVec3::ZERO {
            self.twist_pivot = self.middle_pivot(min, max);
        }
    }

    /// Limits from fractions of the model's extent along the axis (0 = min end, 1 = max end).
    pub fn set_range_fraction(&mut self, min: DVec3, max: DVec3, from: f64, to: f64) {
        let a = self.axis.index();
        let (f0, f1) = (from.min(to).clamp(0.0, 1.0), from.max(to).clamp(0.0, 1.0));
        let len = max[a] - min[a];
        self.lo = min[a] + len * f0 - self.center[a];
        self.hi = min[a] + len * f1 - self.center[a];
    }

    /// Valid copy: finite values in range, bend axis different from the axis, lo < hi.
    pub fn clamped(self) -> Self {
        let mut p = self;
        if p.bend_axis == p.axis {
            p.bend_axis = Axis::from_index((p.axis.index() + 1) % 3).unwrap_or(Axis::X);
        }
        p.center = DVec3::new(finite_or(p.center.x, 0.0), finite_or(p.center.y, 0.0), finite_or(p.center.z, 0.0));
        p.scale = DVec3::new(
            finite_or(p.scale.x, 1.0).clamp(0.01, 100.0),
            finite_or(p.scale.y, 1.0).clamp(0.01, 100.0),
            finite_or(p.scale.z, 1.0).clamp(0.01, 100.0),
        );
        p.lo = finite_or(p.lo, -1.0);
        p.hi = finite_or(p.hi, 1.0);
        if p.hi < p.lo {
            std::mem::swap(&mut p.lo, &mut p.hi);
        }
        if p.hi - p.lo < 0.01 {
            p.hi = p.lo + 0.01;
        }
        p.taper = finite_or(p.taper, 0.0).clamp(-0.99, 10.0);
        p.bend = finite_or(p.bend, 0.0).clamp(-360.0, 360.0);
        p.twist = finite_or(p.twist, 0.0).clamp(-MAX_TWIST, MAX_TWIST);
        p.twist_pivot = DVec3::new(finite_or(p.twist_pivot.x, 0.0), finite_or(p.twist_pivot.y, 0.0), finite_or(p.twist_pivot.z, 0.0));
        p.twist_pivot[p.axis.index()] = 0.0;
        p.tolerance = finite_or(p.tolerance, DEFAULT_TOLERANCE).clamp(0.5, 90.0);
        p.sagitta = finite_or(p.sagitta, DEFAULT_SAGITTA).clamp(0.0, 1000.0);
        p
    }

    pub fn has_bend(&self) -> bool {
        self.bend.abs() > 1e-4
    }

    pub fn has_twist(&self) -> bool {
        self.twist.abs() > 1e-4
    }

    /// True when the deform changes nothing.
    pub fn is_identity(&self) -> bool {
        !self.has_bend() && !self.has_twist() && self.taper.abs() < 1e-9 && (self.scale - DVec3::ONE).abs().max_element() < 1e-9
    }

    /// Frame: (a, b, c) model axis indices and the sign of b (bend toward -b when negative).
    pub fn frame(&self) -> (usize, usize, usize, f64) {
        let a = self.axis.index();
        let b = if self.bend_axis == self.axis { (a + 1) % 3 } else { self.bend_axis.index() };
        let c = 3 - a - b;
        (a, b, c, if self.bend_negative { -1.0 } else { 1.0 })
    }

    /// +1 when the frame (a, sign * b, c) is right-handed in model space, else -1. A twist turns
    /// right-handed about +axis in model space whatever the frame.
    pub fn frame_handedness(&self) -> f64 {
        let (a, b, _, sign) = self.frame();
        let even = (b + 3 - a) % 3 == 1;
        if even { sign } else { -sign }
    }

    /// Keyvalue text. Numbers are written with enough digits to round-trip exactly. Twist and cross
    /// cuts are written only when used, so the text (and bake hash) of older deforms does not change.
    pub fn to_kv(&self) -> String {
        let p = self.clamped();
        let v = |x: DVec3| format!("{},{},{}", num(x.x), num(x.y), num(x.z));
        let mut extra = String::new();
        if p.has_twist() {
            extra.push_str(&format!(" twist={}", num(p.twist)));
            if p.twist_pivot != DVec3::ZERO {
                extra.push_str(&format!(" tpiv={}", v(p.twist_pivot)));
            }
        }
        if p.cross_cuts {
            extra.push_str(" xcut=1");
        }
        let base = format!(
            "v1 axis={} bend_axis={}{} center={} lo={} hi={} scale={} taper={} bend={} tol={} sag={}",
            p.axis.name(),
            if p.bend_negative { "-" } else { "+" },
            p.bend_axis.name(),
            v(p.center),
            num(p.lo),
            num(p.hi),
            v(p.scale),
            num(p.taper),
            num(p.bend),
            num(p.tolerance),
            num(p.sagitta)
        );
        base + &extra
    }

    /// Parses [`Self::to_kv`] text. Unknown words are ignored; missing ones keep their default.
    pub fn from_kv(text: &str) -> Option<Self> {
        let mut words = text.split_whitespace();
        if words.next()? != "v1" {
            return None;
        }
        let mut p = Self::default();
        let vec = |s: &str| -> Option<DVec3> {
            let c: Vec<f64> = s.split(',').map(|x| x.trim().parse::<f64>()).collect::<Result<_, _>>().ok()?;
            (c.len() == 3).then(|| DVec3::new(c[0], c[1], c[2]))
        };
        for w in words {
            let Some((k, v)) = w.split_once('=') else { continue };
            match k {
                "axis" => p.axis = Axis::parse(v)?,
                "bend_axis" => {
                    let (neg, name) = match v.as_bytes().first() {
                        Some(b'-') => (true, &v[1..]),
                        Some(b'+') => (false, &v[1..]),
                        _ => (false, v),
                    };
                    p.bend_negative = neg;
                    p.bend_axis = Axis::parse(name)?;
                }
                "center" => p.center = vec(v)?,
                "scale" => p.scale = vec(v)?,
                "lo" => p.lo = v.parse().ok()?,
                "hi" => p.hi = v.parse().ok()?,
                "taper" => p.taper = v.parse().ok()?,
                "bend" => p.bend = v.parse().ok()?,
                "twist" => p.twist = v.parse().ok()?,
                "xcut" => p.cross_cuts = v.trim() == "1",
                "tpiv" => p.twist_pivot = vec(v)?,
                "tol" => p.tolerance = v.parse().ok()?,
                "sag" => p.sagitta = v.parse().ok()?,
                _ => {}
            }
        }
        Some(p.clamped())
    }

    /// Stable 64-bit hash of the original model and the deform (FNV-1a over the keyvalue text).
    pub fn bake_hash(&self, model: &str) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let model = model.trim().replace('\\', "/").to_ascii_lowercase();
        for b in model.bytes().chain([0u8]).chain(self.to_kv().into_bytes()) {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
        h
    }

    /// Path under models/ (no extension) of the baked model: cseet_deform/<orig>_<hash>.
    pub fn baked_model(&self, model: &str) -> String {
        let clean = model.trim().replace('\\', "/").to_ascii_lowercase();
        let clean = clean.trim_start_matches("models/").trim_end_matches(".mdl");
        let stem: String = clean
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '/' { c } else { '_' })
            .collect();
        let stem = stem.trim_matches('/');
        format!("{BAKE_FOLDER}/{stem}_{:08x}", self.bake_hash(model) as u32 ^ (self.bake_hash(model) >> 32) as u32)
    }

    /// GPU block (4 x vec4): d3 = twist pivot in frame order (b, c) + 0, 0; d0 = (flags bits, lo, hi, bend radians), d1 = scale in frame order + taper,
    /// d2 = center + twist radians (signed for the frame's handedness). flags: bit 0 on, bits 1-2 axis, bits 3-4 bend axis, bit 5 bend negative.
    pub fn gpu(&self) -> [[f32; 4]; 4] {
        let p = self.clamped();
        let (a, b, c, sign) = p.frame();
        // Bit 30 keeps the word a normal float (no denormal flush on any GPU path); the shader masks it.
        let flags: u32 = 0x4000_0000 | 1 | ((a as u32) << 1) | ((b as u32) << 3) | (u32::from(p.bend_negative) << 5);
        [
            [f32::from_bits(flags), p.lo as f32, p.hi as f32, p.bend.to_radians() as f32],
            [p.scale[a] as f32, p.scale[b] as f32, p.scale[c] as f32, p.taper as f32],
            [p.center.x as f32, p.center.y as f32, p.center.z as f32, (p.twist.to_radians() * p.frame_handedness()) as f32],
            [(p.twist_pivot[b] * sign) as f32, p.twist_pivot[c] as f32, 0.0, 0.0],
        ]
    }
}

fn num(x: f64) -> String {
    if x == x.trunc() && x.abs() < 1e15 { format!("{}", x as i64) } else { format!("{x}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyvalue_round_trips_exactly() {
        let p = DeformParams {
            axis: Axis::Z,
            bend_axis: Axis::Y,
            bend_negative: true,
            center: DVec3::new(1.5, -2.25, 0.1),
            lo: -10.125,
            hi: 33.3,
            scale: DVec3::new(1.0, 2.5, 0.75),
            taper: -0.4,
            bend: 90.0,
            twist: -135.5,
            cross_cuts: true,
            twist_pivot: DVec3::new(0.75, 0.5, 0.0),
            tolerance: 7.5,
            sagitta: 0.25,
        };
        let back = DeformParams::from_kv(&p.to_kv()).unwrap();
        assert_eq!(back, p);
        assert_eq!(back.bake_hash("models/a.mdl"), p.bake_hash("MODELS\\A.mdl"));
        // Without twist the text is the one of earlier versions (bake hashes of older props hold).
        let old = DeformParams { twist: 0.0, cross_cuts: false, twist_pivot: DVec3::ZERO, ..p };
        assert!(!old.to_kv().contains("twist") && !old.to_kv().contains("xcut"));
        assert!(p.baked_model("models/props_c17/fence01a.mdl").starts_with("cseet_deform/props_c17/fence01a_"));
    }

    #[test]
    fn bounds_pick_long_axis_and_thin_bend_axis() {
        let p = DeformParams::for_bounds(DVec3::new(-2.0, -60.0, 0.0), DVec3::new(2.0, 60.0, 100.0));
        assert_eq!(p.axis, Axis::Y);
        assert_eq!(p.bend_axis, Axis::X);
        assert_eq!((p.lo, p.hi), (-60.0, 60.0));
        assert!(p.is_identity());
        // Center at the bottom; the twist pivot goes back up to the middle of the cross section.
        assert_eq!(p.center, DVec3::new(0.0, 0.0, 0.0));
        assert_eq!(p.twist_pivot, DVec3::new(0.0, 0.0, 50.0));
    }

    #[test]
    fn clamping_fixes_bad_input() {
        let p = DeformParams { axis: Axis::X, bend_axis: Axis::X, lo: 5.0, hi: -5.0, scale: DVec3::new(0.0, f64::NAN, 1e9), ..Default::default() }.clamped();
        assert_ne!(p.axis, p.bend_axis);
        assert!(p.lo < p.hi);
        assert_eq!(p.scale, DVec3::new(0.01, 1.0, 100.0));
    }
}
