use egui::{Rect, vec2};
use hp_app::view::{Camera2d, Camera3d};

use super::*;

const LEADER: Id = 100;
const NEAR: Id = 101;
const OTHER: Id = 102;

fn state() -> AppState {
    let mut state = hp_app::testing::test_state();
    let mut map = hp_vmf::parse(hp_app::testing::TEST_VMF).expect("parses");
    let mut point = |id: Id, class: &str, name: &str, at: &str, keys: &[(&str, &str)]| {
        let mut e = Entity { id, classname: class.into(), ..Default::default() };
        e.set("targetname", name);
        e.set("origin", at);
        for (k, v) in keys {
            e.set(k, *v);
        }
        map.entities.push(e);
    };
    point(LEADER, "npc_combine_s", "leader", "0 0 64", &[("angles", "0 0 0")]);
    let any = ["ActorSeePlayer", "ActorSeeTarget", "PlayerActorLOS", "PlayerTargetLOS", "PlayerBlockingActor", "ActorInPVS",
        "ActorInVehicle", "PlayerInVehicle", "ScriptStatus"];
    let mut keys: Vec<(&str, &str)> = any.iter().map(|k| (*k, "2")).collect();
    keys.extend([("Actor", "leader"), ("MinimumState", "1"), ("MaximumState", "3"), ("PlayerActorFOV", "360")]);
    keys.extend([("PlayerTargetFOV", "360"), ("PlayerActorProximity", "300")]);
    point(NEAR, "ai_script_conditions", "near", "0 0 0", &keys);
    keys.pop();
    keys.push(("PlayerActorProximity", "700"));
    point(OTHER, "ai_script_conditions", "far", "0 0 0", &keys);
    state.doc = hp_editor::Document::from_map(map);
    state.ui.hovered_view = Some(0);
    state
}

fn top() -> ViewInfo {
    ViewInfo {
        index: 0,
        kind: ViewKind::Top,
        rect: Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0)),
        cam3d: Camera3d { pos: DVec3::new(-900.0, 0.0, 700.0), yaw_deg: 0.0, pitch_deg: -30.0, ..Camera3d::default() },
        cam2d: Camera2d { center: DVec2::ZERO, zoom: 0.5 },
        pixels_per_point: 1.0,
        grid: 16.0,
    }
}

fn select(state: &mut AppState, ids: &[Id]) {
    state.doc.set_selection(&ids.iter().map(|id| hp_editor::ObjRef::Entity(*id)).collect::<Vec<_>>());
}

/// Drags from one point to another, a frame each.
fn drag(d: &mut Design, state: &mut AppState, view: &ViewInfo, way: &[Pos2]) {
    let ctx = egui::Context::default();
    let mut input = FrameInput { focused: true, ..Default::default() };
    for (i, p) in way.iter().enumerate() {
        input.pressed[PRIMARY] = i == 0;
        input.down[PRIMARY] = true;
        assert!(d.input(&ctx, state, view, &input, Some(*p)), "the pointer has the handle at step {i}");
        d.update(state);
    }
    input.pressed[PRIMARY] = false;
    input.down[PRIMARY] = false;
    assert!(d.input(&ctx, state, view, &input, way.last().copied()), "the tool does not see the release");
    assert!(!d.dragging());
    d.update(state);
}

fn key(state: &AppState, id: Id) -> f64 {
    let e = &state.doc.scene().entity(id).expect("entity").entity;
    e.get(PLAYER_ACTOR).and_then(|v| v.parse().ok()).expect("a number")
}

#[test]
fn a_ring_is_dragged_as_one_undo_step() {
    let mut state = state();
    let mut d = Design::default();
    select(&mut state, &[NEAR, OTHER]);
    d.update(&mut state);
    let rings = state.runtime.scene_design.report.rings.clone();
    assert_eq!(rings.iter().map(|r| (r.entity, r.radius)).collect::<Vec<_>>(), [(NEAR, 300.0), (OTHER, 700.0)]);
    assert_eq!(state.runtime.scene_design.report.npcs.len(), 1, "the NPC and its cone once");
    for kind in [ViewKind::Top, ViewKind::Front, ViewKind::Perspective] {
        let view = ViewInfo { kind, ..top() };
        let (at, pos) = ring_handle(&view, &rings[0], 0, 2).expect("a handle in sight");
        assert!((at.truncate().length() - 300.0).abs() < 1e-6 && view.rect.contains(pos), "{kind:?}");
        let back = radius_at(&view, rings[0].center, pos).expect("on the plane");
        if kind != ViewKind::Front {
            assert!((back - 300.0).abs() < 1.0, "{kind:?}: {back}");
        }
    }
    let view = top();
    let center = view.world_to_screen(rings[0].center).expect("in sight");
    let from = ring_handle(&view, &rings[0], 0, 2).expect("a handle").1;
    // 452 units out of the centre at half a point per unit.
    drag(&mut d, &mut state, &view, &[from, from + vec2(9.0, 0.0), center + vec2(226.0, 0.0)]);
    assert_eq!((key(&state, NEAR), key(&state, OTHER)), (450.0, 450.0), "both selected conditions, in steps of 10");
    assert!(state.doc.undo());
    assert_eq!((key(&state, NEAR), key(&state, OTHER)), (300.0, 700.0), "one step");
    // With only one selected the other stays.
    select(&mut state, &[NEAR]);
    d.update(&mut state);
    let ring = state.runtime.scene_design.report.rings[0].clone();
    let from = ring_handle(&view, &ring, 0, 1).expect("a handle").1;
    drag(&mut d, &mut state, &view, &[from, center + vec2(50.0, 0.0)]);
    assert_eq!((key(&state, NEAR), key(&state, OTHER)), (100.0, 700.0));
}

#[test]
fn a_negative_distance_stays_negative() {
    let mut state = state();
    state.doc.set_entity_key(&[NEAR], PLAYER_ACTOR, "-300").expect("sets");
    select(&mut state, &[NEAR]);
    let mut d = Design::default();
    d.update(&mut state);
    let view = top();
    let ring = state.runtime.scene_design.report.rings[0].clone();
    let from = ring_handle(&view, &ring, 0, 1).expect("a handle").1;
    let center = view.world_to_screen(ring.center).expect("in sight");
    drag(&mut d, &mut state, &view, &[from, center + vec2(100.0, 0.0)]);
    assert_eq!(key(&state, NEAR), -200.0);
}

#[test]
fn the_test_player_tells_what_fires() {
    let mut state = state();
    let mut d = Design::default();
    put_player(&mut state, DVec3::new(500.0, 0.0, 64.0), None);
    let p = state.runtime.scene_design.player.expect("he is there");
    assert_eq!(p.yaw, 180.0, "he looks at the NPC");
    d.update(&mut state);
    let said: Vec<(Id, bool)> = state.runtime.scene_design.verdicts.iter().map(|v| (v.entity, v.passed)).collect();
    assert_eq!(said, [(OTHER, true), (NEAR, false)], "nothing selected: every condition, those that fire first");
    assert!(state.runtime.scene_design.report.npcs[0].quiet);
    // Dragged closer, both fire.
    let view = top();
    let at = view.world_to_screen(p.feet).expect("in sight");
    drag(&mut d, &mut state, &view, &[at, at - vec2(150.0, 0.0)]);
    let near = state.runtime.scene_design.player.expect("he is there");
    assert!((near.feet.x - 200.0).abs() < 1.0, "{near:?}");
    assert!(state.runtime.scene_design.verdicts.iter().all(|v| v.passed), "{:?}", state.runtime.scene_design.verdicts);
    // A click makes him crouch.
    let at = view.world_to_screen(near.feet).expect("in sight");
    drag(&mut d, &mut state, &view, &[at]);
    assert!(state.runtime.scene_design.player.expect("he is there").crouched);
    toggle_player(&mut state);
    d.update(&mut state);
    assert!(state.runtime.scene_design.verdicts.is_empty() && state.runtime.scene_design.report.npcs.is_empty());
}

#[test]
fn tuning_in_the_player_view_is_kept_only_when_asked() {
    let mut state = state();
    let ring = |entity, value: f64| SceneRing {
        radius: value.abs(),
        entity,
        key: PLAYER_ACTOR,
        value,
        ..Default::default()
    };
    let scene = SceneReport { rings: vec![ring(OTHER, 250.0), ring(NEAR, 300.0)], ..Default::default() };
    state.runtime.lab.player.scene = Arc::new(scene);
    state.runtime.lab.player.feet = DVec3::new(310.0, 0.0, 0.0);
    let done = tune(&mut state, 50.0, false);
    assert_eq!(done.iter().map(|t| (t.entity, t.value)).collect::<Vec<_>>(), [(NEAR, 350.0)], "the ring he stands at");
    assert!(tuned_note(&state).is_some());
    finish_tuning(&mut state);
    assert_eq!(key(&state, NEAR), 300.0, "not kept");
    tune(&mut state, -50.0, true);
    state.runtime.scene_design.keep = true;
    finish_tuning(&mut state);
    assert_eq!(key(&state, NEAR), 250.0);
    assert!(state.doc.undo() && state.runtime.scene_design.tuned.is_empty() && !state.runtime.scene_design.keep);
    assert_eq!(key(&state, NEAR), 300.0);
}
