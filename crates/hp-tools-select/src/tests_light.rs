use egui::{Modifiers, Pos2, Rect, vec2};
use glam::{DVec2, DVec3};
use hp_app::testing::{MockAssets, run_ui, test_state};
use hp_app::view::{Camera2d, Camera3d};
use hp_app::{AppState, Tool, ToolFlow, ViewInfo, ViewKind};
use hp_editor::{Id, ObjRef};

use crate::input::PointerEvent;
use crate::select::SelectTool;

const FGD: &str = r#"
@PointClass = info_lighting : "Light point" [ targetname(target_source) : "Name" ]
@PointClass = info_target : "Target" [ targetname(target_source) : "Name" ]
@PointClass = prop_static : "Static" [
    lightingorigin(target_destination) : "Lighting Origin"
    disablevertexlighting(integer) : "Disable Vertex lighting" : 0
]
@PointClass = prop_dynamic : "Dynamic" [ lightingorigin(target_destination) : "Lighting Origin" ]
"#;

const PROP: DVec3 = DVec3::new(-100.0, -100.0, 40.0);

fn setup(class: &str) -> (AppState, Id) {
    let mut s = test_state();
    crate::register_translations();
    hp_app::register_translations();
    s.assets = Box::new(MockAssets::with_fgd(FGD));
    let keys = [("model".to_owned(), "models/props/rock01.mdl".to_owned())];
    let id = s.doc.create_point_entity(class, PROP, &keys).expect("prop");
    s.doc.set_selection(&[ObjRef::Entity(id)]);
    s.runtime.entities.select_key("lightingorigin");
    s.runtime.entities.show_key(s.frame.index);
    (s, id)
}

fn view(kind: ViewKind) -> ViewInfo {
    let cam = Camera3d { pos: DVec3::new(-100.0, -800.0, 40.0), yaw_deg: 90.0, pitch_deg: 0.0, ..Camera3d::default() };
    ViewInfo {
        index: kind as usize,
        kind,
        rect: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)),
        cam3d: cam,
        cam2d: Camera2d { center: DVec2::ZERO, zoom: 1.0 },
        pixels_per_point: 1.0,
        grid: 16.0,
    }
}

fn scr(view: &ViewInfo, p: DVec3) -> Pos2 {
    view.world_to_screen(p).expect("on screen")
}

fn drag(tool: &mut SelectTool, state: &mut AppState, view: &ViewInfo, from: DVec3, to: DVec3, mods: Modifiers) {
    let (from, to) = (scr(view, from), scr(view, to));
    tool.handle_event(state, view, PointerEvent::DragStart { origin: from, pos: from }, mods);
    for i in 1..=4 {
        tool.handle_event(state, view, PointerEvent::Drag(from + (to - from) * (i as f32 / 4.0)), mods);
    }
    tool.handle_event(state, view, PointerEvent::DragEnd(to), mods);
}

fn point(state: &AppState) -> Option<(String, DVec3)> {
    let id = state.doc.entities_named("rock_light_1").first().copied()?;
    let e = &state.doc.scene().entity(id)?.entity;
    Some((e.classname.clone(), e.origin()?))
}

#[test]
fn dragging_the_circle_works_in_every_view() {
    let (mut state, prop) = setup("prop_static");
    let mut tool = SelectTool::new();
    let steps = state.doc.history_len().0;
    let top = view(ViewKind::Top);
    drag(&mut tool, &mut state, &top, PROP, DVec3::new(35.0, 60.0, 0.0), Modifiers::NONE);
    assert_eq!(point(&state), Some(("info_lighting".to_owned(), DVec3::new(32.0, 64.0, 40.0))));
    assert_eq!(state.doc.history_len().0, steps + 1, "one drag is one undo step");
    assert_eq!(state.doc.selected_objects(), [ObjRef::Entity(prop)]);
    assert_eq!(state.doc.scene().entity(prop).and_then(|n| n.entity.origin()), Some(PROP), "the prop stays");

    let at = DVec3::new(32.0, 64.0, 40.0);
    // As in Hammer: Side is X/Z and Front is Y/Z.
    let side = view(ViewKind::Side);
    drag(&mut tool, &mut state, &side, at, DVec3::new(65.0, 0.0, 95.0), Modifiers::NONE);
    assert_eq!(point(&state).map(|p| p.1), Some(DVec3::new(64.0, 64.0, 96.0)));
    let front = view(ViewKind::Front);
    drag(&mut tool, &mut state, &front, DVec3::new(64.0, 64.0, 96.0), DVec3::new(0.0, -31.0, 47.0), Modifiers::NONE);
    assert_eq!(point(&state).map(|p| p.1), Some(DVec3::new(64.0, -32.0, 48.0)));
    let v3 = view(ViewKind::Perspective);
    drag(&mut tool, &mut state, &v3, DVec3::new(64.0, -32.0, 48.0), DVec3::new(1.0, -32.0, 81.0), Modifiers::NONE);
    assert_eq!(point(&state).map(|p| p.1), Some(DVec3::new(0.0, -32.0, 80.0)));
    assert_eq!(state.doc.history_len().0, steps + 4);
    for _ in 0..4 {
        assert!(state.doc.undo());
    }
    assert_eq!(point(&state), None);
    assert!(state.doc.redo());
    assert_eq!(point(&state).map(|p| p.1), Some(at));
}

#[test]
fn nothing_is_written_without_a_drag_or_after_escape() {
    let (mut state, prop) = setup("prop_dynamic");
    let mut tool = SelectTool::new();
    let steps = state.doc.history_len().0;
    let v = view(ViewKind::Perspective);
    let at = scr(&v, PROP);
    tool.handle_event(&mut state, &v, PointerEvent::Hover(at), Modifiers::NONE);
    assert_eq!(tool.cursor(&state, &v, at), Some(egui::CursorIcon::Grab));
    let edge = at + vec2(10.0, 0.0);
    assert_eq!(tool.handle_event(&mut state, &v, PointerEvent::Click(edge), Modifiers::NONE), ToolFlow::Handled);
    assert_eq!(state.doc.selected_objects(), [ObjRef::Entity(prop)], "a click on the circle keeps the prop");
    tool.handle_event(&mut state, &v, PointerEvent::DragStart { origin: at, pos: at }, Modifiers::ALT);
    tool.handle_event(&mut state, &v, PointerEvent::Drag(at + vec2(80.0, 0.0)), Modifiers::ALT);
    run_ui(&mut state, |ui, state| tool.paint(state, &ViewInfo { rect: ui.max_rect(), ..v }, ui.painter()));
    assert!(tool.cancel(&mut state));
    assert_eq!(state.doc.history_len().0, steps);
    drag(&mut tool, &mut state, &view(ViewKind::Top), PROP, DVec3::new(0.0, 0.0, 0.0), Modifiers::NONE);
    assert_eq!(point(&state).map(|p| p.0).as_deref(), Some("info_target"));
}

#[test]
fn the_circle_needs_its_line_and_a_class_with_the_key() {
    let (mut state, prop) = setup("prop_static");
    let mut tool = SelectTool::new();
    let v = view(ViewKind::Top);
    state.runtime.entities.select_key("model");
    drag(&mut tool, &mut state, &v, PROP, PROP + DVec3::new(64.0, 0.0, 0.0), Modifiers::NONE);
    assert_eq!(point(&state), None, "the prop itself moved");
    assert_ne!(state.doc.scene().entity(prop).and_then(|n| n.entity.origin()), Some(PROP));
    state.runtime.entities.select_key("lightingorigin");
    state.doc.set_selection(&[ObjRef::Entity(5)]);
    let light = DVec3::new(0.0, 0.0, 96.0);
    drag(&mut tool, &mut state, &v, light, light + DVec3::new(64.0, 0.0, 0.0), Modifiers::NONE);
    assert_eq!(point(&state), None);
}
