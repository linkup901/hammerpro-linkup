use super::*;
use crate::io::checks::WarnKind;
use crate::io::run::FireInput;
use crate::io::scene::tests::entity;
use crate::io::timeline::tests::{options, play, state};
use crate::io::timeline::{BarKind, End, LaneKind};
use crate::trains_tests::block;

/// A leaf of a folding door along x, from its hinge on.
fn leaf(id: Id, name: &str, hinge: f64, to: f64, keys: &[(&str, &str)]) -> Entity {
    let mut e = entity(id, "func_door_rotating", name, &format!("{hinge} 0 48"), &[("wait", "-1")], &[]);
    for (k, v) in keys {
        e.set(k, *v);
    }
    let (lo, hi) = (hinge.min(to), hinge.max(to));
    e.solids.push(block(id * 100, DVec3::new(lo, -2.0, 0.0), DVec3::new(hi, 2.0, 96.0)));
    e
}

fn folding() -> Vec<Entity> {
    vec![
        leaf(1, "inner", 0.0, 48.0, &[("distance", "80"), ("speed", "9")]),
        leaf(2, "outer", 48.0, 96.0, &[("distance", "160"), ("speed", "18"), ("spawnflags", "2"), ("parentname", "inner")]),
        entity(3, "info_target", "lamp", "96 0 50", &[("parentname", "outer")], &[]),
    ]
}

#[test]
fn a_folding_door_folds_with_the_leaf_and_the_lamp_on_it() {
    let s = state(folding());
    for player in [DVec3::Y * 100.0, DVec3::Y * -100.0] {
        let mut sim = IoSim::new(&s);
        let mut doors = Doors::default();
        let trains = crate::trains::Trains::new(&s);
        for name in ["outer", "inner"] {
            sim.send(name, "Open", "");
        }
        let mut moved = Vec::new();
        for _ in 0..200 {
            doors.animate(0.05);
            sim.step(&s, &mut doors, player, player::HEIGHT, 0.05);
            moved = sim.set_carried(&doors, &trains);
        }
        let place = |id: Id, at: DVec3| {
            let m = moved.iter().find(|m| m.0 == id).expect("it moved").1;
            m.transform_point3(at)
        };
        // An input opens to the side of the map, wherever the player is.
        let (sin, cos) = 80f64.to_radians().sin_cos();
        let hinge = DVec3::new(48.0 * cos, 48.0 * sin, 48.0);
        assert!(place(1, DVec3::new(48.0, 0.0, 48.0)).distance(hinge) < 1e-6);
        assert!(place(2, DVec3::new(48.0, 0.0, 48.0)).distance(hinge) < 1e-6, "the outer leaf hangs on the inner one");
        // 80 - 160: it folds back to the line of the wall.
        let tip = DVec3::new(96.0 * cos, 0.0, 48.0);
        assert!(place(2, DVec3::new(96.0, 0.0, 48.0)).distance(tip) < 1e-6);
        assert!(place(3, DVec3::new(96.0, 0.0, 48.0)).distance(tip) < 1e-6);
        assert!(doors.moved(2) && !doors.moved(3));
        // The way is free, and the line of sight.
        let through = hp_geom::Ray::new(DVec3::new(60.0, -50.0, 40.0), DVec3::Y);
        assert!(doors.trace(&through, 100.0).is_none());
        let folded = hp_geom::Ray::new(DVec3::new(6.0, -50.0, 40.0), DVec3::Y);
        assert!(doors.trace(&folded, 200.0).is_some());
    }
}

#[test]
fn a_leaf_that_stays_shut_rides_on_the_other() {
    let s = state(folding());
    let mut doors = Doors::default();
    assert_eq!(doors.set_door(&s, 1, Some(true), None), Some(true));
    for _ in 0..200 {
        doors.animate(0.05);
    }
    assert!(doors.is_closed(2) && doors.moved(2));
    let tip = doors.transform(2).transform_point3(DVec3::new(96.0, 0.0, 0.0));
    let (sin, cos) = 80f64.to_radians().sin_cos();
    assert!(tip.distance(DVec3::new(96.0 * cos, 96.0 * sin, 0.0)) < 1e-6, "{tip}");
    let mut open = Doors::default();
    open.start_open(&s, 1);
    assert!(open.transform(2).transform_point3(DVec3::new(96.0, 0.0, 0.0)).distance(tip) < 1e-6);
}

/// The leader walks through a gate that an earlier button opens. That leads to his start as well, a while later.
fn gate(flags: &str) -> Vec<Entity> {
    let mut gate = entity(4, "func_door", "gate", "100 0 48", &[("movedir", "-90 0 0"), ("speed", "50"), ("wait", "-1"), ("spawnflags", flags)], &[]);
    gate.solids.push(block(400, DVec3::new(98.0, -64.0, 0.0), DVec3::new(102.0, 64.0, 96.0)));
    let keys = [("m_iszEntity", "leader"), ("m_fMoveTo", "1"), ("spawnflags", "4")];
    vec![
        entity(2, "npc_combine_s", "leader", "0 0 0", &[("model", "m")], &[]),
        entity(3, "scripted_sequence", "walk", "300 0 0", &keys, &[]),
        gate,
        entity(5, "logic_relay", "power", "0 0 0", &[], &[("OnTrigger", "gate,Open,,1,-1"), ("OnTrigger", "go,Trigger,,3,-1"), ("OnTrigger", "beep,PlaySound,,5,-1")]),
        entity(6, "logic_relay", "go", "0 0 0", &[], &[("OnTrigger", "walk,BeginSequence,,0.5,-1")]),
        entity(7, "func_button", "", "0 0 0", &[], &[("OnPressed", "power,Trigger,,0,-1")]),
        entity(8, "ambient_generic", "beep", "0 0 0", &[], &[]),
    ]
}

#[test]
fn a_closed_door_in_the_way_is_told_and_what_opens_it() {
    let mut s = state(gate("0"));
    let t = play(&mut s, &options("go", "Trigger", 8.0));
    assert_eq!(t.passages.len(), 1, "{:?}", t.passages);
    let w = t.warnings.iter().find(|w| w.kind == WarnKind::ClosedDoor).expect("a warning");
    assert_eq!((w.entity, w.names.as_slice()), (4, ["leader".to_owned(), "gate".into(), "power".into()].as_slice()));
    assert!(w.at.is_some_and(|at| (at - 1.5).abs() < 0.2), "a second on his way: {:?}", w.at);
    assert_eq!(earlier_starts(&s, &t, |e| class(e) == "logic_relay"), [5]);
    assert_eq!(earlier_starts(&s, &t, |e| class(e) == "func_button"), [7], "one further back");
    let mut locked = state(gate("2048"));
    let t = play(&mut locked, &options("go", "Trigger", 8.0));
    assert!(t.warnings.iter().any(|w| w.kind == WarnKind::LockedDoor));
}

#[test]
fn an_earlier_start_is_played_until_the_scene_begins_by_itself() {
    let mut s = state(gate("0"));
    let mut o = options("go", "Trigger", 8.0);
    o.before = vec![FireInput { target: "power".into(), input: "Trigger".into(), ..Default::default() }];
    let t = play(&mut s, &o);
    assert!((t.lead - 3.0).abs() < 0.11, "{}", t.lead);
    assert!(t.passages.is_empty() && !t.warnings.iter().any(|w| w.kind == WarnKind::ClosedDoor));
    let starts = |t: &Timeline| t.happened.iter().filter(|h| h.input == "BeginSequence").map(|h| h.at).collect::<Vec<_>>();
    assert!(starts(&t).len() == 1 && (starts(&t)[0] - 0.5).abs() < 0.06, "once: {:?}", starts(&t));
    // What was still on its way comes in its time.
    let beep = t.happened.iter().find(|h| h.input == "PlaySound").expect("the sound");
    assert!((beep.at - 2.0).abs() < 0.11 && beep.link.is_some_and(|l| (l.fired_at + 3.0).abs() < 0.11), "{beep:?}");
    let gate = t.lanes.iter().find(|l| l.kind == LaneKind::Door).expect("a lane");
    assert!(!gate.other);
    // It shows where the gate is at a moment.
    let at = |time: f64| t.frame_at(time).expect("a frame").moved.iter().find(|m| m.entity == 4).map(|m| m.matrix.w_axis.z);
    assert!(at(4.0).is_some_and(|z| (z - 96.0).abs() < 1e-6), "{:?}", at(4.0));
    // Two starts: the one that is not the last does not begin the scene.
    o.before.push(FireInput { target: "beep".into(), input: "PlaySound".into(), ..Default::default() });
    let t = play(&mut s, &o);
    assert!(starts(&t).len() == 1 && t.lead > 4.9, "{} {:?}", t.lead, starts(&t));
}

#[test]
fn the_lane_of_a_door_says_what_moves_it() {
    let mut s = state(gate("0"));
    let t = play(&mut s, &options("power", "Trigger", 8.0));
    let lane = t.lanes.iter().find(|l| l.kind == LaneKind::Door).expect("a lane");
    let kinds: Vec<BarKind> = lane.bars.iter().map(|b| b.kind).collect();
    assert_eq!(kinds, [BarKind::Closed, BarKind::Opening, BarKind::Open], "{:#?}", lane.bars);
    assert!(matches!(lane.bars[0].end, End::Delay(l) if l.entity == 5), "{:?}", lane.bars[0]);
    assert_eq!((lane.bars[1].end, lane.bars[1].label.as_str()), (End::Door, "power: OnTrigger > gate.Open"));
    assert!((lane.bars[1].to - lane.bars[1].from - 96.0 / 50.0).abs() < 0.11);
    let half = lane.bars[1].from + 0.96;
    let z = |time: f64| t.frame_at(time).expect("a frame").moved.iter().find(|m| m.entity == 4).map_or(0.0, |m| m.matrix.w_axis.z);
    assert!((z(half) - 48.0).abs() < 6.0 && z(0.5) == 0.0, "{}", z(half));
    // Between two frames too.
    assert!((z(half + 0.05) - f64::midpoint(z(half), z(half + 0.1))).abs() < 0.6);
}
