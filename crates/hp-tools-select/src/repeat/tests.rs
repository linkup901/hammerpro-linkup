use glam::DVec3;
use hp_editor::{ObjRef, SelectOp};

use super::apply::{self, Source};
use super::*;

fn frame(angles: DVec3) -> ModelFrame {
    ModelFrame {
        origin: DVec3::new(100.0, 200.0, 0.0),
        angles,
        scale: 1.0,
        min: DVec3::new(-32.0, -4.0, 0.0),
        max: DVec3::new(32.0, 4.0, 64.0),
        tiling: [None; 3],
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn steps_follow_the_model_axes_of_rotated_props() {
    let s = axis_steps(&frame(DVec3::ZERO), 0.0);
    assert_eq!((s[0].local, s[1].local, s[2].local), (0, 1, 2));
    assert!(close(s[0].step, 64.0) && close(s[1].step, 8.0) && close(s[2].step, 64.0));
    assert_eq!(s[0].source, StepSource::Bounds);

    // Turned 90 degrees: the world X handle repeats the model's thin Y side.
    let s = axis_steps(&frame(DVec3::new(0.0, 90.0, 0.0)), 0.0);
    assert_eq!((s[0].local, s[1].local), (1, 0));
    assert!(close(s[0].step, 8.0) && close(s[1].step, 64.0));
    assert!(s[0].dir.x > 0.999 && s[1].dir.y > 0.999, "directions point toward +world");

    // Turned 30 degrees: copies follow the model's own axis, the handle moves by the projection.
    let s = axis_steps(&frame(DVec3::new(0.0, 30.0, 0.0)), 0.0);
    assert_eq!(s[0].local, 0);
    assert!(close(s[0].step, 64.0) && close(s[0].proj, 64.0 * 30f64.to_radians().cos()));
    assert!(close(s[0].dir.y, 0.5));

    // Pitched 90: the model's X axis points down, so world Z repeats it.
    let s = axis_steps(&frame(DVec3::new(90.0, 0.0, 0.0)), 0.0);
    assert_eq!(s[2].local, 0);
    assert!(s[2].dir.z > 0.999);

    // modelscale and the gap.
    let mut f = frame(DVec3::ZERO);
    f.scale = 2.0;
    let s = axis_steps(&f, 8.0);
    assert!(close(s[0].length, 128.0) && close(s[0].step, 136.0));
    let s = axis_steps(&f, -16.0);
    assert!(close(s[0].step, 112.0), "a negative gap overlaps");

    // A mesh tiling length wins over the bounds.
    let mut f = frame(DVec3::ZERO);
    f.tiling = [Some(56.0), None, None];
    let s = axis_steps(&f, 0.0);
    assert!(close(s[0].step, 56.0) && s[0].source == StepSource::Mesh);
}

#[test]
fn dragging_adds_and_removes_copies_on_each_side() {
    let s = axis_steps(&frame(DVec3::ZERO), 0.0);
    let start = [AxisRange::default(); 3];
    let b0 = (DVec3::new(68.0, 196.0, 0.0), DVec3::new(132.0, 204.0, 64.0));
    let grow = (b0.0, b0.1 + DVec3::new(64.0 * 3.0 + 10.0, 0.0, 0.0));
    let r = ranges_after_drag(start, &s, b0, grow);
    assert_eq!(r[0], AxisRange { lo: 0, hi: 3 });
    assert_eq!(total_count(&r), 4);
    // Dragging back removes them again, live.
    let r2 = ranges_after_drag(r, &s, grow, (grow.0, grow.1 - DVec3::new(128.0, 0.0, 0.0)));
    assert_eq!(r2[0], AxisRange { lo: 0, hi: 1 });
    // Past the start toward negative X.
    let neg = (b0.0 - DVec3::new(128.0, 0.0, 0.0), DVec3::new(b0.0.x, b0.1.y, b0.1.z));
    let r3 = ranges_after_drag(start, &s, b0, neg);
    assert_eq!(r3[0], AxisRange { lo: -2, hi: 0 });
    let p = placements(&frame(DVec3::ZERO), &s, &r3, &RepeatOptions::default(), 1, 0);
    assert_eq!(p.len(), 2);
    assert!(close(p[0].origin.x, 100.0 - 128.0) && close(p[1].origin.x, 100.0 - 64.0));
    // No movement keeps the range.
    assert_eq!(ranges_after_drag(r, &s, b0, b0), r);
}

#[test]
fn two_handles_fill_a_grid() {
    let f = frame(DVec3::ZERO);
    let s = axis_steps(&f, 0.0);
    let b0 = (DVec3::new(68.0, 196.0, 0.0), DVec3::new(132.0, 204.0, 64.0));
    let corner = (b0.0, b0.1 + DVec3::new(128.0, 16.0, 0.0));
    let r = ranges_after_drag([AxisRange::default(); 3], &s, b0, corner);
    assert_eq!((r[0].count(), r[1].count()), (3, 3));
    let p = placements(&f, &s, &r, &RepeatOptions::default(), 1, 0);
    assert_eq!(p.len(), 8, "a 3 x 3 grid without the source");
    let mut xs: Vec<i64> = p.iter().map(|q| q.origin.x as i64).collect();
    xs.sort_unstable();
    xs.dedup();
    assert_eq!(xs, vec![100, 164, 228]);
    assert!(p.iter().all(|q| [200.0, 208.0, 216.0].iter().any(|y| close(q.origin.y, *y))));
}

#[test]
fn variations_are_stable_and_keep_the_center() {
    let f = frame(DVec3::ZERO);
    let s = axis_steps(&f, 0.0);
    let r = [AxisRange::new(0, 9), AxisRange::default(), AxisRange::default()];
    let o = RepeatOptions { flip: true, skins: SkinMode::Cycle, seed: 7, ..RepeatOptions::default() };
    let a = placements(&f, &s, &r, &o, 3, 0);
    assert_eq!(a, placements(&f, &s, &r, &o, 3, 0), "same seed, same copies");
    assert!(a.iter().any(|p| close(p.angles.y.abs(), 180.0)) && a.iter().any(|p| close(p.angles.y, 0.0)));
    for p in &a {
        // A flip turns about the model center (x = 0 here), so the piece stays in its slot.
        let slot = 100.0 + 64.0 * f64::from(p.index[0]);
        assert!(close(p.origin.x, slot), "{p:?}");
        let c_y = if close(p.angles.y, 0.0) { 200.0 } else { 200.0 };
        assert!(close(p.origin.y, c_y));
    }
    assert_eq!(a.iter().map(|p| p.skin.unwrap()).take(3).collect::<Vec<_>>(), vec![1, 2, 0]);
    let j = RepeatOptions { jitter_deg: 5.0, ..RepeatOptions::default() };
    let b = placements(&f, &s, &r, &j, 1, 0);
    assert!(b.iter().all(|p| p.angles.y.abs() <= 5.0 + 1e-9) && b.iter().any(|p| p.angles.y.abs() > 1e-3));
    assert!(b.iter().all(|p| p.skin.is_none()));
}

#[test]
fn meta_round_trips() {
    let m = RepeatMeta {
        ranges: [AxisRange::new(-2, 3), AxisRange::new(0, 1), AxisRange::default()],
        options: RepeatOptions {
            gap: -2.5,
            skins: SkinMode::Random,
            flip: true,
            jitter_deg: 3.0,
            keep_keyvalues: false,
            merge: true,
            seed: 99,
            keep_level: true,
        },
    };
    assert_eq!(RepeatMeta::decode(&m.encode()), Some(m));
    assert_eq!(RepeatMeta::decode("garbage"), None);
    assert_eq!(AxisRange::from_count(4), AxisRange::new(0, 3));
    assert_eq!(AxisRange::from_count(-3), AxisRange::new(-2, 0));
    assert_eq!(AxisRange::from_count(0).count(), 1);
}

fn ring(x: f64, r: f64, n: usize) -> Vec<DVec3> {
    (0..n)
        .map(|i| {
            let a = i as f64 / n as f64 * std::f64::consts::TAU;
            DVec3::new(x, r * a.cos(), r * a.sin())
        })
        .collect()
}

#[test]
fn tiling_length_from_matching_end_faces() {
    // A plain pipe: both ends alike.
    let mut pipe = ring(0.0, 8.0, 8);
    pipe.extend(ring(128.0, 8.0, 8));
    assert_eq!(tiling_length(&pipe, 0), Some(128.0));
    // A pipe with a socket at its far end: the start ring appears again at 120, where the next piece goes.
    let mut socket = ring(0.0, 8.0, 8);
    socket.extend(ring(120.0, 8.0, 8));
    socket.extend(ring(120.0, 10.0, 8));
    socket.extend(ring(136.0, 10.0, 8));
    assert_eq!(tiling_length(&socket, 0), Some(120.0));
    // Unlike ends and no inner match: unknown.
    let mut odd = ring(0.0, 8.0, 8);
    odd.extend(ring(64.0, 5.0, 6));
    assert_eq!(tiling_length(&odd, 0), None);
    assert_eq!(tiling_length(&[DVec3::ZERO], 0), None);
}

#[test]
fn budget_warns_past_the_limit() {
    let b = Budget { kind: BudgetKind::Edicts, used: 2000, adding: 60, max: 2048 };
    assert!(b.exceeded() && b.after() == 2060);
    assert!(!Budget { adding: -60, ..b }.exceeded());
    let mut state = hp_app::testing::test_state();
    let stock = hp_editor::limits::LimitProfile::Stock;
    let s = budget(&state.doc, "prop_static", 10, stock);
    assert_eq!((s.kind, s.max), (BudgetKind::StaticProps, stock.max_static_props()));
    let d = budget(&state.doc, "prop_physics", 10, stock);
    assert_eq!((d.kind, d.max), (BudgetKind::Edicts, 2048));
    let _ = &mut state;
}

fn prop(state: &mut hp_app::AppState, class: &str) -> hp_editor::Id {
    state
        .doc
        .create_point_entity(
            class,
            DVec3::new(0.0, 0.0, 0.0),
            &[
                ("model".to_owned(), "models/props_c17/oil_drum001a.mdl".to_owned()),
                ("targetname".to_owned(), "drum".to_owned()),
                ("solid".to_owned(), "6".to_owned()),
            ],
        )
        .unwrap()
}

fn ranges(x: i32, y: i32) -> [AxisRange; 3] {
    [AxisRange::from_count(x), AxisRange::from_count(y), AxisRange::default()]
}

#[test]
fn a_repeat_is_one_undo_step() {
    let mut state = hp_app::testing::test_state();
    let id = prop(&mut state, "prop_static");
    let before = state.doc.scene().entities().len();
    let src = apply::find(&state.doc, &[ObjRef::Entity(id)]).expect("a lone prop repeats");
    assert!(src.uid.is_none() && src.copies.is_empty());
    let history = state.doc.history_len();
    let (p, ids) = apply::apply(&mut state, &src, ranges(4, 1), RepeatOptions::default(), UNDO_REPEAT).unwrap();
    assert_eq!(ids.len(), 3);
    assert!(close(p.steps[0].step, 32.0), "test models are 32 units wide");
    assert_eq!(state.doc.history_len().0, history.0 + 1, "one undo step");
    let copy = &state.doc.scene().entity(ids[2]).unwrap().entity;
    assert_eq!(copy.get("targetname"), Some("drum"), "keyvalues kept");
    assert!(close(copy.origin().unwrap().x, 96.0));
    let vg = state.doc.scene().visgroups().iter().find(|g| g.name.starts_with(VISGROUP_PREFIX)).map(|g| g.id).unwrap();
    assert_eq!(state.doc.visgroup_members(vg).len(), 4);
    assert!(state.doc.scene().object_group(ObjRef::Entity(id)).is_some(), "linked as a group");
    assert!(state.doc.undo());
    assert_eq!(state.doc.scene().entities().len(), before);
    assert!(apply::uid_of(&state.doc, id).is_none(), "undo removes the link too");
}

#[test]
fn reselecting_reflows_the_copies() {
    let mut state = hp_app::testing::test_state();
    let id = prop(&mut state, "prop_dynamic");
    let src = apply::find(&state.doc, &[ObjRef::Entity(id)]).unwrap();
    let (_, ids) = apply::apply(&mut state, &src, ranges(3, 2), RepeatOptions::default(), UNDO_REPEAT).unwrap();
    assert_eq!(ids.len(), 5);
    // Picking any copy finds the group again with its stored ranges.
    let again = apply::find(&state.doc, &[ObjRef::Entity(ids[3])]).unwrap();
    assert_eq!(again.id, id);
    assert_eq!(again.copies.len(), 5);
    assert_eq!(again.meta.ranges, ranges(3, 2));
    let all: Vec<ObjRef> = std::iter::once(id).chain(ids.iter().copied()).map(ObjRef::Entity).collect();
    assert_eq!(apply::find(&state.doc, &all).map(|s| s.id), Some(id));
    // Moving the source and re-flowing moves every copy; fewer pieces removes the rest.
    state.doc.translate(&[ObjRef::Entity(id)], DVec3::new(0.0, 0.0, 16.0)).unwrap();
    let again = apply::find(&state.doc, &[ObjRef::Entity(id)]).unwrap();
    let keep = RepeatOptions { keep_keyvalues: false, ..again.meta.options.clone() };
    let (_, new) = apply::apply(&mut state, &again, ranges(2, 1), keep, UNDO_REPEAT).unwrap();
    assert_eq!(new.len(), 1);
    assert!(ids.iter().all(|c| state.doc.scene().entity(*c).is_none()), "old copies are gone");
    let c = &state.doc.scene().entity(new[0]).unwrap().entity;
    assert!(close(c.origin().unwrap().z, 16.0));
    assert_eq!(c.get("targetname"), None, "keyvalues not kept");
    assert_eq!(apply::copies_of(&state.doc, &apply::uid_of(&state.doc, id).unwrap()), new);
    // Mixed selections are not repeated.
    assert!(apply::find(&state.doc, &[ObjRef::Entity(id), ObjRef::Solid(3)]).is_none());
}

#[test]
fn merging_hands_static_copies_to_combine_props() {
    let mut state = hp_app::testing::test_state();
    let id = prop(&mut state, "prop_static");
    let src = apply::find(&state.doc, &[ObjRef::Entity(id)]).unwrap();
    let opts = RepeatOptions { merge: true, ..RepeatOptions::default() };
    let (p, ids) = apply::apply(&mut state, &src, ranges(3, 1), opts, UNDO_REPEAT).unwrap();
    assert!(p.options.merge);
    let mut all = vec![id];
    all.extend(ids);
    apply::request_merge(&mut state, &all).unwrap();
    assert!(state.runtime.lab.combine_open, "the Combine props window opens on the pieces");
    assert_eq!(hp_app::actions::selected_static_props(&state).len(), 3);
    let dynamic = prop(&mut state, "prop_dynamic");
    state.doc.select(&[ObjRef::Entity(dynamic)], SelectOp::Replace);
    assert!(apply::request_merge(&mut state, &[dynamic, id]).is_err(), "only prop_static can be combined");
    let _ = Source { id, uid: None, meta: RepeatMeta::default(), copies: Vec::new() };
}

fn level_opts(on: bool) -> RepeatOptions {
    RepeatOptions { keep_level: on, ..RepeatOptions::default() }
}

fn four_along_x(f: &ModelFrame, on: bool) -> (Vec<Placement>, [AxisStep; 3]) {
    let o = level_opts(on);
    let s = steps_for(f, &o);
    let r = [AxisRange::from_count(4), AxisRange::default(), AxisRange::default()];
    (placements(f, &s, &r, &o, 1, 0), s)
}

#[test]
fn keep_level_pitch_20_keeps_every_copy_at_the_same_height() {
    let f = frame(DVec3::new(20.0, 0.0, 0.0));
    // Own axis: the copies sink along the pitched axis.
    let (own, s) = four_along_x(&f, false);
    assert!(s[0].dir.z < -0.3);
    assert!(own.iter().all(|p| p.origin.z < f.origin.z - 1.0));
    // Keep level: same Z, same angles, one horizontal footprint apart.
    let (lvl, s) = four_along_x(&f, true);
    assert_eq!(lvl.len(), 3);
    assert!(close(s[0].dir.z, 0.0) && close(s[0].dir.x, 1.0));
    let (c, sn) = (20f64.to_radians().cos(), 20f64.to_radians().sin());
    let footprint = 64.0 * c + 64.0 * sn;
    assert!(close(s[0].step, footprint), "step {} footprint {}", s[0].step, footprint);
    for (i, p) in lvl.iter().enumerate() {
        assert!(close(p.origin.z, f.origin.z), "copy {i} z {}", p.origin.z);
        assert!((p.origin.x - (f.origin.x + footprint * (i + 1) as f64)).abs() < 1e-3);
        assert_eq!(p.angles, hp_geom::clean_angles(f.angles));
    }
}

#[test]
fn keep_level_yaw_only_is_the_same_in_both_modes() {
    let f = frame(DVec3::new(0.0, 30.0, 0.0));
    let (a, sa) = four_along_x(&f, false);
    let (b, sb) = four_along_x(&f, true);
    assert_eq!(sa, sb);
    assert_eq!(a, b);
}

#[test]
fn keep_level_near_vertical_axis_keeps_its_own_axis() {
    let up = DVec3::new(0.1, 0.0, -0.995).normalize();
    assert_eq!(level_dir(up, 0), None, "horizontal length under 0.2");
    assert!(level_dir(DVec3::new(0.94, 0.0, -0.342), 0).is_some_and(|d| close(d.x, 1.0) && d.z == 0.0));
    assert_eq!(level_dir(DVec3::X, 0), None, "already level");
    // Pitched 85: the steps match the own-axis ones wherever the axis is near-vertical, and Z is never flattened.
    let f = frame(DVec3::new(85.0, 0.0, 0.0));
    let own = axis_steps(&f, 0.0);
    let lvl = steps_for(&f, &level_opts(true));
    assert_eq!(own[2], lvl[2]);
    for w in 0..2 {
        if level_dir(own[w].dir, w).is_none() {
            assert_eq!(own[w], lvl[w]);
        }
    }
}

#[test]
fn keep_level_round_trips_in_the_group_data() {
    let meta = RepeatMeta { ranges: [AxisRange::from_count(3), AxisRange::default(), AxisRange::default()], options: level_opts(true) };
    assert_eq!(RepeatMeta::decode(&meta.encode()), Some(meta.clone()));
    // Groups saved before the option decode as own axis.
    let old = "1;0,2;0,0;0,0;0;same;0;0;1;0;1";
    assert_eq!(RepeatMeta::decode(old).map(|m| m.options.keep_level), Some(false));
}