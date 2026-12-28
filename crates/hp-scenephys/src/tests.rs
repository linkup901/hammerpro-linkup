use super::*;
use hp_geom::PrimitiveParams;

const FRAME: f64 = 1.0 / 60.0;

fn block(doc: &mut Document, min: [f64; 3], max: [f64; 3], owner: Owner) {
    let params = PrimitiveParams { bounds: Aabb::new(min.into(), max.into()), ..Default::default() };
    doc.create_primitive(&params, owner).unwrap();
}

fn entity(doc: &mut Document, class: &str, at: [f64; 3], keys: &[(&str, &str)]) -> Id {
    let keys: Vec<(String, String)> = keys.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    doc.create_point_entity(class, at.into(), &keys).unwrap()
}

/// A floor at height 0.
fn room() -> Document {
    let mut doc = Document::new_empty();
    block(&mut doc, [-1024.0, -1024.0, -32.0], [1024.0, 1024.0, 0.0], Owner::World);
    doc
}

/// A 32 unit crate of 20 kg as `models/box.mdl`.
fn live() -> LivePhysics {
    let corner = |i: usize| [0, 1, 2].map(|axis| if (i >> axis) & 1 == 0 { -16.0f32 } else { 16.0 });
    let quad = |a: u32, b: u32, c: u32, d: u32| [[a, b, c], [a, c, d]];
    let faces =
        [quad(0, 2, 3, 1), quad(4, 5, 7, 6), quad(0, 1, 5, 4), quad(2, 6, 7, 3), quad(0, 4, 6, 2), quad(1, 3, 7, 5)];
    let solid = hp_mdl::CollisionSolid {
        vertices: (0..8).map(corner).collect(),
        triangles: faces.concat(),
        ledges: Vec::new(),
    };
    let collision = hp_mdl::CollisionModel { solids: vec![solid] };
    let model = ModelBody { collision, mass: 20.0, damping: 0.0, angular_damping: 0.0 };
    let mut live = LivePhysics::default();
    live.models.insert("models/box.mdl".into(), Some(Arc::new(model)));
    live
}

const BOX: (&str, &str) = ("model", "models/box.mdl");

struct Play<'a> {
    map: Map<'a>,
    live: LivePhysics,
    hidden: HashSet<Id>,
    moved: HashMap<Id, DMat4>,
    outputs: Vec<(Id, &'static str)>,
}

impl<'a> Play<'a> {
    fn new(doc: &'a Document) -> Self {
        let (hidden, moved, outputs) = Default::default();
        Self { map: Map::new(doc, None), live: live(), hidden, moved, outputs }
    }

    fn input(&mut self, id: Id, input: &str) -> bool {
        let done = self.live.input(self.map, id, input, "", &self.moved, &self.hidden);
        self.drain();
        done
    }

    fn drain(&mut self) {
        for (id, visible) in self.live.take_visibility() {
            if visible {
                self.hidden.remove(&id);
            } else {
                self.hidden.insert(id);
            }
        }
        self.outputs.extend(self.live.take_outputs());
    }

    fn run(&mut self, seconds: f64) {
        for _ in 0..(seconds / FRAME).round() as usize {
            self.live.step(self.map, FRAME, &self.moved, &self.hidden);
            self.drain();
        }
    }

    fn at(&self, id: Id) -> DVec3 {
        self.live.transform(self.map, id).unwrap().w_axis.truncate()
    }
}

#[test]
fn a_crate_released_by_enable_motion_falls_and_rests_on_the_floor() {
    let mut doc = room();
    let prop = entity(&mut doc, "prop_physics", [0.0, 0.0, 200.0], &[BOX, ("spawnflags", "8")]);
    let physbox = entity(&mut doc, "func_physbox", [0.0; 3], &[("spawnflags", "32768")]);
    block(&mut doc, [200.0, 0.0, 100.0], [232.0, 32.0, 132.0], Owner::Entity(physbox));
    let revision = doc.revision();
    let mut play = Play::new(&doc);
    play.run(1.0);
    assert!(!play.live.started() && play.live.poses(play.map).is_empty(), "nothing asked for physics yet");
    assert!(play.input(prop, "wake"));
    play.run(1.0);
    assert_eq!(play.at(prop).z, 200.0, "Wake does not enable motion");
    assert!(play.input(prop, "enablemotion") && play.input(physbox, "enablemotion"));
    let paused = play.live.poses(play.map);
    play.live.step(play.map, 0.0, &play.moved, &play.hidden);
    assert_eq!(play.live.poses(play.map), paused, "a paused scene stands still");
    play.run(0.5);
    // Half a second at 600 units per second squared is 75 units, a little less with the drag of the air.
    let fallen = 200.0 - play.at(prop).z;
    assert!((65.0..=77.0).contains(&fallen), "{fallen}");
    play.run(4.0);
    assert!((play.at(prop).z - 16.0).abs() < 1.0, "{:?}", play.at(prop));
    let poses = play.live.poses(play.map);
    assert_eq!(poses.len(), 1, "the physbox is a brush entity: {poses:?}");
    assert!(poses[0].entity == prop && poses[0].visible);
    let moved = play.live.transforms(play.map);
    assert!(moved.len() == 1 && moved[0].0 == physbox);
    assert!((moved[0].1.w_axis.z + 100.0).abs() < 1.0, "{moved:?}");
    // 32 x 32 x 32 units of the default surface: 2000 kg per cubic metre.
    let mass = play.live.sim.as_ref().unwrap().mass(play.live.bodies[&physbox].body).unwrap();
    assert!((mass - 1073.9).abs() < 1.0, "{mass}");
    assert_eq!(play.outputs, [(prop, "OnMotionEnabled"), (physbox, "OnMotionEnabled")]);
    assert_eq!(doc.revision(), revision, "the map is never edited");
}

#[test]
fn a_crate_leaves_with_what_carries_it() {
    let mut doc = room();
    let table = entity(&mut doc, "func_breakable", [0.0; 3], &[]);
    block(&mut doc, [-64.0, -64.0, 80.0], [64.0, 64.0, 96.0], Owner::Entity(table));
    let shelf = entity(&mut doc, "func_brush", [0.0; 3], &[]);
    block(&mut doc, [300.0, -64.0, 80.0], [400.0, 64.0, 96.0], Owner::Entity(shelf));
    let a = entity(&mut doc, "prop_physics", [0.0, 0.0, 112.0], &[BOX]);
    let b = entity(&mut doc, "prop_physics", [350.0, 0.0, 112.0], &[BOX]);
    let afloat = entity(&mut doc, "prop_physics", [0.0, 200.0, 300.0], &[BOX]);
    let mut play = Play::new(&doc);
    play.live.support_lost(play.map, table, &play.moved, &play.hidden);
    assert!(play.live.started(), "a crate stands on it");
    assert!(play.input(table, "break"));
    assert!(play.hidden.contains(&table) && play.outputs == [(table, "OnBreak")]);
    assert!(play.input(table, "break") && play.outputs.len() == 1, "only once");
    play.run(2.0);
    assert!((play.at(a).z - 16.0).abs() < 1.0, "{:?}", play.at(a));
    assert!((play.at(b).z - 112.0).abs() < 0.1, "the other one keeps standing: {:?}", play.at(b));
    assert_eq!(play.at(afloat).z, 300.0, "what nothing touches sleeps on");
    play.input(b, "wake");
    play.run(0.5);
    assert!((play.at(b).z - 112.0).abs() < 1.0, "still on its shelf: {:?}", play.at(b));
    // Kill and Disable reach the physics as an entity that got hidden.
    play.hidden.insert(shelf);
    play.run(2.0);
    assert!((play.at(b).z - 16.0).abs() < 1.0, "{:?}", play.at(b));
}

#[test]
fn a_lift_carries_a_crate() {
    let mut doc = room();
    let lift = entity(&mut doc, "func_tracktrain", [0.0; 3], &[]);
    block(&mut doc, [-64.0, -64.0, 0.0], [64.0, 64.0, 8.0], Owner::Entity(lift));
    let prop = entity(&mut doc, "prop_physics", [0.0, 0.0, 24.5], &[BOX]);
    let mut play = Play::new(&doc);
    play.input(prop, "wake");
    play.run(1.0);
    for k in 1..=120 {
        play.moved.insert(lift, DMat4::from_translation(DVec3::Z * f64::from(k)));
        play.run(FRAME);
    }
    play.run(0.5);
    assert!((play.at(prop).z - 144.0).abs() < 2.0, "{:?}", play.at(prop));
}

#[test]
fn explosions_push_with_the_numbers_of_the_game() {
    let mut doc = room();
    block(&mut doc, [300.0, -200.0, 0.0], [310.0, 200.0, 200.0], Owner::World);
    let near = entity(&mut doc, "prop_physics", [100.0, 0.0, 17.0], &[BOX]);
    let behind = entity(&mut doc, "prop_physics", [360.0, 0.0, 17.0], &[BOX]);
    let far = entity(&mut doc, "prop_physics", [0.0, 900.0, 17.0], &[BOX]);
    let stuck = entity(&mut doc, "prop_physics", [0.0, -100.0, 17.0], &[BOX, ("forcetoenablemotion", "100")]);
    let boom =
        entity(&mut doc, "env_explosion", [0.0, 0.0, 17.0], &[("iMagnitude", "100"), ("iRadiusOverride", "500")]);
    let push = entity(&mut doc, "env_physexplosion", [0.0, 0.0, 17.0], &[("magnitude", "300"), ("radius", "500")]);
    let mut play = Play::new(&doc);
    assert!(play.input(boom, "explode"));
    play.run(FRAME);
    // 100 - 84 x 100 / 500 = 83 points, 300 kg units per second each, on 20 kg.
    let speed = play.live.velocity(near).unwrap();
    let full = 83.2 * 300.0 / 20.0;
    assert!(speed.x > full * 0.8 && speed.x < full * 1.2, "{speed:?}");
    assert!(play.at(near).x > 100.0);
    assert_eq!(play.at(behind).x, 360.0, "behind a wall");
    assert!(!play.live.owns(far), "out of reach");
    assert_eq!(play.outputs, [(stuck, "OnMotionEnabled")]);
    let before = play.live.velocity(near);
    play.input(boom, "explode");
    assert!(play.live.blasts.is_empty() && play.live.velocity(near) == before, "an explosion happens once");
    play.input(push, "explode");
    play.run(FRAME);
    assert!(play.live.velocity(behind).unwrap().x > 100.0, "a physexplosion goes through walls");
}

fn dropped_torch() -> (Document, [Id; 5]) {
    let mut doc = room();
    let torch = entity(&mut doc, "prop_physics", [500.0, 0.0, 300.0], &[BOX, ("targetname", "torch")]);
    let keys = [("targetname", "beam"), ("parentname", "torch"), ("angles", "0 0 0")];
    let beam = entity(&mut doc, "env_projectedtexture", [520.0, 0.0, 300.0], &keys);
    let keys = [("targetname", "tpl"), ("Template01", "torch"), ("Template02", "beam")];
    let template = entity(&mut doc, "point_template", [500.0, 0.0, 300.0], &keys);
    let keys = [
        ("EntityTemplate", "tpl"),
        ("PostSpawnSpeed", "200"),
        ("PostSpawnDirection", "0 90 0"),
        ("PostSpawnDirectionVariance", "0.1"),
        ("angles", "0 90 0"),
    ];
    let maker = entity(&mut doc, "env_entity_maker", [0.0, 0.0, 100.0], &keys);
    let stand = entity(&mut doc, "prop_physics", [0.0, 60.0, 17.0], &[BOX]);
    (doc, [torch, beam, template, maker, stand])
}

#[test]
fn a_spawned_prop_gets_its_speed_and_its_light_follows() {
    let (doc, [torch, beam, _, maker, _]) = dropped_torch();
    let mut play = Play::new(&doc);
    play.hidden.extend([torch, beam]);
    assert!(play.input(maker, "forcespawn"));
    assert!(play.hidden.is_empty() && play.outputs == [(maker, "OnEntitySpawned")]);
    let speed = play.live.velocity(torch).unwrap();
    assert!((speed.length() - 200.0).abs() < 1e-6 && speed.y > 190.0, "{speed:?}");
    assert!(play.at(torch).distance(DVec3::new(0.0, 0.0, 100.0)) < 1e-6, "{:?}", play.at(torch));
    assert!(play.at(beam).distance(DVec3::new(0.0, 20.0, 100.0)) < 1e-6, "turned with the maker: {:?}", play.at(beam));
    for _ in 0..40 {
        play.run(0.1);
        let body = play.live.transform(play.map, torch).unwrap();
        assert!(play.at(beam).distance(body.transform_point3(DVec3::X * 20.0)) < 1e-6);
    }
    assert!(play.at(torch).z < 60.0, "it fell: {:?}", play.at(torch));
    let poses = play.live.poses(play.map);
    assert!(poses.iter().any(|p| p.entity == beam && p.visible && p.origin.distance(play.at(beam)) < 1e-6));
    play.input(torch, "break");
    assert!(play.hidden.contains(&torch) && play.hidden.contains(&beam), "the light goes with the prop");
    assert!(play.live.poses(play.map).iter().filter(|p| p.entity == beam).all(|p| !p.visible));
}

#[test]
fn the_same_scene_gives_the_same_result() {
    let (doc, [torch, _, template, maker, stand]) = dropped_torch();
    let scene = || {
        let mut play = Play::new(&doc);
        play.input(maker, "forcespawn");
        play.run(3.0);
        let first = play.live.poses(play.map);
        play.input(maker, "forcespawn");
        assert!(play.at(torch).z > 99.0, "a second copy replaces the first");
        play.run(1.0);
        (first, play.live.poses(play.map), play.outputs)
    };
    let a = scene();
    assert_eq!(a, scene(), "bit for bit");
    assert!(a.0.iter().any(|p| p.entity == stand), "it loaded what it could hit");
    let mut play = Play::new(&doc);
    play.input(template, "forcespawn");
    assert_eq!(play.at(torch), DVec3::new(500.0, 0.0, 300.0), "a template alone spawns in place, without a push");
    assert_eq!(play.live.velocity(torch), Some(DVec3::ZERO));
}

#[test]
fn collision_is_loaded_as_far_as_the_bodies_get() {
    let mut doc = Document::new_empty();
    for k in 0..40 {
        let x = f64::from(k) * 512.0;
        block(&mut doc, [x - 256.0, -256.0, -32.0], [x + 256.0, 256.0, 0.0], Owner::World);
    }
    let prop = entity(&mut doc, "prop_physics", [0.0, 0.0, 17.0], &[BOX]);
    let mut play = Play::new(&doc);
    play.input(prop, "wake");
    play.run(0.2);
    let few = play.live.report().triangles;
    assert!(few <= 5 * 12, "{few}");
    play.live.throw(prop, DVec3::new(1500.0, 0.0, 400.0));
    play.run(4.0);
    assert!(play.at(prop).x > 700.0 && play.at(prop).z > 10.0, "{:?}", play.at(prop));
    let more = play.live.report().triangles;
    assert!(more > few && more < 40 * 12, "{few} {more}");
}

fn folder(variable: &str, or: &str) -> std::path::PathBuf {
    std::env::var_os(variable).map_or_else(|| or.into(), Into::into)
}

/// The models of an installed Half-Life 2, or None where there is none.
fn game() -> Option<hp_fs::GameFs> {
    let hl2 = folder("CSEET_HL2_DIR", "C:/SteamLibrary/steamapps/common/Half-Life 2/hl2");
    let fs = hp_fs::GameFs::empty();
    if fs.add_vpk(&hl2.join("hl2_misc_dir.vpk")).is_err() {
        eprintln!("skipping: Half-Life 2 is not installed");
        return None;
    }
    for episode in ["episodic/ep1_pak_dir.vpk", "ep2/ep2_pak_dir.vpk"] {
        let _ = fs.add_vpk(&hl2.with_file_name(episode));
    }
    Some(fs)
}

#[test]
fn a_killed_soldier_falls_from_the_pose_he_was_in() {
    let Some(fs) = game() else { return };
    let mut doc = room();
    let soldier = entity(&mut doc, "npc_combine_s", [0.0; 3], &[("model", "models/combine_soldier.mdl")]);
    let crowbar =
        entity(&mut doc, "prop_physics", [200.0, 0.0, 40.0], &[("model", "models/props_junk/wood_crate001a.mdl")]);
    let run = |sequence: Option<&str>| {
        let mut play = Play::new(&doc);
        play.map.fs = Some(&fs);
        let death = Death {
            placement: Some(DMat4::from_translation(DVec3::new(50.0, 0.0, 0.0))),
            sequence: sequence.map(|s| (s.to_owned(), 0.3)),
            impulse: DVec3::X * 8000.0,
            ..Default::default()
        };
        assert!(play.live.kill(play.map, soldier, &death));
        assert!(!play.live.kill(play.map, soldier, &death), "once");
        let start = play.live.bones();
        play.run(4.0);
        (start, play.live.bones(), play.at(soldier), play)
    };
    let (start, end, at, mut play) = run(Some("walkeasy_all"));
    assert!(start.len() == 1 && start[0].0 == soldier);
    let (still, ..) = run(None);
    assert_ne!(start, still, "the sequence decides how he stands");
    assert!(at.x > 55.0 && at.x < 250.0 && at.z > 0.0 && at.z < 20.0, "pushed and lying: {at:?}");
    assert!(end[0].1.iter().flatten().flatten().all(|v| v.is_finite()));
    assert_eq!(end, run(Some("walkeasy_all")).1, "bit for bit");
    let poses = play.live.poses(play.map);
    assert!(poses.iter().any(|p| p.entity == soldier && p.visible));
    play.input(crowbar, "wake");
    let crate_mass = play.live.sim.as_ref().unwrap().mass(play.live.bodies[&crowbar].body).unwrap();
    assert!(crate_mass > 1.0 && crate_mass != 10.0, "from the .phy: {crate_mass}");
    assert!(play.live.report().skipped.is_empty());
}

/// Cost on a real map: `CSEET_BIG_MAP=<vmf> cargo test -p hp-scenephys -- --ignored --nocapture`.
#[test]
#[ignore = "needs a big map"]
fn cost_on_a_big_map() {
    let Some(fs) = game() else { return };
    let _ = fs.add_game_dir(&folder("CSEET_MOD_DIR", ""));
    let path = std::env::var_os("CSEET_BIG_MAP").expect("CSEET_BIG_MAP");
    let doc = Document::from_map(hp_vmf::parse(&std::fs::read_to_string(path).unwrap()).unwrap());
    let classes = ["prop_physics", "prop_physics_override", "env_entity_maker", "env_physexplosion", "env_explosion"];
    let mut ids: Vec<Id> = doc.scene().entities().keys().copied().collect();
    ids.sort_unstable();
    println!("{} solids, {} entities", doc.scene().solids().len(), ids.len());
    let mut done = HashMap::new();
    for id in ids {
        let class = &doc.scene().entity(id).unwrap().entity.classname;
        let count = done.entry(class.clone()).or_insert(0);
        if !classes.contains(&class.as_str()) || *count >= 4 {
            continue;
        }
        *count += 1;
        let mut play = Play::new(&doc);
        play.map.fs = Some(&fs);
        let from = play.at(id);
        let input = match class.as_str() {
            "env_entity_maker" => "forcespawn",
            "env_physexplosion" | "env_explosion" => "explode",
            _ => "enablemotion",
        };
        let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1000.0;
        let t = std::time::Instant::now();
        play.input(id, input);
        play.run(FRAME);
        let first = ms(t);
        let (mut worst, t) = (0.0f64, std::time::Instant::now());
        for _ in 0..300 {
            let t = std::time::Instant::now();
            play.run(FRAME);
            worst = worst.max(ms(t));
        }
        println!(
            "{class} {id}: first frame {first:.1} ms, then {:.2} ms (worst {worst:.1}), moved {:.0}, {:?}",
            ms(t) / 300.0,
            play.at(id).distance(from),
            play.live.report()
        );
    }
}
