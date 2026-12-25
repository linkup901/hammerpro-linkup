//! CSEET Precision Placement: the magnet key and surface following in a drag, on a hand-made contact scene.

use std::sync::Arc;

use egui::{Modifiers, Pos2, Rect, vec2};
use glam::{DMat4, DVec2, DVec3};
use hp_app::runtime::contact_live::LiveScene;
use hp_app::view::{Camera2d, Camera3d};
use hp_app::{AppState, ViewInfo, ViewKind};
use hp_editor::ObjRef;
use hp_geom::Aabb;
use hp_shape::TriMesh;
use hp_shape::contact::{ContactLevels, ContactScene, MovingShape, Piece, Receiver, ReceiverId, ReceiverKind};

use crate::input::PointerEvent;
use crate::select::SelectTool;

const WALL: ObjRef = ObjRef::Solid(3);

fn view(kind: ViewKind) -> ViewInfo {
    ViewInfo {
        index: 1,
        kind,
        rect: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)),
        cam3d: Camera3d::default(),
        cam2d: Camera2d { center: DVec2::ZERO, zoom: 1.0 },
        pixels_per_point: 1.0,
        grid: 16.0,
    }
}

fn bounds(state: &AppState) -> Aabb {
    state.doc.object_bounds(WALL, &|e| state.entity_bounds(e)).expect("bounds")
}

fn block(id: u32, min: DVec3, max: DVec3) -> Receiver {
    let mesh = Arc::new(TriMesh::convex_box(min, max, 0));
    Receiver::new(ReceiverId::Solid(id), ReceiverKind::Brush, format!("block {id}"), Piece::Mesh(mesh))
}

/// The map's wall selected, with these surfaces around it.
fn setup(receivers: impl Fn(Aabb) -> Vec<Receiver>) -> (AppState, SelectTool, Aabb) {
    let mut state = hp_app::testing::test_state();
    crate::register_translations();
    state.doc.set_selection(&[WALL]);
    let b = bounds(&state);
    let moving = MovingShape::from_mesh(TriMesh::convex_box(b.min, b.max, 0));
    let scene = ContactScene::new(moving, receivers(b), b.expand(4096.0), 64.0, ContactLevels::default());
    state.runtime.contact_live.lock().scene =
        Some(LiveScene { scene: Arc::new(scene), world: None, objs: vec![WALL].into(), sides: vec![DVec3::X, -DVec3::X].into(), base: DMat4::IDENTITY });
    (state, SelectTool::new(), b)
}

struct Hand {
    view: ViewInfo,
    start: Pos2,
}

impl Hand {
    fn press(tool: &mut SelectTool, state: &mut AppState, view: ViewInfo, b: Aabb) -> Self {
        let start = view.world_to_screen(b.center()).expect("on screen");
        tool.handle_event(state, &view, PointerEvent::DragStart { origin: start, pos: start }, Modifiers::NONE);
        tool.publish_for_tests(state);
        Self { view, start }
    }

    /// Moves the hand to this distance (units) from where it pressed.
    fn to(&self, tool: &mut SelectTool, state: &mut AppState, right: f64, up: f64) {
        let p = self.start + vec2(right as f32, -up as f32);
        tool.handle_event(state, &self.view, PointerEvent::Drag(p), Modifiers::ALT);
        tool.publish_for_tests(state);
    }
}

fn wall_ahead(b: Aabb) -> Vec<Receiver> {
    let x = b.max.x + 100.3;
    vec![block(90, DVec3::new(x, -4096.0, -4096.0), DVec3::new(x + 16.0, 4096.0, 4096.0))]
}

#[test]
fn an_ordinary_drag_goes_through_a_wall_as_before() {
    let (mut state, mut tool, b) = setup(wall_ahead);
    let hand = Hand::press(&mut tool, &mut state, view(ViewKind::Top), b);
    hand.to(&mut tool, &mut state, 150.0, 0.0);
    assert!((bounds(&state).min.x - b.min.x - 150.0).abs() < 1e-6);
}

#[test]
fn the_magnet_stops_at_the_wall_slides_along_it_and_lets_go() {
    let (mut state, mut tool, b) = setup(wall_ahead);
    let hand = Hand::press(&mut tool, &mut state, view(ViewKind::Top), b);
    state.runtime.contact_live.magnet = true;
    hand.to(&mut tool, &mut state, 40.0, 0.0);
    assert!((bounds(&state).max.x - b.max.x - 40.0).abs() < 1e-6, "far from the wall nothing pulls");
    hand.to(&mut tool, &mut state, 90.0, 0.0);
    let gap = |state: &AppState| b.max.x + 100.3 - bounds(state).max.x;
    assert!(gap(&state).abs() < 0.01, "the last {} units close by themselves", gap(&state));
    assert!(state.runtime.contact_live.drag.as_ref().is_some_and(|d| d.held.is_some()));
    hand.to(&mut tool, &mut state, 400.0, 64.0);
    assert!(gap(&state).abs() < 0.01, "pushing on never enters the wall: {}", gap(&state));
    assert!((bounds(&state).min.y - b.min.y - 64.0).abs() < 1e-6, "but it slides along it");
    hand.to(&mut tool, &mut state, 100.3 - 40.0, 64.0);
    assert!((gap(&state) - 40.0).abs() < 1e-4, "pulled away farther than the snap distance: free again");
}

#[test]
fn a_fast_hand_cannot_jump_through_a_thin_wall() {
    let (mut state, mut tool, b) = setup(wall_ahead);
    let hand = Hand::press(&mut tool, &mut state, view(ViewKind::Top), b);
    state.runtime.contact_live.magnet = true;
    hand.to(&mut tool, &mut state, 1000.0, 0.0);
    assert!((bounds(&state).max.x - b.max.x - 100.3).abs() < 0.01);
}

#[test]
fn an_overlap_from_before_the_drag_never_makes_the_object_jump() {
    let floor = |b: Aabb| {
        vec![block(91, DVec3::new(-4096.0, -4096.0, b.min.z - 64.0), DVec3::new(4096.0, 4096.0, b.min.z + 5.0))]
    };
    let (mut state, mut tool, b) = setup(floor);
    let hand = Hand::press(&mut tool, &mut state, view(ViewKind::Front), b);
    state.runtime.contact_live.magnet = true;
    hand.to(&mut tool, &mut state, 10.0, 1.0);
    let now = bounds(&state);
    assert!((now.min.z - b.min.z - 1.0).abs() < 1e-6, "still embedded as the mapper wanted: {:?}", now.min);
}

#[test]
fn a_surface_it_was_embedded_in_holds_it_again_once_it_has_left_it() {
    let floor = |b: Aabb| {
        vec![block(91, DVec3::new(-4096.0, -4096.0, b.min.z - 64.0), DVec3::new(4096.0, 4096.0, b.min.z + 5.0))]
    };
    let (mut state, mut tool, b) = setup(floor);
    let hand = Hand::press(&mut tool, &mut state, view(ViewKind::Front), b);
    hand.to(&mut tool, &mut state, 0.0, 40.0);
    state.runtime.contact_live.magnet = true;
    hand.to(&mut tool, &mut state, 0.0, 39.0);
    hand.to(&mut tool, &mut state, 0.0, -20.0);
    let now = bounds(&state);
    assert!((now.min.z - b.min.z - 5.0).abs() < 0.01, "on the floor now: {}", now.min.z - b.min.z);
}

#[test]
fn a_hair_of_overlap_is_put_right_by_the_held_key() {
    let floor = |b: Aabb| {
        vec![block(91, DVec3::new(-4096.0, -4096.0, b.min.z - 64.0), DVec3::new(4096.0, 4096.0, b.min.z + 0.02))]
    };
    let (mut state, mut tool, b) = setup(floor);
    let hand = Hand::press(&mut tool, &mut state, view(ViewKind::Front), b);
    state.runtime.contact_live.magnet = true;
    hand.to(&mut tool, &mut state, 0.0, -30.0);
    let now = bounds(&state);
    assert!((now.min.z - b.min.z - 0.02).abs() < 0.01, "{}", now.min.z - b.min.z);
}

#[test]
fn an_embedded_object_stays_as_embedded_while_it_follows() {
    let stairs = |b: Aabb| {
        let step = |id, y0: f64, y1: f64, top: f64| {
            block(id, DVec3::new(-4096.0, y0, b.min.z - 256.0), DVec3::new(4096.0, y1, b.min.z + top))
        };
        vec![step(92, -4096.0, b.max.y + 50.0, 3.0), step(93, b.max.y + 50.0, 4096.0, 27.0)]
    };
    let (mut state, mut tool, b) = setup(stairs);
    state.settings.placement.contact.follow = true;
    let hand = Hand::press(&mut tool, &mut state, view(ViewKind::Top), b);
    hand.to(&mut tool, &mut state, 0.0, 20.0);
    assert!((bounds(&state).min.z - b.min.z).abs() < 0.01, "no jump: still 3 units deep");
    hand.to(&mut tool, &mut state, 0.0, 90.0);
    assert!((bounds(&state).min.z - b.min.z - 24.0).abs() < 0.01, "3 deep on the step too");
}

#[test]
fn an_object_on_the_ground_never_climbs_a_prop_while_it_follows() {
    let around = |b: Aabb| {
        let low = DVec3::new(-4096.0, -4096.0, b.min.z - 64.0);
        let ground = block(92, low, DVec3::new(4096.0, 4096.0, b.min.z));
        let y = b.max.y + 40.0;
        let tree = TriMesh::convex_box(DVec3::new(-4096.0, y, b.min.z), DVec3::new(4096.0, y + 64.0, b.max.z + 200.0), 0);
        let tree = Piece::Mesh(Arc::new(tree));
        vec![ground, Receiver::new(ReceiverId::Entity(94), ReceiverKind::Model, "tree".to_owned(), tree)]
    };
    let (mut state, mut tool, b) = setup(around);
    state.settings.placement.contact.follow = true;
    let hand = Hand::press(&mut tool, &mut state, view(ViewKind::Top), b);
    hand.to(&mut tool, &mut state, 0.0, 70.0);
    assert!((bounds(&state).min.z - b.min.z).abs() < 0.01, "{}", bounds(&state).min.z - b.min.z);
}

#[test]
fn following_under_a_roof_stays_under_it() {
    let barn = |b: Aabb| {
        let far = |z0: f64, z1: f64| (DVec3::new(-4096.0, -4096.0, z0), DVec3::new(4096.0, 4096.0, z1));
        let (floor, roof) = (far(b.min.z - 64.0, b.min.z), far(b.max.z + 8.0, b.max.z + 24.0));
        // A wall right across the way.
        let y = b.max.y + 40.0;
        let wall = block(96, DVec3::new(-4096.0, y, b.min.z), DVec3::new(4096.0, y + 8.0, b.max.z + 8.0));
        vec![block(92, floor.0, floor.1), block(95, roof.0, roof.1), wall]
    };
    let (mut state, mut tool, b) = setup(barn);
    state.settings.placement.contact.follow = true;
    let hand = Hand::press(&mut tool, &mut state, view(ViewKind::Top), b);
    for up in [30.0, 60.0, 90.0, 400.0] {
        hand.to(&mut tool, &mut state, 0.0, up);
        assert!((bounds(&state).min.z - b.min.z).abs() < 0.01, "at {up}: {}", bounds(&state).min.z - b.min.z);
    }
}

#[test]
fn a_box_on_a_floor_with_terrain_through_it_stays_on_the_floor() {
    // As in a barn: the box rests on the floor, and a hump of the terrain under it comes 2 units through.
    let barn = |b: Aabb| {
        let far = |z0: f64, z1: f64| (DVec3::new(-4096.0, -4096.0, z0), DVec3::new(4096.0, 4096.0, z1));
        let floor = far(b.min.z - 16.0, b.min.z);
        let low = DVec3::new(b.min.x, b.min.y, b.min.z - 64.0);
        let hump = TriMesh::convex_box(low, DVec3::new(b.max.x, b.max.y, b.min.z + 2.0), 0);
        let hump = Piece::Mesh(Arc::new(hump));
        let hump = Receiver::new(ReceiverId::Solid(97), ReceiverKind::Displacement, "terrain".to_owned(), hump);
        vec![block(92, floor.0, floor.1), hump]
    };
    let (mut state, mut tool, b) = setup(barn);
    state.settings.placement.contact.follow = true;
    let hand = Hand::press(&mut tool, &mut state, view(ViewKind::Top), b);
    for up in [1.0, 40.0, 400.0, 420.0] {
        hand.to(&mut tool, &mut state, 0.0, up);
        let height = bounds(&state).min.z - b.min.z;
        assert!(height.abs() < 0.01, "at {up}: {height}, neither lifted onto the hump nor 2 units in the floor");
    }
}

#[test]
fn terrain_carries_it_again_where_the_floor_ends() {
    // The floor ends 60 units ahead; the terrain goes on, 20 units higher than the floor.
    let edge = |b: Aabb| {
        let y = b.max.y + 60.0;
        let floor = block(92, DVec3::new(-4096.0, -4096.0, b.min.z - 16.0), DVec3::new(4096.0, y, b.min.z));
        let mut ground = TriMesh::convex_box(
            DVec3::new(-4096.0, -4096.0, b.min.z - 64.0),
            DVec3::new(4096.0, b.max.y + 8.0, b.min.z + 2.0),
            0,
        );
        let ahead = DVec3::new(-4096.0, y, b.min.z - 64.0);
        ground.append(&TriMesh::convex_box(ahead, DVec3::new(4096.0, 4096.0, b.min.z + 20.0), 0));
        let ground = Piece::Mesh(Arc::new(ground));
        vec![floor, Receiver::new(ReceiverId::Solid(97), ReceiverKind::Displacement, "terrain".to_owned(), ground)]
    };
    let (mut state, mut tool, b) = setup(edge);
    state.settings.placement.contact.follow = true;
    let hand = Hand::press(&mut tool, &mut state, view(ViewKind::Top), b);
    let depth = b.max.y - b.min.y;
    hand.to(&mut tool, &mut state, 0.0, 4.0);
    assert!((bounds(&state).min.z - b.min.z).abs() < 0.01, "still on the floor");
    hand.to(&mut tool, &mut state, 0.0, depth + 100.0);
    let height = bounds(&state).min.z - b.min.z;
    assert!((height - 20.0).abs() < 0.01, "on the terrain: {height}");
}

#[test]
fn a_dear_place_is_worked_out_aside_and_the_release_still_counts() {
    let (mut state, mut tool, b) = setup(wall_ahead);
    let hand = Hand::press(&mut tool, &mut state, view(ViewKind::Top), b);
    state.runtime.contact_live.magnet = true;
    state.runtime.contact_live.lock().cost.last_us = 50_000;
    hand.to(&mut tool, &mut state, 95.0, 0.0);
    let p = hand.start + vec2(95.0, -32.0);
    tool.handle_event(&mut state, &hand.view, PointerEvent::DragEnd(p), Modifiers::ALT);
    tool.publish_for_tests(&mut state);
    let now = bounds(&state);
    assert!((now.max.x - b.max.x - 100.3).abs() < 0.01, "on the wall: {}", now.max.x - b.max.x);
    assert!((now.min.y - b.min.y - 32.0).abs() < 1e-6, "where the hand let go");
    assert_eq!(state.doc.history_len().0, 1);
}

#[test]
fn following_climbs_a_step_and_comes_down_again() {
    let stairs = |b: Aabb| {
        let step = |id, y0: f64, y1: f64, top: f64| {
            block(id, DVec3::new(-4096.0, y0, b.min.z - 256.0), DVec3::new(4096.0, y1, b.min.z + top))
        };
        vec![step(92, -4096.0, b.max.y + 50.0, 0.0), step(93, b.max.y + 50.0, 4096.0, 24.0)]
    };
    let (mut state, mut tool, b) = setup(stairs);
    state.settings.placement.contact.follow = true;
    let hand = Hand::press(&mut tool, &mut state, view(ViewKind::Top), b);
    let height = |state: &AppState| bounds(state).min.z - b.min.z;
    hand.to(&mut tool, &mut state, 0.0, 30.0);
    assert!(height(&state).abs() < 0.01, "on the floor: {}", height(&state));
    hand.to(&mut tool, &mut state, 0.0, 80.0);
    assert!((height(&state) - 24.0).abs() < 0.01, "on the step: {}", height(&state));
    hand.to(&mut tool, &mut state, 0.0, 10.0);
    assert!(height(&state).abs() < 0.01, "back down: {}", height(&state));
    tool.handle_event(&mut state, &hand.view, PointerEvent::DragEnd(hand.start), Modifiers::ALT);
    tool.publish_for_tests(&mut state);
    assert!(state.doc.history_len().0 <= 1, "one undo step at most");
}
