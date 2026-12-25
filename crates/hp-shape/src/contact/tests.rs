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
