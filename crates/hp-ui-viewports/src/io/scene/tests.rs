//! A scene of the shape of the Majestic Forest squad leader: he walks in, his light follows his rifle, he
//! sweeps the doorway, walks a loop, and attacks when the player comes near.

use std::sync::Arc;

use glam::{DMat4, DVec3};
use hp_seq::actor::{AnimSource, ClipInfo, Gait};
use hp_vmf::{Connection, Entity, Id};

use super::*;
use crate::io::run::{FireInput, PlayerPoint, SceneRun, SceneRunOptions, run_scene_in};

struct Soldier;

impl AnimSource for Soldier {
    fn clip(&self, _: &str, sequence: &str) -> Option<ClipInfo> {
        let clip = |seconds, looping| Some(ClipInfo { seconds, looping, movement: Vec::new() });
        match sequence {
            "idle" | "walk" | "run" | "CombatIdle1" => clip(1.0, true),
            "look" => clip(1.0, false),
            _ => None,
        }
    }
    fn gait(&self, _: &str, run: bool) -> Option<Gait> {
        let (sequence, speed) = if run { ("run", 200.0) } else { ("walk", 100.0) };
        Some(Gait { sequence: sequence.into(), speed })
    }
    fn idle(&self, _: &str) -> Option<String> {
        Some("idle".into())
    }
    fn attachment(&self, _: &str, _: &str, _: f32, name: &str) -> Option<DMat4> {
        (name == "zipline").then(|| DMat4::from_translation(DVec3::new(10.0, 0.0, 50.0)))
    }
}

pub(in crate::io) fn around() -> Surroundings {
    let mut around = Surroundings::default();
    around.anim = Arc::new(Soldier);
    around
}

pub(in crate::io) fn entity(id: Id, class: &str, name: &str, at: &str, keys: &[(&str, &str)], outputs: &[(&str, &str)]) -> Entity {
    let mut e = Entity { id, classname: class.into(), ..Default::default() };
    e.set("targetname", name);
    e.set("origin", at);
    for (k, v) in keys {
        e.set(k, *v);
    }
    e.connections = outputs.iter().map(|(output, value)| Connection::parse(output, value)).collect();
    e
}

fn script(id: Id, name: &str, at: &str, yaw: &str, mode: &str, next: &str) -> Entity {
    let keys = [
        ("angles", yaw),
        ("m_iszEntity", "leader"),
        ("m_fMoveTo", mode),
        ("m_iszPlay", "look"),
        ("spawnflags", "4"),
    ];
    entity(id, "scripted_sequence", name, at, &keys, &[("OnEndSequence", next)])
}

const LEADER: Id = 12;
const TORCH: Id = 14;

pub(in crate::io) fn squad() -> Vec<Entity> {
    let mut entry = script(20, "s_entry", "200 0 0", "0 0 0", "1", "s_left,BeginSequence,,0,-1");
    entry.connections.push(Connection::parse("OnEndSequence", "torch,TurnOn,,0,-1"));
    let start = [
        ("OnTrigger", "squad,ForceSpawn,,0,-1"),
        ("OnTrigger", "measure,SetMeasureTarget,aim,0.05,-1"),
        ("OnTrigger", "alert,Enable,,0.1,-1"),
        ("OnTrigger", "s_entry,BeginSequence,,0.1,-1"),
    ];
    let members = [("Template01", "leader"), ("Template02", "aim"), ("spawnflags", "2")];
    let measure =
        [("MeasureTarget", "aim"), ("MeasureReference", "ref"), ("target", "torch"), ("TargetReference", "ref")];
    let mut alert = vec![("Actor", "leader"), ("StartDisabled", "1"), ("MinimumState", "1"), ("MaximumState", "3")];
    alert.extend([("PlayerActorProximity", "250"), ("PlayerActorFOV", "360"), ("PlayerActorLOS", "1")]);
    alert.extend([("PlayerTargetFOV", "360"), ("ActorSeePlayer", "2"), ("ScriptStatus", "2")]);
    alert.extend(
        ["PlayerTargetLOS", "ActorSeeTarget", "PlayerBlockingActor", "ActorInPVS", "ActorInVehicle", "PlayerInVehicle"]
            .map(|k| (k, "2")),
    );
    let alarm = [
        ("OnConditionsSatisfied", "s_*,CancelSequence,,0,-1"),
        ("OnConditionsSatisfied", "leader,UpdateEnemyMemory,!player,0.05,-1"),
    ];
    let model = [("model", "models/combine_super_soldier.mdl")];
    vec![
        entity(10, "logic_relay", "go", "0 0 0", &[], &start),
        entity(11, "point_template", "squad", "0 0 0", &members, &[]),
        entity(LEADER, "npc_combine_s", "leader", "0 0 0", &model, &[("OnDeath", "torch,TurnOff,,0,-1")]),
        entity(13, "info_target", "aim", "0 0 0", &[("parentname", "leader,zipline")], &[]),
        entity(TORCH, "env_projectedtexture", "torch", "0 0 500", &[], &[]),
        entity(15, "info_target", "ref", "0 0 0", &[], &[]),
        entity(16, "logic_measure_movement", "measure", "0 0 0", &measure, &[]),
        entry,
        script(21, "s_left", "0 0 0", "0 60 0", "5", "s_right,BeginSequence,,0,-1"),
        script(22, "s_right", "0 0 0", "0 -60 0", "5", "s_lab1,BeginSequence,,0,-1"),
        script(23, "s_lab1", "200 300 0", "0 90 0", "1", "s_lab2,BeginSequence,,0,-1"),
        script(24, "s_lab2", "400 300 0", "0 0 0", "1", "s_lab1,BeginSequence,,0,-1"),
        entity(30, "ai_script_conditions", "alert", "0 0 0", &alert, &alarm),
    ]
}

type Fire<'a> = (f64, &'a str, &'a str, &'a str);

fn play(entities: Vec<Entity>, player: &[(f64, f64, f64)], seconds: f64, fire: &[Fire<'_>]) -> SceneRun {
    let mut state = hp_app::testing::test_state();
    state.doc = hp_editor::Document::from_map(hp_vmf::Map { entities, ..Default::default() });
    let revision = state.doc.revision();
    let fire = fire.iter().map(|(at, target, input, parameter)| FireInput {
        at: *at,
        target: (*target).into(),
        input: (*input).into(),
        parameter: (*parameter).into(),
    });
    let points = player.iter().map(|(at, x, y)| PlayerPoint {
        at: *at,
        feet: DVec3::new(*x, *y, 0.0),
        ..Default::default()
    });
    let options = SceneRunOptions {
        fire: fire.collect(),
        player: points.collect(),
        seconds,
        every: 0.05,
        startup: "OnNewGame",
        watch: state.doc.scene().entity(TORCH).map(|_| TORCH).into_iter().collect(),
        ..Default::default()
    };
    let run = run_scene_in(&mut state, &options, around()).expect("runs");
    assert_eq!(state.doc.revision(), revision, "the document is not touched");
    assert!(!run.limited);
    run
}
const GO: Fire<'static> = (0.0, "go", "Trigger", "");
const AWAY: &[(f64, f64, f64)] = &[(0.0, 200.0, -5000.0)];

fn began(run: &SceneRun) -> Vec<Id> {
    let begun = run.events.iter().filter(|e| e.kind == "output" && e.name == "OnBeginSequence");
    begun.filter_map(|e| e.entity).collect()
}

fn count(run: &SceneRun, name: &str) -> usize {
    run.events.iter().filter(|e| e.kind == "output" && e.name == name).count()
}

/// What the leader does just before the alert goes off.
fn before_alert(run: &SceneRun) -> (f64, &'static str) {
    let hit = run.events.iter().find(|e| e.name == "OnConditionsSatisfied").expect("alert");
    let before = run.samples.iter().rfind(|s| s.time < hit.time - 0.01).expect("a sample");
    (hit.time, before.actors[0].doing)
}

#[test]
fn nothing_is_there_before_the_template_spawns() {
    let run = play(squad(), AWAY, 1.0, &[]);
    assert!(run.samples.iter().all(|s| s.actors.is_empty()), "{:?}", run.samples.last());
}

#[test]
fn the_leader_enters_sweeps_and_loops() {
    let run = play(squad(), AWAY, 25.0, &[GO]);
    assert_eq!(began(&run)[..7], [20, 21, 22, 23, 24, 23, 24], "{:?}", began(&run));
    let at = |t: f64| run.samples.iter().find(|s| s.time >= t - 1e-6).expect("a sample");
    let walking = &at(1.0).actors[0];
    assert_eq!((walking.doing, walking.sequence.as_deref()), ("walks", Some("walk")));
    assert!(walking.origin.x > 70.0 && walking.origin.x < 100.0, "{walking:?}");
    assert_eq!(at(1.0).watched[0].on, None, "the light waits for the entry to end");
    let yaws: Vec<f64> = run.samples.iter().filter_map(|s| s.actors.first()).map(|a| a.yaw).collect();
    assert!([60.0, -60.0].iter().all(|w| yaws.iter().any(|y| (y - w).abs() < 1e-6)), "he looks to both sides");
    // The light is where the rifle is, and turns with it.
    let sweep = run.samples.iter().find(|s| s.actors.first().is_some_and(|a| (a.yaw - 60.0).abs() < 1e-6)).expect("sweep");
    let torch = &sweep.watched[0];
    assert_eq!(torch.on, Some(true));
    assert!((torch.angles.y - 60.0).abs() < 1e-6, "{torch:?}");
    let rifle = DVec3::new(200.0 + 10.0 * 60f64.to_radians().cos(), 10.0 * 60f64.to_radians().sin(), 50.0);
    assert!(torch.origin.distance(rifle) < 1e-6, "{torch:?}");
    // 350 degrees a second is too sudden for a light.
    let light = run.lights.iter().find(|l| l.id == TORCH).expect("the light is measured");
    assert!(light.fastest > 300.0 && light.off_facing < 1.0, "{light:?}");
}

#[test]
fn he_breaks_off_while_walking() {
    // He walks to the first lab from about 7 s on, and the player comes to him there.
    let run = play(squad(), &[(0.0, 200.0, 2000.0), (6.5, 200.0, 2000.0), (8.0, 200.0, 200.0)], 14.0, &[GO]);
    let (time, doing) = before_alert(&run);
    assert_eq!(doing, "walks", "{time}");
    assert_eq!(count(&run, "OnFoundPlayer"), 1);
    let end = &run.samples.last().expect("end").actors[0];
    assert_eq!((end.doing, end.sequence.as_deref()), ("attacks", Some("CombatIdle1")));
    let begun = run.events.iter().filter(|e| e.name == "OnBeginSequence" && e.time > time + 0.1).count();
    assert_eq!(begun, 0, "no script goes on");
}

#[test]
fn he_breaks_off_while_he_stands() {
    let run = play(squad(), &[(0.0, 200.0, -900.0), (2.2, 200.0, -900.0), (2.4, 200.0, -150.0)], 6.0, &[GO]);
    assert_eq!(before_alert(&run).1, "plays");
    assert_eq!(run.samples.last().expect("end").actors[0].doing, "attacks");
}

#[test]
fn seeing_the_player_does_not_end_a_script() {
    let mut map = squad();
    map.retain(|e| e.id != 30);
    let run = play(map, &[(0.0, 700.0, 0.0)], 3.0, &[GO]);
    assert!(run.events.iter().any(|e| e.kind == "seen"), "he sees the player");
    assert_eq!(count(&run, "OnFoundPlayer"), 0, "like the game: not before his script ends");
}

#[test]
fn killed_he_is_gone_with_what_he_carries() {
    let run = play(squad(), AWAY, 6.0, &[GO, (4.0, "leader", "SetHealth", "0")]);
    let end = run.samples.last().expect("end");
    assert_eq!(end.actors[0].doing, "dead");
    assert_eq!(end.watched[0].on, Some(false), "OnDeath turns his light off");
    assert!(!run.events.iter().any(|e| e.time > 4.1 && e.name == "OnBeginSequence"));
}

#[test]
fn a_measure_that_looks_too_early_says_so() {
    let mut map = squad();
    map[0].connections.retain(|c| c.target != "measure");
    let run = play(map, AWAY, 3.0, &[GO]);
    assert!(run.events.iter().any(|e| e.kind == "note" && (e.name.contains("aim") || e.name.contains("measure_missing"))));
    assert_eq!(run.samples.last().expect("end").watched[0].origin, DVec3::new(0.0, 0.0, 500.0), "it stays");
}

#[test]
fn a_makers_template_appears_at_the_maker() {
    let mut map = squad();
    let keys = [("EntityTemplate", "squad"), ("angles", "0 90 0")];
    map.push(entity(40, "env_entity_maker", "maker", "1000 50 0", &keys, &[]));
    let run = play(map, AWAY, 0.5, &[(0.0, "maker", "ForceSpawn", "")]);
    let a = &run.samples.last().expect("end").actors[0];
    assert!(a.origin.distance(DVec3::new(1000.0, 50.0, 0.0)) < 1e-6 && (a.yaw - 90.0).abs() < 1e-6, "{a:?}");
    assert!(run.events.iter().any(|e| e.entity == Some(40) && e.name == "OnEntitySpawned"));
}

#[test]
fn props_animate_and_cameras_hold() {
    let camera = [("target", "arm"), ("wait", "1"), ("spawnflags", "16")];
    let map = vec![
        entity(2, "prop_dynamic", "arm", "0 0 0", &[("model", "m"), ("DefaultAnim", "idle")], &[]),
        entity(3, "point_viewcontrol", "cam", "0 0 100", &camera, &[]),
    ];
    let run = play(map, AWAY, 3.0, &[(0.0, "arm", "SetAnimation", "look"), (0.5, "cam", "Enable", "")]);
    let done = run.events.iter().find(|e| e.name == "OnAnimationDone").expect("done");
    assert!((done.time - 1.0).abs() < 0.11, "{}", done.time);
    let seen: Vec<f64> = run.samples.iter().filter(|s| s.camera.is_some()).map(|s| s.time).collect();
    assert!((seen[0] - 0.5).abs() < 0.06 && (seen[seen.len() - 1] - 1.5).abs() < 0.11, "{seen:?}");
    let view = run.samples.iter().rfind(|s| s.camera.is_some()).and_then(|s| s.camera).expect("camera");
    assert!((view.1.x - 90.0).abs() < 1.0, "it looks down at the prop: {view:?}");
    assert_eq!(count(&run, "OnEndFollow"), 1);
}

#[test]
fn a_light_turns_to_its_target_wherever_its_carrier_faces() {
    let mut map = squad();
    map.retain(|e| e.id != 16);
    let light = map.iter_mut().find(|e| e.id == TORCH).expect("torch");
    light.set("origin", "0 0 50");
    light.set("parentname", "leader");
    light.set("target", "spot");
    let members = map.iter_mut().find(|e| e.id == 11).expect("template");
    members.set("Template03", "torch");
    map.push(entity(50, "info_target", "spot", "0 1000 50", &[], &[]));
    let run = play(map, AWAY, 1.0, &[GO]);
    let torch = &run.samples.last().expect("end").watched[0];
    assert!((torch.angles.y - 90.0).abs() < 6.0 && torch.origin.x > 70.0, "{torch:?}");
    let light = run.samples.last().and_then(|s| s.actors[0].light).expect("light");
    assert!(light.1 > 80.0, "far to his left: {light:?}");
}

#[test]
fn a_wall_hides_the_player() {
    let mut state = hp_app::testing::test_state();
    let mut map = hp_vmf::parse(hp_app::testing::TEST_VMF).expect("parses");
    let found = [("OnFoundPlayer", "main_light,TurnOff,,0,-1")];
    map.entities.push(entity(100, "npc_combine_s", "guard", "0 0 0", &[("angles", "0 90 0")], &found));
    state.doc = hp_editor::Document::from_map(map);
    let point = |at, y| PlayerPoint { at, feet: DVec3::new(0.0, y, 0.0), ..Default::default() };
    let options = SceneRunOptions {
        player: vec![point(0.0, 320.0), point(1.0, 320.0), point(1.0, 100.0)],
        seconds: 2.0,
        every: 0.1,
        ..Default::default()
    };
    let run = run_scene_in(&mut state, &options, around()).expect("runs");
    let first = &run.samples[3].actors[0];
    assert!(!first.seen && (first.sight.contains("brush") || first.sight.contains("blocked")), "{first:?}");
    let last = &run.samples[run.samples.len() - 1].actors[0];
    assert!(last.seen && last.doing == "attacks", "{last:?}");
    assert_eq!(count(&run, "OnFoundPlayer"), 1);
}

#[test]
fn a_map_without_scenes_has_none() {
    let mut state = hp_app::testing::test_state();
    let entities = vec![entity(2, "npc_combine_s", "guard", "0 0 0", &[], &[])];
    state.doc = hp_editor::Document::from_map(hp_vmf::Map { entities, ..Default::default() });
    let sim = crate::io::IoSim::new(&state);
    assert!(!sim.has_scene());
    assert!(sim.scene_poses(&state, &Doors::default(), DVec3::ZERO).is_empty());
}