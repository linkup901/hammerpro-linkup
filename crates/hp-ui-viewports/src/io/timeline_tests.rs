use super::*;
use crate::io::run::{FireInput, PlayerPoint, run_scene_in};
use crate::io::scene::tests::{around, entity, squad};

pub(in crate::io) fn state(entities: Vec<Entity>) -> AppState {
    let mut state = hp_app::testing::test_state();
    state.doc = hp_editor::Document::from_map(hp_vmf::Map { entities, ..Default::default() });
    state
}

pub(in crate::io) fn options(target: &str, input: &str, seconds: f64) -> SceneRunOptions {
    let player = PlayerPoint { feet: DVec3::new(200.0, -5000.0, 0.0), ..Default::default() };
    let fire = FireInput { target: target.into(), input: input.into(), ..Default::default() };
    SceneRunOptions { fire: vec![fire], player: vec![player], seconds, every: 0.1, frames: true, ..Default::default() }
}

pub(in crate::io) fn play(state: &mut AppState, options: &SceneRunOptions) -> Timeline {
    let run = run_scene_in(state, options, around()).expect("runs");
    build(state, options, run)
}

/// The leader waits at a mark until a relay sends him on, and at the next until a timer does.
pub(in crate::io) fn waits() -> Vec<Entity> {
    let keys = |play| [("m_iszEntity", "leader"), ("m_fMoveTo", "1"), ("m_iszPlay", play), ("spawnflags", "4")];
    let model = [("model", "m")];
    vec![
        entity(2, "npc_combine_s", "leader", "0 0 0", &model, &[]),
        entity(3, "scripted_sequence", "first", "100 0 0", &keys("look"), &[("OnBeginSequence", "relay,Trigger,,0,-1")]),
        entity(4, "scripted_sequence", "second", "200 0 0", &keys(""), &[("OnEndSequence", "clock,Enable,,0,-1")]),
        entity(5, "scripted_sequence", "third", "300 0 0", &keys(""), &[]),
        entity(6, "logic_relay", "relay", "0 0 0", &[], &[("OnTrigger", "second,BeginSequence,,3,-1"), ("OnTrigger", "beep,PlaySound,,1,-1"), ("OnTrigger", "nobody,Kill,,1,-1")]),
        entity(7, "logic_timer", "clock", "0 0 0", &[("StartDisabled", "1"), ("RefireTime", "4")], &[("OnTimer", "third,BeginSequence,,0,-1")]),
        entity(8, "ambient_generic", "beep", "0 0 0", &[], &[]),
    ]
}

#[test]
fn lanes_tell_what_the_leader_does_and_what_decides_it() {
    let mut state = state(waits());
    let t = play(&mut state, &options("first", "BeginSequence", 15.0));
    let actor = &t.lanes[0];
    assert_eq!((actor.kind, actor.name.as_str()), (LaneKind::Actor, "leader"));
    let kinds: Vec<BarKind> = actor.bars.iter().map(|b| b.kind).filter(|k| *k != BarKind::Turn).collect();
    use BarKind::{Free, Play, Walk};
    assert_eq!(kinds, [Walk, Play, Free, Walk, Free, Walk, Free], "{:#?}", actor.bars);
    assert_eq!((actor.bars[0].end, actor.bars[0].entity), (End::Walk, 3));
    let play_bar = actor.bars.iter().find(|b| b.kind == Play).expect("he looks");
    assert_eq!((play_bar.end, play_bar.label.as_str()), (End::Animation, "look"));
    let waiting: Vec<&Bar> = actor.bars.iter().filter(|b| b.kind == Free).collect();
    let End::Delay(link) = waiting[0].end else { panic!("{:?}", waiting[0]) };
    assert_eq!((link.entity, link.connection), (6, 0), "the 3 seconds of the relay");
    assert!(matches!(waiting[1].end, End::Timer { entity: 7, .. }), "{:?}", waiting[1]);
    assert_eq!(waiting[2].end, End::Start, "the simulation ends there");
    let sound = t.lanes.iter().find(|l| l.kind == LaneKind::Sound).expect("a sound");
    assert_eq!(sound.marks.len(), 1);
    let relay = t.lanes.iter().find(|l| l.kind == LaneKind::Logic && l.entity == Some(6)).expect("the relay");
    assert_eq!(relay.marks.iter().filter(|m| m.kind == MarkKind::Missing).count(), 1);
}

#[test]
fn a_dragged_end_changes_the_one_value_that_decides_it() {
    let mut state = state(waits());
    let go = options("first", "BeginSequence", 15.0);
    let t = play(&mut state, &go);
    let ends = |t: &Timeline| -> Vec<Bar> {
        t.lanes[0].bars.iter().filter(|b| b.end.can_drag()).cloned().collect()
    };
    let before = ends(&t);
    for bar in &before {
        let edit = edit_end(&bar.end, 1.5).expect("one value decides");
        assert!(apply(&mut state.doc, edit).expect("writes"));
    }
    let scene = state.doc.scene();
    assert!((scene.entity(6).expect("relay").entity.connections[0].delay - 4.5).abs() < 1e-3);
    assert!((scene.entity(7).expect("timer").entity.get("RefireTime").expect("key").parse::<f64>().expect("number") - 5.5).abs() < 1e-3);
    let after = ends(&play(&mut state, &go));
    let length = |b: &Bar| b.to - b.from;
    for (a, b) in after.iter().zip(&before) {
        assert!((length(a) - length(b) - 1.5).abs() < 0.21, "{} and {}", length(a), length(b));
    }
    assert!(state.doc.undo() && state.doc.undo() && !state.doc.undo(), "a step each");
}

#[test]
fn the_views_get_the_moment_between_two_frames() {
    let mut state = state(squad());
    let t = play(&mut state, &options("go", "Trigger", 12.0));
    assert_eq!(t.frames.len(), 121);
    let at = |time: f64| t.frame_at(time).expect("a frame").poses.into_iter().find(|p| p.entity == 12).expect("leader");
    let (a, b, c) = (at(1.0), at(1.05), at(1.1));
    assert!((b.origin.x - (a.origin.x + c.origin.x) / 2.0).abs() < 1e-6 && a.origin.x < c.origin.x);
    assert!(!at(0.0).visible || at(0.0).origin.x < 1.0);
    let torch = t.lanes.iter().find(|l| l.kind == LaneKind::Light).expect("his torch");
    assert_eq!((torch.name.as_str(), torch.bars.len()), ("torch", 1));
    assert!(torch.bars[0].from > 1.5, "on when he is in: {:?}", torch.bars);
    assert!(t.beams.values().flatten().any(|p| p.speed > 120.0), "the sweep is too fast");
}

#[test]
fn a_job_gives_the_same_as_a_direct_run() {
    let mut state = state(squad());
    let revision = state.doc.revision();
    let go = options("go", "Trigger", 3.0);
    let t = crate::io::job::simulate_now(&mut state, &go).expect("runs");
    assert_eq!(state.doc.revision(), revision);
    assert!(t.frames.len() == 31 && t.lanes[0].name == "leader", "{:?}", t.lanes);
    let mut bad = go;
    bad.player.clear();
    assert!(crate::io::job::simulate_now(&mut state, &bad).is_err());
}

#[test]
fn the_design_is_checked() {
    use crate::io::checks::WarnKind as K;
    let mut state = hp_app::testing::test_state();
    let mut map = hp_vmf::parse(hp_app::testing::TEST_VMF).expect("parses");
    let mut all = squad();
    // Out in the open the floor of the test map ends: each mark is over it, at a height of its own.
    for e in &mut all {
        match e.id {
            20 => e.set("origin", "0 0 120"),
            21 => e.set("m_iszPlay", "dance"),
            22 => e.set("spawnflags", "36"),
            30 => e.set("StartDisabled", "0"),
            _ => {}
        }
    }
    all[0].connections.push(hp_vmf::Connection::parse("OnTrigger", "nobody,Trigger,,1,-1"));
    let mut second = entity(60, "env_projectedtexture", "lamp", "0 0 500", &[("spawnflags", "1"), ("enableshadows", "1")], &[]);
    second.set("angles", "90 0 0");
    all.push(second);
    if let Some(torch) = all.iter_mut().find(|e| e.id == 14) {
        torch.set("enableshadows", "1");
    }
    map.entities.extend(all);
    state.doc = hp_editor::Document::from_map(map);
    let t = play(&mut state, &options("go", "Trigger", 12.0));
    let of = |k: K| t.warnings.iter().filter(|w| w.kind == k).collect::<Vec<_>>();
    assert!(of(K::Floating).iter().any(|w| w.entity == 20 && w.value > 4.0), "{:#?}", t.warnings);
    assert!(of(K::NoSequence).iter().any(|w| w.entity == 21 && w.names[2] == "dance"), "{:#?}", t.warnings);
    assert_eq!(of(K::NoInterruptions).iter().map(|w| w.entity).collect::<Vec<_>>(), [22]);
    assert!(of(K::NoTarget).iter().any(|w| w.entity == 10 && w.names[1].contains("nobody")));
    assert!(of(K::LightFast).iter().any(|w| w.entity == 14 && w.value > 120.0 && w.at.is_some()));
    assert!(of(K::Shadows).iter().any(|w| w.names[0].contains("lamp") && w.names[0].contains("torch")));
    assert!(of(K::NoActor).is_empty() && of(K::NoRoute).is_empty(), "no graph: that is told once, not for each");
}

#[test]
fn other_logic_of_the_map_is_told_apart() {
    let mut map = waits();
    map.push(entity(20, "logic_timer", "music", "0 0 0", &[("RefireTime", "2")], &[("OnTimer", "beep,PlaySound,,0,-1"), ("OnTimer", "gone,Kill,,0,-1")]));
    let mut state = state(map);
    let t = play(&mut state, &options("first", "BeginSequence", 9.0));
    let other: Vec<(LaneKind, Option<Id>)> = t.lanes.iter().filter(|l| l.other).map(|l| (l.kind, l.entity)).collect();
    assert_eq!(other, [(LaneKind::Sound, None), (LaneKind::Logic, Some(20))]);
    assert_eq!(t.others, 2);
    let warned: Vec<(Id, bool)> = t.warnings.iter().filter(|w| w.kind == crate::io::checks::WarnKind::NoTarget).map(|w| (w.entity, w.other)).collect();
    assert!(warned.contains(&(6, false)) && warned.contains(&(20, true)), "{warned:?}");
}

#[test]
fn an_attack_comes_from_the_conditions() {
    let mut state = state(squad());
    let mut go = options("go", "Trigger", 6.0);
    go.player[0].feet = DVec3::new(200.0, 100.0, 0.0);
    let t = play(&mut state, &go);
    let bars = &t.lanes[0].bars;
    let i = bars.iter().position(|b| b.kind == BarKind::Attack).expect("he attacks");
    assert_eq!(bars[i - 1].end, End::Conditions(30), "{bars:#?}");
}

#[test]
fn a_train_decides_not_the_step_of_the_simulation() {
    // The outputs of trains come a step after the logic, which is no delay of the map.
    let mut state = state(waits());
    state.doc.edit_entity(5, |e| e.classname = "path_track".into()).expect("edits");
    let connection = hp_vmf::Connection::parse("OnPass", "second,BeginSequence,,0,-1");
    state.doc.edit_entity(5, |e| e.connections = vec![connection]).expect("edits");
    let link = Link { entity: 5, connection: 0, fired_at: 2.0, delay: 0.0 };
    let event = |link| ReplayEvent {
        time: 2.05,
        kind: "input",
        entity: Some(4),
        caller: Some(5),
        name: "BeginSequence".into(),
        parameter: String::new(),
        target: "second".into(),
        link: Some(link),
    };
    let decides = |link| Logic { state: &state, events: &[event(link)] }.decides(0);
    assert_eq!(decides(link), End::Train(5));
    let logic = Logic { state: &state, events: &[event(link)] };
    assert!(logic.set_off(&options("first", "BeginSequence", 1.0), &[2]).contains(&5), "its diamond is in sight");
    let late = Link { delay: 0.5, ..link };
    assert_eq!(decides(late), End::Delay(late));
    assert_eq!(edit_end(&End::Delay(late), -2.0), Some(TimeEdit::Delay { entity: 5, connection: 0, seconds: 0.0 }));
}
