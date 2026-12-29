use egui::{Event, Modifiers, PointerButton, RawInput};

use super::*;

/// A guard who waits until a relay sends him on.
fn state() -> AppState {
    let mut s = hp_app::testing::test_state();
    let entity = |id: Id, class: &str, name: &str, keys: &[(&str, &str)], outputs: &[(&str, &str)]| {
        let mut e = Entity { id, classname: class.into(), ..Default::default() };
        e.set("targetname", name);
        e.set("origin", "0 0 0");
        for (k, v) in keys {
            e.set(k, *v);
        }
        e.connections = outputs.iter().map(|(o, v)| hp_vmf::Connection::parse(o, v)).collect();
        e
    };
    let walk = [("m_iszEntity", "guard"), ("m_fMoveTo", "1"), ("origin", "200 0 0")];
    let entities = vec![
        entity(2, "npc_combine_s", "guard", &[], &[]),
        entity(3, "scripted_sequence", "walk", &walk, &[]),
        entity(4, "logic_relay", "go", &[], &[("OnTrigger", "walk,BeginSequence,,2,-1")]),
        entity(5, "logic_relay", "other", &[], &[("OnTrigger", "go,Kill,,2,-1")]),
    ];
    s.doc = hp_editor::Document::from_map(hp_vmf::Map { entities, ..Default::default() });
    s
}

struct Window {
    ctx: egui::Context,
    state: AppState,
    time: f64,
}

impl Window {
    fn frame(&mut self, events: Vec<Event>) {
        self.time += 0.05;
        self.state.frame.time = self.time;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 320.0))),
            time: Some(self.time),
            events,
            focused: true,
            ..Default::default()
        };
        let state = &mut self.state;
        let mut out = self.ctx.run_ui(input, |ui| {
            tick(state, ui.ctx());
            egui::CentralPanel::default().show(ui, |ui| super::ui(ui, state));
        });
        out.textures_delta.clear();
    }

    fn wait(&mut self) {
        for _ in 0..400 {
            self.frame(vec![]);
            if with(|p| !p.busy()) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the simulation does not end");
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(from)]);
        self.frame(vec![button(from, true)]);
        for i in 1..=4 {
            self.frame(vec![Event::PointerMoved(from.lerp(to, i as f32 / 4.0))]);
        }
        self.frame(vec![button(to, false)]);
        self.frame(vec![]);
    }
}

fn delay(state: &AppState) -> f32 {
    state.doc.scene().entity(4).expect("relay").entity.connections[0].delay
}

#[test]
fn simulate_scrub_and_drag_a_delay() {
    let mut w = Window { ctx: egui::Context::default(), state: state(), time: 0.0 };
    open(&mut w.state, Some(true));
    with(|p| {
        assert_eq!((p.target.as_str(), p.input.as_str()), ("go", "Trigger"), "the relay that directs an NPC");
        p.seconds = 8.0;
        p.auto = false;
        p.simulate(&w.state);
    });
    let revision = w.state.doc.revision();
    w.wait();
    assert_eq!(w.state.doc.revision(), revision, "nothing in the map changes");
    let t = with(|p| p.timeline.clone()).expect("a timeline");
    let names: Vec<&str> = t.lanes.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["guard", "go"]);
    // The views show the moment of the playhead.
    with(|p| p.seek(0.0, 3.0));
    w.frame(vec![]);
    let shown = w.state.runtime.scene_design.frame.clone().expect("a moment");
    let guard = shown.poses.iter().find(|p| p.entity == 2).expect("the guard");
    assert!((guard.origin.x - 80.0).abs() < 12.0, "a second on his way: {guard:?}");
    // The diamond of the output, two seconds in, a second to the right.
    let place = with(|p| {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 320.0)).shrink(8.0);
        let axis = Axis::new(area, NAMES, &p.view);
        (axis.x(2.0), axis.x(3.0))
    });
    // The rows start below the header: find the second one by trying.
    let mut done = false;
    for y in (40..300).step_by(6) {
        let before = delay(&w.state);
        w.drag(pos2(place.0, y as f32), pos2(place.1, y as f32));
        if delay(&w.state) != before {
            done = true;
            break;
        }
    }
    assert!(done && (delay(&w.state) - 3.0).abs() < 0.11, "{}", delay(&w.state));
    assert!(with(|p| p.busy()), "it is simulated again");
    w.wait();
    let t = with(|p| p.timeline.clone()).expect("a timeline");
    assert!((t.lanes[1].marks[0].at - 3.0).abs() < 0.16, "{:?}", t.lanes[1].marks);
    assert!(w.state.doc.undo() && delay(&w.state) == 2.0, "one step back");
    // Closed, the views show the map again.
    open(&mut w.state, Some(false));
    w.frame(vec![]);
    assert!(w.state.runtime.scene_design.frame.is_none());
}

#[test]
fn a_game_log_is_read_beside_the_window_and_goes_with_the_map() {
    let mut w = Window { ctx: egui::Context::default(), state: state(), time: 0.0 };
    open(&mut w.state, Some(true));
    with(|p| {
        p.seconds = 8.0;
        p.simulate(&w.state);
    });
    w.wait();
    let path = std::env::temp_dir().join(format!("hp_panel_log_{}.log", std::process::id()));
    std::fs::write(&path, "x\n(30.00) input <NULL>: go.Trigger()\n(32.60) input go: walk.BeginSequence()\n(50.00) input : a.B()\n").expect("write");
    let (tx, rx) = crossbeam_channel::bounded(1);
    tx.send(Some(path.clone())).expect("sends");
    with(|p| p.reading = Some(Reading::Pick(rx)));
    for _ in 0..400 {
        w.frame(vec![]);
        if with(|p| p.reading.is_none()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let _ = std::fs::remove_file(&path);
    let result = with(|p| p.game.as_ref().map(|g| Rc::clone(&g.result))).expect("a comparison");
    assert_eq!((result.starts.as_slice(), result.sums().0), ([30.0].as_slice(), 2), "{result:#?}");
    let walk = &result.rows[0];
    assert_eq!((walk.entity, walk.lanes.as_slice()), (Some(3), [0, 1].as_slice()), "the guard and the relay");
    assert!(walk.game.is_some_and(|g| (g - 2.6).abs() < 1e-6), "{walk:?}");
    assert!(walk.difference().is_some_and(|d| (d + 0.6).abs() < 0.06), "{walk:?}");
    // Another delay in the map: compared again.
    w.state.doc.transaction("delay", |doc| doc.edit_entity(4, |e| e.connections[0].delay = 4.0)).expect("edits");
    with(|p| p.simulate(&w.state));
    w.wait();
    let after = with(|p| p.game.as_ref().map(|g| Rc::clone(&g.result))).expect("a comparison");
    assert!((after.rows[0].difference().expect("both") - 1.4).abs() < 0.06, "{after:#?}");
    let (mut state, row) = (w.state, after.rows[0].clone());
    with(|p| go_to(&mut state, p, row.entity, Some(row.at())));
    assert!(state.doc.is_selected(ObjRef::Entity(3)) && with(|p| (p.playhead - row.at()).abs() < 1e-9));
    forget(&mut state);
    assert!(with(|p| p.game.is_none()));
    open(&mut state, Some(false));
}

#[test]
fn earlier_starts_are_kept_for_each_map() {
    let mut s = state();
    let map = |s: &mut AppState, name: &str| {
        s.doc.set_path(Some(name.into()));
        forget(s);
        with(|p| p.before.clone())
    };
    assert!(map(&mut s, "a.vmf").is_empty());
    let other = earlier_start(&s, "OTHER").expect("the relay with its usual input");
    assert_eq!(other, ("other".to_owned(), "Trigger".to_owned()));
    with(|p| p.set_before(&s, vec![other.clone()]));
    assert_eq!(with(|p| p.options(&s)).before.len(), 1);
    assert!(map(&mut s, "b.vmf").is_empty());
    assert_eq!(map(&mut s, "a.vmf"), [other]);
}

#[test]
fn a_walk_keeps_its_corners() {
    let at = |t: f64, x: f64| WalkPoint { at: t, feet: DVec3::X * x, yaw: 0.0, crouched: false };
    let walk: Vec<WalkPoint> = (0..20).map(|i| at(f64::from(i) * 0.1, 0.0)).chain([at(2.0, 10.0), at(2.1, 20.0)]).collect();
    let points = walk_points(&walk);
    let times: Vec<f64> = points.iter().map(|p| p.at).collect();
    assert!(times.len() == 4 && times[0] == 0.0 && (times[1] - 1.9).abs() < 1e-9, "{times:?}");
}

#[test]
fn a_trigger_starts_with_its_output() {
    let mut e = Entity { id: 7, classname: "trigger_once".into(), ..Default::default() };
    e.connections = vec![hp_vmf::Connection::parse("OnStartTouch", "go,Trigger,,0,-1")];
    assert_eq!(start_of(&e), Some(("#7".into(), "OnStartTouch".into())));
}
