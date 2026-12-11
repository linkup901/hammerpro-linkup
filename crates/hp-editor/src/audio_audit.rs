//! CSEET: audio audit, ported from the Map Audit Tool's audio tools (audio QA, footstep check, occlusion check,
//! sound portals, acoustic probes, ambient suggestions) and made generic: nothing here knows a game, a mod or a
//! file path. What the mounted content says (sound files, soundscripts, soundscapes, material surfaceprops) comes
//! through [`AudioContent`]; without it the checks that need content are skipped, never guessed.
//!
//! Geometry is read from a [`MapSnapshot`]: world and detail brushes block sound and rays, faces facing up are
//! walkable, and a probe grid over them stands for "where the player can be". Every estimate is approximate (Source
//! 2013 has no material-aware occlusion and no real reverb tracing); the reports say what to look at, and every
//! change is one undo step.

use std::collections::{BTreeMap, HashMap, HashSet};

use glam::DVec3;
use hp_geom::{Aabb, Plane};
use hp_vmf::Entity;

use crate::limits::checks::{CheckKnowledge, MaterialFacts};
use crate::limits::snapshot::MapSnapshot;
use crate::problems::{Problem, Severity};
use crate::scene::Owner;
use crate::selection::{FaceRef, ObjRef};
use crate::{Document, EditError, EditResult, Id};

/// Characters Source allows in front of a sound path (channel and spatial flags).
pub const SOUND_PREFIX: &str = "*#@><^)}$!?&~`+%";
/// Player ear height above the floor.
pub const EAR_HEIGHT: f64 = 64.0;
/// Rays longer than this count as escaping (open air).
pub const MAX_RAY: f64 = 2048.0;
/// A ray hitting within this distance counts as enclosing the probe.
pub const ENCLOSED_DISTANCE: f64 = 768.0;
/// Metres per Hammer unit.
pub const METRES_PER_UNIT: f64 = 0.01905;
/// Default keyvalue that tags what the ambient tool adds.
pub const DEFAULT_AMBIENT_TAG: &str = "hp_ambient";
/// Default visgroup of what the ambient tool adds.
pub const DEFAULT_AMBIENT_VISGROUP: &str = "Ambient sounds";
/// Default ambient_generic radius (the engine's own default).
pub const AMBIENT_DEFAULT_RADIUS: f64 = 1250.0;
/// Default env_soundscape radius (the engine's own default).
pub const SOUNDSCAPE_DEFAULT_RADIUS: f64 = 128.0;
/// Sample rates the engine plays without resampling.
pub const SOURCE_RATES: [u32; 3] = [11_025, 22_050, 44_100];

// ---------------------------------------------------------------------------------------------------------------
// Content

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundKind {
    Wav,
    Mp3,
    Other,
}

/// What the header of a sound file says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundFile {
    pub kind: SoundKind,
    pub rate: Option<u32>,
    pub channels: Option<u16>,
    /// A wav with a cue or smpl chunk (the engine loops it).
    pub loop_marker: bool,
}

/// Reads the header of a sound file (wav chunks, the first mp3 frame).
pub fn sound_file_info(path: &str, bytes: &[u8]) -> SoundFile {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".mp3") {
        let head = &bytes[..bytes.len().min(8192)];
        let mut rate = None;
        let mut i = if head.starts_with(b"ID3") && head.len() >= 10 {
            10 + ((usize::from(head[6] & 0x7f) << 21)
                | (usize::from(head[7] & 0x7f) << 14)
                | (usize::from(head[8] & 0x7f) << 7)
                | usize::from(head[9] & 0x7f))
        } else {
            0
        };
        let body = if i < bytes.len() { &bytes[i..bytes.len().min(i + 8192)] } else { &[][..] };
        i = 0;
        while i + 2 < body.len() {
            if body[i] == 0xff && (body[i + 1] & 0xe0) == 0xe0 {
                let version = (body[i + 1] >> 3) & 3;
                let idx = (body[i + 2] >> 2) & 3;
                let base = match idx {
                    0 => Some(44_100),
                    1 => Some(48_000),
                    2 => Some(32_000),
                    _ => None,
                };
                rate = base.map(|r| match version {
                    3 => r,
                    2 => r / 2,
                    _ => r / 4,
                });
                if rate.is_some() {
                    break;
                }
            }
            i += 1;
        }
        return SoundFile { kind: SoundKind::Mp3, rate, channels: None, loop_marker: false };
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" {
        let (mut i, mut rate, mut channels, mut looped) = (12usize, None, None, false);
        while i + 8 <= bytes.len() {
            let id = &bytes[i..i + 4];
            let n = u32::from_le_bytes([bytes[i + 4], bytes[i + 5], bytes[i + 6], bytes[i + 7]]) as usize;
            if id == b"fmt " && i + 16 <= bytes.len() {
                channels = Some(u16::from_le_bytes([bytes[i + 10], bytes[i + 11]]));
                rate = Some(u32::from_le_bytes([bytes[i + 12], bytes[i + 13], bytes[i + 14], bytes[i + 15]]));
            }
            if id == b"cue " || id == b"smpl" {
                looped = true;
            }
            let next = i.saturating_add(8).saturating_add(n).saturating_add(n & 1);
            if next <= i {
                break;
            }
            i = next;
        }
        return SoundFile { kind: SoundKind::Wav, rate, channels, loop_marker: looped };
    }
    SoundFile { kind: SoundKind::Other, rate: None, channels: None, loop_marker: false }
}

/// A soundscape as the mounted scripts define it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SoundscapeFacts {
    pub dsp: Option<i32>,
    /// Every wave its rules play (not the nested soundscapes').
    pub waves: Vec<String>,
    /// Soundscapes it plays with playsoundscape.
    pub nested: Vec<String>,
    /// Defined in the map's own soundscape file.
    pub map_file: bool,
}

/// What the mounted content knows. Every method answers `None` when the content cannot tell (nothing
/// mounted); [`mounted`](AudioContent::mounted) says whether a `None` from `sound_file`/`soundscript`/`soundscape`
/// means "missing".
pub trait AudioContent: Sync {
    fn mounted(&self) -> bool {
        false
    }
    /// The header of `sound/<path>` (path without prefix characters), `None` when it is not there.
    fn sound_file(&self, _path: &str) -> Option<SoundFile> {
        None
    }
    /// The waves of a soundscript entry, `None` when the name is not defined.
    fn soundscript(&self, _name: &str) -> Option<Vec<String>> {
        None
    }
    /// A soundscape the map can use, `None` when the name is not loaded for this map.
    fn soundscape(&self, _name: &str) -> Option<SoundscapeFacts> {
        None
    }
    /// The $surfaceprop of a material: `None` unknown material, `Some(None)` no surfaceprop.
    fn surfaceprop(&self, _material: &str) -> Option<Option<String>> {
        None
    }
    /// Looping sounds of the mounted content for an ambient kind, best first.
    fn loop_candidates(&self, _kind: AmbientKind) -> Vec<String> {
        Vec::new()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoAudioContent;

impl AudioContent for NoAudioContent {}

/// A sound path as the engine reads it (prefix characters off, forward slashes, lower case).
pub fn clean_sound_path(s: &str) -> String {
    s.trim().trim_start_matches(|c| SOUND_PREFIX.contains(c)).replace('\\', "/").to_ascii_lowercase()
}

pub fn is_sound_file(s: &str) -> bool {
    let l = s.trim().to_ascii_lowercase();
    l.ends_with(".wav") || l.ends_with(".mp3") || l.ends_with(".ogg")
}

// ---------------------------------------------------------------------------------------------------------------
// Surface families

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Family {
    Concrete,
    Rock,
    Gravel,
    Dirt,
    Grass,
    Sand,
    Snow,
    Metal,
    Wood,
    Glass,
    Tile,
    Plaster,
    Carpet,
    Water,
    Fence,
    Other,
}

impl Family {
    pub fn id(self) -> &'static str {
        match self {
            Family::Concrete => "concrete",
            Family::Rock => "rock",
            Family::Gravel => "gravel",
            Family::Dirt => "dirt",
            Family::Grass => "grass",
            Family::Sand => "sand",
            Family::Snow => "snow",
            Family::Metal => "metal",
            Family::Wood => "wood",
            Family::Glass => "glass",
            Family::Tile => "tile",
            Family::Plaster => "plaster",
            Family::Carpet => "carpet",
            Family::Water => "water",
            Family::Fence => "fence",
            Family::Other => "other",
        }
    }

    /// The family of a surfaceprop name (Source's surfaceproperties names and their usual variants).
    pub fn of_surfaceprop(prop: &str) -> Family {
        let p = prop.trim().to_ascii_lowercase();
        let has = |w: &str| p.contains(w);
        if has("chainlink") || has("grate") || has("fence") {
            Family::Fence
        } else if has("metal") || has("steel") || has("iron") || has("ladder") || has("vent") || has("canister") || has("roller") || has("weapon") || has("solidmetal") {
            Family::Metal
        } else if has("wood") || has("crate") {
            Family::Wood
        } else if has("glass") || has("window") {
            Family::Glass
        } else if has("ceiling_tile") || has("tile") || has("porcelain") || has("ceramic") {
            Family::Tile
        } else if has("plaster") || has("drywall") || has("cardboard") || has("paper") {
            Family::Plaster
        } else if has("carpet") || has("cloth") || has("rubber") || has("upholstery") {
            Family::Carpet
        } else if has("gravel") {
            Family::Gravel
        } else if has("grass") || has("foliage") || has("leaves") {
            Family::Grass
        } else if has("dirt") || has("mud") || has("soil") {
            Family::Dirt
        } else if has("sand") {
            Family::Sand
        } else if has("snow") || has("ice") {
            Family::Snow
        } else if has("water") || has("slosh") || has("wade") {
            Family::Water
        } else if has("rock") || has("boulder") || has("stone") {
            Family::Rock
        } else if has("concrete") || has("brick") || has("asphalt") || has("default") || p.is_empty() {
            Family::Concrete
        } else {
            Family::Other
        }
    }

    /// The family a material name suggests, when its name says so clearly.
    pub fn of_material_name(material: &str) -> Option<Family> {
        let m = material.trim().replace('\\', "/").to_ascii_lowercase();
        let has = |w: &str| m.contains(w);
        let fam = if has("grass") || has("lawn") || has("moss") {
            Family::Grass
        } else if has("gravel") {
            Family::Gravel
        } else if has("dirt") || has("mud") || has("soil") || has("ground/") {
            Family::Dirt
        } else if has("sand") && !has("sandstone") {
            Family::Sand
        } else if has("snow") || has("/ice") {
            Family::Snow
        } else if has("carpet") || has("rug") {
            Family::Carpet
        } else if has("chainlink") || has("metalgrate") || has("grating") {
            Family::Fence
        } else if has("metal") || has("steel") || has("rust") || has("/iron") {
            Family::Metal
        } else if has("wood") || has("plank") {
            Family::Wood
        } else if has("tile") {
            Family::Tile
        } else if has("glass") {
            Family::Glass
        } else if has("plaster") || has("drywall") {
            Family::Plaster
        } else if has("rock") || has("cliff") || has("stone") || has("boulder") {
            Family::Rock
        } else if has("concrete") || has("cement") || has("asphalt") || has("brick") || has("pavement") || has("sidewalk") {
            Family::Concrete
        } else {
            return None;
        };
        Some(fam)
    }

    /// Whether footsteps of `b` are acceptable on a surface that looks like `self`.
    pub fn compatible(self, b: Family) -> bool {
        let group = |f: Family| match f {
            Family::Grass | Family::Dirt => 1,
            Family::Concrete | Family::Rock | Family::Plaster => 2,
            Family::Metal | Family::Fence => 3,
            f => 10 + f as i32,
        };
        self == b
            || group(self) == group(b)
            || (self == Family::Gravel && matches!(b, Family::Dirt | Family::Rock | Family::Concrete))
            || (b == Family::Gravel && matches!(self, Family::Dirt | Family::Rock | Family::Concrete))
    }

    /// Wall transmission loss in dB of one wall of this family (16 units thick).
    pub fn wall_db(self) -> f64 {
        match self {
            Family::Concrete | Family::Tile => 30.0,
            Family::Rock | Family::Dirt | Family::Grass | Family::Sand | Family::Snow | Family::Gravel => 35.0,
            Family::Metal => 22.0,
            Family::Plaster => 18.0,
            Family::Wood => 12.0,
            Family::Carpet => 15.0,
            Family::Glass => 8.0,
            Family::Fence => 3.0,
            Family::Water => 10.0,
            Family::Other => 25.0,
        }
    }

    /// Sound absorption coefficient (mid frequencies).
    pub fn absorption(self) -> f64 {
        match self {
            Family::Concrete | Family::Tile | Family::Water => 0.02,
            Family::Rock | Family::Glass => 0.03,
            Family::Metal | Family::Plaster | Family::Fence => 0.05,
            Family::Wood => 0.1,
            Family::Gravel => 0.25,
            Family::Carpet | Family::Dirt => 0.3,
            Family::Grass | Family::Sand => 0.4,
            Family::Snow => 0.5,
            Family::Other => 0.05,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Settings

/// Extra block of the map that keeps the audio audit settings.
pub const AUDIO_AUDIT_BLOCK: &str = "audioaudit_plus";
const AUDIO_AUDIT_LABEL: &str = "Edit audio audit settings";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AmbientKind {
    Water,
    Fire,
    Machine,
    Buzz,
}

impl AmbientKind {
    pub const ALL: [AmbientKind; 4] = [AmbientKind::Water, AmbientKind::Fire, AmbientKind::Machine, AmbientKind::Buzz];

    pub fn id(self) -> &'static str {
        match self {
            AmbientKind::Water => "water",
            AmbientKind::Fire => "fire",
            AmbientKind::Machine => "machine",
            AmbientKind::Buzz => "buzz",
        }
    }

    pub fn parse(s: &str) -> Option<AmbientKind> {
        Self::ALL.into_iter().find(|k| k.id().eq_ignore_ascii_case(s.trim()))
    }

    /// Default (radius, volume 0-10) of a new ambient_generic of this kind.
    pub fn defaults(self) -> (f64, f64) {
        match self {
            AmbientKind::Water => (640.0, 4.0),
            AmbientKind::Fire => (400.0, 6.0),
            AmbientKind::Machine => (512.0, 5.0),
            AmbientKind::Buzz => (192.0, 3.0),
        }
    }

    /// Words of looping sound names that fit the kind (used to pick from the mounted content).
    pub fn sound_words(self) -> &'static [&'static str] {
        match self {
            AmbientKind::Water => &["water", "stream", "river", "creek", "drip"],
            AmbientKind::Fire => &["fire", "flame", "burn"],
            AmbientKind::Machine => &["machine", "generator", "motor", "engine", "pump", "turbine", "hum"],
            AmbientKind::Buzz => &["fluorescent", "flourescent", "buzz", "hum", "electric"],
        }
    }

    /// Model name words of props that make this sound.
    pub fn model_words(self) -> &'static [&'static str] {
        match self {
            AmbientKind::Water => &["fountain", "waterfall"],
            AmbientKind::Fire => &["fire", "torch", "brazier", "campfire", "burning"],
            AmbientKind::Machine => &["generator", "pump", "turbine", "transformer", "fan", "motor", "compressor", "engine"],
            AmbientKind::Buzz => &["fluorescent", "flourescent", "neon"],
        }
    }
}

/// Per-map settings of the audio audit tools (the defaults the tools use when a call does not say).
#[derive(Clone, Debug, PartialEq)]
pub struct AudioAuditSettings {
    /// Keyvalue that marks the entities the ambient tool adds.
    pub ambient_tag: String,
    /// Visgroup of the entities the ambient tool adds.
    pub ambient_visgroup: String,
    /// Probe grid spacing in units.
    pub probe_spacing: f64,
    /// Most probes per map (the spacing grows past it).
    pub max_probes: usize,
    /// Wall loss (dB) from which an audible sound counts as leaking.
    pub leak_db: f64,
    /// Sounds per ambient kind (empty: picked from the mounted content).
    pub sounds: BTreeMap<AmbientKind, Vec<String>>,
    /// Ambient kinds never suggested.
    pub skip_kinds: Vec<AmbientKind>,
    /// Soundscape placed in quiet areas (no soundscape, no ambient_generic); empty: quiet areas are only listed.
    pub quiet_soundscape: String,
}

impl Default for AudioAuditSettings {
    fn default() -> Self {
        Self {
            ambient_tag: DEFAULT_AMBIENT_TAG.to_owned(),
            ambient_visgroup: DEFAULT_AMBIENT_VISGROUP.to_owned(),
            probe_spacing: 256.0,
            max_probes: 3000,
            leak_db: 20.0,
            sounds: BTreeMap::new(),
            skip_kinds: Vec::new(),
            quiet_soundscape: String::new(),
        }
    }
}

pub fn one_word(v: &str) -> Option<String> {
    let v = v.trim();
    (!v.is_empty() && v.len() <= 64 && !v.contains(char::is_whitespace) && !v.contains('"')).then(|| v.to_owned())
}

impl AudioAuditSettings {
    pub fn from_block(b: &hp_kv::Block) -> Self {
        let d = Self::default();
        let f = |k: &str, def: f64, lo: f64, hi: f64| {
            b.get(k).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite()).map_or(def, |v| v.clamp(lo, hi))
        };
        let mut sounds = BTreeMap::new();
        for k in AmbientKind::ALL {
            let list: Vec<String> = b
                .get(&format!("sounds_{}", k.id()))
                .unwrap_or("")
                .split_whitespace()
                .filter_map(one_word)
                .map(|w| w.replace('\\', "/"))
                .take(32)
                .collect();
            if !list.is_empty() {
                sounds.insert(k, list);
            }
        }
        Self {
            ambient_tag: b.get("ambient_tag").and_then(one_word).unwrap_or(d.ambient_tag),
            ambient_visgroup: b
                .get("ambient_visgroup")
                .map(str::trim)
                .filter(|v| !v.is_empty() && v.len() <= 128 && !v.contains('"'))
                .map_or(d.ambient_visgroup, str::to_owned),
            probe_spacing: f("probe_spacing", d.probe_spacing, 64.0, 2048.0),
            max_probes: f("max_probes", d.max_probes as f64, 100.0, 50_000.0) as usize,
            leak_db: f("leak_db", d.leak_db, 3.0, 120.0),
            sounds,
            skip_kinds: b.get("skip_kinds").unwrap_or("").split_whitespace().filter_map(AmbientKind::parse).collect(),
            quiet_soundscape: b.get("quiet_soundscape").and_then(one_word).unwrap_or_default(),
        }
    }

    pub fn write_to(&self, b: &mut hp_kv::Block) {
        b.set("ambient_tag", self.ambient_tag.clone());
        b.set("ambient_visgroup", self.ambient_visgroup.replace('"', ""));
        b.set("probe_spacing", format!("{}", self.probe_spacing));
        b.set("max_probes", self.max_probes.to_string());
        b.set("leak_db", format!("{}", self.leak_db));
        for k in AmbientKind::ALL {
            b.set(&format!("sounds_{}", k.id()), self.sounds.get(&k).map(|v| v.join(" ")).unwrap_or_default());
        }
        b.set("skip_kinds", self.skip_kinds.iter().map(|k| k.id()).collect::<Vec<_>>().join(" "));
        b.set("quiet_soundscape", self.quiet_soundscape.clone());
    }
}

impl Document {
    pub fn audio_audit_settings(&self) -> AudioAuditSettings {
        self.extra_block(AUDIO_AUDIT_BLOCK).map(AudioAuditSettings::from_block).unwrap_or_default()
    }

    /// Stores the audio audit settings in the map, one undo step. Returns false when nothing changed.
    pub fn set_audio_audit_settings(&mut self, s: &AudioAuditSettings) -> EditResult<bool> {
        let mut block =
            self.extra_block(AUDIO_AUDIT_BLOCK).cloned().unwrap_or_else(|| hp_kv::Block::new(AUDIO_AUDIT_BLOCK));
        s.write_to(&mut block);
        if self.extra_block(AUDIO_AUDIT_BLOCK) == Some(&block) {
            return Ok(false);
        }
        self.tx(AUDIO_AUDIT_LABEL, |doc| doc.set_extra_block(AUDIO_AUDIT_BLOCK, block)).map(|()| true)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Audio QA (entities and scripts)

#[derive(Clone, Debug, PartialEq)]
pub struct AudioIssue {
    pub severity: Severity,
    pub code: &'static str,
    pub message: String,
    pub objects: Vec<Id>,
    /// The sound, soundscape or file concerned.
    pub detail: String,
}

fn issue(severity: Severity, code: &'static str, message: String, objects: Vec<Id>, detail: &str) -> AudioIssue {
    AudioIssue { severity, code, message, objects, detail: detail.to_owned() }
}

fn int_key(e: &Entity, k: &str) -> i64 {
    e.get(k).and_then(|v| v.trim().parse::<f64>().ok()).map_or(0, |v| v as i64)
}

fn f64_key(e: &Entity, k: &str) -> Option<f64> {
    e.get(k).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite())
}

fn class_is(e: &Entity, c: &str) -> bool {
    e.classname.eq_ignore_ascii_case(c)
}

fn where_of(e: &Entity) -> String {
    let name = e.get("targetname").unwrap_or("").trim();
    let o = e.origin().unwrap_or(DVec3::ZERO);
    if name.is_empty() {
        format!("{} {} at {:.0} {:.0} {:.0}", e.classname, e.id, o.x, o.y, o.z)
    } else {
        format!("{} '{name}' at {:.0} {:.0} {:.0}", e.classname, o.x, o.y, o.z)
    }
}

pub const SOUNDSCAPE_CLASSES: [&str; 3] = ["env_soundscape", "env_soundscape_triggerable", "env_soundscape_proxy"];

fn is_soundscape_entity(e: &Entity) -> bool {
    SOUNDSCAPE_CLASSES.iter().any(|c| class_is(e, c))
}

/// Entity and script checks (no geometry). `content` may know nothing: then only the checks that need no content run.
pub fn audio_qa_entities<'a>(ents: impl Iterator<Item = &'a Entity>, content: &dyn AudioContent) -> Vec<AudioIssue> {
    let ents: Vec<&Entity> = ents.collect();
    let mounted = content.mounted();
    let mut out = Vec::new();
    let names: HashSet<String> =
        ents.iter().filter_map(|e| e.get("targetname")).map(|n| n.trim().to_ascii_lowercase()).collect();
    let mut used_files: BTreeMap<String, Vec<Id>> = BTreeMap::new();
    let mut used_scapes: BTreeMap<String, Vec<Id>> = BTreeMap::new();
    let triggerables: HashSet<String> = ents
        .iter()
        .filter(|e| class_is(e, "env_soundscape_triggerable"))
        .filter_map(|e| e.get("targetname"))
        .map(|n| n.trim().to_ascii_lowercase())
        .collect();
    for e in &ents {
        let w = where_of(e);
        if class_is(e, "ambient_generic") {
            let msg = e.get("message").unwrap_or("").trim();
            let fl = int_key(e, "spawnflags");
            if msg.is_empty() {
                out.push(issue(Severity::Warning, "ambient_no_sound", format!("{w}: ambient_generic has no sound"), vec![e.id], ""));
                continue;
            }
            if fl & 16 != 0 && e.get("targetname").is_none_or(|n| n.trim().is_empty()) {
                out.push(issue(
                    Severity::Warning,
                    "ambient_silent_unnamed",
                    format!("{w}: Start Silent with no name, nothing can switch it on"),
                    vec![e.id],
                    msg,
                ));
            }
            if let Some(src) = e.get("SourceEntityName").map(str::trim).filter(|s| !s.is_empty())
                && !names.contains(&src.to_ascii_lowercase())
                && !src.starts_with('!')
            {
                out.push(issue(
                    Severity::Warning,
                    "ambient_bad_source",
                    format!("{w}: SourceEntityName '{src}' names no entity, the sound plays at the ambient_generic"),
                    vec![e.id],
                    src,
                ));
            }
            if is_sound_file(msg) {
                let path = clean_sound_path(msg);
                used_files.entry(path.clone()).or_default().push(e.id);
                if !mounted {
                    continue;
                }
                let Some(info) = content.sound_file(&path) else {
                    out.push(issue(Severity::Error, "ambient_missing_file", format!("{w}: sound file missing: {msg}"), vec![e.id], msg));
                    continue;
                };
                let looped = fl & 32 == 0;
                if looped && info.kind == SoundKind::Mp3 {
                    out.push(issue(
                        Severity::Warning,
                        "ambient_loop_mp3",
                        format!("{w}: looped ambient_generic plays an mp3 (mp3s do not loop, it plays once)"),
                        vec![e.id],
                        msg,
                    ));
                } else if looped && info.kind == SoundKind::Wav && !info.loop_marker {
                    out.push(issue(
                        Severity::Warning,
                        "ambient_loop_no_marker",
                        format!("{w}: looped ambient_generic, but the wav has no loop marker (it plays once)"),
                        vec![e.id],
                        msg,
                    ));
                } else if !looped && info.loop_marker {
                    out.push(issue(
                        Severity::Warning,
                        "ambient_noloop_marker",
                        format!("{w}: 'Is NOT looped' is set but the wav has a loop marker (it never stops by itself)"),
                        vec![e.id],
                        msg,
                    ));
                }
                if info.kind == SoundKind::Wav
                    && info.channels == Some(2)
                    && fl & 1 == 0
                    && !msg.trim_start().starts_with(['*', '#', ')'])
                {
                    out.push(issue(
                        Severity::Info,
                        "ambient_stereo_positional",
                        format!("{w}: stereo wav on a positional ambient_generic (heard without 3D placement)"),
                        vec![e.id],
                        msg,
                    ));
                }
            } else if mounted {
                match content.soundscript(msg) {
                    None => out.push(issue(
                        Severity::Error,
                        "ambient_bad_soundscript",
                        format!("{w}: soundscript name not defined: {msg}"),
                        vec![e.id],
                        msg,
                    )),
                    Some(waves) => {
                        for wv in waves {
                            used_files.entry(clean_sound_path(&wv)).or_default().push(e.id);
                        }
                    }
                }
            }
        } else if is_soundscape_entity(e) {
            if class_is(e, "env_soundscape_proxy") {
                let main = e.get("MainSoundscapeName").unwrap_or("").trim();
                if main.is_empty() || !names.contains(&main.to_ascii_lowercase()) {
                    out.push(issue(
                        Severity::Error,
                        "soundscape_proxy_target",
                        format!("{w}: env_soundscape_proxy names no soundscape entity ('{main}')"),
                        vec![e.id],
                        main,
                    ));
                }
                continue;
            }
            let s = e.get("soundscape").unwrap_or("").trim();
            if s.is_empty() {
                out.push(issue(Severity::Warning, "soundscape_no_name", format!("{w}: no soundscape set"), vec![e.id], ""));
                continue;
            }
            used_scapes.entry(s.to_ascii_lowercase()).or_default().push(e.id);
            if mounted && content.soundscape(s).is_none() {
                out.push(issue(
                    Severity::Error,
                    "soundscape_missing",
                    format!("{w}: soundscape '{s}' is not loaded for this map (not in the map's soundscape file nor the manifest)"),
                    vec![e.id],
                    s,
                ));
            }
        } else if class_is(e, "trigger_soundscape") {
            let t = e.get("soundscape").unwrap_or("").trim();
            if t.is_empty() || !triggerables.contains(&t.to_ascii_lowercase()) {
                out.push(issue(
                    Severity::Error,
                    "trigger_soundscape_target",
                    format!("{w}: trigger_soundscape names no env_soundscape_triggerable ('{t}')"),
                    vec![e.id],
                    t,
                ));
            }
        }
    }
    if mounted {
        // Soundscapes the map uses: their waves and nested names, and the formats of every used file.
        let mut seen: HashSet<String> = HashSet::new();
        let mut todo: Vec<(String, Vec<Id>)> = used_scapes.into_iter().collect();
        while let Some((name, ids)) = todo.pop() {
            if !seen.insert(name.clone()) || seen.len() > 512 {
                continue;
            }
            let Some(f) = content.soundscape(&name) else { continue };
            for wv in &f.waves {
                let p = clean_sound_path(wv);
                if p.is_empty() {
                    continue;
                }
                if content.sound_file(&p).is_none() {
                    out.push(issue(
                        Severity::Error,
                        "soundscape_wave_missing",
                        format!("soundscape '{name}': wave missing: {wv}"),
                        ids.clone(),
                        wv,
                    ));
                } else {
                    used_files.entry(p).or_default().extend(ids.iter().copied());
                }
            }
            for n in &f.nested {
                if content.soundscape(n).is_none() {
                    out.push(issue(
                        Severity::Error,
                        "soundscape_nested_missing",
                        format!("soundscape '{name}': playsoundscape '{n}' is not defined"),
                        ids.clone(),
                        n,
                    ));
                } else {
                    todo.push((n.to_ascii_lowercase(), ids.clone()));
                }
            }
        }
        for (p, ids) in &used_files {
            let Some(info) = content.sound_file(p) else { continue };
            let mut ids = ids.clone();
            ids.sort_unstable();
            ids.dedup();
            match (info.kind, info.rate) {
                (SoundKind::Wav, Some(r)) if !SOURCE_RATES.contains(&r) => out.push(issue(
                    Severity::Warning,
                    "sound_rate",
                    format!("sound/{p}: wav at {r} Hz (the engine expects 11025, 22050 or 44100)"),
                    ids,
                    p,
                )),
                (SoundKind::Mp3, Some(r)) if r != 44_100 => out.push(issue(
                    Severity::Warning,
                    "sound_rate",
                    format!("sound/{p}: mp3 at {r} Hz (Source plays mp3 correctly only at 44.1 kHz)"),
                    ids,
                    p,
                )),
                _ => {}
            }
        }
    }
    out.extend(soundscape_radius_overlaps(&ents));
    out.sort_by_key(|i| std::cmp::Reverse(i.severity));
    out
}

/// env_soundscapes with different soundscapes whose origins lie inside each other's radius: which one plays
/// depends on where the player enters (cheap, no geometry).
pub fn soundscape_radius_overlaps(ents: &[&Entity]) -> Vec<AudioIssue> {
    let list: Vec<(&Entity, DVec3, f64, String)> = ents
        .iter()
        .filter(|e| class_is(e, "env_soundscape") || class_is(e, "env_soundscape_triggerable"))
        .filter_map(|e| {
            let o = e.origin()?;
            let r = f64_key(e, "radius").unwrap_or(SOUNDSCAPE_DEFAULT_RADIUS);
            let s = e.get("soundscape").unwrap_or("").trim().to_ascii_lowercase();
            (r > 0.0 && !s.is_empty()).then_some((*e, o, r, s))
        })
        .collect();
    let mut out = Vec::new();
    for i in 0..list.len() {
        for j in i + 1..list.len() {
            let (a, pa, ra, sa) = &list[i];
            let (b, pb, rb, sb) = &list[j];
            if sa == sb {
                continue;
            }
            let d = pa.distance(*pb);
            if d < ra.min(*rb) {
                out.push(issue(
                    Severity::Info,
                    "soundscape_overlap",
                    format!(
                        "{} and {} ({sa} / {sb}) are {d:.0} units apart, inside each other's radius: the one heard depends on where the player comes from",
                        where_of(a),
                        where_of(b)
                    ),
                    vec![a.id, b.id],
                    &format!("{sa} {sb}"),
                ));
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// Geometry

struct Blocker {
    aabb: Aabb,
    planes: Vec<Plane>,
    family: Family,
}

/// A walkable face (facing up).
#[derive(Clone, Debug)]
pub struct Floor {
    pub face: FaceRef,
    pub material: String,
    pub vertices: Vec<DVec3>,
    pub plane: Plane,
    pub area: f64,
    pub disp: bool,
}

const CELL: f64 = 256.0;

fn cell_of(p: DVec3) -> (i64, i64, i64) {
    let c = |v: f64| (v / CELL).floor().clamp(-1.0e6, 1.0e6) as i64;
    (c(p.x), c(p.y), c(p.z))
}

/// Brushes that block sound and the walkable faces, from a snapshot.
pub struct AudioWorld {
    blockers: Vec<Blocker>,
    cells: HashMap<(i64, i64, i64), Vec<u32>>,
    big: Vec<u32>,
    pub floors: Vec<Floor>,
    pub bounds: Aabb,
}

/// Brush entity classes whose brushes count as walls and floors.
const WALL_CLASSES: &[&str] = &[
    "func_detail",
    "func_brush",
    "func_wall",
    "func_door",
    "func_door_rotating",
    "func_illusionary",
    "func_lod",
    "func_movelinear",
];

impl AudioWorld {
    /// `surface` gives the family of a material (from its surfaceprop when known, else its name).
    pub fn build(snap: &MapSnapshot, k: &dyn CheckKnowledge, surface: &dyn Fn(&str) -> Family) -> AudioWorld {
        let classes: HashMap<Id, &str> = snap.entities.iter().map(|r| (r.entity.id, r.entity.classname.as_str())).collect();
        let mut facts_cache: HashMap<u32, MaterialFacts> = HashMap::new();
        let mut facts = |id: u32| {
            *facts_cache.entry(id).or_insert_with(|| {
                k.material(snap.material_display(id)).unwrap_or_else(|| MaterialFacts::guess(snap.material_key(id)))
            })
        };
        let mut fam_cache: HashMap<u32, Family> = HashMap::new();
        let mut w = AudioWorld { blockers: Vec::new(), cells: HashMap::new(), big: Vec::new(), floors: Vec::new(), bounds: Aabb::EMPTY };
        // The 3D skybox (around sky_camera) is not where the player walks.
        let sky: Vec<DVec3> = snap
            .entities
            .iter()
            .filter(|r| class_is(&r.entity, "sky_camera"))
            .filter_map(|r| r.entity.origin())
            .collect();
        for s in &snap.solids {
            if !s.geom.valid || !snap.is_visible(ObjRef::Solid(s.id)) {
                continue;
            }
            let ok_owner = match s.owner {
                Owner::World => true,
                Owner::Entity(e) => classes.get(&e).is_some_and(|c| WALL_CLASSES.iter().any(|w| c.eq_ignore_ascii_case(w))),
            };
            if !ok_owner {
                continue;
            }
            let in_sky = sky.iter().any(|c| s.bounds.expand(2048.0).contains_point(*c));
            let sides: Vec<MaterialFacts> = s.sides.iter().map(|x| facts(x.material)).collect();
            let disp = s.sides.iter().any(|x| x.disp);
            let sealing = !disp && sides.iter().all(|f| f.seals());
            let mut fam_area: HashMap<Family, f64> = HashMap::new();
            for f in &s.geom.faces {
                let Some(side) = s.sides.get(f.side_index) else { continue };
                let mf = sides[f.side_index];
                if mf.tool.is_some() {
                    continue;
                }
                let fam = *fam_cache.entry(side.material).or_insert_with(|| {
                    if mf.water { Family::Water } else { surface(snap.material_display(side.material)) }
                });
                let area = f.area();
                *fam_area.entry(fam).or_default() += area;
                if f.normal().z >= 0.7 && !mf.water && !in_sky && (!disp || side.disp) {
                    w.floors.push(Floor {
                        face: FaceRef { solid: s.id, side: f.side_index },
                        material: snap.material_display(side.material).to_owned(),
                        vertices: f.vertices.clone(),
                        plane: f.plane,
                        area,
                        disp: side.disp,
                    });
                }
            }
            if !sealing {
                continue;
            }
            let family = fam_area.into_iter().max_by(|a, b| a.1.total_cmp(&b.1)).map_or(Family::Concrete, |(f, _)| f);
            let i = w.blockers.len() as u32;
            let b = s.geom.aabb;
            w.bounds = w.bounds.union(&b);
            w.blockers.push(Blocker { aabb: b, planes: s.geom.faces.iter().map(|f| f.plane).collect(), family });
            let (a, z) = (cell_of(b.min), cell_of(b.max));
            let count = (z.0 - a.0 + 1) * (z.1 - a.1 + 1) * (z.2 - a.2 + 1);
            if count > 4096 {
                w.big.push(i);
                continue;
            }
            for x in a.0..=z.0 {
                for y in a.1..=z.1 {
                    for zz in a.2..=z.2 {
                        w.cells.entry((x, y, zz)).or_default().push(i);
                    }
                }
            }
        }
        w
    }

    pub fn blocker_count(&self) -> usize {
        self.blockers.len()
    }

    fn along(&self, a: DVec3, b: DVec3) -> Vec<u32> {
        let d = b - a;
        let steps = ((d.length() / (CELL * 0.25)).ceil() as usize).clamp(1, 8192);
        let mut out: Vec<u32> = Vec::new();
        let mut last = None;
        for i in 0..=steps {
            let c = cell_of(a + d * (i as f64 / steps as f64));
            if last == Some(c) {
                continue;
            }
            last = Some(c);
            if let Some(list) = self.cells.get(&c) {
                out.extend_from_slice(list);
            }
        }
        out.extend_from_slice(&self.big);
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Entry and exit of a segment start + dir * t, t in [0, max], through a blocker.
    fn clip(b: &Blocker, o: DVec3, d: DVec3, max: f64) -> Option<(f64, f64)> {
        let (mut t0, mut t1) = (0.0_f64, max);
        for p in &b.planes {
            let denom = p.normal.dot(d);
            let dist = p.distance(o);
            if denom.abs() < 1e-12 {
                if dist > 0.0 {
                    return None;
                }
                continue;
            }
            let t = -dist / denom;
            if denom < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
            if t0 > t1 {
                return None;
            }
        }
        (t1 - t0 > 0.01).then_some((t0, t1))
    }

    /// Whether a point lies inside a blocking brush.
    pub fn contains(&self, p: DVec3) -> bool {
        let list = self.cells.get(&cell_of(p)).map(Vec::as_slice).unwrap_or(&[]);
        list.iter().chain(self.big.iter()).any(|&i| {
            let b = &self.blockers[i as usize];
            b.aabb.contains_point(p) && b.planes.iter().all(|pl| pl.distance(p) < -0.01)
        })
    }

    /// Distance to the first blocker along a unit direction (and its family), within `max`.
    pub fn ray(&self, o: DVec3, dir: DVec3, max: f64) -> Option<(f64, Family)> {
        let len = dir.length();
        if len < 1e-9 || !o.is_finite() {
            return None;
        }
        let d = dir / len;
        self.along(o, o + d * max)
            .into_iter()
            .filter_map(|i| {
                let b = &self.blockers[i as usize];
                let (t0, _) = Self::clip(b, o, d, max)?;
                (t0 > 0.01).then_some((t0, b.family))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    pub fn clear(&self, a: DVec3, b: DVec3) -> bool {
        let len = a.distance(b);
        len < 1e-6 || self.ray(a, b - a, len).is_none_or(|(t, _)| t >= len - 0.5)
    }

    /// Transmission loss in dB along a segment and the number of separate walls crossed.
    pub fn wall_loss(&self, a: DVec3, b: DVec3) -> (f64, usize) {
        let len = a.distance(b);
        if len < 1e-6 {
            return (0.0, 0);
        }
        let d = (b - a) / len;
        let mut hits: Vec<(f64, f64, Family)> = self
            .along(a, b)
            .into_iter()
            .filter_map(|i| {
                let bl = &self.blockers[i as usize];
                Self::clip(bl, a, d, len).map(|(t0, t1)| (t0, t1, bl.family))
            })
            .collect();
        hits.sort_by(|x, y| x.0.total_cmp(&y.0));
        let (mut db, mut walls, mut last_exit) = (0.0, 0usize, f64::NEG_INFINITY);
        for (t0, t1, fam) in hits {
            let thick = (t1 - t0).max(0.0);
            if t0 > last_exit + 2.0 {
                walls += 1;
                db += fam.wall_db();
            }
            db += (thick / 16.0 - 1.0).max(0.0).min(20.0);
            last_exit = last_exit.max(t1);
        }
        (db, walls)
    }
}

fn point_in_poly_xy(p: DVec3, verts: &[DVec3]) -> bool {
    let n = verts.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (verts[i], verts[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Probe positions (ears) over the walkable faces on a grid of `spacing` units, at most `max` (the spacing grows).
pub fn probe_points(w: &AudioWorld, spacing: f64, max: usize) -> (Vec<(DVec3, FaceRef)>, f64) {
    let mut spacing = spacing.max(32.0);
    for _ in 0..8 {
        let mut seen: HashSet<(i64, i64, i64)> = HashSet::new();
        let mut out = Vec::new();
        let mut over = false;
        'floors: for f in &w.floors {
            if f.plane.normal.z.abs() < 1e-6 {
                continue;
            }
            let b = Aabb::from_points(f.vertices.iter().copied());
            let (x0, x1) = ((b.min.x / spacing).floor() as i64, (b.max.x / spacing).ceil() as i64);
            let (y0, y1) = ((b.min.y / spacing).floor() as i64, (b.max.y / spacing).ceil() as i64);
            if (x1 - x0) * (y1 - y0) > 1_000_000 {
                continue;
            }
            let mut any = false;
            for ix in x0..=x1 {
                for iy in y0..=y1 {
                    let (x, y) = ((ix as f64 + 0.5) * spacing, (iy as f64 + 0.5) * spacing);
                    let p = DVec3::new(x, y, 0.0);
                    if !point_in_poly_xy(p, &f.vertices) {
                        continue;
                    }
                    let z = (f.plane.dist - f.plane.normal.x * x - f.plane.normal.y * y) / f.plane.normal.z;
                    let ear = DVec3::new(x, y, z + EAR_HEIGHT);
                    let key = (ix, iy, (z / 96.0).round() as i64);
                    if !seen.insert(key) || w.contains(ear) || w.contains(DVec3::new(x, y, z + 8.0)) {
                        continue;
                    }
                    any = true;
                    out.push((ear, f.face));
                    if out.len() > max {
                        over = true;
                        break 'floors;
                    }
                }
            }
            // Faces smaller than the grid still get a probe at their centre.
            if !any && f.area >= spacing * spacing * 0.25 {
                let c = hp_geom::polygon_center(&f.vertices);
                let ear = c + DVec3::Z * EAR_HEIGHT;
                let key = ((c.x / spacing).floor() as i64, (c.y / spacing).floor() as i64, (c.z / 96.0).round() as i64);
                if seen.insert(key) && !w.contains(ear) {
                    out.push((ear, f.face));
                }
            }
        }
        if !over {
            return (out, spacing);
        }
        spacing *= 1.5;
    }
    (Vec::new(), spacing)
}

// ---------------------------------------------------------------------------------------------------------------
// Acoustic probes

/// 26 directions: the cube's faces, edges and corners.
pub fn directions() -> Vec<DVec3> {
    let mut v = Vec::with_capacity(26);
    for x in -1..=1 {
        for y in -1..=1 {
            for z in -1..=1 {
                if (x, y, z) != (0, 0, 0) {
                    v.push(DVec3::new(f64::from(x), f64::from(y), f64::from(z)).normalize());
                }
            }
        }
    }
    v
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PresetFamily {
    Generic,
    Metal,
    Tunnel,
    Chamber,
    Bright,
    Concrete,
    Outside,
    Cavern,
}

impl PresetFamily {
    pub fn id(self) -> &'static str {
        match self {
            PresetFamily::Generic => "generic",
            PresetFamily::Metal => "metal",
            PresetFamily::Tunnel => "tunnel",
            PresetFamily::Chamber => "chamber",
            PresetFamily::Bright => "bright",
            PresetFamily::Concrete => "concrete",
            PresetFamily::Outside => "outside",
            PresetFamily::Cavern => "cavern",
        }
    }

    /// First dsp_room preset of the family (small; medium and large follow), Source's dsp_presets.
    pub fn base(self) -> i32 {
        match self {
            PresetFamily::Generic => 1,
            PresetFamily::Metal => 2,
            PresetFamily::Tunnel => 5,
            PresetFamily::Chamber => 8,
            PresetFamily::Bright => 11,
            PresetFamily::Concrete => 17,
            PresetFamily::Outside => 20,
            PresetFamily::Cavern => 23,
        }
    }

    /// The family of a dsp preset number (None for 0 and presets outside the room range).
    pub fn of_preset(dsp: i32) -> Option<PresetFamily> {
        Some(match dsp {
            1 => PresetFamily::Generic,
            2..=4 => PresetFamily::Metal,
            5..=7 => PresetFamily::Tunnel,
            8..=10 => PresetFamily::Chamber,
            11..=13 => PresetFamily::Bright,
            17..=19 => PresetFamily::Concrete,
            20..=22 => PresetFamily::Outside,
            23..=25 => PresetFamily::Cavern,
            _ => return None,
        })
    }

    pub fn indoor(self) -> bool {
        self != PresetFamily::Outside
    }
}

pub fn preset_name(dsp: i32) -> String {
    let Some(f) = PresetFamily::of_preset(dsp) else { return format!("dsp {dsp}") };
    if f == PresetFamily::Generic {
        return "generic".to_owned();
    }
    let size = ["small", "medium", "large"][((dsp - f.base()).clamp(0, 2)) as usize];
    format!("{} {size}", f.id())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    pub ear: DVec3,
    pub floor: FaceRef,
    /// Share of rays hitting within [`ENCLOSED_DISTANCE`].
    pub enclosure: f64,
    pub roof: bool,
    /// Room volume estimate in cubic metres.
    pub volume_m3: f64,
    /// Reverb time estimate in seconds (Sabine, escaping rays fully absorbing).
    pub rt60: f64,
    pub surface: Family,
    pub tunnel: bool,
    pub family: PresetFamily,
    pub preset: i32,
}

pub fn measure_probe(w: &AudioWorld, ear: DVec3, floor: FaceRef, dirs: &[DVec3]) -> Probe {
    let mut dist = Vec::with_capacity(dirs.len());
    let mut fams: HashMap<Family, usize> = HashMap::new();
    let mut alpha = 0.0;
    for d in dirs {
        match w.ray(ear, *d, MAX_RAY) {
            Some((t, f)) => {
                dist.push(t);
                *fams.entry(f).or_default() += 1;
                alpha += f.absorption();
            }
            None => {
                dist.push(MAX_RAY);
                alpha += 1.0;
            }
        }
    }
    let n = dirs.len().max(1) as f64;
    let enclosure = dist.iter().filter(|t| **t < ENCLOSED_DISTANCE).count() as f64 / n;
    let up = dirs.iter().position(|d| d.z > 0.99);
    let roof = up.is_some_and(|i| dist[i] < 1024.0);
    let r3: f64 = dist.iter().map(|t| (t * METRES_PER_UNIT).powi(3)).sum::<f64>() / n;
    let volume_m3 = 4.0 / 3.0 * std::f64::consts::PI * r3;
    let mfp = dist.iter().map(|t| t * METRES_PER_UNIT).sum::<f64>() / n;
    let rt60 = (0.161 * mfp / 4.0 / (alpha / n).max(0.01)).clamp(0.0, 10.0);
    let surface = fams.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0))).map_or(Family::Other, |(f, _)| f);
    // Tunnel: closed overhead, narrow one way and long the other.
    let horiz: Vec<(DVec3, f64)> = dirs.iter().zip(&dist).filter(|(d, _)| d.z.abs() < 1e-6).map(|(d, t)| (*d, *t)).collect();
    let mut widths: Vec<f64> = Vec::new();
    for (d, t) in &horiz {
        if let Some((_, o)) = horiz.iter().find(|(e, _)| e.dot(*d) < -0.99) {
            widths.push(t + o);
        }
    }
    let narrow = widths.iter().copied().fold(f64::INFINITY, f64::min);
    let long = widths.iter().copied().fold(0.0, f64::max);
    let tunnel = roof && enclosure >= 0.6 && narrow < 384.0 && long > 1536.0;
    let family = if enclosure < 0.45 || !roof {
        PresetFamily::Outside
    } else if tunnel {
        PresetFamily::Tunnel
    } else {
        match surface {
            Family::Metal | Family::Fence => PresetFamily::Metal,
            Family::Rock | Family::Dirt | Family::Gravel | Family::Sand | Family::Snow | Family::Grass if volume_m3 > 1500.0 => PresetFamily::Cavern,
            Family::Concrete | Family::Rock | Family::Plaster | Family::Dirt | Family::Gravel => PresetFamily::Concrete,
            Family::Tile | Family::Glass | Family::Water => PresetFamily::Bright,
            Family::Wood | Family::Carpet => PresetFamily::Chamber,
            _ => PresetFamily::Generic,
        }
    };
    let preset = preset_for(family, volume_m3, enclosure);
    Probe { ear, floor, enclosure, roof, volume_m3, rt60, surface, tunnel, family, preset }
}

fn preset_for(family: PresetFamily, volume_m3: f64, enclosure: f64) -> i32 {
    if family == PresetFamily::Generic {
        return 1;
    }
    let size = if family == PresetFamily::Outside {
        if enclosure > 0.3 { 0 } else if enclosure > 0.12 { 1 } else { 2 }
    } else if volume_m3 < 300.0 {
        0
    } else if volume_m3 < 3000.0 {
        1
    } else {
        2
    };
    family.base() + size
}

/// The soundscape entity the engine would pick at a point (nearest enabled one in range with a clear line).
#[derive(Clone, Debug)]
pub struct ScapeEnt {
    pub id: Id,
    pub origin: DVec3,
    pub radius: f64,
    pub name: String,
}

pub fn soundscape_entities(snap: &MapSnapshot) -> Vec<ScapeEnt> {
    let by_name: HashMap<String, &Entity> = snap
        .entities
        .iter()
        .filter_map(|r| r.entity.get("targetname").map(|n| (n.trim().to_ascii_lowercase(), &r.entity)))
        .collect();
    snap.entities
        .iter()
        .map(|r| &r.entity)
        .filter(|e| is_soundscape_entity(e) && int_key(e, "StartDisabled") == 0)
        .filter_map(|e| {
            let origin = e.origin()?;
            let radius = f64_key(e, "radius").unwrap_or(SOUNDSCAPE_DEFAULT_RADIUS);
            let name = if class_is(e, "env_soundscape_proxy") {
                let main = by_name.get(&e.get("MainSoundscapeName")?.trim().to_ascii_lowercase())?;
                main.get("soundscape")?.trim().to_ascii_lowercase()
            } else {
                e.get("soundscape")?.trim().to_ascii_lowercase()
            };
            (!name.is_empty()).then_some(ScapeEnt { id: e.id, origin, radius, name })
        })
        .collect()
}

pub fn scape_at<'a>(w: &AudioWorld, scapes: &'a [ScapeEnt], ear: DVec3) -> Option<&'a ScapeEnt> {
    let mut list: Vec<(&ScapeEnt, f64)> = scapes
        .iter()
        .map(|s| (s, s.origin.distance(ear)))
        .filter(|(s, d)| s.radius < 0.0 || *d < s.radius)
        .collect();
    list.sort_by(|a, b| a.1.total_cmp(&b.1));
    list.into_iter().find(|(s, _)| w.clear(s.origin, ear)).map(|(s, _)| s)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mismatch {
    None,
    Weak,
    Strong,
}

impl Mismatch {
    pub fn id(self) -> &'static str {
        match self {
            Mismatch::None => "none",
            Mismatch::Weak => "weak",
            Mismatch::Strong => "strong",
        }
    }
}

/// A connected group of probes of one preset family.
#[derive(Clone, Debug)]
pub struct Area {
    pub index: usize,
    pub probes: Vec<usize>,
    pub center: DVec3,
    pub bounds: Aabb,
    pub enclosure: f64,
    pub volume_m3: f64,
    pub rt60: f64,
    pub surface: Family,
    pub family: PresetFamily,
    pub preset: i32,
    /// The soundscape heard at most probes (entity, name), if any.
    pub soundscape: Option<(Id, String)>,
    /// Probes where no soundscape plays.
    pub uncovered: usize,
    /// The dsp of that soundscape, when the content knows it.
    pub scape_dsp: Option<i32>,
    pub mismatch: Mismatch,
    /// An ambient_generic is audible somewhere in the area.
    pub has_ambient: bool,
}

#[derive(Clone, Debug)]
pub struct Doorway {
    pub position: DVec3,
    pub a: usize,
    pub b: usize,
    pub crossings: usize,
}

/// Everything the geometric reports share: probes, their areas and the doorways between areas.
pub struct AcousticModel {
    pub world: AudioWorld,
    pub probes: Vec<Probe>,
    pub spacing: f64,
    /// Area of each probe.
    pub area_of: Vec<usize>,
    pub areas: Vec<Area>,
    pub doorways: Vec<Doorway>,
    pub scapes: Vec<ScapeEnt>,
    /// Soundscape heard at each probe (index into `scapes`).
    pub heard: Vec<Option<usize>>,
    pub ambients: Vec<AmbientSource>,
}

/// An ambient_generic as the occlusion check sees it.
#[derive(Clone, Debug)]
pub struct AmbientSource {
    pub id: Id,
    pub position: DVec3,
    pub radius: f64,
    pub volume: f64,
    pub everywhere: bool,
    pub sound: String,
    pub silent: bool,
}

pub fn ambient_sources(snap: &MapSnapshot) -> Vec<AmbientSource> {
    let by_name: HashMap<String, DVec3> = snap
        .entities
        .iter()
        .filter_map(|r| Some((r.entity.get("targetname")?.trim().to_ascii_lowercase(), r.entity.origin()?)))
        .collect();
    snap.entities
        .iter()
        .map(|r| &r.entity)
        .filter(|e| class_is(e, "ambient_generic"))
        .filter_map(|e| {
            let o = e.origin()?;
            let fl = int_key(e, "spawnflags");
            let position = e
                .get("SourceEntityName")
                .and_then(|n| by_name.get(&n.trim().to_ascii_lowercase()).copied())
                .unwrap_or(o);
            Some(AmbientSource {
                id: e.id,
                position,
                radius: f64_key(e, "radius").filter(|r| *r > 0.0).unwrap_or(AMBIENT_DEFAULT_RADIUS),
                volume: f64_key(e, "health").unwrap_or(10.0).clamp(0.0, 10.0),
                everywhere: fl & 1 != 0,
                sound: e.get("message").unwrap_or("").trim().to_owned(),
                silent: fl & 16 != 0,
            })
        })
        .collect()
}

fn neighbours(probes: &[Probe], spacing: f64) -> Vec<Vec<usize>> {
    let key = |p: DVec3| ((p.x / spacing).floor() as i64, (p.y / spacing).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, p) in probes.iter().enumerate() {
        grid.entry(key(p.ear)).or_default().push(i);
    }
    probes
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let (x, y) = key(p.ear);
            let mut v = Vec::new();
            for dx in -1..=1 {
                for dy in -1..=1 {
                    if let Some(l) = grid.get(&(x + dx, y + dy)) {
                        for &j in l {
                            let q = &probes[j];
                            if j != i
                                && (q.ear.z - p.ear.z).abs() <= 80.0
                                && (q.ear - p.ear).truncate().length() <= spacing * 1.5
                            {
                                v.push(j);
                            }
                        }
                    }
                }
            }
            v
        })
        .collect()
}

/// Builds the acoustic model of a map: probes, areas, the soundscape heard, doorways. `cancel` stops early.
pub fn acoustic_model(
    snap: &MapSnapshot,
    k: &dyn CheckKnowledge,
    content: &dyn AudioContent,
    settings: &AudioAuditSettings,
) -> AcousticModel {
    let surface = |m: &str| match content.surfaceprop(m) {
        Some(Some(p)) => Family::of_surfaceprop(&p),
        _ => Family::of_material_name(m).unwrap_or(Family::Concrete),
    };
    let world = AudioWorld::build(snap, k, &surface);
    let (points, spacing) = probe_points(&world, settings.probe_spacing, settings.max_probes);
    let dirs = directions();
    let probes: Vec<Probe> = {
        use rayon::prelude::*;
        points.par_iter().map(|(ear, f)| measure_probe(&world, *ear, *f, &dirs)).collect()
    };
    let scapes = soundscape_entities(snap);
    let heard: Vec<Option<usize>> = {
        use rayon::prelude::*;
        probes
            .par_iter()
            .map(|p| scape_at(&world, &scapes, p.ear).and_then(|s| scapes.iter().position(|x| x.id == s.id)))
            .collect()
    };
    let ambients = ambient_sources(snap);
    // Areas: flood over neighbours with a clear line and the same preset family.
    let nb = neighbours(&probes, spacing);
    let mut area_of = vec![usize::MAX; probes.len()];
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for start in 0..probes.len() {
        if area_of[start] != usize::MAX {
            continue;
        }
        let a = groups.len();
        let mut stack = vec![start];
        area_of[start] = a;
        let mut members = Vec::new();
        while let Some(i) = stack.pop() {
            members.push(i);
            for &j in &nb[i] {
                if area_of[j] == usize::MAX && probes[j].family == probes[i].family && world.clear(probes[i].ear, probes[j].ear) {
                    area_of[j] = a;
                    stack.push(j);
                }
            }
        }
        groups.push(members);
    }
    let mut areas = Vec::with_capacity(groups.len());
    for (index, members) in groups.into_iter().enumerate() {
        let n = members.len() as f64;
        let center = members.iter().map(|&i| probes[i].ear).sum::<DVec3>() / n;
        let bounds = Aabb::from_points(members.iter().map(|&i| probes[i].ear));
        let enclosure = members.iter().map(|&i| probes[i].enclosure).sum::<f64>() / n;
        let mut vols: Vec<f64> = members.iter().map(|&i| probes[i].volume_m3).collect();
        vols.sort_by(f64::total_cmp);
        let volume_m3 = vols[vols.len() / 2];
        let rt60 = members.iter().map(|&i| probes[i].rt60).sum::<f64>() / n;
        let mut surf: HashMap<Family, usize> = HashMap::new();
        for &i in &members {
            *surf.entry(probes[i].surface).or_default() += 1;
        }
        let surface = surf.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0))).map_or(Family::Other, |(f, _)| f);
        let family = probes[members[0]].family;
        let preset = preset_for(family, volume_m3, enclosure);
        let mut count: HashMap<usize, usize> = HashMap::new();
        let mut uncovered = 0;
        for &i in &members {
            match heard[i] {
                Some(s) => *count.entry(s).or_default() += 1,
                None => uncovered += 1,
            }
        }
        let soundscape = count.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0))).map(|(s, _)| (scapes[s].id, scapes[s].name.clone()));
        let scape_dsp = soundscape.as_ref().and_then(|(_, n)| content.soundscape(n)).and_then(|f| f.dsp);
        let mismatch = match scape_dsp.and_then(PresetFamily::of_preset) {
            None => Mismatch::None,
            Some(have) if have == family => Mismatch::None,
            Some(have) => {
                if (!have.indoor() && enclosure >= 0.7) || (have.indoor() && enclosure < 0.35) {
                    Mismatch::Strong
                } else {
                    Mismatch::Weak
                }
            }
        };
        let has_ambient = ambients.iter().any(|s| {
            !s.silent
                && (s.everywhere || members.iter().any(|&i| probes[i].ear.distance(s.position) < s.radius))
        });
        areas.push(Area {
            index,
            probes: members,
            center,
            bounds,
            enclosure,
            volume_m3,
            rt60,
            surface,
            family,
            preset,
            soundscape,
            uncovered,
            scape_dsp,
            mismatch,
            has_ambient,
        });
    }
    // Doorways: clear links between neighbouring probes of different areas where indoor meets outdoor, or the
    // soundscape changes.
    let mut raw: Vec<(DVec3, usize, usize)> = Vec::new();
    for (i, list) in nb.iter().enumerate() {
        for &j in list {
            if j <= i || area_of[i] == area_of[j] {
                continue;
            }
            let (a, b) = (&areas[area_of[i]], &areas[area_of[j]]);
            let differs = a.family.indoor() != b.family.indoor() || heard[i].map(|s| &scapes[s].name) != heard[j].map(|s| &scapes[s].name);
            if differs && world.clear(probes[i].ear, probes[j].ear) {
                raw.push(((probes[i].ear + probes[j].ear) * 0.5, area_of[i].min(area_of[j]), area_of[i].max(area_of[j])));
            }
        }
    }
    let mut doorways: Vec<Doorway> = Vec::new();
    for (p, a, b) in raw {
        if let Some(d) = doorways.iter_mut().find(|d| d.a == a && d.b == b && d.position.distance(p) < 192.0) {
            d.crossings += 1;
            continue;
        }
        doorways.push(Doorway { position: p, a, b, crossings: 1 });
    }
    AcousticModel { world, probes, spacing, area_of, areas, doorways, scapes, heard, ambients }
}

// ---------------------------------------------------------------------------------------------------------------
// Occlusion

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OcclusionFix {
    /// Lower the radius to this value.
    LowerRadius(f64),
    /// Start Silent plus a trigger over the clear area that plays and stops it.
    SplitByArea,
    /// An indoor room tone: a soundscape only plays with a clear line.
    SwitchToSoundscape,
}

impl OcclusionFix {
    pub fn id(self) -> &'static str {
        match self {
            OcclusionFix::LowerRadius(_) => "lower_radius",
            OcclusionFix::SplitByArea => "split_by_area",
            OcclusionFix::SwitchToSoundscape => "switch_to_soundscape",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Leak {
    pub source: Id,
    pub sound: String,
    pub position: DVec3,
    pub radius: f64,
    pub in_range: usize,
    pub leaks: usize,
    pub worst_db: f64,
    /// The farthest probe heard with a clear line.
    pub clear_reach: f64,
    /// Leaking probe positions (some).
    pub samples: Vec<DVec3>,
    pub fix: OcclusionFix,
}

/// Sounds that will be heard through walls. Play-everywhere sounds are skipped.
pub fn occlusion(m: &AcousticModel, leak_db: f64) -> Vec<Leak> {
    use rayon::prelude::*;
    let mut out: Vec<Leak> = m
        .ambients
        .par_iter()
        .filter(|s| !s.everywhere && !s.sound.is_empty() && s.volume > 0.0)
        .filter_map(|s| {
            let (mut in_range, mut leaks, mut worst, mut reach) = (0usize, 0usize, 0.0_f64, 0.0_f64);
            let mut samples = Vec::new();
            let mut leak_d: Vec<f64> = Vec::new();
            for p in &m.probes {
                let d = p.ear.distance(s.position);
                if d >= s.radius {
                    continue;
                }
                in_range += 1;
                let gain = s.volume / 10.0 * (1.0 - d / s.radius);
                let gain_db = 20.0 * gain.max(1e-6).log10();
                let (loss, walls) = m.world.wall_loss(s.position, p.ear);
                if walls == 0 {
                    reach = reach.max(d);
                    continue;
                }
                if gain_db > -12.0 && loss >= leak_db {
                    leaks += 1;
                    worst = worst.max(loss);
                    leak_d.push(d);
                    if samples.len() < 8 {
                        samples.push(p.ear);
                    }
                }
            }
            if leaks < 2 {
                return None;
            }
            let new_radius = (reach + 64.0).max(64.0);
            let removed = leak_d.iter().filter(|d| **d >= new_radius * 0.75).count();
            let indoor = m
                .probes
                .iter()
                .min_by(|a, b| a.ear.distance(s.position).total_cmp(&b.ear.distance(s.position)))
                .is_some_and(|p| p.enclosure >= 0.7 && p.roof);
            let fix = if new_radius < s.radius * 0.85 && removed * 10 >= leaks * 7 {
                OcclusionFix::LowerRadius(new_radius.round())
            } else if indoor {
                OcclusionFix::SwitchToSoundscape
            } else {
                OcclusionFix::SplitByArea
            };
            Some(Leak {
                source: s.id,
                sound: s.sound.clone(),
                position: s.position,
                radius: s.radius,
                in_range,
                leaks,
                worst_db: worst,
                clear_reach: reach,
                samples,
                fix,
            })
        })
        .collect();
    out.sort_by(|a, b| b.leaks.cmp(&a.leaks).then(a.source.cmp(&b.source)));
    out
}

impl Document {
    /// Lowers the radius of the given ambient_generics (entity, radius), one undo step.
    pub fn set_ambient_radii(&mut self, list: &[(Id, f64)]) -> EditResult<usize> {
        let changes: Vec<(Id, String, String)> =
            list.iter().map(|(id, r)| (*id, "radius".to_owned(), format!("{}", r.round().max(1.0)))).collect();
        self.set_entity_values("Lower sound radii", &changes)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Zoning (sound portals)

#[derive(Clone, Debug)]
pub struct ZoneSuggestion {
    pub area: usize,
    pub kind: &'static str,
    pub position: DVec3,
    pub radius: f64,
    pub dsp: i32,
    pub reason: String,
}

/// dsp / soundscape zoning suggestions from the areas: indoor areas with no soundscape, areas whose soundscape's
/// dsp is the wrong kind of room.
pub fn zoning(m: &AcousticModel) -> Vec<ZoneSuggestion> {
    let mut out = Vec::new();
    for a in &m.areas {
        if a.probes.len() < 2 {
            continue;
        }
        let radius = a
            .probes
            .iter()
            .map(|&i| m.probes[i].ear.distance(a.center))
            .fold(0.0, f64::max)
            .clamp(128.0, 4096.0)
            + 64.0;
        // A point of the area near its centre with a clear line to most of it.
        let pos = a
            .probes
            .iter()
            .map(|&i| m.probes[i].ear)
            .min_by(|x, y| x.distance(a.center).total_cmp(&y.distance(a.center)))
            .unwrap_or(a.center);
        if a.uncovered * 2 > a.probes.len() {
            out.push(ZoneSuggestion {
                area: a.index,
                kind: "add_soundscape",
                position: pos,
                radius,
                dsp: a.preset,
                reason: format!(
                    "{} of {} probes hear no soundscape (the last one heard keeps playing): add an env_soundscape with a {} room (dsp {})",
                    a.uncovered,
                    a.probes.len(),
                    preset_name(a.preset),
                    a.preset
                ),
            });
        } else if a.mismatch != Mismatch::None {
            let (_, name) = a.soundscape.clone().unwrap_or_default();
            out.push(ZoneSuggestion {
                area: a.index,
                kind: if a.mismatch == Mismatch::Strong { "change_dsp_strong" } else { "change_dsp" },
                position: pos,
                radius,
                dsp: a.preset,
                reason: format!(
                    "soundscape '{name}' uses dsp {} ({}) but the area sounds like a {} room: use a soundscape with dsp {} here",
                    a.scape_dsp.unwrap_or(0),
                    preset_name(a.scape_dsp.unwrap_or(0)),
                    preset_name(a.preset),
                    a.preset
                ),
            });
        }
    }
    for d in &m.doorways {
        let (a, b) = (&m.areas[d.a], &m.areas[d.b]);
        if a.family.indoor() == b.family.indoor() || a.soundscape.as_ref().map(|s| &s.1) == b.soundscape.as_ref().map(|s| &s.1) {
            continue;
        }
        if a.probes.len() < 2 || b.probes.len() < 2 {
            continue;
        }
        out.push(ZoneSuggestion {
            area: if a.family.indoor() { d.a } else { d.b },
            kind: "portal",
            position: d.position,
            radius: 0.0,
            dsp: 0,
            reason: format!(
                "doorway between area {} ({}) and area {} ({}): an info_target here used as a position of the indoor soundscape with a playsoundscape of the outdoor one lets it come through the door",
                d.a,
                a.soundscape.as_ref().map_or("no soundscape", |s| s.1.as_str()),
                d.b,
                b.soundscape.as_ref().map_or("no soundscape", |s| s.1.as_str())
            ),
        });
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// Ambient suggestions

#[derive(Clone, Debug, PartialEq)]
pub struct AmbientSuggestion {
    pub kind: AmbientKind,
    pub position: DVec3,
    /// What makes the sound (entity, or the water brush).
    pub source: ObjRef,
    pub why: String,
    pub sound: Option<String>,
    pub radius: f64,
    pub volume: f64,
}

/// An area where nothing plays: no soundscape and no ambient_generic.
#[derive(Clone, Debug, PartialEq)]
pub struct QuietArea {
    pub area: usize,
    pub position: DVec3,
    pub probes: usize,
    pub radius: f64,
    pub dsp: i32,
}

fn model_kind(model: &str) -> Option<AmbientKind> {
    let name = model.rsplit(['/', '\\']).next().unwrap_or(model).to_ascii_lowercase();
    [AmbientKind::Buzz, AmbientKind::Fire, AmbientKind::Machine, AmbientKind::Water]
        .into_iter()
        .find(|k| k.model_words().iter().any(|w| name.contains(w)))
}

/// Sound sources of the map that have no ambient_generic within their radius.
pub fn ambient_suggestions(
    snap: &MapSnapshot,
    k: &dyn CheckKnowledge,
    content: &dyn AudioContent,
    settings: &AudioAuditSettings,
    kinds: &[AmbientKind],
) -> Vec<AmbientSuggestion> {
    let existing: Vec<DVec3> = ambient_sources(snap).into_iter().filter(|a| !a.sound.is_empty()).map(|a| a.position).collect();
    let mut raw: Vec<(AmbientKind, DVec3, ObjRef, String)> = Vec::new();
    let want = |kd: AmbientKind| kinds.contains(&kd) && !settings.skip_kinds.contains(&kd);
    for r in &snap.entities {
        let e = &r.entity;
        if !snap.is_visible(ObjRef::Entity(e.id)) || e.get(&settings.ambient_tag).is_some() {
            continue;
        }
        let Some(o) = e.origin() else { continue };
        let c = e.classname.to_ascii_lowercase();
        let kind = if c == "env_fire" || c == "env_firesource" {
            Some(AmbientKind::Fire)
        } else if c == "info_particle_system" {
            e.get("effect_name").filter(|n| n.to_ascii_lowercase().contains("fire")).map(|_| AmbientKind::Fire)
        } else if c.starts_with("prop_") {
            e.get("model").and_then(model_kind)
        } else {
            None
        };
        if let Some(kd) = kind
            && want(kd)
        {
            raw.push((kd, o, ObjRef::Entity(e.id), format!("{} {}", e.classname, e.get("model").or(e.get("effect_name")).unwrap_or(""))));
        }
    }
    if want(AmbientKind::Water) {
        for s in &snap.solids {
            if !snap.is_visible(ObjRef::Solid(s.id)) || !s.geom.valid {
                continue;
            }
            for f in &s.geom.faces {
                let Some(side) = s.sides.get(f.side_index) else { continue };
                let facts =
                    k.material(snap.material_display(side.material)).unwrap_or_else(|| MaterialFacts::guess(snap.material_key(side.material)));
                if !facts.water || f.normal().z < 0.7 {
                    continue;
                }
                let b = Aabb::from_points(f.vertices.iter().copied());
                let step = 640.0;
                let (nx, ny) = (((b.size().x / step).ceil() as i64).clamp(1, 6), ((b.size().y / step).ceil() as i64).clamp(1, 6));
                for ix in 0..nx {
                    for iy in 0..ny {
                        let p = DVec3::new(
                            b.min.x + (ix as f64 + 0.5) * b.size().x / nx as f64,
                            b.min.y + (iy as f64 + 0.5) * b.size().y / ny as f64,
                            b.max.z + 16.0,
                        );
                        if point_in_poly_xy(p, &f.vertices) {
                            raw.push((AmbientKind::Water, p, ObjRef::Solid(s.id), snap.material_display(side.material).to_owned()));
                        }
                    }
                }
            }
        }
    }
    let mut picked: HashMap<AmbientKind, Option<String>> = HashMap::new();
    let mut out: Vec<AmbientSuggestion> = Vec::new();
    for (kind, pos, source, why) in raw {
        let (radius, volume) = kind.defaults();
        if existing.iter().any(|p| p.distance(pos) < radius) {
            continue;
        }
        if out.iter().any(|s| s.kind == kind && s.position.distance(pos) < radius * 0.75) {
            continue;
        }
        let sound = picked
            .entry(kind)
            .or_insert_with(|| {
                settings.sounds.get(&kind).and_then(|l| l.first().cloned()).or_else(|| content.loop_candidates(kind).into_iter().next())
            })
            .clone();
        out.push(AmbientSuggestion { kind, position: pos, source, why, sound, radius, volume });
    }
    out
}

/// Areas of the model where nothing plays (no soundscape at most probes, no ambient_generic).
pub fn quiet_areas(m: &AcousticModel) -> Vec<QuietArea> {
    m.areas
        .iter()
        .filter(|a| a.probes.len() >= 3 && a.uncovered * 2 > a.probes.len() && !a.has_ambient)
        .map(|a| {
            let pos = a
                .probes
                .iter()
                .map(|&i| m.probes[i].ear)
                .min_by(|x, y| x.distance(a.center).total_cmp(&y.distance(a.center)))
                .unwrap_or(a.center);
            let radius = a.probes.iter().map(|&i| m.probes[i].ear.distance(pos)).fold(0.0, f64::max).clamp(128.0, 4096.0) + 64.0;
            QuietArea { area: a.index, position: pos, probes: a.probes.len(), radius, dsp: a.preset }
        })
        .collect()
}

impl Document {
    /// Adds an ambient_generic per suggestion that has a sound (and an env_soundscape of `quiet_soundscape` per
    /// quiet area when given), tagged with `tag` ("1", and `<tag>_kind`), in `visgroup`, as one undo step.
    pub fn add_ambient_sounds(
        &mut self,
        list: &[AmbientSuggestion],
        quiet: &[QuietArea],
        quiet_soundscape: &str,
        tag: &str,
        visgroup: &str,
    ) -> EditResult<Vec<Id>> {
        let tag = tag.trim();
        if one_word(tag).is_none() {
            return Err(EditError::Invalid("the ambient tag key must be one word".to_owned()));
        }
        let list: Vec<&AmbientSuggestion> = list.iter().filter(|s| s.sound.is_some()).collect();
        let quiet: &[QuietArea] = if quiet_soundscape.trim().is_empty() { &[] } else { quiet };
        if list.is_empty() && quiet.is_empty() {
            return Err(EditError::Nothing("no ambient sound to add"));
        }
        let kind_key = format!("{tag}_kind");
        self.tx("Add ambient sounds", |doc| {
            let mut ids = Vec::new();
            for s in &list {
                let kv = vec![
                    ("message".to_owned(), s.sound.clone().unwrap_or_default()),
                    ("health".to_owned(), format!("{}", s.volume)),
                    ("radius".to_owned(), format!("{}", s.radius)),
                    ("pitch".to_owned(), "100".to_owned()),
                    ("pitchstart".to_owned(), "100".to_owned()),
                    ("spawnflags".to_owned(), "0".to_owned()),
                    (tag.to_owned(), "1".to_owned()),
                    (kind_key.clone(), s.kind.id().to_owned()),
                ];
                ids.push(doc.create_point_entity("ambient_generic", s.position, &kv)?);
            }
            for q in quiet {
                let kv = vec![
                    ("soundscape".to_owned(), quiet_soundscape.trim().to_owned()),
                    ("radius".to_owned(), format!("{}", q.radius.round())),
                    (tag.to_owned(), "1".to_owned()),
                    (kind_key.clone(), "quiet".to_owned()),
                ];
                ids.push(doc.create_point_entity("env_soundscape", q.position, &kv)?);
            }
            let objs: Vec<ObjRef> = ids.iter().map(|i| ObjRef::Entity(*i)).collect();
            doc.add_to_named_visgroup(visgroup, &objs)?;
            Ok(ids)
        })
    }

    /// Removes what the ambient tool added (entities tagged with `tag`), one undo step.
    pub fn strip_ambient_sounds(&mut self, tag: &str) -> EditResult<usize> {
        let objs: Vec<ObjRef> = self.tagged_entities(tag).into_iter().map(ObjRef::Entity).collect();
        if objs.is_empty() {
            return Err(EditError::Nothing("no tagged entity"));
        }
        self.tx("Remove ambient sounds", |doc| doc.delete(&objs))
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Footsteps

#[derive(Clone, Debug, PartialEq)]
pub struct FootstepRow {
    pub material: String,
    pub code: &'static str,
    /// The surfaceprop the material has (empty: none).
    pub surfaceprop: String,
    /// The family its name suggests.
    pub expected: Option<Family>,
    pub faces: Vec<FaceRef>,
    /// Walkable area in square units.
    pub area: f64,
}

/// Walkable faces whose material has no surfaceprop, or one of another family than its name says.
/// Needs content (every material unknown to it is skipped).
pub fn footsteps(snap: &MapSnapshot, k: &dyn CheckKnowledge, content: &dyn AudioContent) -> Vec<FootstepRow> {
    let classes: HashMap<Id, &str> = snap.entities.iter().map(|r| (r.entity.id, r.entity.classname.as_str())).collect();
    let mut rows: BTreeMap<String, FootstepRow> = BTreeMap::new();
    let mut verdict: HashMap<u32, Option<(&'static str, String, Option<Family>)>> = HashMap::new();
    for s in &snap.solids {
        if !s.geom.valid || !snap.is_visible(ObjRef::Solid(s.id)) {
            continue;
        }
        let ok_owner = match s.owner {
            Owner::World => true,
            Owner::Entity(e) => classes.get(&e).is_some_and(|c| WALL_CLASSES.iter().any(|w| c.eq_ignore_ascii_case(w))),
        };
        if !ok_owner {
            continue;
        }
        let has_disp = s.sides.iter().any(|x| x.disp);
        for f in &s.geom.faces {
            let Some(side) = s.sides.get(f.side_index) else { continue };
            if !(side.disp || (!has_disp && f.normal().z >= 0.7)) {
                continue;
            }
            let v = verdict.entry(side.material).or_insert_with(|| {
                let name = snap.material_display(side.material);
                let facts = k.material(name).unwrap_or_else(|| MaterialFacts::guess(snap.material_key(side.material)));
                if facts.tool.is_some() || facts.water || facts.missing {
                    return None;
                }
                let prop = content.surfaceprop(name)?;
                let expected = Family::of_material_name(name);
                match prop {
                    None => Some(("footstep_no_surfaceprop", String::new(), expected)),
                    Some(p) => {
                        let have = Family::of_surfaceprop(&p);
                        match expected {
                            Some(e) if !e.compatible(have) => Some(("footstep_wrong_surfaceprop", p, expected)),
                            _ => None,
                        }
                    }
                }
            });
            let Some((code, prop, expected)) = v.clone() else { continue };
            let name = snap.material_display(side.material).to_owned();
            let row = rows.entry(name.clone()).or_insert_with(|| FootstepRow {
                material: name,
                code,
                surfaceprop: prop,
                expected,
                faces: Vec::new(),
                area: 0.0,
            });
            row.faces.push(FaceRef { solid: s.id, side: f.side_index });
            row.area += f.area();
        }
    }
    let mut out: Vec<FootstepRow> = rows.into_values().collect();
    out.sort_by(|a, b| b.area.total_cmp(&a.area));
    out
}

// ---------------------------------------------------------------------------------------------------------------
// Live checks

fn issue_problem(i: AudioIssue) -> Problem {
    Problem::new(i.severity, i.code, i.message, i.objects.into_iter().map(ObjRef::Entity).collect(), false)
        .with_args(vec![i.detail])
}

/// Live check group `check_audio`: entity and script checks (no geometry).
pub(crate) fn check_audio(snap: &MapSnapshot, k: &dyn CheckKnowledge, out: &mut Vec<Problem>) {
    let none = NoAudioContent;
    let content: &dyn AudioContent = k.audio().unwrap_or(&none);
    let ents = snap.entities.iter().filter(|r| snap.is_visible(ObjRef::Entity(r.entity.id))).map(|r| &r.entity);
    for i in audio_qa_entities(ents, content) {
        // Missing files and soundscript names are already reported by the asset check (missing_sound).
        if matches!(i.code, "ambient_missing_file" | "ambient_bad_soundscript") {
            continue;
        }
        out.push(issue_problem(i));
    }
}

/// Live check group `check_footsteps`: walkable faces with no or the wrong surfaceprop (needs content).
pub(crate) fn check_footsteps(snap: &MapSnapshot, k: &dyn CheckKnowledge, out: &mut Vec<Problem>) {
    let Some(content) = k.audio() else { return };
    for r in footsteps(snap, k, content) {
        let faces = r.faces.len();
        let (sev, msg) = if r.code == "footstep_no_surfaceprop" {
            (
                Severity::Info,
                format!("{}: walkable material with no $surfaceprop on {faces} faces: the engine plays its default footsteps", r.material),
            )
        } else {
            (
                Severity::Warning,
                format!(
                    "{}: walkable material looks like {} but its $surfaceprop is {} ({faces} faces): wrong footsteps",
                    r.material,
                    r.expected.map_or("?", Family::id),
                    r.surfaceprop
                ),
            )
        };
        let mut p = crate::limits::checks::face_problem(sev, r.code, msg, r.faces, false);
        p.args = vec![
            r.material.clone(),
            r.surfaceprop.clone(),
            r.expected.map_or(String::new(), |f| f.id().to_owned()),
            faces.to_string(),
        ];
        out.push(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::checks::NoKnowledge;
    use crate::tests::box_sides;

    struct Content;

    impl AudioContent for Content {
        fn mounted(&self) -> bool {
            true
        }
        fn sound_file(&self, path: &str) -> Option<SoundFile> {
            match path {
                "ambient/loop.wav" => Some(SoundFile { kind: SoundKind::Wav, rate: Some(44_100), channels: Some(1), loop_marker: true }),
                "ambient/once.wav" => Some(SoundFile { kind: SoundKind::Wav, rate: Some(48_000), channels: Some(2), loop_marker: false }),
                "music/song.mp3" => Some(SoundFile { kind: SoundKind::Mp3, rate: Some(44_100), channels: None, loop_marker: false }),
                _ => None,
            }
        }
        fn soundscript(&self, name: &str) -> Option<Vec<String>> {
            (name == "Ambient.Hum").then(|| vec!["ambient/loop.wav".to_owned()])
        }
        fn soundscape(&self, name: &str) -> Option<SoundscapeFacts> {
            match name.to_ascii_lowercase().as_str() {
                "outside" => Some(SoundscapeFacts { dsp: Some(21), waves: vec!["ambient/missing.wav".into()], nested: vec!["nope".into()], map_file: true }),
                "room" => Some(SoundscapeFacts { dsp: Some(17), ..SoundscapeFacts::default() }),
                _ => None,
            }
        }
        fn surfaceprop(&self, material: &str) -> Option<Option<String>> {
            let m = material.to_ascii_lowercase();
            if m.contains("grass") {
                Some(Some("concrete".into()))
            } else if m.contains("brick") {
                Some(None)
            } else {
                Some(Some("concrete".into()))
            }
        }
        fn loop_candidates(&self, kind: AmbientKind) -> Vec<String> {
            vec![format!("ambient/{}_loop.wav", kind.id())]
        }
    }

    fn kv(k: &str, v: &str) -> (String, String) {
        (k.to_owned(), v.to_owned())
    }

    /// A closed room 1024 x 1024 x 256 (inside from 0 to 1024) with a grass floor.
    fn room(doc: &mut Document) {
        let t = 16.0;
        let boxes = [
            (DVec3::new(-t, -t, -t), DVec3::new(1024.0 + t, 1024.0 + t, 0.0), "NATURE/GRASS01"),
            (DVec3::new(-t, -t, 256.0), DVec3::new(1024.0 + t, 1024.0 + t, 256.0 + t), "BRICK/WALL"),
            (DVec3::new(-t, -t, 0.0), DVec3::new(0.0, 1024.0 + t, 256.0), "BRICK/WALL"),
            (DVec3::new(1024.0, -t, 0.0), DVec3::new(1024.0 + t, 1024.0 + t, 256.0), "BRICK/WALL"),
            (DVec3::new(0.0, -t, 0.0), DVec3::new(1024.0, 0.0, 256.0), "BRICK/WALL"),
            (DVec3::new(0.0, 1024.0, 0.0), DVec3::new(1024.0, 1024.0 + t, 256.0), "BRICK/WALL"),
        ];
        for (a, b, m) in boxes {
            doc.create_solid(box_sides(a, b, m), Owner::World).expect("solid");
        }
    }

    #[test]
    fn sound_headers() {
        let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0\x44\xac\0\0".to_vec();
        wav.extend_from_slice(&[0u8; 8]);
        wav.extend_from_slice(b"cue \x04\0\0\0\0\0\0\0");
        let i = sound_file_info("a.wav", &wav);
        assert_eq!((i.kind, i.rate, i.channels, i.loop_marker), (SoundKind::Wav, Some(44_100), Some(2), true));
        let mp3 = [0xffu8, 0xfb, 0x90, 0x00];
        assert_eq!(sound_file_info("a.mp3", &mp3).rate, Some(44_100));
        assert_eq!(sound_file_info("a.ogg", b"OggS").kind, SoundKind::Other);
        assert_eq!(clean_sound_path(")Ambient\\Loop.wav"), "ambient/loop.wav");
    }

    #[test]
    fn families() {
        assert_eq!(Family::of_surfaceprop("metalpanel"), Family::Metal);
        assert_eq!(Family::of_surfaceprop("chainlink"), Family::Fence);
        assert_eq!(Family::of_surfaceprop("wood_plank"), Family::Wood);
        assert_eq!(Family::of_material_name("nature/blendgrassdirt01"), Some(Family::Grass));
        assert_eq!(Family::of_material_name("concrete/concretefloor001a"), Some(Family::Concrete));
        assert_eq!(Family::of_material_name("dev/dev_measuregeneric01"), None);
        assert!(Family::Grass.compatible(Family::Dirt));
        assert!(!Family::Grass.compatible(Family::Concrete));
        assert_eq!(preset_name(18), "concrete medium");
        assert_eq!(PresetFamily::of_preset(21), Some(PresetFamily::Outside));
    }

    #[test]
    fn qa_finds_entity_and_script_problems() {
        let mut doc = Document::new_empty();
        let mk = |doc: &mut Document, c: &str, kvs: &[(String, String)]| doc.create_point_entity(c, DVec3::new(64.0, 64.0, 64.0), kvs).unwrap();
        let empty = mk(&mut doc, "ambient_generic", &[]);
        let gone = mk(&mut doc, "ambient_generic", &[kv("message", "ambient/gone.wav")]);
        let once = mk(&mut doc, "ambient_generic", &[kv("message", "ambient/once.wav"), kv("spawnflags", "16")]);
        let mp3 = mk(&mut doc, "ambient_generic", &[kv("message", "music/song.mp3"), kv("targetname", "m")]);
        let ok = mk(&mut doc, "ambient_generic", &[kv("message", "Ambient.Hum")]);
        let bad = mk(&mut doc, "ambient_generic", &[kv("message", "Nope.Sound")]);
        let ss = mk(&mut doc, "env_soundscape", &[kv("soundscape", "outside"), kv("radius", "512")]);
        let ss2 = mk(&mut doc, "env_soundscape", &[kv("soundscape", "Missing.Scape"), kv("radius", "512")]);
        let trig = mk(&mut doc, "trigger_soundscape", &[kv("soundscape", "nobody")]);
        let snap = MapSnapshot::capture(&doc);
        let issues = audio_qa_entities(snap.entities.iter().map(|r| &r.entity), &Content);
        let has = |code: &str, id: Id| issues.iter().any(|i| i.code == code && i.objects.contains(&id));
        assert!(has("ambient_no_sound", empty));
        assert!(has("ambient_missing_file", gone));
        assert!(has("ambient_loop_no_marker", once));
        assert!(has("ambient_silent_unnamed", once));
        assert!(has("ambient_stereo_positional", once));
        assert!(has("ambient_loop_mp3", mp3));
        assert!(!issues.iter().any(|i| i.objects.contains(&ok)), "{issues:?}");
        assert!(has("ambient_bad_soundscript", bad));
        assert!(has("soundscape_missing", ss2));
        assert!(has("soundscape_wave_missing", ss));
        assert!(has("soundscape_nested_missing", ss));
        assert!(has("trigger_soundscape_target", trig));
        assert!(has("soundscape_overlap", ss));
        assert!(issues.iter().any(|i| i.code == "sound_rate"));
        // Without content only the content-free checks run.
        let bare = audio_qa_entities(snap.entities.iter().map(|r| &r.entity), &NoAudioContent);
        assert!(bare.iter().all(|i| !matches!(i.code, "ambient_missing_file" | "soundscape_missing" | "sound_rate")));
        assert!(bare.iter().any(|i| i.code == "ambient_no_sound"));
    }

    #[test]
    fn probes_areas_zoning_and_occlusion() {
        let mut doc = Document::new_empty();
        room(&mut doc);
        // Outside the room: a loud sound right behind the wall, and a soundscape with an outdoor dsp inside.
        doc.create_point_entity("ambient_generic", DVec3::new(1100.0, 512.0, 64.0), &[kv("message", "ambient/loop.wav"), kv("radius", "1500")]).unwrap();
        let ss = doc.create_point_entity("env_soundscape", DVec3::new(512.0, 512.0, 128.0), &[kv("soundscape", "outside"), kv("radius", "2000")]).unwrap();
        let snap = MapSnapshot::capture(&doc);
        let settings = AudioAuditSettings { probe_spacing: 128.0, ..AudioAuditSettings::default() };
        let m = acoustic_model(&snap, &NoKnowledge, &Content, &settings);
        assert!(m.probes.len() >= 40, "{}", m.probes.len());
        let centre = DVec3::new(512.0, 512.0, EAR_HEIGHT);
        let p = m.probes.iter().min_by(|a, b| a.ear.distance(centre).total_cmp(&b.ear.distance(centre))).expect("probe");
        assert!(p.enclosure > 0.9 && p.roof, "{p:?}");
        assert!(PresetFamily::of_preset(p.preset).is_some_and(PresetFamily::indoor), "{p:?}");
        assert!(m.areas.len() <= 2, "{}", m.areas.len());
        let a = &m.areas[0];
        assert_eq!(a.soundscape.as_ref().map(|s| s.0), Some(ss));
        assert_eq!(a.mismatch, Mismatch::Strong);
        let z = zoning(&m);
        assert!(z.iter().any(|s| s.kind == "change_dsp_strong"), "{z:?}");
        let leaks = occlusion(&m, settings.leak_db);
        assert_eq!(leaks.len(), 1, "{leaks:?}");
        assert!(leaks[0].worst_db >= 30.0);
        let (loss, walls) = m.world.wall_loss(DVec3::new(-100.0, 512.0, 64.0), DVec3::new(512.0, 512.0, 64.0));
        assert_eq!(walls, 1);
        assert!(loss >= 30.0);
        assert!(quiet_areas(&m).is_empty());
    }

    #[test]
    fn footsteps_and_live_checks() {
        struct K;
        impl CheckKnowledge for K {
            fn audio(&self) -> Option<&dyn AudioContent> {
                Some(&Content)
            }
        }
        let mut doc = Document::new_empty();
        room(&mut doc);
        doc.create_point_entity("ambient_generic", DVec3::new(64.0, 64.0, 64.0), &[]).unwrap();
        let snap = MapSnapshot::capture(&doc);
        let rows = footsteps(&snap, &K, &Content);
        let grass = rows.iter().find(|r| r.material.eq_ignore_ascii_case("NATURE/GRASS01")).expect("grass");
        assert_eq!(grass.code, "footstep_wrong_surfaceprop");
        assert_eq!(grass.expected, Some(Family::Grass));
        assert_eq!(grass.faces.len(), 1);
        let brick = rows.iter().find(|r| r.material.eq_ignore_ascii_case("BRICK/WALL")).expect("brick");
        assert_eq!(brick.code, "footstep_no_surfaceprop");
        let mut out = Vec::new();
        check_footsteps(&snap, &K, &mut out);
        assert_eq!(out.len(), 2);
        check_audio(&snap, &K, &mut out);
        assert!(out.iter().any(|p| p.code == "ambient_no_sound"));
        let mut none = Vec::new();
        check_footsteps(&snap, &NoKnowledge, &mut none);
        assert!(none.is_empty());
    }

    #[test]
    fn ambient_suggestions_apply_strip_and_settings() {
        let mut doc = Document::new_empty();
        room(&mut doc);
        let fire = doc.create_point_entity("env_fire", DVec3::new(200.0, 200.0, 8.0), &[]).unwrap();
        doc.create_point_entity("prop_static", DVec3::new(800.0, 800.0, 8.0), &[kv("model", "models/props/generator01.mdl")]).unwrap();
        doc.create_point_entity("prop_static", DVec3::new(820.0, 800.0, 8.0), &[kv("model", "models/props/generator01.mdl")]).unwrap();
        let snap = MapSnapshot::capture(&doc);
        let mut st = AudioAuditSettings::default();
        let list = ambient_suggestions(&snap, &NoKnowledge, &Content, &st, &AmbientKind::ALL);
        assert_eq!(list.len(), 2, "{list:?}");
        assert!(list.iter().any(|s| s.source == ObjRef::Entity(fire) && s.sound.as_deref() == Some("ambient/fire_loop.wav")));
        st.skip_kinds = vec![AmbientKind::Machine];
        assert_eq!(ambient_suggestions(&snap, &NoKnowledge, &Content, &st, &AmbientKind::ALL).len(), 1);
        let ids = doc.add_ambient_sounds(&list, &[], "", "my_amb", "Amb").unwrap();
        assert_eq!(ids.len(), 2);
        assert_eq!(doc.undo_label(), Some("Add ambient sounds"));
        let snap = MapSnapshot::capture(&doc);
        assert!(ambient_suggestions(&snap, &NoKnowledge, &Content, &AudioAuditSettings::default(), &AmbientKind::ALL).is_empty());
        assert!(doc.add_ambient_sounds(&list, &[], "", "two words", "Amb").is_err());
        assert_eq!(doc.strip_ambient_sounds("my_amb").unwrap(), 2);
        assert_eq!(doc.undo_label(), Some("Remove ambient sounds"));
        // Settings round trip through the map.
        let mut s = AudioAuditSettings::default();
        s.ambient_tag = "zz_amb".into();
        s.sounds.insert(AmbientKind::Water, vec!["ambient/water/river.wav".into()]);
        s.skip_kinds = vec![AmbientKind::Buzz];
        s.quiet_soundscape = "my.quiet".into();
        assert!(doc.set_audio_audit_settings(&s).unwrap());
        assert!(!doc.set_audio_audit_settings(&s).unwrap());
        assert_eq!(doc.audio_audit_settings(), s);
        let reopened = Document::from_map(hp_vmf::parse(&doc.to_vmf_string()).unwrap());
        assert_eq!(reopened.audio_audit_settings(), s);
        // Quiet areas get a soundscape when one is set.
        let quiet = [QuietArea { area: 0, position: DVec3::new(512.0, 512.0, 64.0), probes: 5, radius: 600.0, dsp: 17 }];
        let ids = doc.add_ambient_sounds(&[], &quiet, "my.quiet", "zz_amb", "Amb").unwrap();
        assert_eq!(ids.len(), 1);
        assert!(doc.add_ambient_sounds(&[], &quiet, "", "zz_amb", "Amb").is_err());
    }
}
