use std::sync::Arc;

use glam::{DMat4, DQuat, DVec3};
use hp_geom::Aabb;

use super::*;
use crate::mesh::TriMesh;

const I: DMat4 = DMat4::IDENTITY;

fn v(x: f64, y: f64, z: f64) -> DVec3 {
    DVec3::new(x, y, z)
}

fn brush(id: u32, m: TriMesh) -> Receiver {
    Receiver::new(ReceiverId::Solid(id), ReceiverKind::Brush, String::new(), Piece::Mesh(Arc::new(m)))
}

fn block(id: u32, a: DVec3, b: DVec3) -> Receiver {
    brush(id, TriMesh::convex_box(a, b, 3))
}

fn scene(moving: TriMesh, receivers: Vec<Receiver>) -> ContactScene {
    let all = Aabb { min: DVec3::splat(-4096.0), max: DVec3::splat(4096.0) };
    ContactScene::new(MovingShape::from_mesh(moving), receivers, all, 32.0, ContactLevels::default())
}

fn crate_at(z: f64) -> TriMesh {
    TriMesh::convex_box(v(-16.0, -16.0, z), v(16.0, 16.0, z + 32.0), 0)
}

fn floor() -> Receiver {
    block(1, v(-256.0, -256.0, -16.0), v(256.0, 256.0, 0.0))
}

/// A bumpy grid of triangles facing up.
fn hills(f: impl Fn(f64, f64) -> f64) -> TriMesh {
    let mut m = TriMesh::new();
    let n = 32u32;
    for y in 0..=n {
        for x in 0..=n {
            let (px, py) = (f64::from(x) * 16.0 - 256.0, f64::from(y) * 16.0 - 256.0);
            m.add_vertex(v(px, py, f(px, py)));
        }
    }
    for y in 0..n {
        for x in 0..n {
            let a = y * (n + 1) + x;
            m.add_tri_facing([a, a + 1, a + n + 2], DVec3::Z, 7);
            m.add_tri_facing([a, a + n + 2, a + n + 1], DVec3::Z, 7);
        }
    }
    m
}

fn terrain(f: impl Fn(f64, f64) -> f64) -> Receiver {
    Receiver::new(ReceiverId::Solid(9), ReceiverKind::Displacement, String::new(), Piece::Mesh(Arc::new(hills(f))))
}

#[test]
fn the_table_of_the_spec_gives_its_words() {
    let l = ContactLevels::default();
    let want = [
        (8.0, ContactStatus::Separated),
        (1.25, ContactStatus::Approaching),
        (0.125, ContactStatus::AlmostTouching),
        (0.0, ContactStatus::Contact),
        (-0.25, ContactStatus::Penetrating),
        (-4.0, ContactStatus::Intersecting),
    ];
    for (d, s) in want {
        assert_eq!(l.status(d), s, "{d}");
    }
}

#[test]
fn a_crate_over_a_floor_has_a_signed_exact_distance() {
    for z in [8.0, 1.25, 0.125, 0.004, 0.0, -0.004, -0.25, -4.0] {
        let s = scene(crate_at(z), vec![floor()]);
        let r = s.probe(&I);
        let c = r.nearest().unwrap_or_else(|| panic!("no contact at {z}"));
        assert!((c.distance - z).abs() < 1e-3, "{z}: {}", c.distance);
        assert!(c.normal.distance(DVec3::Z) < 1e-6, "{z}: {}", c.normal);
        assert_eq!(c.id, ReceiverId::Solid(1));
        // Moving by the distance along the normal ends in exact contact.
        let after = s.probe(&DMat4::from_translation(c.normal * -c.distance));
        assert!(after.nearest().is_some_and(|c| c.distance.abs() < 1e-6), "{z}: {after:?}");
    }
}

#[test]
fn a_crate_out_of_reach_reports_nothing_and_a_swallowed_one_is_contained() {
    assert!(scene(crate_at(40.0), vec![floor()]).probe(&I).contacts.is_empty());
    let big = block(1, DVec3::splat(-200.0), DVec3::splat(200.0));
    let r = scene(crate_at(100.0), vec![big]).probe(&I);
    let c = r.nearest().expect("inside");
    assert!(c.contained);
    assert!((c.distance + 100.0).abs() < 1e-6, "{}", c.distance);
}

#[test]
fn a_turned_beam_in_a_slope_is_measured_along_the_slope_normal() {
    let tilt = DQuat::from_rotation_x(0.4);
    let slab = TriMesh::convex_box(v(-200.0, -200.0, -20.0), v(200.0, 200.0, 0.0), 1).transformed(&DMat4::from_quat(tilt));
    let n = tilt * DVec3::Z;
    let turn = DQuat::from_rotation_y(0.7) * DQuat::from_rotation_z(0.3);
    let beam = TriMesh::convex_box(v(-4.0, -4.0, 0.0), v(4.0, 4.0, 96.0), 0).transformed(&DMat4::from_quat(turn));
    let low = beam.verts.iter().map(|p| p.dot(n)).fold(f64::MAX, f64::min);
    for d in [3.0, 0.5, -0.5, -3.0] {
        let s = scene(beam.translated(n * (d - low)), vec![brush(1, slab.clone())]);
        let c = *s.probe(&I).nearest().expect("near");
        assert!((c.distance - d).abs() < 1e-6, "{d}: {}", c.distance);
        assert!(c.normal.distance(n) < 1e-6, "{d}");
    }
}

#[test]
fn one_leg_on_the_floor_is_not_the_whole_table() {
    let mut table = TriMesh::convex_box(v(-20.0, -20.0, 30.0), v(20.0, 20.0, 32.0), 0);
    for (x, y, z) in [(-20.0, -20.0, 0.0), (18.0, -20.0, 1.0), (-20.0, 18.0, 1.0), (18.0, 18.0, 1.0)] {
        table.append(&TriMesh::convex_box(v(x, y, z), v(x + 2.0, y + 2.0, 30.0), 0));
    }
    let s = scene(table, vec![floor()]);
    let a = s.contact_area(&I, 0);
    assert!((a.area - 4.0).abs() < 1e-3, "{}", a.area);
    let whole = scene(crate_at(0.0), vec![floor()]).contact_area(&I, 0);
    assert!((whole.area - 1024.0).abs() < 1e-3, "{}", whole.area);
    assert!(whole.points.is_empty(), "{:?}", whole.points);
}

#[test]
fn terrain_gives_the_gap_and_the_depth() {
    let bumps = |x: f64, y: f64| (x * 0.03).sin() * 6.0 + (y * 0.05).cos() * 4.0;
    let s = scene(crate_at(40.0), vec![terrain(bumps)]);
    let hit = s.cast(&I, DVec3::NEG_Z, 200.0).expect("lands");
    let down = DMat4::from_translation(DVec3::NEG_Z * hit.t);
    let c = *s.probe(&down).nearest().expect("touches");
    assert!(c.distance.abs() < 1e-6, "{}", c.distance);
    let sunk = DMat4::from_translation(DVec3::NEG_Z * (hit.t + 2.0));
    let c = *s.probe(&sunk).nearest().expect("sunk");
    assert!(c.distance < -1.5 && c.distance > -2.0 - 1e-6, "{}", c.distance);
    let out = s.probe(&(DMat4::from_translation(c.normal * -c.distance) * sunk));
    assert!(out.nearest().is_none_or(|c| c.distance.abs() < 1e-3), "{out:?}");
    let part = s.buried(&sunk, 0);
    assert!(!part.triangles.is_empty() && !part.outline.is_empty() && !part.approximate);
    for t in &part.triangles {
        for p in t {
            assert!(p.z <= 11.0, "{p}");
        }
    }
}

#[test]
fn the_buried_part_is_cut_at_the_surface() {
    let s = scene(crate_at(-4.0), vec![floor()]);
    let part = s.buried(&I, 0);
    let mut m = TriMesh::new();
    for t in &part.triangles {
        m.add_polygon(t, 0);
    }
    let b = m.bounds();
    assert_eq!((b.min.z, b.max.z), (-4.0, 0.0));
    // The bottom and four strips, 4 high.
    assert!((m.area() - (1024.0 + 4.0 * 32.0 * 4.0)).abs() < 1e-6, "{}", m.area());
    let line: f64 = part.outline.iter().map(|s| s[0].distance(s[1])).sum();
    assert!((line - 128.0).abs() < 1e-6, "{line}");
}

#[test]
fn a_model_like_mesh_is_cut_like_a_brush() {
    // The same block as a model: no planes, only triangles.
    let m = TriMesh::convex_box(v(-256.0, -256.0, -16.0), v(256.0, 256.0, 0.0), 3);
    let r = Receiver::new(ReceiverId::Entity(5), ReceiverKind::Model, String::new(), Piece::Mesh(Arc::new(m)));
    let s = scene(crate_at(-4.0), vec![r]);
    let c = *s.probe(&I).nearest().expect("overlap");
    assert!((c.distance + 4.0).abs() < 1e-3, "{}", c.distance);
    let mut cutm = TriMesh::new();
    for t in &s.buried(&I, 0).triangles {
        cutm.add_polygon(t, 0);
    }
    assert!((cutm.area() - 1536.0).abs() < 1e-3, "{}", cutm.area());
}

#[test]
fn a_frame_slides_to_the_wall_over_floor_seams() {
    let mut rs: Vec<Receiver> =
        (0..8).map(|i| block(10 + i, v(-256.0 + 64.0 * f64::from(i), -64.0, -16.0), v(-192.0 + 64.0 * f64::from(i), 64.0, 0.0))).collect();
    rs.push(block(50, v(200.0, -64.0, 0.0), v(216.0, 64.0, 128.0)));
    let s = scene(crate_at(0.0), rs);
    let hit = s.cast(&I, DVec3::X, 500.0).expect("wall");
    assert_eq!(hit.id, ReceiverId::Solid(50));
    assert!((hit.t - 184.0).abs() < 1e-9, "{}", hit.t);
    // Against the wall it can still slide along it, but not into it.
    let at = DMat4::from_translation(DVec3::X * 184.0);
    assert!(s.cast(&at, DVec3::Y, 20.0).is_none());
    assert_eq!(s.cast(&at, DVec3::X, 20.0).map(|h| h.t), Some(0.0));
    let r = s.probe(&at);
    assert!(r.of(ReceiverId::Solid(50)).is_some_and(|c| c.distance.abs() < 1e-9 && c.normal.distance(DVec3::NEG_X) < 1e-9));
}

#[test]
fn points_alone_can_be_the_contact() {
    let all = Aabb { min: DVec3::splat(-4096.0), max: DVec3::splat(4096.0) };
    let m = MovingShape::from_points(&[v(0.0, 0.0, 2.0), v(8.0, 0.0, 3.0)]);
    let s = ContactScene::new(m, vec![floor()], all, 32.0, ContactLevels::default());
    let c = *s.probe(&I).nearest().expect("near");
    assert!((c.distance - 2.0).abs() < 1e-4, "{}", c.distance);
    assert!(s.nearest_surface(v(0.0, 0.0, 5.0), 32.0).is_some_and(|p| (p.distance - 5.0).abs() < 1e-9));
    assert!(s.ray(v(0.0, 0.0, 5.0), DVec3::NEG_Z, 32.0).is_some_and(|p| p.point == DVec3::ZERO && p.normal == DVec3::Z));
}

fn chair(leg: [f64; 4]) -> TriMesh {
    let mut m = TriMesh::convex_box(v(-10.0, -10.0, 18.0), v(10.0, 10.0, 20.0), 0);
    for (k, (x, y)) in [(8.0, 8.0), (8.0, -10.0), (-10.0, 8.0), (-10.0, -10.0)].into_iter().enumerate() {
        m.append(&TriMesh::convex_box(v(x, y, leg[k]), v(x + 2.0, y + 2.0, 18.0), 0));
    }
    m
}

const FEET: &[&str] = &["front_left", "front_right", "rear_left", "rear_right"];

#[test]
fn a_chair_reports_every_leg_and_can_be_settled_balanced_and_conformed() {
    let bumps = |x: f64, y: f64| x * 0.12 + (y * 0.11).sin() * 0.8 + (x * 0.2).cos() * 0.5;
    let s = scene(chair([0.0; 4]).translated(v(0.0, 0.0, 12.0)), vec![terrain(bumps)]);
    let feet = s.feet(DVec3::NEG_Z, DVec3::X);
    assert_eq!(feet.len(), 4, "{feet:?}");
    let names: Vec<&str> = s.supports(&I, &feet, DVec3::NEG_Z, 64.0).iter().map(SupportPoint::name).collect();
    assert_eq!(names, FEET);
    let gaps = |m: &DMat4| -> Vec<f64> {
        s.supports(m, &feet, DVec3::NEG_Z, 64.0).iter().map(|p| p.distance.expect("ground")).collect()
    };
    let flat = s.settle(&I, DVec3::NEG_Z, 200.0).expect("settled");
    let g = gaps(&flat);
    assert!(g.iter().all(|x| *x > -1e-6) && g.iter().any(|x| *x > 1.0), "{g:?}");
    assert!(s.probe(&flat).nearest().is_some_and(|c| c.distance.abs() < 1e-6));
    let level = s.balance(&I, &feet, DVec3::NEG_Z, 200.0, 30.0).expect("balanced");
    let b = gaps(&level);
    let max = |g: &[f64]| g.iter().copied().fold(0.0, f64::max);
    assert!(max(&b) < max(&g) * 0.2, "{b:?} from {g:?}");
    assert!(b.iter().filter(|x| x.abs() < 0.01).count() >= 3 && b.iter().all(|x| *x > -0.01), "{b:?}");
    assert!(s.probe(&level).nearest().is_some_and(|c| c.distance.abs() < 0.01));
    let laid = s.conform(&I, &feet, DVec3::NEG_Z, 200.0).expect("conformed");
    assert!(tilt_degrees(&I, &laid) > 3.0 && max(&gaps(&laid)) < 1.0, "{:?}", gaps(&laid));
}

#[test]
fn a_book_on_a_sloped_desk_gets_the_best_seat() {
    let q = DQuat::from_rotation_y(-0.25);
    let desk = TriMesh::convex_box(v(-40.0, -40.0, -2.0), v(40.0, 40.0, 0.0), 1).transformed(&DMat4::from_quat(q));
    let book = TriMesh::convex_box(v(-4.0, -3.0, 6.0), v(4.0, 3.0, 7.5), 0);
    let s = scene(book, vec![brush(1, desk), floor_at(-30.0)]);
    let feet = s.feet(DVec3::NEG_Z, DVec3::X);
    assert_eq!(feet.len(), 4);
    let (m, how) = s.best_seat(&I, &feet, DVec3::NEG_Z, 100.0, 45.0).expect("seat");
    assert_ne!(how, "settle");
    let p = s.supports(&m, &feet, DVec3::NEG_Z, 64.0);
    assert!(p.iter().all(|x| x.distance.is_some_and(|d| d.abs() < 1e-3)), "{p:?}");
    let a = s.contact_area(&m, 0);
    assert!((a.area - 48.0).abs() < 0.1, "{}", a.area);
    // On a level top nothing is turned.
    let t = scene(TriMesh::convex_box(v(-4.0, -3.0, 6.0), v(4.0, 3.0, 7.5), 0), vec![floor()]);
    let (m, how) = t.best_seat(&I, &t.feet(DVec3::NEG_Z, DVec3::X), DVec3::NEG_Z, 100.0, 45.0).expect("seat");
    assert_eq!(how, "settle");
    assert_eq!(m, DMat4::from_translation(v(0.0, 0.0, -6.0)));
}

fn floor_at(z: f64) -> Receiver {
    block(2, v(-256.0, -256.0, z - 16.0), v(256.0, 256.0, z))
}

#[test]
fn contact_offset_embed_and_clear() {
    let wall = block(4, v(40.0, -200.0, -200.0), v(56.0, 200.0, 200.0));
    let s = scene(crate_at(3.0), vec![floor(), wall]);
    let at = |m: DMat4| m.w_axis.truncate();
    assert_eq!(at(s.make_contact(&I, None, 100.0).expect("floor")), v(0.0, 0.0, -3.0));
    assert_eq!(at(s.make_contact(&I, Some(DVec3::X), 100.0).expect("wall")), v(24.0, 0.0, 0.0));
    assert_eq!(at(s.set_distance(&I, None, 0.5, 100.0).expect("offset")), v(0.0, 0.0, -2.5));
    assert_eq!(at(s.set_distance(&I, None, -2.0, 100.0).expect("embed")), v(0.0, 0.0, -5.0));
    assert_eq!(s.remove_intersection(&I, &[]), Err(MoveIssue::NothingOverlaps));
    // In the corner of floor and wall it leaves both.
    let deep = DMat4::from_translation(v(26.0, 0.0, -7.0));
    let out = s.remove_intersection(&deep, &[]).expect("clear");
    assert!((at(out) - v(24.0, 0.0, -3.0)).length() < 1e-6, "{}", at(out));
    // An accepted overlap stays.
    let out = s.remove_intersection(&deep, &[ReceiverId::Solid(1)]).expect("clear");
    assert!((at(out) - v(24.0, 0.0, -7.0)).length() < 1e-6, "{}", at(out));
}

#[test]
fn aligning_keeps_the_turn_around_the_normal() {
    let q = DQuat::from_rotation_y(0.3);
    let slab = TriMesh::convex_box(v(-300.0, -300.0, -20.0), v(300.0, 300.0, 0.0), 1).transformed(&DMat4::from_quat(q));
    let s = scene(crate_at(12.0), vec![brush(1, slab)]);
    let sides = [DVec3::X, DVec3::NEG_X, DVec3::Y, DVec3::NEG_Y, DVec3::Z, DVec3::NEG_Z];
    let m = s.align_to_surface(&I, &sides, v(0.0, 0.0, 28.0), None, 200.0).expect("aligned");
    let r = glam::DMat3::from_mat4(m);
    assert!((r * DVec3::Z).distance(q * DVec3::Z) < 1e-9);
    assert!((r * DVec3::Y).distance(DVec3::Y) < 1e-9);
    assert!((s.contact_area(&m, 0).area - 1024.0).abs() < 0.5);
}

#[test]
fn the_quick_probe_agrees_with_the_full_one() {
    let bumps = |x: f64, y: f64| (x * 0.03).sin() * 6.0 + (y * 0.05).cos() * 4.0;
    let mut rs = vec![terrain(bumps)];
    for i in 0..40 {
        let a = f64::from(i) * 0.7;
        let c = v(a.cos() * (22.0 + f64::from(i)), a.sin() * (22.0 + f64::from(i)), 12.0);
        rs.push(block(100 + i, c - DVec3::splat(3.0), c + DVec3::splat(3.0)));
    }
    let s = scene(crate_at(9.0), rs);
    for k in 0..12 {
        let m = DMat4::from_translation(v(f64::from(k) * 1.5, f64::from(k) * -0.8, f64::from(k) * 0.3 - 1.0));
        let (full, quick) = (s.probe(&m), s.probe_near(&m, 3));
        let deep = |r: &ContactReport| r.contacts.iter().filter(|c| c.distance < -0.01).copied().collect::<Vec<_>>();
        assert_eq!(deep(&full), deep(&quick), "{k}");
        let gaps = |r: &ContactReport| r.contacts.iter().filter(|c| c.distance >= -0.01).take(3).map(|c| (c.receiver, c.distance)).collect::<Vec<_>>();
        assert_eq!(gaps(&full), gaps(&quick), "{k}");
        assert!(quick.contacts.len() <= full.contacts.len());
    }
}

#[test]
fn a_book_that_sticks_out_over_the_table_edge_stays_on_the_table() {
    let table = block(1, v(-40.0, -40.0, 28.0), v(40.0, 40.0, 30.0));
    let book = TriMesh::convex_box(v(35.0, -3.0, 30.4), v(43.0, 3.0, 32.0), 0);
    let s = scene(book, vec![table, floor()]);
    let feet = s.feet(DVec3::NEG_Z, DVec3::X);
    let (m, how) = s.best_seat(&I, &feet, DVec3::NEG_Z, 100.0, 45.0).expect("seat");
    assert_eq!(how, "settle");
    assert!((m.w_axis.z + 0.4).abs() < 1e-9, "{}", m.w_axis);
}

#[test]
fn a_hair_of_gap_within_the_tolerance_is_closed_too() {
    let s = scene(crate_at(0.008), vec![floor()]);
    let m = s.settle(&I, DVec3::NEG_Z, 10.0).expect("settled");
    assert!((m.w_axis.z + 0.008).abs() < 1e-9);
}

#[test]
fn a_lamp_half_on_a_record_player_says_so_and_knows_a_better_place() {
    // A cabinet top with a player on it, 2 higher; the lamp stands across its edge.
    let top = block(1, v(-60.0, -20.0, 0.0), v(60.0, 20.0, 30.0));
    let player = block(2, v(-60.0, -20.0, 30.0), v(0.0, 20.0, 32.0));
    let lamp = |x: f64| TriMesh::convex_box(v(x - 4.0, -4.0, 32.0), v(x + 4.0, 4.0, 40.0), 0);
    let s = scene(lamp(-1.0), vec![top.clone(), player.clone()]);
    let feet = s.feet(DVec3::NEG_Z, DVec3::X);
    let r = s.rest(&I, &feet, DVec3::NEG_Z);
    assert!(r.stable && !r.whole_base && r.feet_carried == 2, "{r:?}");
    let m = s.flat_spot(&I, &feet, DVec3::NEG_Z, 12.0).expect("a place beside it");
    assert!((m.w_axis.truncate() - v(-3.0, 0.0, 0.0)).length() < 0.51, "{}", m.w_axis);
    assert!(s.rest(&m, &feet, DVec3::NEG_Z).whole_base);
    // Mostly over the edge it would tip.
    let s = scene(lamp(3.0), vec![top, player]);
    assert!(!s.rest(&I, &s.feet(DVec3::NEG_Z, DVec3::X), DVec3::NEG_Z).stable);
}

#[test]
fn only_true_gaps_are_listed() {
    let s = scene(crate_at(0.2), vec![floor()]);
    let at = |z: f64| s.gaps(&DMat4::from_translation(v(0.0, 0.0, z)), 0.25, |_| true);
    let g = at(0.0);
    assert!(g.len() == 1 && (g[0].1 - 0.2).abs() < 1e-9 && g[0].3.z > 0.999, "{g:?}");
    assert!(at(-0.2).is_empty() && at(-1.0).is_empty() && at(0.1).is_empty());
}

#[test]
fn the_quick_overlap_test_agrees_with_the_probe() {
    let id = ReceiverId::Solid(1);
    let wave = terrain(|x, y| (x * 0.05).sin() * 6.0 + (y * 0.07).cos() * 4.0);
    let s = scene(crate_at(0.0), vec![wave]);
    let base = s.probe(&I).contacts[0].distance;
    for k in -60..60 {
        let m = DMat4::from_translation(v(f64::from(k) * 0.7, 0.0, -base + f64::from(k) * 0.5));
        let d = s.probe(&m).contacts.first().map_or(1.0, |c| c.distance);
        if (d + 0.01).abs() > 0.01 {
            assert_eq!(s.overlaps(&m, &[]).is_some(), d < -0.01, "{k}: {d}");
        }
    }
    let s = scene(crate_at(0.0), vec![floor()]);
    let at = |z: f64| s.overlaps(&DMat4::from_translation(v(0.0, 0.0, z)), &[]);
    assert_eq!((at(0.0), at(-0.005), at(-0.5)), (None, None, Some(ReceiverKind::Brush)));
    let big = block(9, v(-500.0, -500.0, -500.0), v(500.0, 500.0, 500.0));
    assert!(scene(crate_at(0.0), vec![big]).overlaps(&I, &[]).is_some(), "swallowed");
    assert_eq!(s.overlaps(&DMat4::from_translation(v(0.0, 0.0, -0.5)), &[id, s.receivers()[0].id]), None);
}

#[test]
fn embedding_over_a_corner_reaches_the_depth_asked() {
    // A thin plate that meets the slanted corner of a post first.
    let post = TriMesh::convex_box(v(-10.0, -10.0, 0.0), v(10.0, 10.0, 40.0), 0)
        .transformed(&DMat4::from_rotation_z(0.9));
    let plate = TriMesh::convex_box(v(20.0, -1.0, 10.0), v(22.0, 1.0, 12.0), 0);
    let s = scene(plate, vec![Receiver::new(ReceiverId::Entity(1), ReceiverKind::Model, "post".into(), Piece::Mesh(std::sync::Arc::new(post)))]);
    let m = s.set_distance(&I, None, -0.25, 100.0).expect("embedded");
    let d = s.probe(&m).contacts[0].distance;
    assert!((d + 0.25).abs() < 1e-5, "{d}");
    let m = s.set_distance(&I, None, 0.5, 100.0).expect("offset");
    let d = s.probe(&m).contacts[0].distance;
    assert!((d - 0.5).abs() < 1e-5, "{d}");
}

#[test]
fn a_lamp_with_a_felt_disc_is_lifted_onto_the_disc() {
    // The disc under the base looks out by 0.02; with the base exactly in the surface it cuts nothing.
    let mut lamp = TriMesh::convex_box(v(-5.0, -5.0, 29.82), v(5.0, 5.0, 40.0), 0);
    lamp.append(&TriMesh::convex_box(v(-4.0, -4.0, 29.8), v(4.0, 4.0, 29.82), 0));
    let desk = TriMesh::convex_box(v(-40.0, -40.0, 0.0), v(40.0, 40.0, 30.0), 0);
    let desk = Receiver::new(ReceiverId::Entity(1), ReceiverKind::Model, "desk".into(), Piece::Mesh(std::sync::Arc::new(desk)));
    let m = scene(lamp, vec![desk]).settle(&I, DVec3::NEG_Z, 10.0).expect("settled");
    assert!((m.w_axis.z - 0.2).abs() < 1e-9, "{}", m.w_axis.z);
}
