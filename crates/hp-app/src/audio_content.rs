//! CSEET: what the mounted content says about sounds, for the audio audit (hp_editor::audio_audit): sound file
//! headers, soundscripts (game_sounds_manifest and the map's level sounds), soundscapes (soundscapes_manifest and
//! the map's own soundscape file), material surfaceprops and looping sounds per ambient kind. Also the loudness
//! report (peak and RMS of the mounted WAV/MP3 data). Everything is read lazily and cached per index.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::OnceLock;

use hp_editor::audio_audit::{
    AmbientKind, AudioContent, SoundFile, SoundKind, SoundscapeFacts, clean_sound_path, is_sound_file, sound_file_info,
};
use hp_fs::GameFs;
use hp_soundscape::game_sounds::GameSounds;
use hp_soundscape::library::{Library, Origin, manifest_files};
use hp_vmf::Entity;
use parking_lot::Mutex;
use serde::Serialize;

const MAX_SCRIPT_BYTES: usize = 8 << 20;
/// Sound files decoded by the loudness report at most (bigger ones are skipped).
pub const MAX_LOUDNESS_BYTES: usize = 64 << 20;

/// The audio facts of one mounted game for one map.
pub struct AudioIndex {
    fs: Option<GameFs>,
    map: Option<String>,
    scripts: OnceLock<GameSounds>,
    scapes: OnceLock<Library>,
    files: Mutex<HashMap<String, Option<SoundFile>>>,
    props: Mutex<HashMap<String, Option<Option<String>>>>,
    loops: Mutex<HashMap<AmbientKind, Vec<String>>>,
}

impl std::fmt::Debug for AudioIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioIndex").field("mounted", &self.fs.is_some()).field("map", &self.map).finish()
    }
}

impl AudioIndex {
    /// `map`: the map's name (no extension), for scripts/soundscapes_<map>.txt and maps/<map>_level_sounds.txt.
    pub fn new(fs: Option<GameFs>, map: Option<String>) -> AudioIndex {
        AudioIndex {
            fs,
            map: map.map(|m| m.to_ascii_lowercase()),
            scripts: OnceLock::new(),
            scapes: OnceLock::new(),
            files: Mutex::new(HashMap::new()),
            props: Mutex::new(HashMap::new()),
            loops: Mutex::new(HashMap::new()),
        }
    }

    /// The index of the app's mounted content for the open map.
    pub fn of_state(state: &crate::AppState) -> AudioIndex {
        let map = state.doc.path().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned());
        AudioIndex::new(state.assets.fs().cloned(), map)
    }

    pub fn fs(&self) -> Option<&GameFs> {
        self.fs.as_ref()
    }

    fn text(&self, rel: &str) -> Option<String> {
        let b = self.fs.as_ref()?.read(rel)?;
        (b.len() <= MAX_SCRIPT_BYTES).then(|| hp_kv::decode(&b).0.into_owned())
    }

    fn scripts(&self) -> &GameSounds {
        self.scripts.get_or_init(|| {
            let mut g = GameSounds::default();
            if let Some(manifest) = self.text("scripts/game_sounds_manifest.txt")
                && let Ok(root) = hp_kv::parse(&manifest)
            {
                let mut blocks = vec![&root];
                while let Some(b) = blocks.pop() {
                    for (k, v) in &b.props {
                        if (k.eq_ignore_ascii_case("precache_file") || k.eq_ignore_ascii_case("preload_file"))
                            && let Some(t) = self.text(&v.trim().replace('\\', "/").to_ascii_lowercase())
                        {
                            g.add_file(&t, false);
                        }
                    }
                    blocks.extend(b.children.iter());
                }
            }
            if let Some(m) = &self.map
                && let Some(t) = self.text(&format!("maps/{m}_level_sounds.txt"))
            {
                g.add_file(&t, true);
            }
            g
        })
    }

    fn scapes(&self) -> &Library {
        self.scapes.get_or_init(|| {
            let mut lib = Library::default();
            let own = self.map.as_ref().map(|m| format!("scripts/soundscapes_{m}.txt"));
            if let Some(manifest) = self.text("scripts/soundscapes_manifest.txt") {
                for f in manifest_files(&manifest) {
                    if own.as_deref() == Some(f.as_str()) {
                        continue;
                    }
                    if let Some(t) = self.text(&f) {
                        lib.add_file(&f, &t, Origin::Game, false);
                    }
                }
            }
            if let Some(own) = own
                && let Some(t) = self.text(&own)
            {
                lib.add_file(&own, &t, Origin::Map, true);
            }
            lib
        })
    }

    /// Soundscript entries and soundscapes loaded (for reports).
    pub fn counts(&self) -> (usize, usize) {
        if self.fs.is_none() {
            return (0, 0);
        }
        (self.scripts().len(), self.scapes().len())
    }

    /// Every sound file the map uses: ambient_generic sounds (soundscript waves too) and the waves of the
    /// soundscapes its soundscape entities name (nested ones too). Paths are relative to sound/.
    pub fn used_sounds<'a>(&self, ents: impl Iterator<Item = &'a Entity>) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut scapes: Vec<String> = Vec::new();
        for e in ents {
            let c = e.classname.to_ascii_lowercase();
            if c == "ambient_generic" {
                let m = e.get("message").unwrap_or("").trim();
                if is_sound_file(m) {
                    out.insert(clean_sound_path(m));
                } else if let Some(w) = self.soundscript(m) {
                    out.extend(w.iter().map(|x| clean_sound_path(x)));
                }
            } else if c == "env_soundscape" || c == "env_soundscape_triggerable" {
                if let Some(s) = e.get("soundscape") {
                    scapes.push(s.trim().to_ascii_lowercase());
                }
            }
        }
        let mut seen = BTreeSet::new();
        while let Some(s) = scapes.pop() {
            if !seen.insert(s.clone()) || seen.len() > 512 {
                continue;
            }
            if let Some(f) = self.soundscape(&s) {
                out.extend(f.waves.iter().map(|w| clean_sound_path(w)).filter(|w| !w.is_empty()));
                scapes.extend(f.nested.iter().map(|n| n.to_ascii_lowercase()));
            }
        }
        out
    }
}

impl AudioContent for AudioIndex {
    fn mounted(&self) -> bool {
        self.fs.is_some()
    }

    fn sound_file(&self, path: &str) -> Option<SoundFile> {
        let fs = self.fs.as_ref()?;
        let p = clean_sound_path(path);
        if let Some(hit) = self.files.lock().get(&p) {
            return *hit;
        }
        let rel = format!("sound/{p}");
        let info = if p.ends_with(".mp3") || p.ends_with(".wav") {
            fs.read(&rel).map(|b| sound_file_info(&p, &b))
        } else {
            fs.exists(&rel).then_some(SoundFile { kind: SoundKind::Other, rate: None, channels: None, loop_marker: false })
        };
        self.files.lock().insert(p, info);
        info
    }

    fn soundscript(&self, name: &str) -> Option<Vec<String>> {
        self.fs.as_ref()?;
        self.scripts().get(name.trim()).map(|s| s.waves.clone())
    }

    fn soundscape(&self, name: &str) -> Option<SoundscapeFacts> {
        self.fs.as_ref()?;
        let e = self.scapes().get(name.trim())?;
        let s = e.soundscape();
        Some(SoundscapeFacts {
            dsp: s.dsp,
            waves: s.waves().into_iter().map(str::to_owned).collect(),
            nested: s.nested().map(|n| n.name.clone()).collect(),
            map_file: e.origin == Origin::Map,
        })
    }

    fn surfaceprop(&self, material: &str) -> Option<Option<String>> {
        let fs = self.fs.as_ref()?;
        let key = material.trim().to_ascii_lowercase();
        if let Some(hit) = self.props.lock().get(&key) {
            return hit.clone();
        }
        let v = fs.material(&key).map(|m| {
            m.surface_prop().or_else(|| m.surface_prop2()).map(str::to_owned).filter(|s| !s.trim().is_empty())
        });
        self.props.lock().insert(key, v.clone());
        v
    }

    fn loop_candidates(&self, kind: AmbientKind) -> Vec<String> {
        let Some(fs) = self.fs.as_ref() else { return Vec::new() };
        if let Some(hit) = self.loops.lock().get(&kind) {
            return hit.clone();
        }
        let words = kind.sound_words();
        let sounds = fs.sounds();
        let mut cands: Vec<&str> = sounds
            .iter()
            .map(|s| s.name.as_str())
            .filter(|n| {
                let l = n.to_ascii_lowercase();
                l.ends_with(".wav") && words.iter().any(|w| l.contains(w))
            })
            .collect();
        // Ambient folders and names saying "loop" first, then shorter names.
        cands.sort_by_key(|n| {
            let l = n.to_ascii_lowercase();
            (!l.starts_with("ambient/"), !l.contains("loop"), l.len(), l)
        });
        let mut out = Vec::new();
        for n in cands.into_iter().take(200) {
            if self.sound_file(n).is_some_and(|f| f.loop_marker) {
                out.push(n.to_ascii_lowercase());
                if out.len() >= 5 {
                    break;
                }
            }
        }
        self.loops.lock().insert(kind, out.clone());
        out
    }
}

/// Loudness of one sound file.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LoudRow {
    pub path: String,
    pub group: &'static str,
    pub rate: u32,
    pub channels: u16,
    pub seconds: f64,
    pub peak_db: f64,
    pub rms_db: f64,
    /// RMS difference with the median of its group (dB).
    pub vs_group_db: f64,
    pub flags: Vec<&'static str>,
}

/// Group of a sound path (loudness is compared inside a group).
pub fn sound_group(path: &str) -> &'static str {
    let p = path.to_ascii_lowercase();
    if p.starts_with("music/") || p.contains("/music/") {
        "music"
    } else if p.starts_with("ambient/") || p.contains("ambience") || p.contains("loop") {
        "ambient"
    } else if p.starts_with("ui/") || p.starts_with("buttons/") || p.starts_with("common/") {
        "ui"
    } else if p.starts_with("vo/") || p.starts_with("npc/") || p.contains("voice") {
        "voice"
    } else {
        "sfx"
    }
}

fn db(x: f64) -> f64 {
    if x <= 1e-9 { -180.0 } else { 20.0 * x.log10() }
}

/// Peak and RMS (dBFS) of decoded samples.
pub fn levels(samples: &[f32]) -> (f64, f64) {
    let mut peak = 0.0_f64;
    let mut sum = 0.0_f64;
    let mut n = 0usize;
    for s in samples {
        if s.is_finite() {
            let v = f64::from(*s);
            peak = peak.max(v.abs());
            sum += v * v;
            n += 1;
        }
    }
    (db(peak), db((sum / n.max(1) as f64).sqrt()))
}

/// Measures the given sound files (paths relative to sound/) from the mounted content. Files that cannot be
/// read or decoded are returned in the second list with the reason.
pub fn loudness(fs: &GameFs, paths: &[String]) -> (Vec<LoudRow>, Vec<(String, String)>) {
    use rayon::prelude::*;
    let results: Vec<Result<LoudRow, (String, String)>> = paths
        .par_iter()
        .map(|p| {
            let rel = format!("sound/{}", clean_sound_path(p));
            let bytes = fs.read(&rel).ok_or_else(|| (p.clone(), "missing".to_owned()))?;
            if bytes.len() > MAX_LOUDNESS_BYTES {
                return Err((p.clone(), "too big".to_owned()));
            }
            let s = hp_audio::decode(&bytes, p).map_err(|e| (p.clone(), e.to_string()))?;
            let (peak_db, rms_db) = levels(&s.samples);
            Ok(LoudRow {
                path: p.clone(),
                group: sound_group(p),
                rate: s.rate,
                channels: s.channels,
                seconds: s.duration(),
                peak_db,
                rms_db,
                vs_group_db: 0.0,
                flags: Vec::new(),
            })
        })
        .collect();
    let mut rows = Vec::new();
    let mut failed = Vec::new();
    for r in results {
        match r {
            Ok(x) => rows.push(x),
            Err(e) => failed.push(e),
        }
    }
    flag_loudness(&mut rows);
    (rows, failed)
}

/// Sets each row's difference with its group's median RMS and its flags: CLIP (peak above -0.5 dBFS),
/// SILENT (peak below -60 dBFS), LOUD / QUIET (more than 6 dB from the group median).
pub fn flag_loudness(rows: &mut [LoudRow]) {
    let mut by: BTreeMap<&'static str, Vec<f64>> = BTreeMap::new();
    for r in rows.iter() {
        if r.peak_db > -60.0 {
            by.entry(r.group).or_default().push(r.rms_db);
        }
    }
    let medians: BTreeMap<&'static str, f64> = by
        .into_iter()
        .map(|(g, mut v)| {
            v.sort_by(f64::total_cmp);
            (g, v[v.len() / 2])
        })
        .collect();
    for r in rows.iter_mut() {
        r.flags.clear();
        if r.peak_db > -0.5 {
            r.flags.push("clip");
        }
        if r.peak_db < -60.0 {
            r.flags.push("silent");
            continue;
        }
        if let Some(m) = medians.get(r.group) {
            r.vs_group_db = ((r.rms_db - m) * 10.0).round() / 10.0;
            if r.vs_group_db > 6.0 {
                r.flags.push("loud");
            } else if r.vs_group_db < -6.0 {
                r.flags.push("quiet");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(path: &str, peak: f64, rms: f64) -> LoudRow {
        LoudRow {
            path: path.into(),
            group: sound_group(path),
            rate: 44_100,
            channels: 1,
            seconds: 1.0,
            peak_db: peak,
            rms_db: rms,
            vs_group_db: 0.0,
            flags: Vec::new(),
        }
    }

    #[test]
    fn levels_groups_and_flags() {
        let (p, r) = levels(&[0.5, -0.5, 0.5, -0.5]);
        assert!((p - -6.02).abs() < 0.01 && (r - -6.02).abs() < 0.01);
        assert_eq!(levels(&[]).0, -180.0);
        assert_eq!(sound_group("music/theme.mp3"), "music");
        assert_eq!(sound_group("ambient/wind_loop.wav"), "ambient");
        assert_eq!(sound_group("vo/hello.wav"), "voice");
        assert_eq!(sound_group("weapons/shot.wav"), "sfx");
        let mut rows = vec![
            row("weapons/a.wav", -3.0, -20.0),
            row("weapons/b.wav", -0.1, -21.0),
            row("weapons/c.wav", -10.0, -35.0),
            row("weapons/d.wav", -80.0, -90.0),
        ];
        flag_loudness(&mut rows);
        assert!(rows[1].flags.contains(&"clip"));
        assert!(rows[2].flags.contains(&"quiet"));
        assert_eq!(rows[3].flags, vec!["silent"]);
        assert!(rows[0].flags.is_empty());
    }

    #[test]
    fn unmounted_index_knows_nothing() {
        let i = AudioIndex::new(None, Some("Map".into()));
        assert!(!i.mounted());
        assert_eq!(i.sound_file("a.wav"), None);
        assert_eq!(i.surfaceprop("x"), None);
        assert!(i.loop_candidates(AmbientKind::Fire).is_empty());
        assert_eq!(i.counts(), (0, 0));
    }
}

/// Material facts of the snapshot's materials from the app's mounted content (tool textures, water,
/// translucency), for the audio audit's geometry.
#[derive(Debug, Default)]
pub struct MaterialKnowledge(HashMap<String, hp_editor::limits::checks::MaterialFacts>);

impl hp_editor::limits::checks::CheckKnowledge for MaterialKnowledge {
    fn material(&self, name: &str) -> Option<hp_editor::limits::checks::MaterialFacts> {
        self.0.get(&name.trim().to_ascii_lowercase()).copied()
    }
}

/// Reads the facts of every material of the snapshot (content must be ready; unknown materials are guessed
/// from their names by the audit).
pub fn material_knowledge(state: &mut crate::AppState, snap: &hp_editor::limits::snapshot::MapSnapshot) -> MaterialKnowledge {
    use hp_editor::limits::checks::{MaterialFacts, ToolUse};
    let mut map = HashMap::new();
    if state.assets.status() != crate::state::AssetStatus::Ready {
        return MaterialKnowledge(map);
    }
    for m in snap.materials.iter() {
        let Some(info) = state.assets.material_info(&m.display) else { continue };
        let tool = info.tool.map(|_| MaterialFacts::guess(&info.name).tool.unwrap_or(ToolUse::NonSolid));
        map.insert(
            m.display.trim().to_ascii_lowercase(),
            MaterialFacts {
                missing: info.missing,
                tool,
                water: info.is_water && tool.is_none(),
                translucent: (info.translucent || info.non_solid) && tool.is_none(),
                blend: (!info.missing).then_some(info.is_blend),
            },
        );
    }
    MaterialKnowledge(map)
}

/// Everything the Audio panel and the audio_report tool show, computed in one pass.
#[derive(Clone, Debug, Default)]
pub struct AudioSummary {
    pub mounted: bool,
    pub soundscripts: usize,
    pub soundscapes: usize,
    pub issues: Vec<hp_editor::audio_audit::AudioIssue>,
    pub footsteps: Vec<hp_editor::audio_audit::FootstepRow>,
    pub probes: usize,
    pub spacing: f64,
    pub areas: Vec<hp_editor::audio_audit::Area>,
    pub uncovered_probes: usize,
    pub leaks: Vec<hp_editor::audio_audit::Leak>,
    pub zoning: Vec<hp_editor::audio_audit::ZoneSuggestion>,
    pub ambient: Vec<hp_editor::audio_audit::AmbientSuggestion>,
    pub quiet: Vec<hp_editor::audio_audit::QuietArea>,
    pub ms: u64,
}

/// Soundscape gaps of a model as QA issues: areas (3 probes or more) where most probes hear no soundscape.
pub fn gap_issues(m: &hp_editor::audio_audit::AcousticModel) -> Vec<hp_editor::audio_audit::AudioIssue> {
    m.areas
        .iter()
        .filter(|a| a.probes.len() >= 3 && a.uncovered * 2 > a.probes.len())
        .map(|a| hp_editor::audio_audit::AudioIssue {
            severity: hp_editor::Severity::Warning,
            code: "soundscape_gap",
            message: format!(
                "area {} around {:.0} {:.0} {:.0}: {} of {} probes hear no soundscape (the previous one keeps playing)",
                a.index,
                a.center.x,
                a.center.y,
                a.center.z,
                a.uncovered,
                a.probes.len()
            ),
            objects: Vec::new(),
            detail: format!("{:.0} {:.0} {:.0}", a.center.x, a.center.y, a.center.z),
        })
        .collect()
}

/// Runs every audio check and report (not the loudness report) on a snapshot.
pub fn audio_summary(
    snap: &hp_editor::limits::snapshot::MapSnapshot,
    k: &dyn hp_editor::limits::checks::CheckKnowledge,
    content: &AudioIndex,
    settings: &hp_editor::audio_audit::AudioAuditSettings,
) -> AudioSummary {
    use hp_editor::audio_audit as aa;
    let t = std::time::Instant::now();
    let ents = snap.entities.iter().map(|r| &r.entity);
    let mut issues = aa::audio_qa_entities(ents, content);
    let model = aa::acoustic_model(snap, k, content, settings);
    issues.extend(gap_issues(&model));
    let (soundscripts, soundscapes) = content.counts();
    AudioSummary {
        mounted: content.mounted(),
        soundscripts,
        soundscapes,
        issues,
        footsteps: aa::footsteps(snap, k, content),
        probes: model.probes.len(),
        spacing: model.spacing,
        uncovered_probes: model.heard.iter().filter(|h| h.is_none()).count(),
        leaks: aa::occlusion(&model, settings.leak_db),
        zoning: aa::zoning(&model),
        ambient: aa::ambient_suggestions(snap, k, content, settings, &aa::AmbientKind::ALL),
        quiet: aa::quiet_areas(&model),
        areas: model.areas,
        ms: t.elapsed().as_millis() as u64,
    }
}
