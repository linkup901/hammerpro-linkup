//! CSEET: repeat a model along the axes of a scale drag instead of stretching it (the Source 2 Hammer
//! "extend" of any prop). The step along an axis is the model's own length along its matching local axis
//! (render bounds times modelscale, or the tiling length of the mesh when its end faces match), plus an
//! optional gap (negative: overlap). The copies are real entities linked to the source by editor keys
//! (`hammerpro_repeat` on the source, `hammerpro_repeat_of` on the copies), grouped with it and put in the
//! visgroup "Repeated: <model>", so dragging the group again re-flows them.

use std::collections::HashMap;

use glam::{DMat3, DVec3};

pub mod apply;
#[cfg(test)]
mod tests;

pub const REPEAT_KEY: &str = "hammerpro_repeat";
pub const REPEAT_DATA: &str = "hammerpro_repeat_data";
pub const REPEAT_OF: &str = "hammerpro_repeat_of";
pub const UNDO_REPEAT: &str = "Repeat model";
pub const VISGROUP_PREFIX: &str = "Repeated: ";
pub const MAX_GAP: f64 = 4096.0;
pub const MAX_JITTER: f64 = 45.0;
pub const MAX_PER_AXIS: i32 = 1024;
pub const MAX_COPIES: usize = 4096;
pub const MIN_STEP: f64 = 0.5;
/// The hold key that inverts "Repeat instead of scale" during a drag of the 2D scale handles.
pub const HOLD_KEY_LABEL: &str = "A";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkinMode {
    #[default]
    Same,
    Cycle,
    Random,
}

impl SkinMode {
    pub const ALL: [SkinMode; 3] = [SkinMode::Same, SkinMode::Cycle, SkinMode::Random];

    pub fn id(self) -> &'static str {
        match self {
            SkinMode::Same => "same",
            SkinMode::Cycle => "cycle",
            SkinMode::Random => "random",
        }
    }

    pub fn from_id(s: &str) -> Option<SkinMode> {
        let s = s.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|m| m.id() == s || (s == "off" && *m == SkinMode::Same))
    }

    pub fn label_key(self) -> &'static str {
        match self {
            SkinMode::Same => "seltool.repeat.skins.same",
            SkinMode::Cycle => "seltool.repeat.skins.cycle",
            SkinMode::Random => "seltool.repeat.skins.random",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RepeatOptions {
    /// Added to the step (negative: overlap).
    pub gap: f64,
    pub skins: SkinMode,
    /// Turn about half of the copies by 180 degrees of yaw, about their center.
    pub flip: bool,
    /// Largest random yaw change in degrees (0: off).
    pub jitter_deg: f64,
    /// Copy every keyvalue of the source (else only model, modelscale, skin and solid).
    pub keep_keyvalues: bool,
    /// After the repeat, merge the pieces into one model with Combine props.
    pub merge: bool,
    pub seed: u64,
    /// Keep level: the X and Y steps go along the model axis flattened onto the world XY plane (its Z part
    /// removed), one horizontal footprint apart, so a pitched or rolled model repeats at the same height
    /// instead of climbing or sinking. Off: along the model's own rotated axis.
    pub keep_level: bool,
}

impl Default for RepeatOptions {
    fn default() -> Self {
        Self { gap: 0.0, skins: SkinMode::Same, flip: false, jitter_deg: 0.0, keep_keyvalues: true, merge: false, seed: 1, keep_level: false }
    }
}

impl RepeatOptions {
    pub fn clamped(mut self) -> Self {
        self.gap = if self.gap.is_finite() { self.gap.clamp(-MAX_GAP, MAX_GAP) } else { 0.0 };
        self.jitter_deg = if self.jitter_deg.is_finite() { self.jitter_deg.clamp(0.0, MAX_JITTER) } else { 0.0 };
        self
    }
}

/// Copies from `lo` to `hi` steps along one world axis; 0 is the source, so lo <= 0 <= hi.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AxisRange {
    pub lo: i32,
    pub hi: i32,
}

impl AxisRange {
    pub fn new(a: i32, b: i32) -> Self {
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        Self { lo: lo.clamp(-MAX_PER_AXIS, 0), hi: hi.clamp(0, MAX_PER_AXIS) }
    }

    /// Pieces along the axis, the source included.
    pub fn count(self) -> usize {
        (self.hi - self.lo + 1).max(1) as usize
    }

    /// `count` pieces (the source included), toward negative world coordinates when count is negative.
    pub fn from_count(count: i32) -> Self {
        match count {
            c if c >= 1 => Self::new(0, c - 1),
            c if c <= -1 => Self::new(c + 1, 0),
            _ => Self::default(),
        }
    }
}

pub fn total_count(r: &[AxisRange; 3]) -> usize {
    r.iter().map(|a| a.count()).product()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RepeatMeta {
    pub ranges: [AxisRange; 3],
    pub options: RepeatOptions,
}

impl RepeatMeta {
    pub fn encode(&self) -> String {
        let r = &self.ranges;
        let o = &self.options;
        format!(
            "1;{},{};{},{};{},{};{};{};{};{};{};{};{};{}",
            r[0].lo,
            r[0].hi,
            r[1].lo,
            r[1].hi,
            r[2].lo,
            r[2].hi,
            o.gap,
            o.skins.id(),
            u8::from(o.flip),
            o.jitter_deg,
            u8::from(o.keep_keyvalues),
            u8::from(o.merge),
            o.seed,
            u8::from(o.keep_level)
        )
    }

    pub fn decode(s: &str) -> Option<RepeatMeta> {
        let p: Vec<&str> = s.trim().split(';').collect();
        if !(p.len() == 11 || p.len() == 12) || p[0] != "1" {
            return None;
        }
        let range = |t: &str| -> Option<AxisRange> {
            let (a, b) = t.split_once(',')?;
            Some(AxisRange::new(a.trim().parse().ok()?, b.trim().parse().ok()?))
        };
        let flag = |t: &str| t.trim() == "1";
        let options = RepeatOptions {
            gap: p[4].parse().ok()?,
            skins: SkinMode::from_id(p[5])?,
            flip: flag(p[6]),
            jitter_deg: p[7].parse().ok()?,
            keep_keyvalues: flag(p[8]),
            merge: flag(p[9]),
            seed: p[10].parse().ok()?,
            keep_level: p.get(11).is_some_and(|t| flag(t)),
        }
        .clamped();
        Some(RepeatMeta { ranges: [range(p[1])?, range(p[2])?, range(p[3])?], options })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepSource {
    Bounds,
    Mesh,
}

impl StepSource {
    pub fn id(self) -> &'static str {
        match self {
            StepSource::Bounds => "bounds",
            StepSource::Mesh => "mesh",
        }
    }
}

/// The source prop: where it is, how it is turned and scaled, and its model bounds in model space.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelFrame {
    pub origin: DVec3,
    pub angles: DVec3,
    pub scale: f64,
    pub min: DVec3,
    pub max: DVec3,
    /// Tiling length of the mesh along each local axis, when its end faces match.
    pub tiling: [Option<f64>; 3],
}

impl ModelFrame {
    pub fn rot(&self) -> DMat3 {
        hp_geom::angle_matrix(self.angles)
    }
}

/// How one world axis of the drag maps onto the model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisStep {
    pub world: usize,
    /// Local model axis repeated for this world axis.
    pub local: usize,
    /// That local axis in the world, signed toward the positive world axis.
    pub dir: DVec3,
    /// Model length along the local axis (modelscale applied).
    pub length: f64,
    /// Length plus the gap: the distance between two copies.
    pub step: f64,
    /// How far one step moves along the world axis (the handle).
    pub proj: f64,
    pub source: StepSource,
}

/// Maps each world axis to a distinct local axis of the model (the most aligned first) and its step.
pub fn axis_steps(frame: &ModelFrame, gap: f64) -> [AxisStep; 3] {
    let rot = frame.rot();
    let cols = [rot.x_axis, rot.y_axis, rot.z_axis];
    let best = |w: usize| (0..3).map(|k| cols[k][w].abs()).fold(0.0, f64::max);
    let mut order = [0usize, 1, 2];
    order.sort_by(|a, b| best(*b).total_cmp(&best(*a)));
    let mut used = [false; 3];
    let mut out = [AxisStep {
        world: 0,
        local: 0,
        dir: DVec3::X,
        length: 0.0,
        step: MIN_STEP,
        proj: MIN_STEP,
        source: StepSource::Bounds,
    }; 3];
    let scale = if frame.scale.is_finite() && frame.scale > 0.0 { frame.scale } else { 1.0 };
    for w in order {
        let k = (0..3).filter(|k| !used[*k]).max_by(|a, b| cols[*a][w].abs().total_cmp(&cols[*b][w].abs())).unwrap_or(0);
        used[k] = true;
        let dot = cols[k][w];
        let dir = if dot < 0.0 { -cols[k] } else { cols[k] };
        let size = (frame.max[k] - frame.min[k]).max(0.0);
        let (len, source) = match frame.tiling[k] {
            Some(t) if t > MIN_STEP && t <= size + 1e-6 => (t, StepSource::Mesh),
            _ => (size, StepSource::Bounds),
        };
        let length = len * scale;
        let step = (length + gap).max(MIN_STEP);
        out[w] = AxisStep { world: w, local: k, dir, length, step, proj: step * dot.abs(), source };
    }
    out
}

/// Below this horizontal length (of a unit axis) Keep level falls back to the model's own axis.
pub const LEVEL_MIN_HORIZONTAL: f64 = 0.2;

/// The steps for these options: `axis_steps`, then with `keep_level` the X and Y steps flattened onto the
/// world XY plane. A flattened step is the model's horizontal footprint along the flat direction (its
/// turned bounds projected on it, times modelscale) plus the gap, so neighbours touch without overlapping;
/// the copies keep the source's angles and height. An axis already level (a yaw-only prop) is unchanged, so
/// both modes agree there; a near-vertical axis (horizontal length under 0.2) keeps its own axis. The Z
/// step is never flattened.
pub fn steps_for(frame: &ModelFrame, opts: &RepeatOptions) -> [AxisStep; 3] {
    let mut out = axis_steps(frame, opts.gap);
    if !opts.keep_level {
        return out;
    }
    let rot = frame.rot();
    let cols = [rot.x_axis, rot.y_axis, rot.z_axis];
    let scale = if frame.scale.is_finite() && frame.scale > 0.0 { frame.scale } else { 1.0 };
    let size = (frame.max - frame.min).max(DVec3::ZERO) * scale;
    for s in out.iter_mut().take(2) {
        let Some(dir) = level_dir(s.dir, s.world) else { continue };
        let footprint: f64 = (0..3).map(|k| cols[k].dot(dir).abs() * size[k]).sum();
        let step = (footprint + opts.gap).max(MIN_STEP);
        *s = AxisStep { dir, length: footprint, step, proj: step * dir[s.world].abs(), source: StepSource::Bounds, ..*s };
    }
    out
}

/// The step direction flattened onto the world XY plane and renormalized, signed toward the positive
/// `world` axis. None when it is already level (nothing to change) or near-vertical (horizontal length under
/// [`LEVEL_MIN_HORIZONTAL`]): then the model's own axis is kept.
pub fn level_dir(dir: DVec3, world: usize) -> Option<DVec3> {
    if dir.z.abs() < 1e-9 || world > 2 {
        return None;
    }
    let flat = DVec3::new(dir.x, dir.y, 0.0);
    let h = flat.length();
    if !h.is_finite() || h < LEVEL_MIN_HORIZONTAL {
        return None;
    }
    let d = flat / h;
    Some(if d[world] < 0.0 { -d } else { d })
}

/// New ranges after the selection box went from `old` to `new` (min, max): each side moved by a whole
/// number of world steps adds or removes copies on that side. Axes that did not move keep their range.
pub fn ranges_after_drag(
    current: [AxisRange; 3],
    steps: &[AxisStep; 3],
    old: (DVec3, DVec3),
    new: (DVec3, DVec3),
) -> [AxisRange; 3] {
    let mut out = current;
    for w in 0..3 {
        let p = steps[w].proj;
        let dmin = new.0[w] - old.0[w];
        let dmax = new.1[w] - old.1[w];
        if p < 1e-6 || !dmin.is_finite() || !dmax.is_finite() || (dmin.abs() < 1e-9 && dmax.abs() < 1e-9) {
            continue;
        }
        let lim = f64::from(MAX_PER_AXIS) * 2.0;
        let steps_of = |d: f64| (d / p).round().clamp(-lim, lim) as i32;
        out[w] = AxisRange::new(current[w].lo + steps_of(dmin), current[w].hi + steps_of(dmax));
    }
    out
}

/// One copy to create.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub index: [i32; 3],
    pub origin: DVec3,
    pub angles: DVec3,
    pub skin: Option<u32>,
}

fn mix(seed: u64, idx: [i32; 3]) -> u64 {
    let mut z = seed
        ^ (idx[0] as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (idx[1] as i64 as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ (idx[2] as i64 as u64).wrapping_mul(0x1656_67B1_9E37_79F9);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn round3(v: DVec3) -> DVec3 {
    v.map(|x| {
        let r = (x * 1000.0).round() / 1000.0;
        if r == 0.0 { 0.0 } else { r }
    })
}

/// Every copy (the source at index 0, 0, 0 is left out), in z, y, x order. Variations (flip, jitter,
/// random skins) depend only on the seed and the index, so a re-flow keeps them.
pub fn placements(
    frame: &ModelFrame,
    steps: &[AxisStep; 3],
    ranges: &[AxisRange; 3],
    opts: &RepeatOptions,
    skins: u32,
    base_skin: u32,
) -> Vec<Placement> {
    let rot = frame.rot();
    let scale = if frame.scale.is_finite() && frame.scale > 0.0 { frame.scale } else { 1.0 };
    let center = (frame.min + frame.max) * 0.5 * scale;
    let mut out = Vec::with_capacity(total_count(ranges).saturating_sub(1));
    let mut k = 0u32;
    for z in ranges[2].lo..=ranges[2].hi {
        for y in ranges[1].lo..=ranges[1].hi {
            for x in ranges[0].lo..=ranges[0].hi {
                let index = [x, y, z];
                if index == [0, 0, 0] {
                    continue;
                }
                k += 1;
                let base = frame.origin
                    + steps[0].dir * steps[0].step * f64::from(x)
                    + steps[1].dir * steps[1].step * f64::from(y)
                    + steps[2].dir * steps[2].step * f64::from(z);
                let h = mix(opts.seed, index);
                let mut yaw = 0.0;
                if opts.flip && h & 1 == 1 {
                    yaw += 180.0;
                }
                if opts.jitter_deg > 0.0 {
                    let u = ((h >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0;
                    yaw += u * opts.jitter_deg;
                }
                let (origin, angles) = if yaw.abs() > 1e-9 {
                    let rz = DMat3::from_rotation_z(yaw.to_radians());
                    let c_world = base + rot * center;
                    let angles = hp_geom::transform_angles_mat(frame.angles, &rz);
                    (c_world - rz * rot * center, angles)
                } else {
                    (base, frame.angles)
                };
                let skin = match opts.skins {
                    SkinMode::Cycle if skins > 1 => Some((base_skin + k) % skins),
                    SkinMode::Random if skins > 1 => Some(((h >> 32) % u64::from(skins)) as u32),
                    _ => None,
                };
                out.push(Placement { index, origin: round3(origin), angles: hp_geom::clean_angles(angles), skin });
            }
        }
    }
    out
}

/// Every point of `part` is in `whole` (both sorted).
fn contains(whole: &[(i64, i64)], part: &[(i64, i64)]) -> bool {
    part.iter().all(|p| whole.binary_search(p).is_ok())
}

fn q(x: f64) -> i64 {
    (x * 64.0).round() as i64
}

/// The tiling length of a mesh along `axis`: the full length when the vertices of its two end faces match
/// (a plain section), or the distance to the inner face that matches an end face when the section has a
/// socket or overlap at one end. None when no such match is found (then the bounds are used).
pub fn tiling_length(verts: &[DVec3], axis: usize) -> Option<f64> {
    if verts.len() < 6 || verts.len() > 500_000 || axis > 2 {
        return None;
    }
    let (u, v) = match axis {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    let mut slices: HashMap<i64, Vec<(i64, i64)>> = HashMap::new();
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in verts.iter().filter(|p| p.is_finite()) {
        lo = lo.min(p[axis]);
        hi = hi.max(p[axis]);
        slices.entry(q(p[axis])).or_default().push((q(p[u]), q(p[v])));
    }
    let len = hi - lo;
    if !len.is_finite() || len < 1.0 {
        return None;
    }
    for s in slices.values_mut() {
        s.sort_unstable();
        s.dedup();
    }
    let start = slices.get(&q(lo))?.clone();
    let end = slices.get(&q(hi))?.clone();
    if start.len() < 3 || end.len() < 3 {
        return None;
    }
    if start == end {
        return Some(len);
    }
    let mut keys: Vec<i64> = slices.keys().copied().collect();
    keys.sort_unstable();
    let half = lo + len * 0.5;
    // A socket at the far end: the start face appears again inside, where the next piece begins.
    for key in keys.iter().rev() {
        let c = *key as f64 / 64.0;
        if c >= hi - 1e-9 || c <= half {
            continue;
        }
        if contains(&slices[key], &start) {
            return Some(c - lo);
        }
    }
    // A socket at the start: the end face appears inside, where the previous piece ends.
    for key in &keys {
        let c = *key as f64 / 64.0;
        if c <= lo + 1e-9 || c >= half {
            continue;
        }
        if contains(&slices[key], &end) {
            return Some(hi - c);
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetKind {
    StaticProps,
    Edicts,
}

impl BudgetKind {
    pub fn id(self) -> &'static str {
        match self {
            BudgetKind::StaticProps => "static_props",
            BudgetKind::Edicts => "edicts",
        }
    }
}

/// The engine limit the copies count against: static props for prop_static, edicts for the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub kind: BudgetKind,
    pub used: u64,
    pub adding: i64,
    pub max: u64,
}

impl Budget {
    pub fn after(&self) -> u64 {
        (self.used as i64 + self.adding).max(0) as u64
    }

    pub fn exceeded(&self) -> bool {
        self.max > 0 && self.adding > 0 && self.after() > self.max
    }
}

pub fn budget(
    doc: &hp_editor::Document,
    class: &str,
    adding: i64,
    profile: hp_editor::limits::LimitProfile,
) -> Budget {
    let scene = doc.scene();
    if class.eq_ignore_ascii_case("prop_static") {
        let used =
            scene.entities().values().filter(|n| n.entity.classname.eq_ignore_ascii_case("prop_static")).count() as u64;
        Budget { kind: BudgetKind::StaticProps, used, adding, max: profile.max_static_props() }
    } else {
        let used = hp_editor::limits::edict_estimate(
            scene.entities().values().map(|n| (n.entity.classname.as_str(), hp_editor::edicts::has_name(&n.entity))),
        );
        Budget { kind: BudgetKind::Edicts, used, adding, max: profile.max(hp_editor::limits::Limit::Edicts) }
    }
}

/// "X: 3 x 128 = 384" per repeated axis, for the live label.
pub fn label(steps: &[AxisStep; 3], ranges: &[AxisRange; 3]) -> String {
    let names = ["X", "Y", "Z"];
    let parts: Vec<String> = (0..3)
        .filter(|w| ranges[*w].count() > 1)
        .map(|w| {
            let n = ranges[w].count();
            let s = steps[w].step;
            format!("{}: {n} \u{d7} {} = {}", names[w], fmt(s), fmt(s * n as f64))
        })
        .collect();
    if parts.is_empty() { "1".to_owned() } else { parts.join("   ") }
}

fn fmt(x: f64) -> String {
    let r = (x * 100.0).round() / 100.0;
    if (r - r.round()).abs() < 1e-9 { format!("{}", r.round() as i64) } else { format!("{r}") }
}
