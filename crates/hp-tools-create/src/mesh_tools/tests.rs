use egui::Modifiers;
use glam::{DVec2, DVec3};
use hp_app::state::AppState;
use hp_app::{Tool, ToolFlow, ViewInfo, ViewKind};
use hp_editor::Id;
use hp_geom::{Aabb, Primitive, PrimitiveParams};
use hp_render::Overlay;

use super::{KnifeSnap, KnifeTool, LoopCutTool};
use crate::common::Mouse;
use crate::tests_support::{info_2d, info_3d_looking_down, settle};

const LO: DVec3 = DVec3::new(1000.0, 1000.0, 0.0);
const HI: DVec3 = DVec3::new(1128.0, 1128.0, 64.0);

fn block(state: &mut AppState) -> Id {
    let params = PrimitiveParams {
        kind: Primitive::Block,
        bounds: Aabb::new(LO, HI),
        material: "BRICK/BRICKWALL001A".to_owned(),
        ..PrimitiveParams::default()
    };
    state.doc.create_primitive(&params, hp_editor::Owner::World).expect("block")[0]
}

fn count(state: &AppState) -> usize {
    state.doc.scene().solids().len()
}

fn top_view() -> ViewInfo {
    let mut v = info_2d(ViewKind::Top, 2.0);
    v.cam2d.center = DVec2::new(1064.0, 1064.0);
    v
}

#[test]
fn loop_cut_hover_wheel_and_click() {
    let mut state = settle();
    state.settings.edit.grid_size = 16.0;
    let id = block(&mut state);
    let before = count(&state);
    let mut tool = LoopCutTool::new();
    let view = top_view();
    let s = view.world_to_screen(DVec3::new(1035.0, 1000.0, 64.0)).expect("on screen");
    tool.handle_mouse(&mut state, &view, &Mouse::hover(s));
    let (edge, t) = tool.hovered().expect("the front edge is under the cursor");
    assert_eq!(edge.solid, id);
    assert!((edge.a.y - 1000.0).abs() < 1e-9 && (edge.b.y - 1000.0).abs() < 1e-9, "{edge:?}");
    let at = edge.a.lerp(edge.b, t);
    assert!((at.x - 1032.0).abs() < 1e-6, "snapped on the grid along the edge: {at}");
    assert_eq!(tool.preview_counts(&state), (1, 1));
    let mut out = Overlay::default();
    tool.overlay(&state, &view, &mut out);
    assert!(!out.lines_on_top.is_empty(), "the ring and the loop are drawn");
    assert_eq!(tool.wheel(&mut state, &view, 1.0, Modifiers::NONE), ToolFlow::Handled);
    assert_eq!(tool.cuts, 2);
    assert_eq!(tool.preview_counts(&state), (1, 2));
    let alt = Mouse::hover(s).with_modifiers(Modifiers::ALT);
    tool.handle_mouse(&mut state, &view, &alt);
    let (e, free) = tool.hovered().expect("edge");
    let x = e.a.lerp(e.b, free).x;
    assert!((x - 1035.0).abs() < 2.0, "Alt slides freely: {x}");
    let shift = Mouse::hover(s).with_modifiers(Modifiers::SHIFT);
    tool.handle_mouse(&mut state, &view, &shift);
    assert_eq!(tool.hovered().expect("edge").1, 0.5, "Shift centres the loops");
    let (undo, _) = state.doc.history_len();
    tool.handle_mouse(&mut state, &view, &Mouse::click(s));
    assert_eq!(count(&state), before + 2, "two loops: three pieces");
    assert_eq!(state.doc.history_len().0, undo + 1, "one undo step");
    assert!(state.doc.scene().solids().values().all(|n| n.geom.valid));
    for _ in 0..40 {
        tool.step_cuts(1);
    }
    assert_eq!(tool.cuts, hp_editor::MAX_EDGE_LOOP_CUTS);
    assert!(tool.set_option(&mut state, "cuts", "3") && tool.cuts == 3);
    assert!(!tool.set_option(&mut state, "cuts", "0"));
    assert!(tool.set_option(&mut state, "even", "on") && tool.even);
}

#[test]
fn loop_cut_ignores_the_wheel_away_from_edges() {
    let mut state = settle();
    block(&mut state);
    let mut tool = LoopCutTool::new();
    let view = top_view();
    let s = view.world_to_screen(DVec3::new(1064.0, 1064.0, 64.0)).expect("on screen");
    tool.handle_mouse(&mut state, &view, &Mouse::hover(s));
    assert!(tool.hovered().is_none(), "the middle of the top face is not an edge");
    assert_eq!(tool.wheel(&mut state, &view, 1.0, Modifiers::NONE), ToolFlow::Ignored, "the wheel zooms");
}

#[test]
fn knife_draws_on_a_face_snaps_and_cuts() {
    let mut state = settle();
    state.settings.edit.grid_size = 16.0;
    let id = block(&mut state);
    let before = count(&state);
    let mut tool = KnifeTool::new();
    let view = info_3d_looking_down(DVec3::new(1064.0, 1064.0, 400.0));
    let corner = view.world_to_screen(DVec3::new(1001.5, 1001.5, 64.0)).expect("on screen");
    tool.handle_mouse(&mut state, &view, &Mouse::hover(corner), false);
    let (p, snap) = tool.cursor_point().expect("on the top face");
    assert_eq!(snap, KnifeSnap::Corner);
    assert!(p.distance(DVec3::new(1000.0, 1000.0, 64.0)) < 1e-6, "{p}");
    let grid = view.world_to_screen(DVec3::new(1041.0, 1030.0, 64.0)).expect("on screen");
    tool.handle_mouse(&mut state, &view, &Mouse::hover(grid), false);
    let (p, snap) = tool.cursor_point().expect("on the top face");
    assert_eq!(snap, KnifeSnap::Grid);
    assert!((p.x - 1040.0).abs() < 1e-6 && (p.y - 1024.0).abs() < 1e-6 && (p.z - 64.0).abs() < 1e-6, "{p}");
    tool.handle_mouse(&mut state, &view, &Mouse::click(grid), false);
    assert_eq!(tool.face().map(|f| f.solid), Some(id));
    let far = view.world_to_screen(DVec3::new(1040.0, 1104.0, 64.0)).expect("on screen");
    tool.handle_mouse(&mut state, &view, &Mouse::click(far), false);
    assert_eq!(tool.points().len(), 2);
    assert_eq!(tool.preview_cuts(&state).len(), 1);
    tool.handle_mouse(&mut state, &view, &Mouse::click(corner), false);
    assert_eq!(tool.points().len(), 3);
    tool.handle_mouse(&mut state, &view, &Mouse::hover(corner), true);
    assert_eq!(tool.points().len(), 2, "right click removes the last point");
    let mut out = Overlay::default();
    tool.overlay(&state, &view, &mut out);
    assert!(!out.lines.is_empty());
    let (undo, _) = state.doc.history_len();
    tool.handle_mouse(&mut state, &view, &Mouse::double_click(far), false);
    assert_eq!(count(&state), before + 1, "the line across the face splits the brush in two");
    assert_eq!(state.doc.history_len().0, undo + 1, "one undo step");
    assert!(tool.points().is_empty() && tool.face().is_none());
    assert!(tool.set_option(&mut state, "all_selected", "on") && tool.all_selected);
}