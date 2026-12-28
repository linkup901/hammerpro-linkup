//! CSEET Sequence Preview: what the logic asks about animations (length, movement, walks, attachments), read from
//! the models of the mounted game.

use std::sync::Arc;

use ahash::AHashMap;
use glam::{DMat4, DVec3, DVec4};
use hp_mdl::{AnimRef, AnimSet};
use hp_seq::actor::{AnimSource, ClipInfo, Gait};
use parking_lot::Mutex;

use crate::util::model_key;

type Read = Box<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

/// Models kept in memory; one more empties the cache.
const MAX_MODELS: usize = 48;
/// A walk slower than this (units per second) goes nowhere.
const MIN_SPEED: f64 = 1.0;

const WALKS: [&str; 6] =
    ["ACT_WALK", "ACT_WALK_RIFLE", "ACT_WALK_PISTOL", "ACT_WALK_AIM_RIFLE", "ACT_WALK_ANGRY", "ACT_WALK_RELAXED"];
const RUNS: [&str; 6] =
    ["ACT_RUN", "ACT_RUN_RIFLE", "ACT_RUN_PISTOL", "ACT_RUN_AIM_RIFLE", "ACT_RUN_PROTECTED", "ACT_RUN_CROUCH"];
/// Combine soldiers always carry a gun, and their weapon turns ACT_WALK into ACT_WALK_RIFLE.
const RIFLE_WALKS: [&str; 4] = ["ACT_WALK_RIFLE", "ACT_WALK", "ACT_WALK_AIM_RIFLE", "ACT_WALK_EASY"];
const RIFLE_RUNS: [&str; 4] = ["ACT_RUN_RIFLE", "ACT_RUN", "ACT_RUN_AIM_RIFLE", "ACT_RUN_CROUCH_RIFLE"];
const WALK_NAMES: [&str; 5] = ["walk_all", "walkunarmed_all", "walk", "walk1", "walk_all_moderate"];
const RUN_NAMES: [&str; 5] = ["run_all", "runall", "run", "run1", "sprint_all"];

struct ModelAnims {
    set: AnimSet,
    clips: Mutex<AHashMap<String, Option<ClipInfo>>>,
    gaits: Mutex<[Option<Option<Gait>>; 2]>,
}

impl ModelAnims {
    fn anim(&self, sequence: &str) -> Option<AnimRef> {
        self.set.sequence_at(self.set.sequence_index(sequence)?, &[])
    }

    fn clip_of(&self, anim: &AnimRef) -> ClipInfo {
        let movement = self.set.movement(anim).into_iter();
        ClipInfo {
            seconds: anim.clip.duration(),
            looping: anim.clip.looping,
            movement: movement.map(|(c, p, yaw)| (c, DVec3::from(p.map(f64::from)), f64::from(yaw))).collect(),
        }
    }

    fn gait_at(&self, index: usize) -> Option<Gait> {
        let anim = self.set.sequence_at(index, &[])?;
        let clip = self.clip_of(&anim);
        let distance = clip.movement.last().map_or(0.0, |(_, p, _)| p.length());
        let speed = distance / f64::from(clip.seconds);
        (speed.is_finite() && speed > MIN_SPEED)
            .then(|| Some(Gait { sequence: self.set.sequence_info(index)?.name.clone(), speed }))
            .flatten()
    }

    fn find_gait(&self, model: &str, run: bool) -> Option<Gait> {
        let file = model.rsplit('/').next().unwrap_or(model);
        let rifle = file.starts_with("combine_") && file.contains("soldier");
        let activities: &[&str] = match (run, rifle) {
            (false, false) => &WALKS,
            (true, false) => &RUNS,
            (false, true) => &RIFLE_WALKS,
            (true, true) => &RIFLE_RUNS,
        };
        let names: &[&str] = if run { &RUN_NAMES } else { &WALK_NAMES };
        let by_activity = activities.iter().filter_map(|a| self.set.activity_sequence(a));
        let by_name = names.iter().filter_map(|n| self.set.sequence_index(n));
        by_activity.chain(by_name).find_map(|i| self.gait_at(i))
    }
}

/// The animation facts of one mounted game. Models are read on first use and kept, so it may be asked every frame.
pub struct AnimFacts {
    read: Read,
    models: Mutex<AHashMap<String, Option<Arc<ModelAnims>>>>,
}

impl AnimFacts {
    /// `read` returns a file by its game path (`models/...`).
    pub fn new(read: impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static) -> Self {
        Self { read: Box::new(read), models: Mutex::default() }
    }

    fn model(&self, path: &str) -> Option<Arc<ModelAnims>> {
        let path = model_key(path);
        if let Some(known) = self.models.lock().get(&path) {
            return known.clone();
        }
        let set = (self.read)(&path).and_then(|mdl| AnimSet::load(&mdl, |p| (self.read)(p)));
        let anims = set.map(|set| Arc::new(ModelAnims { set, clips: Mutex::default(), gaits: Mutex::default() }));
        let mut models = self.models.lock();
        if models.len() >= MAX_MODELS {
            models.clear();
        }
        models.insert(path, anims.clone());
        anims
    }

    /// The sequences of a model, those of its included models too.
    pub fn sequences(&self, model: &str) -> Vec<String> {
        let Some(m) = self.model(model) else { return Vec::new() };
        (0..m.set.sequence_count()).filter_map(|i| m.set.sequence_info(i).map(|s| s.name.clone())).collect()
    }

    /// The attachments of a model.
    pub fn attachments(&self, model: &str) -> Vec<String> {
        self.model(model).map(|m| m.set.attachment_names().map(str::to_owned).collect()).unwrap_or_default()
    }
}

impl AnimSource for AnimFacts {
    fn clip(&self, model: &str, sequence: &str) -> Option<ClipInfo> {
        let m = self.model(model)?;
        let key = sequence.trim().to_ascii_lowercase();
        if let Some(known) = m.clips.lock().get(&key) {
            return known.clone();
        }
        let clip = m.anim(&key).map(|a| m.clip_of(&a));
        m.clips.lock().insert(key, clip.clone());
        clip
    }

    /// The first of the usual walk (run) activities whose sequence really moves; then the usual sequence names.
    fn gait(&self, model: &str, run: bool) -> Option<Gait> {
        let m = self.model(model)?;
        let known = m.gaits.lock()[usize::from(run)].clone();
        known.unwrap_or_else(|| {
            let gait = m.find_gait(&model_key(model), run);
            m.gaits.lock()[usize::from(run)] = Some(gait.clone());
            gait
        })
    }

    fn idle(&self, model: &str) -> Option<String> {
        let m = self.model(model)?;
        Some(m.set.sequence_info(m.set.default_sequence(None, true)?)?.name.clone())
    }

    fn attachment(&self, model: &str, sequence: &str, cycle: f32, name: &str) -> Option<DMat4> {
        let m = self.model(model)?;
        let a = m.set.attachment(&m.anim(sequence)?, cycle, name)?;
        let row = |r: [f32; 4]| DVec4::from(r.map(f64::from));
        Some(DMat4::from_cols(row(a[0]), row(a[1]), row(a[2]), DVec4::W).transpose())
    }
}

impl crate::AssetManager {
    pub(crate) fn anim_source_impl(&self) -> Option<Arc<AnimFacts>> {
        let fs = self.fs.as_ref()?;
        let stamp = (self.mount_gen, fs.generation());
        let mut slot = self.anim_facts.lock();
        if let Some((s, facts)) = slot.as_ref()
            && *s == stamp
        {
            return Some(Arc::clone(facts));
        }
        let fs = fs.clone();
        let facts = Arc::new(AnimFacts::new(move |p| fs.read(p)));
        *slot = Some((stamp, Arc::clone(&facts)));
        Some(facts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_walker as walker;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const MODEL: &str = "models/test/walker.mdl";

    #[test]
    fn facts_come_from_the_model_and_its_includes_and_files_are_read_once() {
        let reads = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&reads);
        let facts = AnimFacts::new(move |p| {
            count.fetch_add(1, Ordering::Relaxed);
            walker::files().into_iter().find(|(n, _)| *n == p).map(|(_, b)| b)
        });
        assert_eq!(facts.idle(MODEL).as_deref(), Some("idle01"));
        assert_eq!(facts.gait(MODEL, false), Some(Gait { sequence: "walk_all".into(), speed: 100.0 }));
        assert_eq!(facts.gait(MODEL, true), Some(Gait { sequence: "run_all".into(), speed: 200.0 }));
        let clip = facts.clip(r"Models\Test\Walker.mdl", "WALK_ALL").expect("clip");
        assert!(clip.looping && clip.seconds == 1.0);
        assert_eq!(clip.movement.last(), Some(&(1.0, DVec3::new(100.0, 0.0, 0.0), 0.0)));
        assert!(facts.clip(MODEL, "idle01").expect("idle").movement.is_empty());
        assert!(facts.clip(MODEL, "nothing").is_none() && facts.clip("models/none.mdl", "idle01").is_none());
        let m = facts.attachment(MODEL, "walk_all", 0.5, "light").expect("attachment");
        assert!((m.transform_point3(DVec3::ZERO) - DVec3::new(5.0, 20.0, 52.0)).length() < 1e-3, "{m:?}");
        assert!((m.transform_vector3(DVec3::X) - DVec3::X).length() < 1e-6);
        assert_eq!(facts.attachments(MODEL)[0], "light");
        assert_eq!(facts.sequences(MODEL), ["idle01", "walk_all", "run_all"]);
        assert_eq!(reads.load(Ordering::Relaxed), 3, "the model, its include and the missing one, each once");
    }

    #[test]
    fn soldiers_walk_with_their_rifle_and_a_walk_in_place_does_not_count() {
        let walks = |rifle: Vec<walker::Move>| {
            let own = [
                walker::seq("walkunarmed_all", "ACT_WALK", 11, 0, walker::ahead(11, 50.0)),
                walker::seq("walk_all", "ACT_WALK_RIFLE", 11, 0, rifle),
            ];
            let mdl = walker::mdl(&own, None);
            AnimFacts::new(move |_| Some(mdl.clone()))
        };
        let name = |f: &AnimFacts, m: &str| f.gait(m, false).map(|g| g.sequence);
        let armed = walks(walker::ahead(11, 80.0));
        assert_eq!(name(&armed, "models/combine_super_soldier.mdl").as_deref(), Some("walk_all"));
        assert_eq!(name(&armed, "models/humans/group01/male_01.mdl").as_deref(), Some("walkunarmed_all"));
        let still = walks(Vec::new());
        assert_eq!(name(&still, "models/combine_super_soldier.mdl").as_deref(), Some("walkunarmed_all"));
        assert!(armed.gait("models/combine_super_soldier.mdl", true).is_none(), "no run at all");
    }
}
