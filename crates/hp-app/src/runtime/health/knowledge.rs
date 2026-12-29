use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use hp_editor::limits::checks::{AssetKey, CheckKnowledge, MaterialFacts, ToolUse};
use hp_editor::limits::snapshot::MapSnapshot;
use hp_editor::model_fix::{ModelFacts, suggest_models};
use hp_fgd::{PropertyType, ResolvedFgd};
use hp_fs::GameFs;
use hp_fs::deps::{DepKind, DepRoot, DepsCache, ResolveOptions, RootKind, sound_path};
use parking_lot::Mutex;

use crate::state::MaterialInfo;

#[derive(Clone, Debug, Default)]
pub(crate) struct ClassFacts {
    pub solid: bool,
    pub keys: HashMap<String, bool>,
    pub assets: HashMap<String, AssetKey>,
    pub inputs: HashSet<String>,
}

pub(crate) fn class_facts(fgd: &ResolvedFgd, class: &str) -> Option<ClassFacts> {
    let c = fgd.class(class)?;
    let mut keys = HashMap::new();
    let mut assets = HashMap::new();
    for p in &c.props {
        let name = p.name.to_ascii_lowercase();
        keys.insert(name.clone(), matches!(p.kind, PropertyType::TargetDestination | PropertyType::TargetNameOrClass));
        let kind = match p.kind {
            PropertyType::Studio => Some(AssetKey::Model),
            PropertyType::Sound => Some(AssetKey::Sound),
            PropertyType::ParticleSystem => Some(AssetKey::Particle),
            PropertyType::Material | PropertyType::Sprite | PropertyType::Decal => Some(AssetKey::Material),
            _ => None,
        };
        if let Some(k) = kind {
            assets.insert(name, k);
        }
    }
    let inputs = c.inputs.iter().map(|i| i.name.to_ascii_lowercase()).collect();
    Some(ClassFacts { solid: c.is_solid(), keys, assets, inputs })
}

pub(crate) fn material_facts(info: &MaterialInfo) -> MaterialFacts {
    use hp_vmt::ToolKind;
    let tool = info.tool.map(|t| match t {
        ToolKind::Nodraw => ToolUse::Nodraw,
        ToolKind::Clip | ToolKind::PlayerClip | ToolKind::NpcClip => ToolUse::Clip,
        ToolKind::Trigger => ToolUse::Trigger,
        ToolKind::Skybox | ToolKind::Skybox2d => ToolUse::Sky,
        ToolKind::Hint => ToolUse::Hint,
        ToolKind::Skip => ToolUse::Skip,
        ToolKind::AreaPortal => ToolUse::AreaPortal,
        ToolKind::Occluder => ToolUse::Occluder,
        ToolKind::Origin => ToolUse::Origin,
        ToolKind::Invisible | ToolKind::BlockLight | ToolKind::BlockBullets | ToolKind::Fog | ToolKind::Ladder => {
            ToolUse::NonSolid
        }
        ToolKind::Other => MaterialFacts::guess(&info.name).tool.unwrap_or(ToolUse::NonSolid),
    });
    MaterialFacts {
        missing: info.missing,
        tool,
        water: info.is_water && tool.is_none(),
        translucent: (info.translucent || info.non_solid) && tool.is_none(),
        blend: (!info.missing).then_some(info.is_blend),
    }
}

pub(crate) fn can_shatter(material: &hp_vmt::Material) -> bool {
    material.get("$crackmaterial").is_some_and(|v| !v.trim().is_empty())
        || material.shader.eq_ignore_ascii_case("shatteredglass")
        || material.proxies.as_ref().is_some_and(|p| p.child("breakablesurface").is_some())
}

#[derive(Debug, Default)]
pub(crate) struct AssetAnswers {
    pub generation: u64,
    pub sounds: HashMap<String, bool>,
    pub particles: HashMap<String, bool>,
    /// CSEET model fixer: facts per model path (lower case), read once per content generation.
    pub models: HashMap<String, Option<ModelFacts>>,
}

fn read_i32(d: &[u8], at: usize) -> Option<i32> {
    d.get(at..at + 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Body combinations of a model: the product of the model counts of its body parts.
pub(crate) fn body_combinations(mdl: &[u8]) -> u64 {
    let (Some(n), Some(index)) = (read_i32(mdl, 232), read_i32(mdl, 236)) else { return 1 };
    if !(1..=256).contains(&n) || index <= 0 {
        return 1;
    }
    let mut total: u64 = 1;
    for i in 0..n as usize {
        let models = read_i32(mdl, index as usize + i * 16 + 4).unwrap_or(1).max(1);
        total = total.saturating_mul(models as u64);
    }
    total
}

/// CSEET model fixer: what an MDL says ($staticprop, prop_data, skins, bodies); `collision` from its `.phy`.
pub(crate) fn model_facts_of(mdl: &[u8], collision: bool) -> Option<ModelFacts> {
    let h = hp_mdl::read_header(mdl).ok()?;
    let mut f = ModelFacts {
        static_prop: h.is_static_prop(),
        collision,
        skins: h.num_skin_families.max(1),
        bodies: body_combinations(mdl),
        ..ModelFacts::default()
    };
    f.read_keyvalues(&h.keyvalues);
    Some(f)
}

pub(crate) struct Knowledge {
    pub classes: Option<Arc<HashMap<String, Option<ClassFacts>>>>,
    pub materials: Arc<HashMap<String, MaterialFacts>>,
    pub fs: Option<GameFs>,
    pub answers: Arc<Mutex<AssetAnswers>>,
    pub deps_cache: Arc<DepsCache>,
    pub instance_names: Arc<Vec<String>>,
    /// CSEET: the confirmed neighbour maps of the open map (transition sync).
    pub transitions: Option<Arc<crate::transition_sync::TransitionKnowledge>>,
    /// CSEET audio audit: sounds, soundscapes and surfaceprops of the mounted content.
    pub audio: Option<Arc<crate::audio_content::AudioIndex>>,
}

fn normalize(name: &str) -> String {
    let mut s = name.trim().replace('\\', "/").to_ascii_lowercase();
    if let Some(rest) = s.strip_prefix("materials/") {
        s = rest.to_owned();
    }
    if let Some(rest) = s.strip_suffix(".vmt") {
        s = rest.to_owned();
    }
    s
}

impl Knowledge {
    fn class(&self, class: &str) -> Option<&ClassFacts> {
        self.classes.as_ref()?.get(&class.trim().to_ascii_lowercase())?.as_ref()
    }

    pub(crate) fn resolve_assets(&self, snap: &MapSnapshot, cancel: &std::sync::atomic::AtomicBool) {
        let Some(fs) = &self.fs else { return };
        let mut sounds: HashSet<String> = HashSet::new();
        let mut particles: HashSet<String> = HashSet::new();
        for r in &snap.entities {
            let e = &r.entity;
            for (key, v) in &e.props {
                let v = v.trim();
                if v.is_empty() || v.len() > 260 {
                    continue;
                }
                match self.asset_key(&e.classname, key) {
                    Some(AssetKey::Sound) => {
                        sounds.insert(v.to_owned());
                    }
                    Some(AssetKey::Particle) => {
                        particles.insert(v.to_owned());
                    }
                    _ => {}
                }
            }
        }
        let todo: Vec<DepRoot> = {
            let mut a = self.answers.lock();
            if a.generation != fs.generation() {
                *a = AssetAnswers { generation: fs.generation(), ..AssetAnswers::default() };
            }
            let s = sounds.iter().filter(|n| !a.sounds.contains_key(*n)).map(|n| (RootKind::Sound, n.clone()));
            let p = particles.iter().filter(|n| !a.particles.contains_key(*n)).map(|n| (RootKind::Particle, n.clone()));
            s.chain(p).map(|(kind, name)| DepRoot { kind, name, why: String::new() }).collect()
        };
        if todo.is_empty() {
            return;
        }
        let graph = fs.resolve_dependencies(
            &todo,
            &ResolveOptions { map_name: "", cancel: Some(cancel), ..ResolveOptions::default() },
            &self.deps_cache,
        );
        if graph.cancelled {
            return;
        }
        let missing: HashSet<(DepKind, String)> =
            graph.missing.iter().map(|m| (m.kind, m.name.to_ascii_lowercase())).collect();
        let mut a = self.answers.lock();
        for root in todo {
            let name = root.name.trim().to_ascii_lowercase();
            match root.kind {
                RootKind::Sound => {
                    let file = sound_path(&root.name).map(|p| p.to_ascii_lowercase());
                    let gone = missing.contains(&(DepKind::Sound, name.clone()))
                        || file.is_some_and(|f| missing.contains(&(DepKind::Sound, f)));
                    a.sounds.insert(root.name, !gone);
                }
                RootKind::Particle => {
                    let gone = missing.contains(&(DepKind::ParticleSystem, name));
                    a.particles.insert(root.name, !gone);
                }
                _ => {}
            }
        }
    }
}

impl CheckKnowledge for Knowledge {
    fn class_exists(&self, class: &str) -> Option<bool> {
        let classes = self.classes.as_ref()?;
        Some(classes.get(&class.trim().to_ascii_lowercase()).is_some_and(Option::is_some))
    }

    fn is_brush_class(&self, class: &str) -> Option<bool> {
        self.class(class).map(|c| c.solid)
    }

    fn is_target_key(&self, class: &str, key: &str) -> Option<bool> {
        self.class(class)?.keys.get(&key.to_ascii_lowercase()).copied()
    }

    fn class_has_input(&self, class: &str, input: &str) -> Option<bool> {
        let c = self.class(class)?;
        (!c.inputs.is_empty()).then(|| c.inputs.contains(&input.trim().to_ascii_lowercase()))
    }

    fn asset_key(&self, class: &str, key: &str) -> Option<AssetKey> {
        self.class(class)?.assets.get(&key.to_ascii_lowercase()).copied()
    }

    fn material(&self, name: &str) -> Option<MaterialFacts> {
        self.materials.get(&normalize(name)).copied()
    }

    fn model_exists(&self, path: &str) -> Option<bool> {
        Some(self.fs.as_ref()?.exists(&path.trim().replace('\\', "/").to_ascii_lowercase()))
    }

    fn material_has_crack(&self, name: &str) -> Option<bool> {
        let material = self.fs.as_ref()?.material(&normalize(name))?;
        Some(can_shatter(&material))
    }

    fn sound_exists(&self, name: &str) -> Option<bool> {
        self.fs.as_ref()?;
        self.answers.lock().sounds.get(name.trim()).copied()
    }

    fn particle_exists(&self, name: &str) -> Option<bool> {
        self.fs.as_ref()?;
        self.answers.lock().particles.get(name.trim()).copied()
    }

    fn extra_target_names(&self) -> &[String] {
        &self.instance_names
    }

    fn audio(&self) -> Option<&dyn hp_editor::audio_audit::AudioContent> {
        self.audio.as_deref().map(|a| a as &dyn hp_editor::audio_audit::AudioContent)
    }

    fn transition_map(&self) -> Option<&str> {
        self.transitions.as_ref().map(|t| t.this_map.as_str())
    }

    fn paired_map(&self, map: &str) -> hp_editor::transition::Paired {
        self.transitions.as_ref().map_or(hp_editor::transition::Paired::Unknown, |t| t.lookup(map))
    }

    fn model_facts(&self, path: &str) -> Option<ModelFacts> {
        let fs = self.fs.as_ref()?;
        let key = path.trim().replace('\\', "/").to_ascii_lowercase();
        if let Some(f) = self.answers.lock().models.get(&key) {
            return *f;
        }
        let facts = fs.read(&key).and_then(|d| model_facts_of(&d, fs.exists(&hp_mdl::phy_path(&key))));
        self.answers.lock().models.insert(key, facts);
        facts
    }

    fn model_suggestions(&self, path: &str) -> Vec<String> {
        let Some(fs) = self.fs.as_ref() else { return Vec::new() };
        let models = fs.models();
        suggest_models(path, models.iter().map(|m| m.name.as_str()), 3)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CSEET: model fixer / edict optimizer trial on copies of real maps, with the real mounted content.
    /// `CSEET_MODELFIX_GAME` game dir, `CSEET_MODELFIX_EXTRA` extra game dirs (`;`), `CSEET_MODELFIX_VMFS` VMF
    /// copies (`;`), `CSEET_MODELFIX_OUT` folder for the fixed copies and `report.txt`.
    /// `cargo test -p hp-app --release --lib modelfix_trial -- --ignored --nocapture`
    #[test]
    #[ignore = "needs CSEET_MODELFIX_* and game content"]
    #[allow(clippy::print_stderr, clippy::unwrap_used, clippy::expect_used)]
    fn modelfix_trial() {
        use std::fmt::Write as _;

        use hp_editor::edicts::estimate_edicts_for;
        // MAX_EDICTS of the SDK 2013 engines (BS2 runs on them), not Garry's Mod's 8192.
        const LIMIT: usize = 2048;
        use hp_editor::limits::checks::{CheckOptions, check_snapshot};
        use hp_editor::{Document, Problem};
        let (Ok(game), Ok(vmfs), Ok(out)) = (
            std::env::var("CSEET_MODELFIX_GAME"),
            std::env::var("CSEET_MODELFIX_VMFS"),
            std::env::var("CSEET_MODELFIX_OUT"),
        ) else {
            return;
        };
        let extra: Vec<std::path::PathBuf> = std::env::var("CSEET_MODELFIX_EXTRA")
            .unwrap_or_default()
            .split(';')
            .filter(|s| !s.trim().is_empty())
            .map(std::path::PathBuf::from)
            .collect();
        let profile = hp_fs::games::GameProfile::from_game_dir(std::path::Path::new(&game), &[]).expect("game");
        let opts = hp_fs::MountOptions { extra_game_dirs: extra, ..hp_fs::MountOptions::default() };
        let fs = GameFs::for_game(&profile, &opts).expect("mount");
        eprintln!("mounted {} models", fs.models().len());
        let codes = [
            "static_physics_model",
            "static_not_staticprop",
            "physics_no_collision",
            "bad_skin",
            "bad_body",
            "missing_model",
            "texture_seam",
            "edict_dynamic_to_static",
            "edict_physics_to_static",
            "edict_brush_to_detail",
            "edict_light_name",
            "edict_merge_logic_auto",
        ];
        let mut report = String::new();
        for vmf in vmfs.split(';').filter(|s| !s.trim().is_empty()) {
            let t = std::time::Instant::now();
            let mut doc = Document::open(std::path::Path::new(vmf)).expect("open");
            let k = Knowledge {
                classes: None,
                materials: Arc::new(HashMap::new()),
                fs: Some(fs.clone()),
                answers: Arc::default(),
                deps_cache: Arc::new(DepsCache::new()),
                instance_names: Arc::new(Vec::new()),
                transitions: None,
                audio: None,
            };
            let snap = MapSnapshot::capture(&doc);
            let before = estimate_edicts_for(&snap, LIMIT).used;
            let problems = check_snapshot(&snap, &k, &CheckOptions::default());
            let _ = writeln!(report, "== {vmf}\nedicts before: {before} / {LIMIT} ({} free) (checked in {:.1} s)", LIMIT as i64 - before as i64, t.elapsed().as_secs_f64());
            for code in codes {
                let list: Vec<&Problem> = problems.iter().filter(|p| p.code == code).collect();
                if list.is_empty() {
                    let _ = writeln!(report, "  {code}: 0");
                    continue;
                }
                let objects: usize = list.iter().map(|p| p.objects.len()).sum();
                let with_fix = list.iter().filter(|p| p.fixable).count();
                let _ = writeln!(report, "  {code}: {} problems, {objects} objects, {with_fix} fixable", list.len());
                for p in list.iter().take(3) {
                    let _ = writeln!(report, "    e.g. {}", p.message);
                }
                if code == "missing_model" {
                    continue; // suggestions are reviewed one by one, never applied in bulk
                }
                let mut fixed = 0;
                for p in &list {
                    if doc.fix_problem(p).expect("fix") {
                        fixed += 1;
                    }
                }
                let _ = writeln!(report, "    fixed {fixed}");
            }
            let snap = MapSnapshot::capture(&doc);
            let after = estimate_edicts_for(&snap, LIMIT).used;
            let left = check_snapshot(&snap, &k, &CheckOptions::default());
            let _ = writeln!(report, "edicts after: {after} / {LIMIT} ({} free, saved {})", LIMIT as i64 - after as i64, before.saturating_sub(after));
            for code in codes {
                let n = left.iter().filter(|p| p.code == code).map(|p| p.objects.len()).sum::<usize>();
                let _ = writeln!(report, "  left {code}: {n} objects");
            }
            let name = std::path::Path::new(vmf).file_stem().unwrap().to_string_lossy().into_owned();
            let dest = std::path::Path::new(&out).join(format!("{name}_MODELFIX.vmf"));
            std::fs::write(&dest, hp_vmf::write(&doc.to_map())).expect("save");
            let _ = writeln!(report, "saved {}\n", dest.display());
            eprintln!("{report}");
        }
        std::fs::write(std::path::Path::new(&out).join("report.txt"), &report).expect("report");
    }

    #[test]
    fn model_bodies_and_bad_files() {
        let mut d = vec![0u8; 400];
        d[232..236].copy_from_slice(&2i32.to_le_bytes());
        d[236..240].copy_from_slice(&300i32.to_le_bytes());
        d[304..308].copy_from_slice(&3i32.to_le_bytes());
        d[320..324].copy_from_slice(&2i32.to_le_bytes());
        assert_eq!(body_combinations(&d), 6);
        assert_eq!(body_combinations(&d[..100]), 1);
        assert_eq!(model_facts_of(b"not a model", false), None);
    }

    #[test]
    fn material_facts_from_infos() {
        let info = |tool: Option<hp_vmt::ToolKind>| MaterialInfo { name: "x".into(), tool, ..MaterialInfo::default() };
        assert_eq!(material_facts(&info(Some(hp_vmt::ToolKind::Nodraw))).tool, Some(ToolUse::Nodraw));
        assert!(material_facts(&info(Some(hp_vmt::ToolKind::Skybox2d))).sky());
        assert!(!material_facts(&info(Some(hp_vmt::ToolKind::PlayerClip))).seals());
        let glass = MaterialInfo { translucent: true, ..MaterialInfo::default() };
        assert!(!material_facts(&glass).seals());
        let grate = MaterialInfo { alpha_test: true, non_solid: true, ..MaterialInfo::default() };
        assert!(!material_facts(&grate).seals(), "alpha tested brushes do not seal, like in the compiler");
        let water = MaterialInfo { is_water: true, ..MaterialInfo::default() };
        assert!(material_facts(&water).water);
        let parse = |s: &str| hp_vmt::parse(s).expect("vmt");
        assert!(can_shatter(&parse("ShatteredGlass { $basetexture glass/a }")));
        assert!(can_shatter(&parse("LightmappedGeneric { $crackmaterial glass/b }")));
        assert!(can_shatter(&parse("LightmappedGeneric { Proxies { BreakableSurface { } } }")));
        assert!(!can_shatter(&parse("LightmappedGeneric { $basetexture glass/c $translucent 1 }")));
        assert_eq!(normalize("Materials\\Brick/Wall.VMT"), "brick/wall");
    }

    #[test]
    fn class_facts_from_the_fgd() {
        let src = r#"
@BaseClass = Targetname [ targetname(target_source) : "Name" input Kill(void) : "" ]
@PointClass base(Targetname) = ambient_generic : "Sound" [ message(sound) : "Sound" target(target_destination) : "T" ]
@SolidClass base(Targetname) = func_door : "Door" [ input Open(void) : "" ]
"#;
        let fgd = hp_fgd::Fgd::parse(src, None).resolve();
        let amb = class_facts(&fgd, "AMBIENT_GENERIC").expect("class");
        assert!(!amb.solid);
        assert_eq!(amb.keys.get("target"), Some(&true));
        assert_eq!(amb.keys.get("message"), Some(&false));
        assert_eq!(amb.assets.get("message"), Some(&AssetKey::Sound));
        let door = class_facts(&fgd, "func_door").expect("door");
        assert!(door.solid);
        assert!(door.inputs.contains("open") && door.inputs.contains("kill"));
        assert!(class_facts(&fgd, "nothing").is_none());
        let mut classes = HashMap::new();
        classes.insert("func_door".to_owned(), Some(door));
        classes.insert("weird".to_owned(), None);
        let k = Knowledge {
            classes: Some(Arc::new(classes)),
            materials: Arc::new(HashMap::new()),
            fs: None,
            answers: Arc::default(),
            deps_cache: Arc::new(DepsCache::new()),
            instance_names: Arc::new(vec!["a-door".to_owned()]),
            transitions: None,
            audio: None,
        };
        assert_eq!(k.extra_target_names(), ["a-door".to_owned()]);
        assert_eq!(k.class_exists("Func_Door"), Some(true));
        assert_eq!(k.class_exists("weird"), Some(false));
        assert_eq!(k.class_has_input("func_door", "Open"), Some(true));
        assert_eq!(k.class_has_input("func_door", "Explode"), Some(false));
        assert_eq!(k.model_exists("models/x.mdl"), None);
        assert_eq!(k.sound_exists("x.wav"), None);
    }
}
