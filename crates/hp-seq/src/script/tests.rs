use super::*;
use crate::actor::{Blocker, Gait};

/// A model with a walk, a run, an idle and a few sequences.
struct Doll;

impl AnimSource for Doll {
    fn clip(&self, _: &str, sequence: &str) -> Option<ClipInfo> {
        let clip = |seconds, looping| Some(ClipInfo { seconds, looping, movement: Vec::new() });
        match sequence {
            "idle" | "walk" | "run" | "CombatIdle1" => clip(1.0, true),
            "look" => clip(2.0, false),
            "stride" => Some(ClipInfo {
                seconds: 1.0,
                looping: false,
                movement: vec![(0.5, DVec3::X * 20.0, 0.0), (1.0, DVec3::X * 40.0, 90.0)],
            }),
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
    fn attachment(&self, _: &str, _: &str, _: f32, _: &str) -> Option<glam::DMat4> {
        None
    }
}

struct Flat;

impl SceneWorld for Flat {
    fn blocks_sight(&self, _: DVec3, _: DVec3) -> Option<Blocker> {
        None
    }
    fn ground(&self, _: DVec3, _: f64) -> Option<f64> {
        Some(0.0)
    }
}

fn direct(_: &str, a: DVec3, b: DVec3) -> Route {
    Route { points: vec![a, b], from_graph: false }
}

const SV: Services<'static> = Services { anim: &Doll, world: &Flat, route: &direct };
const FAR: DVec3 = DVec3::new(5000.0, 0.0, 0.0);

fn script(id: u32, name: &str, keys: &[(&str, &str)], at: DVec3, yaw: f64) -> ScriptDef {
    ScriptDef::read(id, at, yaw, |k| match k {
        "targetname" => Some(name),
        _ => keys.iter().find(|(n, _)| *n == k).map(|(_, v)| *v).or((k == "m_iszEntity").then_some("bob")),
    })
}

fn stage(defs: Vec<ScriptDef>) -> Stage {
    let mut s = Stage::default();
    s.add_actor(Actor::new(1, "npc_combine_s", "bob", "m", DVec3::ZERO, DVec3::ZERO));
    s.add_scripts(defs);
    s
}

fn run(s: &mut Stage, seconds: f64) -> Vec<(u32, &'static str)> {
    let mut out = Vec::new();
    for _ in 0..(seconds / 0.05).round() as i32 {
        s.step(0.05, &SV, FAR);
        out.extend(outputs(s));
    }
    out
}

fn outputs(s: &mut Stage) -> Vec<(u32, &'static str)> {
    let output = |e| if let Event::Output { entity, output } = e { Some((entity, output)) } else { None };
    s.take_events().into_iter().filter_map(output).collect()
}

fn begun(out: &[(u32, &'static str)]) -> Vec<u32> {
    out.iter().filter(|o| o.1 == "OnBeginSequence").map(|o| o.0).collect()
}

#[test]
fn walks_to_the_mark_turns_and_plays() {
    let keys = [("m_fMoveTo", "1"), ("m_iszPlay", "look")];
    let mut s = stage(vec![script(2, "a", &keys, DVec3::X * 200.0, 90.0)]);
    s.begin(2, &SV);
    assert!(run(&mut s, 1.0).is_empty());
    let a = &s.actors[&1];
    assert_eq!((a.origin.x.round(), a.sequence.as_deref()), (100.0, Some("walk")));
    assert_eq!(run(&mut s, 1.5), [(2, "OnBeginSequence")]);
    assert_eq!(s.actors[&1].angles.y, 90.0);
    assert_eq!(s.actors[&1].sequence.as_deref(), Some("look"));
    assert_eq!(run(&mut s, 2.0), [(2, "OnPostIdleEndSequence"), (2, "OnEndSequence")]);
    assert_eq!(s.actors[&1].mind, Mind::Ai);
    s.begin(2, &SV);
    assert!(run(&mut s, 1.0).is_empty(), "not repeatable: the game removed it");
}

#[test]
fn turning_takes_the_time_of_the_class() {
    let mut s = stage(vec![script(2, "a", &[("m_fMoveTo", "5")], DVec3::X * 200.0, 90.0)]);
    s.begin(2, &SV);
    s.step(0.1, &SV, FAR);
    assert!((s.actors[&1].angles.y - 35.0).abs() < 1e-6, "350 degrees a second");
    assert_eq!(s.actors[&1].origin, DVec3::ZERO);
    assert_eq!(run(&mut s, 0.3).len(), 3, "no action: ends at once");
}

#[test]
fn move_to_position_waits_for_begin_with_its_idle() {
    let keys = [("m_fMoveTo", "4"), ("m_iszIdle", "CombatIdle1"), ("m_iszPlay", "stride"), ("spawnflags", "4")];
    let mut s = stage(vec![script(2, "a", &keys, DVec3::X * 50.0, 0.0)]);
    s.move_to_position(2, &SV);
    assert!(run(&mut s, 2.0).is_empty());
    assert_eq!(s.actors[&1].sequence.as_deref(), Some("CombatIdle1"));
    s.begin(2, &SV);
    assert_eq!(run(&mut s, 0.5), [(2, "OnBeginSequence")]);
    run(&mut s, 1.0);
    let a = &s.actors[&1];
    assert!((a.origin.x - 90.0).abs() < 1e-3 && (a.angles.y - 90.0).abs() < 1e-3, "moved by its animation: {a:?}");
}

#[test]
fn a_busy_npc_is_not_taken_without_override() {
    let long = [("m_iszPlay", "look"), ("spawnflags", "4")];
    let mut s = stage(vec![
        script(2, "a", &long, DVec3::ZERO, 0.0),
        script(3, "b", &long, DVec3::ZERO, 0.0),
        script(4, "c", &[("m_iszPlay", "look"), ("spawnflags", "68")], DVec3::ZERO, 0.0),
    ]);
    s.begin(2, &SV);
    run(&mut s, 0.5);
    s.begin(3, &SV);
    assert_eq!(outputs(&mut s), [(3, "OnCancelSequence"), (3, "OnCancelFailedSequence")]);
    s.begin(4, &SV);
    assert!(outputs(&mut s).is_empty(), "in line");
    assert_eq!(begun(&run(&mut s, 2.0)), [4], "the overriding script goes next");
}

#[test]
fn next_scripts_loop_and_post_idles_hold() {
    let a = [("m_iszPlay", "look"), ("m_iszNextScript", "b"), ("spawnflags", "4")];
    let b = [("m_iszPlay", "look"), ("m_iszNextScript", "a"), ("spawnflags", "4")];
    let mut s = stage(vec![script(2, "a", &a, DVec3::ZERO, 0.0), script(3, "b", &b, DVec3::ZERO, 0.0)]);
    s.begin(2, &SV);
    assert_eq!(begun(&run(&mut s, 9.0)), [2, 3, 2, 3, 2]);
    let keys = [("m_iszPlay", "look"), ("m_iszPostIdle", "CombatIdle1"), ("spawnflags", "260")];
    let mut s = stage(vec![script(2, "a", &keys, DVec3::ZERO, 0.0)]);
    s.begin(2, &SV);
    run(&mut s, 6.0);
    assert_eq!((s.actors[&1].phase, s.actors[&1].sequence.as_deref()), (Phase::PostIdle, Some("CombatIdle1")));
    s.cancel(2);
    assert_eq!(outputs(&mut s), [(2, "OnCancelSequence")]);
    assert_eq!(s.actors[&1].mind, Mind::Ai);
}

#[test]
fn scripts_with_one_name_start_together() {
    let near = script(2, "both", &[("m_fMoveTo", "1"), ("m_iszPlay", "look")], DVec3::X * 50.0, 0.0);
    let mut far = script(3, "both", &[("m_fMoveTo", "1"), ("m_iszPlay", "look")], DVec3::X * 200.0, 0.0);
    far.entity = "tom".into();
    let mut s = stage(vec![near, far]);
    s.add_actor(Actor::new(9, "npc_citizen", "tom", "m", DVec3::ZERO, DVec3::ZERO));
    s.begin(2, &SV);
    s.begin(3, &SV);
    assert!(run(&mut s, 1.5).is_empty(), "the near one waits");
    assert_eq!(run(&mut s, 0.7).len(), 2);
}

#[test]
fn damage_ends_a_script_unless_it_may_not() {
    for (flags, ends) in [("4", true), ("36", false)] {
        let mut s = stage(vec![script(2, "a", &[("m_iszPlay", "look"), ("spawnflags", flags)], DVec3::ZERO, 0.0)]);
        s.begin(2, &SV);
        run(&mut s, 0.5);
        assert_eq!(s.interrupt(1), ends);
        assert_eq!(s.actors[&1].mind == Mind::Ai, ends);
    }
}

#[test]
fn an_npc_fights_only_once_its_script_ends() {
    let mut s = stage(vec![script(2, "a", &[("m_iszPlay", "look")], DVec3::ZERO, 0.0)]);
    s.begin(2, &SV);
    run(&mut s, 0.2);
    s.alert(1);
    run(&mut s, 0.5);
    assert_eq!(s.actors[&1].mind, Mind::Script, "the game does not leave a script for an enemy");
    s.cancel(2);
    for _ in 0..200 {
        s.step(0.05, &SV, DVec3::X * 900.0);
    }
    let a = &s.actors[&1];
    assert_eq!((a.mind, a.sequence.as_deref()), (Mind::Attack, Some("CombatIdle1")));
    assert!((a.origin.x - 600.0).abs() < 15.0, "{}", a.origin.x);
}

#[test]
fn nobody_there_is_reported_and_tried_again() {
    let mut s = stage(vec![script(2, "a", &[("m_iszEntity", "ann"), ("m_iszPlay", "look")], DVec3::ZERO, 0.0)]);
    s.begin(2, &SV);
    assert_eq!(s.take_events()[0], Event::NoActor { script: 2 });
    s.add_actor(Actor::new(5, "npc_citizen", "ann", "m", DVec3::ZERO, DVec3::ZERO));
    assert!(run(&mut s, 1.2).contains(&(2, "OnBeginSequence")), "found a second later");
    s.kill(5);
    assert!(!s.actors[&5].pose().visible);
    assert!(run(&mut s, 3.0).is_empty());
}