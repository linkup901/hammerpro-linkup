//! CSEET: lighting reports, checks and fixes ported from the Map Audit Tool's lighting tools (light
//! consistency, light usage, tonemap report, glow sprites, visgroup check), made generic: nothing here knows a
//! game, a mod or a file path. Reports read entities; every fix is one undo step.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use glam::DVec3;
use hp_vmf::Entity;

use crate::selection::ObjRef;
use crate::{Document, EditError, EditResult, Id};

/// Classes whose light the compiler bakes.
pub const BAKED_LIGHTS: [&str; 2] = ["light", "light_spot"];
/// Colour difference (per channel, colour normalised to its brightest channel) above which two lights differ.
pub const COLOR_TOLERANCE: f64 = 0.12;
/// Brightness ratio difference above which two lights differ.
pub const BRIGHTNESS_TOLERANCE: f64 = 0.25;
/// Brightness below which a light bakes almost nothing.
pub const DIM_BRIGHTNESS: f64 = 4.0;
// Mergeable lights have one implementation, Optimize the map's `light_redundant`
// (`optimize::lights::redundant_pairs`, 24 units): `Document::light_usage` lists its pairs.
/// Estimated reach (units) above which a light is reported as expensive.
pub const EXPENSIVE_REACH: f64 = 4096.0;
/// Switch groups within this distance of each other likely light the same faces.
pub const STYLE_RISK_DISTANCE: f64 = 512.0;
/// A face takes at most 4 light styles (the normal light included).
pub const STYLES_PER_FACE: usize = 4;
/// Default keyvalue that tags the glow sprites/lights this tool adds.
pub const DEFAULT_GLOW_TAG: &str = "hp_glow";
/// Default visgroup of the glow sprites/lights this tool adds.
pub const DEFAULT_GLOW_VISGROUP: &str = "Glow sprites";
const FALLOFF_KEYS: [&str; 6] =
    ["_constant_attn", "_linear_attn", "_quadratic_attn", "_fifty_percent_distance", "_zero_percent_distance", "_distance"];

fn num(e: &Entity, key: &str) -> Option<f64> {
    e.get(key).and_then(|v| v.split_whitespace().next()?.parse::<f64>().ok()).filter(|v| v.is_finite())
}

/// Parses an `origin`-like "x y z".
pub fn vec3(s: &str) -> Option<DVec3> {
    let v: Vec<f64> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    (v.len() >= 3 && v[..3].iter().all(|x| x.is_finite())).then(|| DVec3::new(v[0], v[1], v[2]))
}

/// `_light` "R G B brightness": colour normalised to its brightest channel and the effective brightness
/// (brightness scaled by that channel / 255), like the Map Audit Tool.
pub fn parse_light(s: &str) -> Option<([f64; 3], f64)> {
    let p: Vec<f64> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    if p.len() < 3 || p.iter().any(|x| !x.is_finite()) {
        return None;
    }
    let i = p.get(3).copied().unwrap_or(200.0);
    let m = p[0].max(p[1]).max(p[2]).max(1.0);
    Some(([p[0] / m, p[1] / m, p[2] / m], i * m / 255.0))
}

/// How a light falls off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Falloff {
    pub constant: f64,
    pub linear: f64,
    pub quadratic: f64,
    pub fifty: f64,
    pub zero: f64,
}

impl Falloff {
    pub fn of(e: &Entity) -> Self {
        let g = |k| num(e, k).unwrap_or(0.0);
        Self {
            constant: g("_constant_attn"),
            linear: g("_linear_attn"),
            quadratic: g("_quadratic_attn"),
            fifty: g("_fifty_percent_distance"),
            zero: g("_zero_percent_distance"),
        }
    }
    /// No attenuation and no distances set: the compiler falls back to quadratic, the mapper's intent is unknown.
    pub fn unset(&self) -> bool {
        self.constant == 0.0 && self.linear == 0.0 && self.quadratic == 0.0 && self.fifty <= 0.0 && self.zero <= 0.0
    }
    /// Only a constant term: the light never fades and reaches the whole map.
    pub fn constant_only(&self) -> bool {
        self.constant > 0.0 && self.linear == 0.0 && self.quadratic == 0.0 && self.fifty <= 0.0 && self.zero <= 0.0
    }
    /// Rough distance (units) where the light stops mattering, for `raw` brightness (the 4th `_light` value).
    pub fn reach(&self, raw: f64) -> f64 {
        let raw = raw.max(0.0);
        if self.zero > 0.0 {
            self.zero
        } else if self.fifty > 0.0 {
            self.fifty * 4.0
        } else if self.constant_only() {
            f64::INFINITY
        } else if self.quadratic > 0.0 || self.unset() {
            32.0 * (raw / self.quadratic.max(1.0)).sqrt()
        } else if self.linear > 0.0 {
            4.0 * raw / self.linear
        } else {
            32.0 * raw.sqrt()
        }
    }
    fn key(&self) -> [i64; 5] {
        [self.constant, self.linear, self.quadratic, self.fifty, self.zero].map(|v| (v * 1000.0).round() as i64)
    }
}

/// One baked light of the map.
#[derive(Clone, Debug, PartialEq)]
pub struct LightInfo {
    pub id: Id,
    pub class: String,
    pub origin: DVec3,
    pub color: [f64; 3],
    pub brightness: f64,
    /// The raw 4th `_light` value.
    pub raw: f64,
    pub light: String,
    pub name: String,
    pub style: i64,
    pub falloff: Falloff,
}

impl LightInfo {
    /// The switch group: the targetname, or the custom style when unnamed. None for a plain static light.
    pub fn switch_key(&self) -> Option<String> {
        if !self.name.is_empty() {
            Some(format!("name:{}", self.name.to_ascii_lowercase()))
        } else if self.style != 0 {
            Some(format!("style:{}", self.style))
        } else {
            None
        }
    }
    fn same_setup(&self, o: &LightInfo) -> bool {
        color_diff(self.color, o.color) <= COLOR_TOLERANCE
            && (self.brightness / o.brightness.max(1e-3) - 1.0).abs() <= BRIGHTNESS_TOLERANCE
    }
}

fn color_diff(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0, f64::max)
}

/// The baked lights among `entities` (those with a readable origin and `_light`).
pub fn lights<'a>(entities: impl IntoIterator<Item = &'a Entity>) -> Vec<LightInfo> {
    let mut out: Vec<LightInfo> = entities
        .into_iter()
        .filter(|e| BAKED_LIGHTS.iter().any(|c| e.classname.eq_ignore_ascii_case(c)))
        .filter_map(|e| {
            let origin = vec3(e.get("origin")?)?;
            let light = e.get("_light")?.trim().to_owned();
            let (color, brightness) = parse_light(&light)?;
            let raw = light.split_whitespace().nth(3).and_then(|x| x.parse().ok()).unwrap_or(200.0);
            Some(LightInfo {
                id: e.id,
                class: e.classname.to_ascii_lowercase(),
                origin,
                color,
                brightness,
                raw,
                light,
                name: e.get("targetname").unwrap_or("").trim().to_owned(),
                style: num(e, "style").unwrap_or(0.0) as i64,
                falloff: Falloff::of(e),
            })
        })
        .collect();
    out.sort_by_key(|l| l.id);
    out
}

/// The switchable light names of a map and the lights that carry one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SwitchableNames {
    /// Different targetnames (trimmed, lower case): each takes one switchable light style.
    pub names: BTreeSet<String>,
    /// The named `light` and `light_spot` entities.
    pub lights: Vec<Id>,
}

/// The one counter of switchable lights: the different targetnames among `light` and `light_spot` entities
/// (lights sharing a name share one style; hidden lights count, the compiler sees them unless a visgroup is
/// left out). Its three readers and their thresholds:
///
/// - the live check `too_many_named_lights` (Check for problems): error above the limit;
/// - Optimize the map's `lights_switchable` (`audit_lights`): medium above 75% of the limit, high above it;
/// - `light_usage` and the Lighting audit window: `switchable_level` (near above 75%, over above the limit).
///
/// The limit is the active limit profile's (`LimitProfile::max_switchable_lights`, 32 or 96). After a compile,
/// the compile statistics hint separately from two thirds of the styles the compiler really assigned.
pub fn switchable_names<'a>(entities: impl IntoIterator<Item = &'a Entity>) -> SwitchableNames {
    let mut out = SwitchableNames::default();
    for e in entities {
        if !BAKED_LIGHTS.iter().any(|c| e.classname.eq_ignore_ascii_case(c)) {
            continue;
        }
        let Some(name) = e.get("targetname").map(|t| t.trim().to_ascii_lowercase()).filter(|t| !t.is_empty()) else {
            continue;
        };
        out.names.insert(name);
        out.lights.push(e.id);
    }
    out.lights.sort_unstable();
    out
}

/// Where a count of switchable light names stands against the limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchableLevel {
    Ok,
    /// Above 75% of the limit (where Optimize the map starts to warn).
    Near,
    /// Above the limit: the compiler refuses the map.
    Over,
}

impl SwitchableLevel {
    pub fn id(self) -> &'static str {
        match self {
            SwitchableLevel::Ok => "ok",
            SwitchableLevel::Near => "near",
            SwitchableLevel::Over => "over",
        }
    }
}

pub fn switchable_level(names: usize, limit: usize) -> SwitchableLevel {
    let limit = limit.max(1);
    if names > limit {
        SwitchableLevel::Over
    } else if names * 4 > limit * 3 {
        SwitchableLevel::Near
    } else {
        SwitchableLevel::Ok
    }
}

/// A light that differs from the usual setup of its switch group.
#[derive(Clone, Debug, PartialEq)]
pub struct Mismatch {
    pub group: String,
    pub id: Id,
    /// The light whose setup most of the group shares.
    pub reference: Id,
    pub color_diff: f64,
    pub brightness: f64,
    pub reference_brightness: f64,
    pub falloff_differs: bool,
    /// The `_light` value of the reference (what the fix writes).
    pub reference_light: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConsistencyReport {
    pub lights: usize,
    /// Switch groups (targetname or style) with 2 lights or more.
    pub groups: usize,
    pub mismatches: Vec<Mismatch>,
    /// Lights with no falloff set at all.
    pub no_falloff: Vec<Id>,
    /// Lights whose falloff has only a constant term (they never fade).
    pub constant_only: Vec<Id>,
    /// Lights with zero brightness.
    pub black: Vec<Id>,
    /// light_spot with an inner cone wider than the outer one, or an outer cone of 90 or more.
    pub bad_cones: Vec<Id>,
}

/// Light consistency: lights sharing a targetname or style should share colour and brightness (one switch
/// lights them together), plus lights with no falloff, never-fading lights, black lights and broken cones.
pub fn consistency<'a>(entities: impl IntoIterator<Item = &'a Entity> + Clone) -> ConsistencyReport {
    let ls = lights(entities.clone());
    let mut r = ConsistencyReport { lights: ls.len(), ..ConsistencyReport::default() };
    let mut groups: BTreeMap<String, Vec<&LightInfo>> = BTreeMap::new();
    for l in &ls {
        if let Some(k) = l.switch_key() {
            groups.entry(k).or_default().push(l);
        }
        if l.falloff.unset() {
            r.no_falloff.push(l.id);
        } else if l.falloff.constant_only() {
            r.constant_only.push(l.id);
        }
        if l.raw <= 0.0 || l.brightness <= 0.0 {
            r.black.push(l.id);
        }
    }
    for e in entities {
        if e.classname.eq_ignore_ascii_case("light_spot") {
            let (inner, outer) = (num(e, "_inner_cone").unwrap_or(30.0), num(e, "_cone").unwrap_or(45.0));
            if inner > outer + 1e-6 || outer >= 90.0 {
                r.bad_cones.push(e.id);
            }
        }
    }
    r.bad_cones.sort_unstable();
    for (key, g) in groups {
        if g.len() < 2 {
            continue;
        }
        r.groups += 1;
        let reference = g
            .iter()
            .max_by_key(|a| (g.iter().filter(|b| a.same_setup(b) && a.falloff.key() == b.falloff.key()).count(), std::cmp::Reverse(a.id)))
            .copied()
            .expect("group");
        for l in &g {
            let falloff_differs = l.falloff.key() != reference.falloff.key();
            if l.id == reference.id || (l.same_setup(reference) && !falloff_differs) {
                continue;
            }
            r.mismatches.push(Mismatch {
                group: key.clone(),
                id: l.id,
                reference: reference.id,
                color_diff: color_diff(l.color, reference.color),
                brightness: l.brightness,
                reference_brightness: reference.brightness,
                falloff_differs,
                reference_light: reference.light.clone(),
            });
        }
    }
    r
}

/// One switch group of the usage report.
#[derive(Clone, Debug, PartialEq)]
pub struct SwitchGroup {
    pub key: String,
    pub lights: Vec<Id>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsageReport {
    pub lights: usize,
    pub spots: usize,
    /// Lights per switch group (targetname or style).
    pub groups: Vec<SwitchGroup>,
    /// Lights with a targetname (entities), from `switchable_names`.
    pub named_lights: usize,
    /// Different targetnames among the lights, from `switchable_names`: each takes one switchable style.
    pub switchable_names: usize,
    /// Unnamed lights with a custom style (preset patterns, not counted against the switchable limit).
    pub styled_unnamed: usize,
    pub limit: usize,
    /// Lights too dim to bake anything visible.
    pub dim: Vec<Id>,
    /// Lights that can be merged, as [keep, remove] pairs: Optimize the map's `light_redundant` findings
    /// (unnamed, unstyled lights of one colour within 24 units). Filled by `Document::light_usage`; `usage`
    /// alone leaves it empty, there is no second implementation.
    pub mergeable: Vec<Vec<Id>>,
    /// Lights with a very long reach (never-fading, huge brightness or zero-percent distance): slow to compile
    /// and they light far more than the room they are in.
    pub expensive: Vec<(Id, f64)>,
    /// Places where 4 or more switch groups meet within 512 units: some faces may lose a style.
    pub style_risk: Vec<(Id, usize)>,
}

impl UsageReport {
    pub fn over_limit(&self) -> bool {
        self.switchable_names > self.limit
    }
    pub fn switchable_level(&self) -> SwitchableLevel {
        switchable_level(self.switchable_names, self.limit)
    }
    pub fn removable_by_merging(&self) -> usize {
        self.mergeable.iter().map(|g| g.len().saturating_sub(1)).sum()
    }
}

/// Light usage: lights per switch group, switchable names against `limit` (different targetnames, not entities),
/// and lights that cost much (long reach) or do little (dim). Mergeable lights come from
/// `Document::light_usage`.
pub fn usage<'a>(entities: impl IntoIterator<Item = &'a Entity> + Clone, limit: usize) -> UsageReport {
    let switchable = switchable_names(entities.clone());
    let ls = lights(entities);
    let mut r = UsageReport { lights: ls.len(), limit, ..UsageReport::default() };
    r.spots = ls.iter().filter(|l| l.class == "light_spot").count();
    let mut groups: BTreeMap<String, Vec<Id>> = BTreeMap::new();
    for l in &ls {
        if let Some(k) = l.switch_key() {
            groups.entry(k).or_default().push(l.id);
        }
        if l.name.is_empty() && l.style != 0 {
            r.styled_unnamed += 1;
        }
        if l.brightness < DIM_BRIGHTNESS {
            r.dim.push(l.id);
        }
        let reach = l.falloff.reach(l.raw);
        if reach > EXPENSIVE_REACH {
            r.expensive.push((l.id, reach));
        }
    }
    r.switchable_names = switchable.names.len();
    r.named_lights = switchable.lights.len();
    r.groups = groups.into_iter().map(|(key, lights)| SwitchGroup { key, lights }).collect();
    r.groups.sort_by(|a, b| b.lights.len().cmp(&a.lights.len()).then_with(|| a.key.cmp(&b.key)));
    let switch: Vec<&LightInfo> = ls.iter().filter(|l| l.switch_key().is_some()).collect();
    let mut seen: HashSet<Id> = HashSet::new();
    for a in &switch {
        if seen.contains(&a.id) {
            continue;
        }
        let near: Vec<&&LightInfo> = switch.iter().filter(|b| a.origin.distance(b.origin) < STYLE_RISK_DISTANCE).collect();
        let keys: HashSet<String> = near.iter().filter_map(|b| b.switch_key()).collect();
        if keys.len() >= STYLES_PER_FACE {
            r.style_risk.push((a.id, keys.len()));
            seen.extend(near.iter().map(|b| b.id));
        }
    }
    r
}

/// One finding of the tonemap report.
#[derive(Clone, Debug, PartialEq)]
pub struct TonemapIssue {
    pub code: &'static str,
    pub severity: crate::Severity,
    pub message: String,
    pub objects: Vec<Id>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TonemapReport {
    pub controllers: Vec<Id>,
    /// The values the map's outputs (or the controller's own keys) set.
    pub exposure_min: Option<f64>,
    pub exposure_max: Option<f64>,
    pub bloom_scale: Option<f64>,
    pub tonemap_rate: Option<f64>,
    pub issues: Vec<TonemapIssue>,
}

const TONEMAP_INPUTS: [(&str, &str); 4] = [
    ("setautoexposuremin", "auto_exposure_min"),
    ("setautoexposuremax", "auto_exposure_max"),
    ("setbloomscale", "bloom_scale"),
    ("settonemaprate", "tonemap_rate"),
];

/// env_tonemap_controller sanity: one controller, its inputs aimed at a controller that exists, and sane
/// values (auto exposure min below max, both positive, bloom scale and tonemap rate in range).
pub fn tonemap<'a>(entities: impl IntoIterator<Item = &'a Entity> + Clone) -> TonemapReport {
    use crate::Severity::{Error, Info, Warning};
    let mut r = TonemapReport::default();
    let ctrl: Vec<&Entity> =
        entities.clone().into_iter().filter(|e| e.classname.eq_ignore_ascii_case("env_tonemap_controller")).collect();
    r.controllers = ctrl.iter().map(|e| e.id).collect();
    let names: HashSet<String> =
        ctrl.iter().filter_map(|e| e.get("targetname")).map(|n| n.trim().to_ascii_lowercase()).collect();
    let mut values: [Vec<f64>; 4] = Default::default();
    for e in &ctrl {
        for (i, (_, key)) in TONEMAP_INPUTS.iter().enumerate() {
            if let Some(v) = num(e, key) {
                values[i].push(v);
            }
        }
    }
    let mut orphan: Vec<Id> = Vec::new();
    for e in entities {
        for c in &e.connections {
            let input = c.input.trim().to_ascii_lowercase();
            let Some(i) = TONEMAP_INPUTS.iter().position(|(n, _)| *n == input) else { continue };
            let target = c.target.trim().to_ascii_lowercase();
            let known = names.contains(&target)
                || (target.contains('*') && names.iter().any(|n| crate::glob_match(&target, n)))
                || target == "!activator";
            if !known && !orphan.contains(&e.id) {
                orphan.push(e.id);
            }
            if let Ok(v) = c.param.trim().parse::<f64>()
                && v.is_finite()
            {
                values[i].push(v);
            }
        }
    }
    let last = |v: &Vec<f64>| v.last().copied();
    r.exposure_min = values[0].iter().copied().fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.min(b))));
    r.exposure_max = values[1].iter().copied().fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.max(b))));
    r.bloom_scale = last(&values[2]);
    r.tonemap_rate = last(&values[3]);
    let ids = r.controllers.clone();
    let mut push = |code, severity, message: String, objects: Vec<Id>| {
        r.issues.push(TonemapIssue { code, severity, message, objects });
    };
    if ctrl.len() > 1 {
        push("tonemap_multiple", Warning, format!("{} env_tonemap_controller entities: only one drives the exposure at a time", ctrl.len()), ids.clone());
    }
    if !orphan.is_empty() {
        push("tonemap_missing_target", Warning, format!("{} entities send tonemap inputs to a name no env_tonemap_controller has", orphan.len()), orphan);
    }
    if ctrl.is_empty() && values.iter().any(|v| !v.is_empty()) {
        push("tonemap_no_controller", Warning, "Tonemap inputs are sent but the map has no env_tonemap_controller".into(), Vec::new());
    }
    if let (Some(lo), Some(hi)) = (values[0].iter().copied().reduce(f64::max), values[1].iter().copied().reduce(f64::min))
        && lo > hi
    {
        push("tonemap_min_above_max", Error, format!("Auto exposure min {lo} is above max {hi}: the exposure jumps between them"), ids.clone());
    }
    if values[0].iter().chain(values[1].iter()).any(|v| *v <= 0.0) {
        push("tonemap_exposure_zero", Error, "An auto exposure limit is 0 or below: the screen goes black or the engine ignores it".into(), ids.clone());
    }
    if values[1].iter().any(|v| *v > 16.0) {
        push("tonemap_exposure_high", Warning, "Auto exposure max above 16: dark places get washed out and noisy".into(), ids.clone());
    }
    if values[2].iter().any(|v| *v < 0.0 || *v > 4.0) {
        push("tonemap_bloom", Warning, "Bloom scale outside 0 to 4: bloom vanishes or floods the screen".into(), ids.clone());
    }
    if values[3].iter().any(|v| *v <= 0.0 || *v > 10.0) {
        push("tonemap_rate", Warning, "Tonemap rate outside 0 to 10: the exposure never adapts or flickers".into(), ids.clone());
    }
    if ctrl.len() == 1 && values.iter().all(Vec::is_empty) {
        push("tonemap_defaults", Info, "The env_tonemap_controller gets no settings: the engine defaults apply".into(), ids);
    }
    r
}

/// Notes on how the baked brightness (luminance percentiles 10, 50 and 90 from the compiled map) fits the
/// auto exposure range; the engine aims at middle grey (0.18).
pub fn exposure_notes(p10: f64, p50: f64, p90: f64, min: Option<f64>, max: Option<f64>) -> Vec<String> {
    let want = |l: f64| 0.18 / l.max(1e-4);
    let mut notes = Vec::new();
    if let Some(hi) = max {
        if want(p50) > hi * 1.5 {
            notes.push(format!("the whole map is darker than auto exposure max {hi} can lift (about {:.1} needed)", want(p50).min(16.0)));
        } else if want(p10) > hi * 2.5 {
            notes.push(format!("the darkest 10% stays crushed; raise auto exposure max toward {:.1} if that is not wanted", (want(p10) / 2.0).min(16.0)));
        }
    }
    if let Some(lo) = min
        && want(p90) < lo * 0.5
    {
        notes.push(format!("the brightest 10% can blow out; lower auto exposure min toward {:.2}", want(p90).max(0.05)));
    }
    notes
}

/// Settings of the glow tool.
#[derive(Clone, Debug, PartialEq)]
pub struct GlowOptions {
    /// Keyvalue put on what the tool adds ("1"), so it can find and remove them again.
    pub tag_key: String,
    pub visgroup: String,
    /// Add `env_sprite` glows (true) or small baked `light` entities (false).
    pub sprites: bool,
    pub sprite_material: String,
    pub sprite_scale: f64,
    pub color: [u8; 3],
    /// Sprite alpha (0-255) or light brightness.
    pub brightness: f64,
    /// Props closer than this to a glow, sprite or light already there are skipped.
    pub min_distance: f64,
    /// Lifted this far above the anchor (top of the model when its bounds are known).
    pub lift: f64,
}

impl Default for GlowOptions {
    fn default() -> Self {
        Self {
            tag_key: DEFAULT_GLOW_TAG.to_owned(),
            visgroup: DEFAULT_GLOW_VISGROUP.to_owned(),
            sprites: true,
            sprite_material: "sprites/light_glow03.vmt".to_owned(),
            sprite_scale: 0.25,
            color: [255, 220, 170],
            brightness: 160.0,
            min_distance: 48.0,
            lift: 4.0,
        }
    }
}

/// The built-in model name words of light-emitting props: the one lamp word list, shared with the fixtures
/// of Optimize the map (`optimize::lights::LAMP_WORDS`).
pub fn default_model_words() -> Vec<&'static str> {
    crate::optimize::lights::LAMP_WORDS.iter().chain(EXTRA_GLOW_WORDS.iter()).copied().collect()
}

/// CSEET extras on top of upstream's `LAMP_WORDS` (Isa, 23 Dec 2026): props that glow without being a lamp.
/// Only the glow tool reads them; the fixtures of Optimize the map (a lamp with no light) keep upstream's list.
pub const EXTRA_GLOW_WORDS: [&str; 4] = ["monitor", "screen", "sign_lit", "emergency"];

/// CSEET (Isa, 23 Dec 2026): upstream's stacked-light pairs (`optimize::lights::redundant_pairs`, 24 units, unnamed,
/// unstyled, same colour), offered only between lights of EQUAL falloff. Merging two lights with different falloff
/// changes how far the light reaches. Upstream's loop is untouched: it runs once per falloff class.
pub(crate) fn redundant_pairs_same_falloff(doc: &Document, ls: &[crate::optimize::lights::LightRec]) -> Vec<(usize, usize)> {
    let falloff: HashMap<Id, [i64; 5]> =
        doc.scene.entities.values().map(|n| (n.entity.id, Falloff::of(&n.entity).key())).collect();
    let key = |i: usize| falloff.get(&ls[i].id).copied().unwrap_or([0; 5]);
    let mut classes: Vec<[i64; 5]> = (0..ls.len()).map(key).collect();
    classes.sort_unstable();
    classes.dedup();
    let mut out = Vec::new();
    for class in classes {
        let idx: Vec<usize> = (0..ls.len()).filter(|i| key(*i) == class).collect();
        if idx.len() < 2 {
            continue;
        }
        let sub: Vec<_> = idx.iter().map(|i| ls[*i].clone()).collect();
        out.extend(crate::optimize::lights::redundant_pairs(&sub).into_iter().map(|(k, r)| (idx[k], idx[r])));
    }
    out.sort_unstable_by_key(|(k, r)| (*k.min(r), *k.max(r)));
    out
}

/// True when a model path looks like a lamp by the built-in words (`optimize::lights::lamp_model`, which
/// also leaves out lighthouses and light switches).
pub fn default_emits(model: &str) -> bool {
    let m = model.replace('\\', "/").to_ascii_lowercase();
    let last = m.rsplit('/').next().unwrap_or(&m);
    crate::optimize::lights::lamp_model(&m)
        || (!last.contains("lighthouse") && !last.contains("lightswitch") && EXTRA_GLOW_WORDS.iter().any(|w| last.contains(w)))
}

#[derive(Clone, Debug, PartialEq)]
pub struct GlowSuggestion {
    pub prop: Id,
    pub model: String,
    pub position: DVec3,
}

/// True for the classes that already glow or light a spot.
fn is_glow_source(e: &Entity) -> bool {
    let c = e.classname.to_ascii_lowercase();
    matches!(c.as_str(), "env_sprite" | "env_glow" | "env_lightglow" | "point_spotlight" | "light" | "light_spot")
}

impl Document {
    fn entity_list(&self) -> Vec<&Entity> {
        let mut v: Vec<&Entity> = self.scene.entities.values().map(|n| &n.entity).collect();
        v.sort_by_key(|e| e.id);
        v
    }

    pub fn light_consistency(&self) -> ConsistencyReport {
        consistency(self.entity_list().into_iter())
    }

    /// Light usage, with the mergeable lights of Optimize the map (`light_redundant`) as [keep, remove] pairs.
    pub fn light_usage(&self, limit: usize) -> UsageReport {
        let mut r = usage(self.entity_list().into_iter(), limit);
        r.mergeable = self
            .light_merge_fixes()
            .iter()
            .filter_map(|f| match f {
                crate::optimize::lights::LightFix::Merge { keep, remove, .. } => Some(vec![*keep, *remove]),
                _ => None,
            })
            .collect();
        r
    }

    /// The merge fixes of the mergeable lights (apply with `apply_light_fixes`, like `audit_lights` kind
    /// `merge`).
    pub fn light_merge_fixes(&self) -> Vec<crate::optimize::lights::LightFix> {
        crate::optimize::lights::redundant_merges(self)
    }

    pub fn tonemap_report(&self) -> TonemapReport {
        tonemap(self.entity_list().into_iter())
    }

    /// Light-emitting props (`emits` says, per model) with no glow, sprite or light within
    /// `opts.min_distance`. `anchor` gives the glow point of a prop (top of its model), else its origin.
    pub fn glow_suggestions(
        &self,
        opts: &GlowOptions,
        emits: &dyn Fn(&str) -> bool,
        anchor: &dyn Fn(&Entity) -> Option<DVec3>,
    ) -> Vec<GlowSuggestion> {
        let ents = self.entity_list();
        let sources: Vec<DVec3> = ents
            .iter()
            .filter(|e| is_glow_source(e) || e.get(&opts.tag_key).is_some())
            .filter_map(|e| vec3(e.get("origin")?))
            .collect();
        let mut out: Vec<GlowSuggestion> = Vec::new();
        for e in ents {
            if !e.classname.to_ascii_lowercase().starts_with("prop_") {
                continue;
            }
            let Some(model) = e.get("model").map(str::trim).filter(|m| !m.is_empty()) else { continue };
            if !emits(model) {
                continue;
            }
            let Some(origin) = e.get("origin").and_then(vec3) else { continue };
            let position = anchor(e).unwrap_or(origin) + DVec3::Z * opts.lift;
            let near = |p: DVec3| p.distance(position) < opts.min_distance || p.distance(origin) < opts.min_distance;
            if sources.iter().any(|p| near(*p)) || out.iter().any(|g| near(g.position)) {
                continue;
            }
            out.push(GlowSuggestion { prop: e.id, model: model.to_owned(), position });
        }
        out
    }

    /// Adds a glow sprite (or small light) per suggestion, tagged with `opts.tag_key` and put in
    /// `opts.visgroup`, as one undo step. Returns the new entities.
    pub fn add_glows(&mut self, list: &[GlowSuggestion], opts: &GlowOptions) -> EditResult<Vec<Id>> {
        let tag = opts.tag_key.trim();
        if tag.is_empty() || tag.contains(char::is_whitespace) {
            return Err(EditError::Invalid("the glow tag key must be one word".to_owned()));
        }
        if list.is_empty() {
            return Err(EditError::Nothing("no glow to add"));
        }
        let [r, g, b] = opts.color;
        self.tx("Add glow sprites", |doc| {
            let mut ids = Vec::new();
            for s in list {
                let mut kv: Vec<(String, String)> = vec![(tag.to_owned(), "1".to_owned())];
                let class = if opts.sprites {
                    kv.extend([
                        ("model".to_owned(), opts.sprite_material.clone()),
                        ("rendermode".to_owned(), "9".to_owned()),
                        ("rendercolor".to_owned(), format!("{r} {g} {b}")),
                        ("renderamt".to_owned(), format!("{}", opts.brightness.clamp(0.0, 255.0).round())),
                        ("scale".to_owned(), format!("{}", opts.sprite_scale)),
                        ("GlowProxySize".to_owned(), "4".to_owned()),
                        ("spawnflags".to_owned(), "1".to_owned()),
                    ]);
                    "env_sprite"
                } else {
                    kv.extend([
                        ("_light".to_owned(), format!("{r} {g} {b} {}", opts.brightness.max(1.0).round())),
                        ("_quadratic_attn".to_owned(), "1".to_owned()),
                    ]);
                    "light"
                };
                ids.push(doc.create_point_entity(class, s.position, &kv)?);
            }
            let objs: Vec<ObjRef> = ids.iter().map(|i| ObjRef::Entity(*i)).collect();
            doc.add_to_named_visgroup(&opts.visgroup, &objs)?;
            Ok(ids)
        })
    }

    /// Entities carrying `tag_key` (any value but "0" or empty).
    pub fn tagged_entities(&self, tag_key: &str) -> Vec<Id> {
        self.entity_list()
            .into_iter()
            .filter(|e| e.get(tag_key).is_some_and(|v| !v.trim().is_empty() && v.trim() != "0"))
            .map(|e| e.id)
            .collect()
    }

    /// Removes what the glow tool added (entities tagged with `tag_key`), one undo step.
    pub fn strip_tagged(&mut self, tag_key: &str) -> EditResult<usize> {
        let objs: Vec<ObjRef> = self.tagged_entities(tag_key).into_iter().map(ObjRef::Entity).collect();
        if objs.is_empty() {
            return Err(EditError::Nothing("no tagged entity"));
        }
        self.tx("Remove glow sprites", |doc| doc.delete(&objs))
    }

    /// Visgroup check: for each tag key, how many entities carry it and which are in no visgroup.
    pub fn visgroup_check(&self, tags: &[String]) -> Vec<VisgroupCheckRow> {
        tags.iter()
            .map(|t| t.trim())
            .filter(|t| !t.is_empty())
            .map(|tag| {
                let ids = self.tagged_entities(tag);
                let missing: Vec<Id> = ids
                    .iter()
                    .copied()
                    .filter(|id| self.scene.entities.get(id).is_some_and(|n| n.entity.editor.visgroup_ids.is_empty()))
                    .collect();
                VisgroupCheckRow { tag: tag.to_owned(), count: ids.len(), missing }
            })
            .collect()
    }

    /// Puts the tagged entities that are in no visgroup into one visgroup per tag (`name_of(tag)`), one undo step.
    pub fn fix_visgroup_check(&mut self, rows: &[VisgroupCheckRow], name_of: &dyn Fn(&str) -> String) -> EditResult<usize> {
        let todo: Vec<&VisgroupCheckRow> = rows.iter().filter(|r| !r.missing.is_empty()).collect();
        if todo.is_empty() {
            return Err(EditError::Nothing("every tagged entity is in a visgroup"));
        }
        self.tx("Put into visgroups", |doc| {
            let mut n = 0;
            for r in todo {
                let objs: Vec<ObjRef> = r.missing.iter().map(|i| ObjRef::Entity(*i)).collect();
                n += doc.add_to_named_visgroup(&name_of(&r.tag), &objs)?.1;
            }
            Ok(n)
        })
    }

    /// Sets keyvalues on several entities as one undo step (the light fixes): (entity, key, value).
    pub fn set_entity_values(&mut self, label: &str, changes: &[(Id, String, String)]) -> EditResult<usize> {
        let todo: Vec<&(Id, String, String)> = changes
            .iter()
            .filter(|(id, k, v)| self.scene.entities.get(id).is_some_and(|n| n.entity.get(k) != Some(v.as_str())))
            .collect();
        if todo.is_empty() {
            return Err(EditError::Nothing("nothing to change"));
        }
        self.tx(label, |doc| {
            for (id, k, v) in &todo {
                doc.update_entity(*id, |e| e.set(k.as_str(), v.as_str()));
            }
            Ok(todo.len())
        })
    }

    /// The light consistency fixes: mismatched lights get the `_light` of their group's usual setup (falloff
    /// keys too), lights with no falloff get an explicit `_quadratic_attn` 1 (what the compiler assumes).
    pub fn light_consistency_fixes(&self, report: &ConsistencyReport, harmonize: bool, falloff: bool) -> Vec<(Id, String, String)> {
        let mut out = Vec::new();
        if harmonize {
            for m in &report.mismatches {
                out.push((m.id, "_light".to_owned(), m.reference_light.clone()));
                if m.falloff_differs
                    && let Some(r) = self.scene.entities.get(&m.reference)
                {
                    for k in FALLOFF_KEYS {
                        if let Some(v) = r.entity.get(k) {
                            out.push((m.id, k.to_owned(), v.to_owned()));
                        }
                    }
                }
            }
        }
        if falloff {
            out.extend(report.no_falloff.iter().map(|id| (*id, "_quadratic_attn".to_owned(), "1".to_owned())));
        }
        out
    }

    /// Sets lightmap scales on faces as one undo step: (face, scale).
    pub fn set_lightmap_scales(&mut self, changes: &[(crate::FaceRef, i32)]) -> EditResult<usize> {
        let mut by_scale: BTreeMap<i32, Vec<crate::FaceRef>> = BTreeMap::new();
        for (f, s) in changes {
            if *s > 0 && self.scene.solids.get(&f.solid).is_some_and(|n| n.solid.sides.len() > f.side) {
                by_scale.entry(*s).or_default().push(*f);
            }
        }
        if by_scale.is_empty() {
            return Err(EditError::Nothing("no face to change"));
        }
        self.tx("Set lightmap scales", |doc| {
            let mut n = 0;
            for (scale, faces) in by_scale {
                let edit = crate::FaceEdit { lightmap_scale: Some(scale), ..Default::default() };
                n += doc.edit_faces(&faces, &edit)?;
            }
            Ok(n)
        })
    }
}

/// Extra block of the map that keeps the lighting audit settings.
pub const LIGHT_AUDIT_BLOCK: &str = "lightaudit_plus";
const LIGHT_AUDIT_LABEL: &str = "Edit lighting audit settings";

/// Per-map settings of the lighting audit tools (the defaults the tools use when a call does not say).
#[derive(Clone, Debug, PartialEq)]
pub struct LightAuditSettings {
    pub glow: GlowOptions,
    /// Model name words of light-emitting props (empty: the built-in lamp words, `default_model_words`).
    pub model_words: Vec<String>,
    /// Coarser lightmap scale suggestions reach at least this scale.
    pub min_scale: i32,
    /// Tag keys the visgroup check looks at (empty: the glow tag).
    pub tags: Vec<String>,
}

impl Default for LightAuditSettings {
    fn default() -> Self {
        Self { glow: GlowOptions::default(), model_words: Vec::new(), min_scale: 32, tags: Vec::new() }
    }
}

fn one_word(v: &str) -> Option<String> {
    let v = v.trim();
    (!v.is_empty() && v.len() <= 64 && !v.contains(char::is_whitespace) && !v.contains('"')).then(|| v.to_owned())
}

impl LightAuditSettings {
    /// The tag keys the visgroup check uses.
    pub fn check_tags(&self) -> Vec<String> {
        if self.tags.is_empty() { vec![self.glow.tag_key.clone()] } else { self.tags.clone() }
    }

    /// True when a model emits light by these settings' words.
    pub fn emits(&self, model: &str) -> bool {
        if self.model_words.is_empty() {
            return default_emits(model);
        }
        let name = model.rsplit(['/', '\\']).next().unwrap_or(model).to_ascii_lowercase();
        self.model_words.iter().any(|w| name.contains(w.as_str()))
    }

    pub fn from_block(b: &hp_kv::Block) -> Self {
        let d = Self::default();
        let f = |k: &str, def: f64, lo: f64, hi: f64| {
            b.get(k).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite()).map_or(def, |v| v.clamp(lo, hi))
        };
        let words = |k: &str| -> Vec<String> {
            b.get(k).unwrap_or("").split_whitespace().filter_map(one_word).map(|w| w.to_ascii_lowercase()).take(64).collect()
        };
        let color: Vec<u8> = b.get("glow_color").unwrap_or("").split_whitespace().filter_map(|x| x.parse::<f64>().ok()).map(|x| x.clamp(0.0, 255.0) as u8).collect();
        Self {
            glow: GlowOptions {
                tag_key: b.get("glow_tag").and_then(one_word).unwrap_or(d.glow.tag_key),
                visgroup: b.get("glow_visgroup").map(str::trim).filter(|v| !v.is_empty() && v.len() <= 128 && !v.contains('"')).map_or(d.glow.visgroup, str::to_owned),
                sprites: b.get("glow_kind").is_none_or(|k| k.trim() != "light"),
                sprite_material: b.get("glow_material").and_then(one_word).unwrap_or(d.glow.sprite_material),
                sprite_scale: f("glow_scale", d.glow.sprite_scale, 0.01, 16.0),
                color: if color.len() == 3 { [color[0], color[1], color[2]] } else { d.glow.color },
                brightness: f("glow_brightness", d.glow.brightness, 1.0, 2000.0),
                min_distance: f("glow_min_distance", d.glow.min_distance, 0.0, 1024.0),
                lift: d.glow.lift,
            },
            model_words: words("glow_model_words"),
            min_scale: f("min_scale", f64::from(d.min_scale), 16.0, 512.0) as i32,
            tags: words("visgroup_tags"),
        }
    }

    pub fn write_to(&self, b: &mut hp_kv::Block) {
        let g = &self.glow;
        b.set("glow_tag", g.tag_key.clone());
        b.set("glow_visgroup", g.visgroup.replace('"', ""));
        b.set("glow_kind", if g.sprites { "sprite" } else { "light" });
        b.set("glow_material", g.sprite_material.clone());
        b.set("glow_scale", format!("{}", g.sprite_scale));
        b.set("glow_color", format!("{} {} {}", g.color[0], g.color[1], g.color[2]));
        b.set("glow_brightness", format!("{}", g.brightness));
        b.set("glow_min_distance", format!("{}", g.min_distance));
        b.set("glow_model_words", self.model_words.join(" "));
        b.set("min_scale", self.min_scale.to_string());
        b.set("visgroup_tags", self.tags.join(" "));
    }
}

impl Document {
    pub fn light_audit_settings(&self) -> LightAuditSettings {
        self.extra_block(LIGHT_AUDIT_BLOCK).map(LightAuditSettings::from_block).unwrap_or_default()
    }

    /// Stores the lighting audit settings in the map, one undo step. Returns false when nothing changed.
    pub fn set_light_audit_settings(&mut self, s: &LightAuditSettings) -> EditResult<bool> {
        let mut block = self.extra_block(LIGHT_AUDIT_BLOCK).cloned().unwrap_or_else(|| hp_kv::Block::new(LIGHT_AUDIT_BLOCK));
        s.write_to(&mut block);
        if self.extra_block(LIGHT_AUDIT_BLOCK) == Some(&block) {
            return Ok(false);
        }
        self.tx(LIGHT_AUDIT_LABEL, |doc| doc.set_extra_block(LIGHT_AUDIT_BLOCK, block)).map(|()| true)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VisgroupCheckRow {
    pub tag: String,
    pub count: usize,
    pub missing: Vec<Id>,
}

/// Groups `items` by key, counting (used by reports).
pub fn count_by<K: std::hash::Hash + Eq + Ord + Clone>(items: impl IntoIterator<Item = K>) -> Vec<(K, usize)> {
    let mut m: HashMap<K, usize> = HashMap::new();
    for k in items {
        *m.entry(k).or_default() += 1;
    }
    let mut v: Vec<(K, usize)> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ent(id: Id, class: &str, kv: &[(&str, &str)]) -> Entity {
        Entity {
            id,
            classname: class.into(),
            props: kv.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect(),
            ..Entity::default()
        }
    }

    fn light(id: Id, x: f64, l: &str, name: &str, style: &str) -> Entity {
        ent(id, "light", &[("origin", &format!("{x} 0 64")), ("_light", l), ("targetname", name), ("style", style), ("_quadratic_attn", "1")])
    }

    #[test]
    fn parses_light_values() {
        let (c, b) = parse_light("255 128 0 200").unwrap();
        assert_eq!(c, [1.0, 128.0 / 255.0, 0.0]);
        assert!((b - 200.0).abs() < 1e-9);
        assert!(parse_light("x").is_none());
        assert_eq!(parse_light("255 255 255").unwrap().1, 200.0);
    }

    #[test]
    fn consistency_flags_the_odd_light_of_a_group() {
        let e = vec![
            light(1, 0.0, "255 200 150 300", "hall", "0"),
            light(2, 100.0, "255 200 150 300", "hall", "0"),
            light(3, 200.0, "150 200 255 300", "hall", "0"),
            light(4, 300.0, "255 200 150 120", "", "5"),
            light(5, 400.0, "255 200 150 300", "", "5"),
            ent(6, "light", &[("origin", "0 0 0"), ("_light", "255 255 255 0")]),
            ent(7, "light_spot", &[("origin", "0 0 0"), ("_light", "255 255 255 50"), ("_inner_cone", "60"), ("_cone", "45"), ("_constant_attn", "1")]),
        ];
        let r = consistency(&e);
        assert_eq!((r.lights, r.groups), (7, 2));
        let odd: Vec<Id> = r.mismatches.iter().map(|m| m.id).collect();
        assert!(odd.contains(&3), "{r:?}");
        assert_eq!(r.mismatches.iter().find(|m| m.id == 3).unwrap().reference_light, "255 200 150 300");
        assert!(odd.contains(&4) || odd.contains(&5));
        assert_eq!(r.no_falloff, vec![6]);
        assert_eq!(r.constant_only, vec![7]);
        assert_eq!(r.black, vec![6]);
        assert_eq!(r.bad_cones, vec![7]);
    }

    #[test]
    fn usage_counts_unique_names_merges_and_reach() {
        let mut e: Vec<Entity> = (1..=5).map(|i| light(i, f64::from(i) * 10.0, "255 255 255 200", "same", "0")).collect();
        e.push(light(6, 0.0, "255 255 255 200", "other", "0"));
        e.push(light(7, 2000.0, "255 255 255 200", "", "0"));
        e.push(light(8, 2010.0, "255 255 255 100", "", "0"));
        e.push(light(9, 5000.0, "255 255 255 2", "", "0"));
        e.push(ent(10, "light", &[("origin", "9000 0 0"), ("_light", "255 255 255 50"), ("_constant_attn", "1")]));
        let r = usage(&e, 1);
        assert_eq!(r.switchable_names, 2, "names, not entities");
        assert_eq!(r.named_lights, 6);
        assert!(r.over_limit());
        assert_eq!(r.groups[0].lights.len(), 5);
        assert!(r.mergeable.is_empty(), "the mergeable lights come from Document::light_usage");
        assert_eq!(r.dim, vec![9]);
        assert_eq!(r.expensive.iter().map(|x| x.0).collect::<Vec<_>>(), vec![10]);
        let mut many: Vec<Entity> = (1..=4).map(|i| light(i, f64::from(i), "255 255 255 200", &format!("n{i}"), "0")).collect();
        many.push(light(9, 9000.0, "255 255 255 200", "far", "0"));
        assert_eq!(usage(&many, 32).style_risk.len(), 1);
    }

    #[test]
    fn tonemap_sanity() {
        let mut relay = ent(2, "logic_auto", &[]);
        for (input, v, target) in [("SetAutoExposureMin", "2", "tm"), ("SetAutoExposureMax", "1", "tm"), ("SetBloomScale", "9", "nobody")] {
            relay.connections.push(hp_vmf::Connection { output: "OnMapSpawn".into(), target: target.into(), input: input.into(), param: v.into(), ..Default::default() });
        }
        let e = vec![ent(1, "env_tonemap_controller", &[("targetname", "tm")]), relay];
        let r = tonemap(&e);
        let codes: Vec<&str> = r.issues.iter().map(|i| i.code).collect();
        assert!(codes.contains(&"tonemap_min_above_max"), "{codes:?}");
        assert!(codes.contains(&"tonemap_missing_target"));
        assert!(codes.contains(&"tonemap_bloom"));
        assert_eq!((r.exposure_min, r.exposure_max), (Some(2.0), Some(1.0)));
        let alone = tonemap(&vec![ent(1, "env_tonemap_controller", &[])]);
        assert_eq!(alone.issues[0].code, "tonemap_defaults");
        assert!(tonemap(&Vec::<Entity>::new()).issues.is_empty());
        assert!(!exposure_notes(0.001, 0.005, 0.02, Some(0.5), Some(2.0)).is_empty());
        assert!(exposure_notes(0.1, 0.18, 0.3, Some(0.5), Some(2.0)).is_empty());
    }

    #[test]
    fn glow_add_strip_and_visgroup_check_are_undoable() {
        let mut doc = Document::new_empty();
        let p = doc
            .create_point_entity("prop_static", DVec3::new(0.0, 0.0, 0.0), &[("model".into(), "models/props/wall_lamp01.mdl".into())])
            .unwrap();
        doc.create_point_entity("prop_static", DVec3::new(500.0, 0.0, 0.0), &[("model".into(), "models/props/crate.mdl".into())]).unwrap();
        let lit = doc
            .create_point_entity("prop_static", DVec3::new(900.0, 0.0, 0.0), &[("model".into(), "models/props/lamp_b.mdl".into())])
            .unwrap();
        doc.create_point_entity("light", DVec3::new(900.0, 0.0, 10.0), &[("_light".into(), "255 255 255 50".into())]).unwrap();
        let opts = GlowOptions::default();
        let s = doc.glow_suggestions(&opts, &default_emits, &|_| None);
        assert_eq!(s.iter().map(|g| g.prop).collect::<Vec<_>>(), vec![p], "lamp_b already has a light");
        assert!(s.iter().all(|g| g.prop != lit));
        let (undo, _) = doc.history_len();
        let ids = doc.add_glows(&s, &opts).unwrap();
        assert_eq!(doc.history_len().0, undo + 1, "one undo step");
        assert_eq!(doc.tagged_entities(DEFAULT_GLOW_TAG), ids);
        let vg = doc.visgroup_by_name(DEFAULT_GLOW_VISGROUP).expect("visgroup");
        assert_eq!(doc.visgroup_members(vg).len(), 1);
        assert!(doc.glow_suggestions(&opts, &default_emits, &|_| None).is_empty(), "re-run adds nothing");
        let rows = doc.visgroup_check(&[DEFAULT_GLOW_TAG.to_owned()]);
        assert_eq!((rows[0].count, rows[0].missing.len()), (1, 0));
        doc.create_point_entity("info_target", DVec3::ZERO, &[(DEFAULT_GLOW_TAG.into(), "1".into())]).unwrap();
        let rows = doc.visgroup_check(&[DEFAULT_GLOW_TAG.to_owned()]);
        assert_eq!(rows[0].missing.len(), 1);
        assert_eq!(doc.fix_visgroup_check(&rows, &|_| DEFAULT_GLOW_VISGROUP.to_owned()).unwrap(), 1);
        assert_eq!(doc.strip_tagged(DEFAULT_GLOW_TAG).unwrap(), 2);
        assert!(doc.tagged_entities(DEFAULT_GLOW_TAG).is_empty());
        doc.undo();
        assert_eq!(doc.tagged_entities(DEFAULT_GLOW_TAG).len(), 2);
        let custom = GlowOptions { tag_key: "my tag".into(), ..GlowOptions::default() };
        assert!(doc.add_glows(&s, &custom).is_err());
    }

    #[test]
    fn consistency_fixes_are_one_step() {
        let mut doc = Document::new_empty();
        let a = doc.create_point_entity("light", DVec3::ZERO, &[("_light".into(), "255 0 0 200".into()), ("targetname".into(), "x".into()), ("_quadratic_attn".into(), "1".into())]).unwrap();
        doc.create_point_entity("light", DVec3::X * 50.0, &[("_light".into(), "255 0 0 200".into()), ("targetname".into(), "x".into()), ("_quadratic_attn".into(), "1".into())]).unwrap();
        let c = doc.create_point_entity("light", DVec3::X * 90.0, &[("_light".into(), "0 0 255 50".into()), ("targetname".into(), "x".into()), ("_quadratic_attn".into(), "1".into())]).unwrap();
        let n = doc.create_point_entity("light", DVec3::Y * 90.0, &[("_light".into(), "255 255 255 50".into())]).unwrap();
        let r = doc.light_consistency();
        assert_eq!(r.mismatches.len(), 1);
        let fixes = doc.light_consistency_fixes(&r, true, true);
        let (undo, _) = doc.history_len();
        assert_eq!(doc.set_entity_values("Fix lights", &fixes).unwrap(), 2);
        assert_eq!(doc.history_len().0, undo + 1);
        assert_eq!(doc.scene.entities.get(&c).unwrap().entity.get("_light"), Some("255 0 0 200"));
        assert_eq!(doc.scene.entities.get(&n).unwrap().entity.get("_quadratic_attn"), Some("1"));
        assert!(doc.light_consistency().mismatches.is_empty());
        doc.undo();
        assert_eq!(doc.scene.entities.get(&c).unwrap().entity.get("_light"), Some("0 0 255 50"));
        let _ = a;
    }
    #[test]
    fn settings_round_trip_and_undo() {
        let mut doc = Document::new_empty();
        assert_eq!(doc.light_audit_settings(), LightAuditSettings::default());
        let mut st = LightAuditSettings::default();
        st.glow.tag_key = "my_tag".into();
        st.glow.sprites = false;
        st.model_words = vec!["torch".into()];
        st.min_scale = 64;
        st.tags = vec!["a".into(), "b".into()];
        assert!(doc.set_light_audit_settings(&st).unwrap());
        assert!(!doc.set_light_audit_settings(&st).unwrap());
        assert_eq!(doc.light_audit_settings(), st);
        assert!(st.emits("models/x/wall_torch.mdl") && !st.emits("models/lamp.mdl"));
        let reopened = Document::from_map(hp_vmf::parse(&hp_vmf::write(&doc.to_map())).unwrap());
        assert_eq!(reopened.light_audit_settings(), st);
        doc.undo();
        assert_eq!(doc.light_audit_settings(), LightAuditSettings::default());
    }

    fn optimize_audit(doc: &Document, max_switchable: usize) -> crate::optimize::lights::LightAudit {
        let k = crate::optimize::lights::LightKnowledge {
            model_bounds: &|_| None,
            inside_model: &|_, _| None,
            light_material: &|_| false,
            texlight: &|_| false,
            max_switchable,
        };
        crate::optimize::lights::audit(doc, &k)
    }

    fn kv(k: &str, v: &str) -> (String, String) {
        (k.to_owned(), v.to_owned())
    }

    #[test]
    fn usage_mergeable_is_the_optimize_light_redundant_finding() {
        let mut doc = Document::new_empty();
        let a = doc.create_point_entity("light", DVec3::new(0.0, 0.0, 64.0), &[kv("_light", "255 255 255 200")]).unwrap();
        let b = doc.create_point_entity("light", DVec3::new(10.0, 0.0, 64.0), &[kv("_light", "255 255 255 100")]).unwrap();
        // 30 units apart: the old CSEET copy (40 units) paired these, the one implementation (24 units) does not.
        doc.create_point_entity("light", DVec3::new(500.0, 0.0, 64.0), &[kv("_light", "255 255 255 200")]).unwrap();
        doc.create_point_entity("light", DVec3::new(530.0, 0.0, 64.0), &[kv("_light", "255 255 255 200")]).unwrap();
        // Named lights never merge.
        doc.create_point_entity("light", DVec3::new(900.0, 0.0, 64.0), &[kv("_light", "255 255 255 200"), kv("targetname", "n")]).unwrap();
        doc.create_point_entity("light", DVec3::new(905.0, 0.0, 64.0), &[kv("_light", "255 255 255 200"), kv("targetname", "n")]).unwrap();
        // Different falloff: never offered, merging would change the reach (CSEET filter over upstream's pairs).
        doc.create_point_entity("light", DVec3::new(1300.0, 0.0, 64.0), &[kv("_light", "255 255 255 200"), kv("_fifty_percent_distance", "100")]).unwrap();
        doc.create_point_entity("light", DVec3::new(1305.0, 0.0, 64.0), &[kv("_light", "255 255 255 200"), kv("_fifty_percent_distance", "300")]).unwrap();
        let r = doc.light_usage(32);
        assert_eq!(r.mergeable, vec![vec![a, b]], "[keep, remove]: the brighter light is kept");
        assert_eq!(r.removable_by_merging(), 1);
        let audit = optimize_audit(&doc, 32);
        let found: Vec<Vec<Id>> = audit
            .findings
            .iter()
            .filter(|f| f.code == "light_redundant")
            .map(|f| f.objects.iter().filter_map(|o| if let ObjRef::Entity(id) = o { Some(*id) } else { None }).collect())
            .collect();
        assert_eq!(r.mergeable, found, "light_usage lists the ids of audit_lights");
        assert_eq!(doc.light_merge_fixes(), audit.fixes_for(&["merge"]), "and the same merge fix");
        let (undo, _) = doc.history_len();
        doc.apply_light_fixes(&doc.light_merge_fixes()).unwrap();
        assert_eq!(doc.history_len().0, undo + 1, "one undo step");
        assert!(doc.light_usage(32).mergeable.is_empty());
        assert_eq!(doc.scene.entities.get(&a).unwrap().entity.get("_light"), Some("255 255 255 300"));
        assert!(doc.scene.entities.get(&b).is_none());
    }

    #[test]
    fn switchable_names_has_one_counter_for_every_reader() {
        let mut doc = Document::new_empty();
        for (i, name) in ["hall", "Hall ", "door", "lab"].iter().enumerate() {
            doc.create_point_entity("light", DVec3::new(i as f64 * 600.0, 0.0, 64.0), &[kv("_light", "255 255 255 200"), kv("targetname", name)]).unwrap();
        }
        // A named light_spot with no _light value still takes a style; other classes and blank names do not.
        doc.create_point_entity("light_spot", DVec3::new(0.0, 900.0, 64.0), &[kv("targetname", "spot")]).unwrap();
        doc.create_point_entity("light_dynamic", DVec3::new(0.0, 1800.0, 64.0), &[kv("targetname", "dyn")]).unwrap();
        doc.create_point_entity("light", DVec3::new(0.0, 2700.0, 64.0), &[kv("_light", "255 255 255 200"), kv("targetname", "  ")]).unwrap();
        let s = switchable_names(doc.entity_list().into_iter());
        assert_eq!(s.names.iter().map(String::as_str).collect::<Vec<_>>(), ["door", "hall", "lab", "spot"]);
        assert_eq!(s.lights.len(), 5);
        let r = doc.light_usage(4);
        assert_eq!((r.switchable_names, r.named_lights), (4, 5));
        assert_eq!(r.switchable_level(), SwitchableLevel::Near);
        let finding = |max| optimize_audit(&doc, max).findings.into_iter().find(|f| f.code == "lights_switchable");
        assert_eq!(finding(4).expect("near the limit").arg(0), "4", "Optimize the map counts the same names");
        assert!(finding(32).is_none());
        assert_eq!(finding(3).expect("over").impact, crate::optimize::Impact::High);
        assert_eq!(
            [switchable_level(24, 32), switchable_level(25, 32), switchable_level(32, 32), switchable_level(33, 32)],
            [SwitchableLevel::Ok, SwitchableLevel::Near, SwitchableLevel::Near, SwitchableLevel::Over]
        );
        let snap = crate::limits::snapshot::MapSnapshot::capture(&doc);
        let live = |max| {
            crate::limits::checks::check_snapshot(&snap, &crate::limits::checks::NoKnowledge, &crate::limits::checks::CheckOptions { max_switchable_lights: max, ..Default::default() })
                .into_iter()
                .find(|p| p.code == "too_many_named_lights")
        };
        assert!(live(4).is_none(), "the live check is an error only above the limit");
        assert_eq!(live(3).expect("over the limit").objects.len(), 5);
    }

    #[test]
    fn emits_follows_the_one_lamp_word_list_unless_the_map_has_words() {
        let d = LightAuditSettings::default();
        for m in ["models/props_c17/light_cagelight02_on.mdl", "models\\props\\Wall_Sconce01.mdl", "models/x/fixture_a.mdl"] {
            assert_eq!(d.emits(m), crate::optimize::lights::lamp_model(&m.replace('\\', "/")), "{m}");
            assert!(d.emits(m), "{m}");
        }
        // Upstream's exclusions apply, and the folder name does not count.
        assert!(!d.emits("models/props/lightswitch01.mdl") && !d.emits("models/lighthouse/lighthouse.mdl"));
        assert!(!d.emits("models\\lights\\crate.mdl"));
        // CSEET extras: monitors, screens, lit signs and emergency lights glow by default; the lamp list itself is upstream's.
        for m in ["models/props_lab/monitor01a.mdl", "models/props/tv_screen.mdl", "models/props/exit_sign_lit.mdl", "models/props/emergency_box.mdl"] {
            assert!(d.emits(m) && !crate::optimize::lights::lamp_model(m), "{m}");
        }
        assert!(!d.emits("models/props/lightswitch_emergency.mdl"));
        let words = default_model_words();
        assert!(words.starts_with(&crate::optimize::lights::LAMP_WORDS) && words.ends_with(&EXTRA_GLOW_WORDS));
        let own = LightAuditSettings { model_words: vec!["monitor".into()], ..LightAuditSettings::default() };
        assert!(own.emits("models/props_lab/monitor01a.mdl") && !own.emits("models/props/wall_lamp01.mdl"));
    }

    #[test]
    fn blocks_saved_before_the_merge_read_the_same() {
        // A map saved by the lighting audit before the lamp word lists were merged: nothing to migrate.
        let old = r#"world { "id" "1" "classname" "worldspawn" }
lightaudit_plus { "glow_tag" "bs_glow" "glow_visgroup" "My glows" "glow_kind" "light" "glow_material" "sprites/glow01.vmt" "glow_scale" "0.5" "glow_color" "10 20 30" "glow_brightness" "90" "glow_min_distance" "32" "glow_model_words" "monitor screen sign_lit" "min_scale" "64" "visgroup_tags" "bs_glow other" }"#;
        let doc = Document::from_map(hp_vmf::parse(old).unwrap());
        let s = doc.light_audit_settings();
        assert_eq!(s.model_words, ["monitor", "screen", "sign_lit"], "the map's own words are kept");
        assert_eq!((s.glow.tag_key.as_str(), s.glow.visgroup.as_str(), s.glow.sprites), ("bs_glow", "My glows", false));
        assert_eq!((s.glow.color, s.glow.brightness, s.glow.min_distance, s.min_scale), ([10, 20, 30], 90.0, 32.0, 64));
        assert_eq!(s.tags, ["bs_glow", "other"]);
        assert!(s.emits("models/props_lab/monitor01a.mdl") && !s.emits("models/props/wall_lamp01.mdl"));
        let reopened = Document::from_map(hp_vmf::parse(&hp_vmf::write(&doc.to_map())).unwrap());
        assert_eq!(reopened.light_audit_settings(), s, "and written back unchanged");
        // No words saved (the usual case): the map follows the one built-in list from now on.
        let plain = Document::from_map(hp_vmf::parse(r#"world { "id" "1" "classname" "worldspawn" } lightaudit_plus { "glow_tag" "hp_glow" "glow_model_words" "" }"#).unwrap());
        let p = plain.light_audit_settings();
        assert!(p.model_words.is_empty() && p.emits("models/props/wall_sconce01.mdl"));
    }
}
