#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::atomic::{AtomicBool, Ordering};

use glam::DVec3;
use hp_geom::Aabb;

use super::*;
use crate::tests::{box_sides, vmf};
use crate::{Document, FaceRef, Owner};

const SKYBOX: &str = "TOOLS/TOOLSSKYBOX";
const CAM_Z: f64 = -12000.0;

/// A square map of 4096 units of flat ground in a sky shell, and a sky room whose ground runs to 8192.
struct Setup {
    scale: f64,
    camera: DVec3,
    /// Height of the sky ground outside the map and deep inside it (world units).
    outside: f64,
    under: f64,
    /// Sky tiles (column, row) left out.
    skip: Vec<(i32, i32)>,
    /// Tiles (column, row) of the map itself left out.
    cut: Vec<(i32, i32)>,
    /// Extra height by world position.
    bump: fn(f64, f64) -> f64,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            scale: 16.0,
            camera: DVec3::new(0.0, 0.0, CAM_Z),
            outside: -4.0,
            under: -512.0,
            skip: Vec::new(),
            cut: Vec::new(),
            bump: |_, _| 0.0,
        }
    }
}

fn block(doc: &mut Document, lo: DVec3, hi: DVec3, material: &str) -> Id {
    doc.create_solid(box_sides(lo, hi, material), Owner::World).expect("block")
}

fn shell(doc: &mut Document, lo: DVec3, hi: DVec3) {
    let v = DVec3::new;
    let t = 16.0;
    block(doc, v(lo.x - t, lo.y - t, lo.z - t), v(hi.x + t, hi.y + t, lo.z), SKYBOX);
    block(doc, v(lo.x - t, lo.y - t, hi.z), v(hi.x + t, hi.y + t, hi.z + t), SKYBOX);
    block(doc, v(lo.x - t, lo.y - t, lo.z), v(lo.x, hi.y + t, hi.z), SKYBOX);
    block(doc, v(hi.x, lo.y - t, lo.z), v(hi.x + t, hi.y + t, hi.z), SKYBOX);
    block(doc, v(lo.x, lo.y - t, lo.z), v(hi.x, lo.y, hi.z), SKYBOX);
    block(doc, v(lo.x, hi.y, lo.z), v(hi.x, hi.y + t, hi.z), SKYBOX);
}

/// A displacement tile whose surface is `f(x, y)`.
fn tile(doc: &mut Document, lo: DVec3, hi: DVec3, power: u32, material: &str, f: impl Fn(f64, f64) -> f64) -> Id {
    let id = block(doc, lo, hi, material);
    let top = FaceRef::new(id, 0);
    doc.create_displacements(&[top], power).expect("displacement");
    let mesh = doc.scene().solid(id).unwrap().disp_mesh(0).unwrap().clone();
    let mut d = (**doc.scene().solid(id).unwrap().solid.sides[0].disp.as_ref().unwrap()).clone();
    for (k, p) in mesh.base_positions.iter().enumerate() {
        d.normals[k] = DVec3::Z;
        d.distances[k] = f(p.x, p.y) - p.z;
    }
    doc.set_disp_data("shape", vec![(top, d)]).expect("shape");
    id
}

fn camera(doc: &mut Document, at: DVec3, scale: f64) -> Id {
    doc.create_point_entity(crate::sky::SKY_CAMERA, at, &[("scale".to_owned(), format!("{scale}"))]).expect("camera")
}

fn build(s: &Setup) -> Document {
    let v = DVec3::new;
    let mut doc = Document::new_empty();
    shell(&mut doc, v(-2048.0, -2048.0, -1024.0), v(2048.0, 2048.0, 4096.0));
    for x in 0..4 {
        for y in 0..4 {
            if s.cut.contains(&(x, y)) {
                continue;
            }
            let (x, y) = (f64::from(x) * 1024.0 - 2048.0, f64::from(y) * 1024.0 - 2048.0);
            tile(&mut doc, v(x, y, -64.0), v(x + 1024.0, y + 1024.0, 0.0), 3, "nature/grass", |_, _| 0.0);
        }
    }
    let k = 1.0 / s.scale;
    let c = s.camera;
    shell(&mut doc, c + v(-10240.0, -10240.0, -4096.0) * k, c + v(10240.0, 10240.0, 8192.0) * k);
    let height = |x: f64, y: f64| {
        let (wx, wy) = ((x - c.x) * s.scale, (y - c.y) * s.scale);
        // Under the map, not on its rim.
        let on = |x: f64, y: f64| {
            let c = (((x + 2048.0) / 1024.0).floor() as i32, ((y + 2048.0) / 1024.0).floor() as i32);
            (0..4).contains(&c.0) && (0..4).contains(&c.1) && !s.cut.contains(&c)
        };
        let deep = [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)].iter().all(|d| on(wx + d.0, wy + d.1));
        let z = if deep { s.under } else { s.outside };
        c.z + (z + (s.bump)(wx, wy)) * k
    };
    for i in 0..8 {
        for j in 0..8 {
            if s.skip.contains(&(i, j)) {
                continue;
            }
            let (x, y) = (f64::from(i) * 2048.0 - 8192.0, f64::from(j) * 2048.0 - 8192.0);
            let lo = c + v(x, y, -1024.0) * k;
            let hi = c + v(x + 2048.0, y + 2048.0, -512.0) * k;
            tile(&mut doc, lo, hi, 3, "nature/grass_sky", height);
        }
    }
    camera(&mut doc, c, s.scale);
    doc.clear_history();
    doc.clear_selection();
    doc
}

/// A tree of 32 x 32 x 320 world units at scale 16 (2 x 2 x 20 in the sky room), standing on its origin.
fn tree(model: &str, _: u32) -> Option<PropShape> {
    if !model.contains("tree") {
        return None;
    }
    let (r, h) = (1.0, 20.0);
    let p = |x: f64, y: f64, z: f64| DVec3::new(x * r, y * r, z * h);
    Some(PropShape {
        tris: vec![
            [p(-1.0, -1.0, 0.0), p(1.0, 1.0, 0.0), p(0.0, 0.0, 1.0)],
            [p(-1.0, 1.0, 0.0), p(1.0, -1.0, 0.0), p(0.0, 0.0, 1.0)],
        ],
    })
}

fn sky_tree(doc: &mut Document, s: &Setup, at: DVec3, model: &str) -> Id {
    let p = s.camera + at / s.scale;
    doc.create_point_entity("prop_static", p, &[("model".to_owned(), model.to_owned())]).expect("prop")
}

fn report(doc: &Document) -> (SkyScene, SkyAlignReport) {
    let opts = SkyAlignOptions::default();
    let scene = collect(doc, &opts, &[], &water_by_name).expect("scene");
    let r = analyse(&scene, &opts, &tree, &AtomicBool::new(false)).expect("report");
    (scene, r)
}

fn kinds(r: &SkyAlignReport) -> Vec<FindingKind> {
    let mut k: Vec<FindingKind> = r.findings.iter().map(|f| f.kind).collect();
    k.sort();
    k.dedup();
    k
}

fn brief(r: &SkyAlignReport) -> String {
    r.findings
        .iter()
        .map(|f| {
            format!("{} {} at {} value {:.1} {:?}\n", f.severity.name(), f.kind.name(), f.world_pos, f.value, f.objects)
        })
        .collect()
}

/// Plans and applies a fix, checks the single undo step, and gives the report after it.
fn fixed(doc: &mut Document, req: &SkyFixRequest) -> (SkyFixPlan, SkyAlignReport) {
    let (scene, r) = report(doc);
    let before = vmf(doc);
    let steps = doc.history_len().0;
    let plan = plan_fix(doc, &scene, &r, req, &tree);
    assert_eq!(vmf(doc), before, "planning changes nothing");
    assert!(!plan.is_empty(), "nothing planned: {:?}\n{}", plan.skipped, brief(&r));
    let n = doc.apply_sky_fix(&plan, "Sky fix", Some("Sky alignment")).expect("apply");
    assert_eq!(n, plan.len());
    assert_eq!(doc.history_len().0, steps + 1, "one undo step");
    let after = vmf(doc);
    assert!(doc.undo());
    assert_eq!(vmf(doc), before, "one undo restores the map");
    assert!(doc.redo());
    assert_eq!(vmf(doc), after);
    (plan, report(doc).1)
}

#[test]
fn a_good_seam_is_silent() {
    let (_, r) = report(&build(&Setup::default()));
    assert!(r.findings.is_empty(), "{}", brief(&r));
    assert!(r.samples.len() > 60, "{}", r.samples.len());
    assert!(r.samples.iter().all(|s| s.status == EdgeStatus::Ok && s.visible), "{:?}", r.samples[0]);
    for s in &r.samples {
        let far = s.world_pos.x.abs().max(s.world_pos.y.abs());
        assert!((far - 2048.0).abs() < 1.0, "on the edge: {}", s.world_pos);
        assert!(s.outward.dot(s.world_pos) > 0.0, "points out");
    }
    assert!(!r.footprint.is_empty() && r.room.is_some());
    assert_eq!((r.stats.sky_displacements, r.stats.edge_closed), (64, 0));
}

#[test]
fn a_constant_offset_is_one_finding_and_both_fixes_clear_it() {
    for kind in [SkyFixKind::OffsetGround, SkyFixKind::OffsetCamera] {
        let s = Setup { outside: 210.0, under: -300.0, ..Setup::default() };
        let mut doc = build(&s);
        sky_tree(&mut doc, &s, DVec3::new(5000.0, 0.0, 210.0), "models/tree.mdl");
        doc.clear_history();
        let (_, r) = report(&doc);
        assert_eq!(kinds(&r), [FindingKind::WrongScaleOrCamera], "{}", brief(&r));
        let f = &r.findings[0];
        assert!((f.value - 210.0).abs() < 1.0, "{}", f.value);
        assert_eq!(f.severity, FindingSeverity::High);
        let (plan, after) = fixed(&mut doc, &SkyFixRequest::new(kind));
        assert!((plan.moves[0].1.z.abs() - 210.0 / 16.0).abs() < 0.1);
        assert!(after.findings.is_empty(), "{kind:?}: {}", brief(&after));
    }
}

#[test]
fn a_missing_tile_at_the_edge_is_a_gap_and_a_hole_and_gets_filled() {
    // Column 6 starts at world x 4096: away from the map. Column 5 touches it.
    for (skip, gap) in [((6, 3), false), ((5, 3), true), ((7, 4), false)] {
        let mut doc = build(&Setup { skip: vec![skip], ..Setup::default() });
        let (_, r) = report(&doc);
        let hole = r.worst(FindingKind::HoleInSky).unwrap_or_else(|| panic!("{skip:?}: {}", brief(&r)));
        assert!(hole.extent.contains_point(hole.world_pos));
        assert!(hole.value > 2048.0 * 2048.0 * 0.6 && hole.value < 2048.0 * 2048.0 * 1.4, "{}", hole.value);
        assert_eq!(r.count(FindingKind::Gap) > 0, gap, "{skip:?}: {}", brief(&r));
        let (plan, after) = fixed(&mut doc, &SkyFixRequest::new(SkyFixKind::FillHoles));
        assert_eq!(plan.create.len(), 1);
        assert!(after.findings.is_empty(), "{skip:?}: {}", brief(&after));
        let vg = doc.visgroup_by_name("Sky alignment").expect("visgroup");
        assert_eq!(doc.visgroup_members(vg).len(), 1);
        let new = &plan.create[0].sides[0];
        assert_eq!(new.material, "nature/grass_sky");
        assert_eq!(new.disp.as_ref().unwrap().power, 3);
    }
}

#[test]
fn sunk_ground_outside_the_map_is_a_cliff_and_match_edge_raises_it() {
    // Sunk until 1000 units beyond the east edge, then a wall up to the normal height.
    let s = Setup {
        bump: |x, y| if (2047.0..3000.0).contains(&x) && y.abs() < 1500.0 { -2000.0 } else { 0.0 },
        ..Setup::default()
    };
    let mut doc = build(&s);
    let (_, r) = report(&doc);
    let cliff = r.worst(FindingKind::SkyCliff).unwrap_or_else(|| panic!("{}", brief(&r)));
    assert!(cliff.world_pos.x > 2048.0 && cliff.value > 1500.0, "{cliff:?}");
    assert!(r.count(FindingKind::StepDown) > 0, "{}", brief(&r));
    assert_eq!(r.count(FindingKind::SkyAboveWorld), 0, "sunk ground under the map is right");
    let (_, after) = fixed(&mut doc, &SkyFixRequest::new(SkyFixKind::MatchEdge));
    assert!(after.findings.is_empty(), "{}", brief(&after));
}

#[test]
fn a_local_step_up_is_matched_to_the_edge() {
    let s = Setup { bump: |x, y| if x > 1700.0 && y.abs() < 1200.0 { 150.0 } else { 0.0 }, ..Setup::default() };
    let mut doc = build(&s);
    let t = sky_tree(&mut doc, &s, DVec3::new(2600.0, 0.0, 146.0), "models/tree.mdl");
    doc.clear_history();
    let (_, r) = report(&doc);
    let f = r.worst(FindingKind::StepUp).unwrap_or_else(|| panic!("{}", brief(&r)));
    assert!((f.value - 146.0).abs() < 2.0 && f.severity == FindingSeverity::High, "{f:?}");
    let (plan, after) = fixed(&mut doc, &SkyFixRequest::new(SkyFixKind::MatchEdge));
    assert!(plan.moves.iter().any(|m| m.0 == ObjRef::Entity(t)), "the tree follows its ground");
    assert!(after.findings.is_empty(), "{}", brief(&after));
}

#[test]
fn sky_ground_above_the_map_inside_its_outline() {
    let (_, r) = report(&build(&Setup { under: 100.0, ..Setup::default() }));
    assert_eq!(kinds(&r), [FindingKind::SkyAboveWorld], "{}", brief(&r));
    assert!((r.findings[0].value - 100.0).abs() < 1.0 && r.findings[0].severity == FindingSeverity::High);
}

#[test]
fn floating_sunk_and_inside_props() {
    let s = Setup::default();
    let mut doc = build(&s);
    let m = "models/props_skybox/tree.mdl";
    let ok = sky_tree(&mut doc, &s, DVec3::new(4000.0, 0.0, -4.0), m);
    let floats = sky_tree(&mut doc, &s, DVec3::new(4000.0, 1000.0, 300.0), m);
    let sunk = sky_tree(&mut doc, &s, DVec3::new(4000.0, -1000.0, -290.0), m);
    let inside = sky_tree(&mut doc, &s, DVec3::new(500.0, 0.0, -100.0), m);
    let unread = sky_tree(&mut doc, &s, DVec3::new(-4000.0, 0.0, 300.0), "models/rock.mdl");
    let bird = sky_tree(&mut doc, &s, DVec3::new(-4000.0, 500.0, 900.0), "models/birds_tree.mdl");
    doc.clear_history();
    let (_, r) = report(&doc);
    let of = |id: Id| r.findings.iter().find(|f| f.objects == [ObjRef::Entity(id)]).map(|f| (f.kind, f.value.round()));
    assert_eq!(of(ok), None);
    assert_eq!(of(bird), None);
    assert_eq!(of(floats), Some((FindingKind::FloatingSkyProp, 304.0)));
    assert_eq!(of(sunk), Some((FindingKind::SunkSkyProp, 286.0)));
    assert_eq!(of(inside).map(|x| x.0), Some(FindingKind::SkyPropInsideMap));
    let f = r.findings.iter().find(|f| f.objects == [ObjRef::Entity(unread)]).expect("origin only");
    assert_eq!(f.notes, [FindingNote::OriginOnly]);
    assert_eq!((r.stats.sky_props, r.stats.props_without_model), (6, 1));
    // Only the chosen prop.
    let (scene, r) = report(&doc);
    let one = SkyFixRequest { only: vec![ObjRef::Entity(floats)], ..SkyFixRequest::new(SkyFixKind::DropProps) };
    assert_eq!(plan_fix(&doc, &scene, &r, &one, &tree).moves.len(), 1);
    let (plan, after) = fixed(&mut doc, &SkyFixRequest::new(SkyFixKind::DropProps));
    assert_eq!(plan.moves.len(), 2);
    assert_eq!(plan.skipped, [(Some(ObjRef::Entity(unread)), SkyFixSkip::NoModel)]);
    assert_eq!(kinds(&after), [FindingKind::FloatingSkyProp, FindingKind::SkyPropInsideMap], "{}", brief(&after));
    let (plan, after) = fixed(&mut doc, &SkyFixRequest::new(SkyFixKind::RemoveInsideProps));
    assert_eq!(plan.remove, [ObjRef::Entity(inside)]);
    assert_eq!(after.count(FindingKind::SkyPropInsideMap), 0);
}

#[test]
fn an_open_seam_between_two_sky_tiles() {
    let mut doc = build(&Setup::default());
    let id = *doc
        .scene()
        .solids()
        .iter()
        .find(|(_, n)| {
            n.has_disp() && n.bounds.center().z < -5000.0 && n.bounds.min.x > 200.0 && n.bounds.min.y > 200.0
        })
        .unwrap()
        .0;
    let f = FaceRef::new(id, 0);
    let mut d = (**doc.scene().solid(id).unwrap().solid.sides[0].disp.as_ref().unwrap()).clone();
    d.distances[4] += 6.0;
    doc.set_disp_data("open", vec![(f, d)]).unwrap();
    let (_, r) = report(&doc);
    let s = r.worst(FindingKind::UnsewnSkySeam).unwrap_or_else(|| panic!("{}", brief(&r)));
    assert!((s.value - 96.0).abs() < 1.0, "{}", s.value);
    assert_eq!(s.objects.len(), 2);
}

#[test]
fn another_scale_and_an_offset_camera() {
    let s = Setup { scale: 4.0, camera: DVec3::new(300.0, -200.0, CAM_Z), ..Setup::default() };
    let (_, r) = report(&build(&s));
    assert!(r.findings.is_empty(), "{}", brief(&r));
    assert_eq!(r.space.scale, 4.0);
    let p = DVec3::new(1.0, 2.0, 3.0);
    assert!((r.space.to_world(r.space.to_sky(p)) - p).length() < 1e-9);
}

#[test]
fn no_camera_two_cameras_and_a_turned_camera() {
    let opts = SkyAlignOptions::default();
    let mut doc = Document::new_empty();
    block(&mut doc, DVec3::ZERO, DVec3::splat(64.0), "brick/a");
    assert_eq!(collect(&doc, &opts, &[], &water_by_name).unwrap_err(), SkyAlignError::NoSkyCamera);
    let mut doc = build(&Setup::default());
    let good = crate::sky::game_sky_camera(&doc).unwrap();
    // A second one, later in the file: the game uses it. It has no room.
    let other = camera(&mut doc, DVec3::new(0.0, 0.0, 30000.0), 16.0);
    let (_, r) = report(&doc);
    assert_eq!(r.camera, other);
    assert!(r.room.is_none());
    assert_eq!(r.worst(FindingKind::OutsideRoom).unwrap().severity, FindingSeverity::High);
    let chosen = SkyAlignOptions { camera: Some(good), ..opts.clone() };
    let scene = collect(&doc, &chosen, &[], &water_by_name).unwrap();
    let r = analyse(&scene, &chosen, &tree, &AtomicBool::new(false)).unwrap();
    assert!(r.findings.is_empty(), "{}", brief(&r));
    assert_eq!(
        collect(&doc, &SkyAlignOptions { camera: Some(1), ..opts }, &[], &water_by_name).unwrap_err(),
        SkyAlignError::NotASkyCamera
    );
    // Source ignores the angles of a sky_camera: said, and the seam is still judged unturned.
    let mut doc = build(&Setup::default());
    let cam = crate::sky::game_sky_camera(&doc).unwrap();
    doc.set_entity_key(&[cam], "angles", "0 45 0").unwrap();
    let (_, r) = report(&doc);
    assert_eq!(r.findings.len(), 1, "{}", brief(&r));
    assert_eq!(r.findings[0].notes, [FindingNote::CameraAnglesIgnored]);
}

#[test]
fn a_sky_without_ground_is_one_quiet_finding() {
    let all = (0..8).flat_map(|i| (0..8).map(move |j| (i, j))).collect();
    let (_, r) = report(&build(&Setup { skip: all, ..Setup::default() }));
    assert_eq!(r.findings.len(), 1, "{}", brief(&r));
    assert_eq!((r.findings[0].kind, r.findings[0].severity), (FindingKind::Gap, FindingSeverity::Medium));
    assert!(r.findings[0].notes.contains(&FindingNote::MayBeOnPurpose));
}

#[test]
fn a_wall_at_the_edge_closes_it() {
    let mut doc = build(&Setup { skip: vec![(5, 2), (5, 3), (5, 4), (5, 5)], ..Setup::default() });
    block(&mut doc, DVec3::new(2000.0, -2048.0, 0.0), DVec3::new(2040.0, 2048.0, 1024.0), "brick/a");
    let (_, r) = report(&doc);
    assert_eq!(r.count(FindingKind::Gap), 0, "{}", brief(&r));
    assert!(r.stats.edge_closed > 20);
}

#[test]
fn a_river_goes_on_at_its_height_and_without_a_gap() {
    let s = Setup::default();
    let mut doc = build(&s);
    let v = DVec3::new;
    let water = |doc: &mut Document, lo: DVec3, hi: DVec3| {
        let mut sides = box_sides(lo, hi, "tools/toolsnodraw");
        sides[0].material = "nature/water_river".to_owned();
        doc.create_solid(sides, Owner::World).expect("water")
    };
    water(&mut doc, v(0.0, -256.0, -8.0), v(2048.0, 256.0, 40.0));
    let c = s.camera;
    let strip = water(&mut doc, c + v(2560.0, -256.0, -64.0) / 16.0, c + v(8192.0, 256.0, 100.0) / 16.0);
    doc.clear_history();
    let (_, r) = report(&doc);
    let f = r.worst(FindingKind::WaterBreak).unwrap_or_else(|| panic!("{}", brief(&r)));
    assert!((f.value - 60.0).abs() < 0.5 && f.objects == [ObjRef::Solid(strip)], "{f:?}");
    let (plan, after) = fixed(&mut doc, &SkyFixRequest::new(SkyFixKind::MatchWater));
    assert_eq!(plan.moves[0], (ObjRef::Solid(strip), DVec3::Z * (-60.0 / 16.0)));
    assert_eq!(plan.create.len(), 1, "the gap of 512 units is one sheet");
    assert_eq!(after.count(FindingKind::WaterBreak), 0, "{}", brief(&after));
}

#[test]
fn a_prop_is_never_dropped_into_a_river_or_onto_a_cliff() {
    // A sky river along x at world y 0, its bed 60 deep, and a wall of 70 degrees at y 1500.
    let s = Setup {
        bump: |_, y| if y.abs() < 300.0 { -60.0 } else { ((y - 1500.0) * 2.75).clamp(0.0, 1400.0) },
        ..Setup::default()
    };
    let mut doc = build(&s);
    let v = DVec3::new;
    let c = s.camera;
    let mut sides =
        box_sides(c + v(2060.0, -280.0, -90.0) / 16.0, c + v(8192.0, 280.0, -20.0) / 16.0, "tools/toolsnodraw");
    sides[0].material = "nature/water_river".to_owned();
    doc.create_solid(sides, Owner::World).unwrap();
    let m = "models/tree.mdl";
    let wet = sky_tree(&mut doc, &s, v(5000.0, 0.0, 400.0), m);
    let steep = sky_tree(&mut doc, &s, v(5000.0, 1800.0, 2000.0), m);
    let stands = sky_tree(&mut doc, &s, v(6000.0, 40.0, -64.0), m);
    let fine = sky_tree(&mut doc, &s, v(5000.0, -900.0, -4.0), m);
    doc.clear_history();
    let (_, r) = report(&doc);
    let of = |r: &SkyAlignReport, id: Id| r.findings.iter().find(|f| f.objects == [ObjRef::Entity(id)]).cloned();
    let f = of(&r, stands).expect("a tree in the river");
    assert_eq!(f.kind, FindingKind::MisplacedSkyProp);
    assert!(f.notes.contains(&FindingNote::InWater));
    assert!(of(&r, fine).is_none(), "{}", brief(&r));
    let (plan, after) = fixed(&mut doc, &SkyFixRequest::new(SkyFixKind::DropProps));
    assert_eq!(plan.moves.len(), 3, "{:?}", plan.skipped);
    for id in [wet, steep, stands, fine] {
        assert!(of(&after, id).is_none(), "{id}: {}", brief(&after));
    }
    let at = |id: Id| (doc.scene().entity(id).unwrap().entity.origin().unwrap() - c) * 16.0;
    assert!(at(wet).y.abs() > 280.0 && at(stands).y.abs() > 280.0, "{} {}", at(wet), at(stands));
}

#[test]
fn a_river_ends_behind_a_hill_and_a_lip_in_it_is_dug_out() {
    // The river runs east. A lip lies across it just outside the map, and a hill closes the valley at x 5500.
    let s = Setup {
        bump: |x, y| {
            let bed = if y.abs() < 500.0 && x > 2000.0 { -100.0 } else { 0.0 };
            let lip = if (2300.0..2700.0).contains(&x) && y.abs() < 500.0 { 140.0 } else { 0.0 };
            bed + lip + if x > 5500.0 { 600.0 } else { 0.0 }
        },
        ..Setup::default()
    };
    let mut doc = build(&s);
    let v = DVec3::new;
    let water = |doc: &mut Document, lo: DVec3, hi: DVec3| {
        let mut sides = box_sides(lo, hi, "tools/toolsnodraw");
        sides[0].material = "nature/water_river".to_owned();
        doc.create_solid(sides, Owner::World).expect("water")
    };
    water(&mut doc, v(0.0, -384.0, -8.0), v(2048.0, 384.0, 8.0));
    let c = s.camera;
    // 40 too low, and it goes on under the hill.
    water(&mut doc, c + v(2060.0, -384.0, -90.0) / 16.0, c + v(8000.0, 384.0, -32.0) / 16.0);
    doc.clear_history();
    let (_, r) = report(&doc);
    let lip = |r: &SkyAlignReport| r.findings.iter().any(|f| f.notes.contains(&FindingNote::GroundOverWater));
    assert!(lip(&r), "{}", brief(&r));
    let (plan, _) = fixed(&mut doc, &SkyFixRequest::new(SkyFixKind::MatchWater));
    let (scene, after) = report(&doc);
    assert!(!lip(&after), "{}", brief(&after));
    assert_eq!(after.count(FindingKind::SkyBelowHorizon), 0, "{}", brief(&after));
    assert!(!plan.tiles.is_empty());
    let hill = scene
        .sky
        .tiles
        .iter()
        .flat_map(|t| t.mesh.positions.iter().map(|p| scene.space.to_world(*p)))
        .filter(|p| p.x > 5600.0 && p.y.abs() < 400.0)
        .map(|p| p.z)
        .fold(f64::INFINITY, f64::min);
    assert!(hill > 400.0, "the hill is still closed: {hill}");
}

#[test]
fn smoothing_the_banks_does_not_close_the_river() {
    // A gorge with walls of 70 degrees, open to the end of the sky ground, and a step at the edge beside it.
    let s = Setup {
        bump: |x, y| {
            if x < 2000.0 {
                return 0.0;
            }
            let side = y.abs() - 260.0;
            if side < 0.0 { -140.0 } else { (side * 2.7 - 140.0).min(700.0) }
        },
        ..Setup::default()
    };
    let mut doc = build(&s);
    let v = DVec3::new;
    let water = |doc: &mut Document, lo: DVec3, hi: DVec3| {
        let mut sides = box_sides(lo, hi, "tools/toolsnodraw");
        sides[0].material = "nature/water_river".to_owned();
        doc.create_solid(sides, Owner::World).expect("water")
    };
    water(&mut doc, v(0.0, -256.0, -8.0), v(2048.0, 256.0, 8.0));
    let c = s.camera;
    water(&mut doc, c + v(2060.0, -512.0, -90.0) / 16.0, c + v(8000.0, 512.0, 8.0) / 16.0);
    doc.clear_history();
    let (_, after) = fixed(&mut doc, &SkyFixRequest::new(SkyFixKind::MatchEdge));
    assert_eq!(after.count(FindingKind::WaterBreak), 0, "{}", brief(&after));
    let (scene, _) = report(&doc);
    let w = work::Work::build(&scene, &SkyAlignOptions::default(), &tree, &AtomicBool::new(false)).unwrap();
    for x in 0..40 {
        assert!(w.wet(glam::DVec2::new(2100.0 + f64::from(x) * 100.0, 0.0)), "open at {x}");
    }
}

#[test]
fn a_slot_through_the_hills_shows_the_sky() {
    // A wall of hills in the east with one tile cell cut through it, down to the end of the ground.
    let hills: fn(f64, f64) -> f64 = |x, _| if x > 5000.0 { 900.0 } else { 0.0 };
    let (_, r) = report(&build(&Setup { bump: hills, ..Setup::default() }));
    assert_eq!(r.count(FindingKind::SkyBelowHorizon), 0, "{}", brief(&r));
    let slot: fn(f64, f64) -> f64 =
        |x, y| if x > 5000.0 { if (200.0..600.0).contains(&y) { -200.0 } else { 900.0 } } else { 0.0 };
    let (_, r) = report(&build(&Setup { bump: slot, ..Setup::default() }));
    let f = r.worst(FindingKind::SkyBelowHorizon).unwrap_or_else(|| panic!("{}", brief(&r)));
    assert!(f.value < 12.0 && f.world_pos.x > 3000.0, "{f:?}");
}

#[test]
fn sky_ground_never_looks_over_the_rim_and_no_prop_stands_across_it() {
    // A bump of the sky ground just inside the east edge.
    let s = Setup { bump: |x, y| if (1700.0..1900.0).contains(&x) && y.abs() < 300.0 { 540.0 } else { 0.0 }, ..Setup::default() };
    let mut doc = build(&s);
    let t = sky_tree(&mut doc, &s, DVec3::new(2040.0, 900.0, -4.0), "models/tree.mdl");
    doc.clear_history();
    let (_, r) = report(&doc);
    let rim = |r: &SkyAlignReport| r.findings.iter().any(|f| f.kind == FindingKind::SkyAboveWorld && f.notes.contains(&FindingNote::AtTheEdge));
    assert!(rim(&r), "{}", brief(&r));
    let across = r.findings.iter().find(|f| f.objects == [ObjRef::Entity(t)]).unwrap_or_else(|| panic!("{}", brief(&r)));
    assert_eq!(across.kind, FindingKind::MisplacedSkyProp);
    fixed(&mut doc, &SkyFixRequest::new(SkyFixKind::MatchEdge));
    let (_, after) = fixed(&mut doc, &SkyFixRequest::new(SkyFixKind::DropProps));
    assert!(after.findings.is_empty(), "{}", brief(&after));
}

#[test]
fn a_ridge_on_the_edge_line_is_seen_and_laid_down() {
    // The vertices on the east edge stand 40 up, the ground falls away steeply on both sides of them.
    let s = Setup {
        bump: |x, y| {
            if y.abs() > 1000.0 || x < 1900.0 {
                0.0
            } else if x < 2200.0 {
                40.0
            } else {
                -150.0
            }
        },
        ..Setup::default()
    };
    let mut doc = build(&s);
    let rim = |r: &SkyAlignReport| r.findings.iter().any(|f| f.notes.contains(&FindingNote::AtTheEdge));
    assert!(rim(&report(&doc).1));
    let (_, after) = fixed(&mut doc, &SkyFixRequest::new(SkyFixKind::MatchEdge));
    assert!(!rim(&after), "{}", brief(&after));
}

fn river_box(doc: &mut Document, lo: DVec3, hi: DVec3) -> Id {
    let mut sides = box_sides(lo, hi, "tools/toolsnodraw");
    sides[0].material = "nature/water_river".to_owned();
    doc.create_solid(sides, Owner::World).expect("water")
}

#[test]
fn a_sky_hill_does_not_stand_in_front_of_another_part_of_the_map() {
    // An L-shaped map; the notch in its south-east holds a sky hill that a player looks across.
    let cut = vec![(2, 0), (2, 1), (3, 0), (3, 1)];
    let hill: fn(f64, f64) -> f64 = |x, y| {
        let d = ((x - 900.0).powi(2) + (y + 900.0).powi(2)).sqrt();
        (420.0 - d * 0.7).max(0.0)
    };
    let mut doc = build(&Setup { cut: cut.clone(), bump: hill, ..Setup::default() });
    let (_, r) = report(&doc);
    let f = r.worst(FindingKind::SkyInFrontOfMap).unwrap_or_else(|| panic!("{}", brief(&r)));
    assert!(f.world_pos.x > 0.0 && f.world_pos.y < 0.0 && f.value > 100.0, "{f:?}");
    let (_, after) = fixed(&mut doc, &SkyFixRequest::new(SkyFixKind::MatchEdge));
    assert!(after.findings.is_empty(), "{}", brief(&after));
    // The same hill outside the outline, with no map behind it, is a hill.
    let far: fn(f64, f64) -> f64 = |x, y| {
        let d = ((x - 4200.0).powi(2) + (y - 900.0).powi(2)).sqrt();
        (420.0 - d * 0.4).max(0.0)
    };
    let (_, r) = report(&build(&Setup { cut, bump: far, ..Setup::default() }));
    assert_eq!(r.count(FindingKind::SkyInFrontOfMap), 0, "{}", brief(&r));
}

#[test]
fn lowering_a_river_keeps_its_shoreline() {
    // A river that bends, 40 too high, with sloping banks, and an edge beside it that has to be raised.
    let s = Setup {
        bump: |x, y| {
            if x < 2040.0 {
                return 0.0;
            }
            let mid = 500.0 * ((x - 2048.0) / 1500.0).sin();
            let bank = ((y - mid).abs() - 420.0) * 0.6;
            bank.clamp(-90.0, 60.0) - if y > 1000.0 && x < 3000.0 { 90.0 } else { 0.0 }
        },
        ..Setup::default()
    };
    let mut doc = build(&s);
    river_box(&mut doc, DVec3::new(0.0, -384.0, -300.0), DVec3::new(2048.0, 384.0, -60.0));
    let c = s.camera;
    river_box(&mut doc, c + DVec3::new(2048.0, -1100.0, -300.0) / 16.0, c + DVec3::new(8000.0, 1100.0, -20.0) / 16.0);
    doc.clear_history();
    let opts = SkyAlignOptions::default();
    let shore = |doc: &Document| -> Vec<bool> {
        let (scene, _) = report(doc);
        let w = work::Work::build(&scene, &opts, &tree, &AtomicBool::new(false)).unwrap();
        (0..60)
            .flat_map(|x| (0..60).map(move |y| glam::DVec2::new(2200.0 + f64::from(x) * 80.0, -1000.0 + f64::from(y) * 33.0)))
            .map(|q| w.wet(q))
            .collect()
    };
    let before = shore(&doc);
    fixed(&mut doc, &SkyFixRequest::new(SkyFixKind::MatchWater));
    let (_, r) = report(&doc);
    assert_eq!(r.count(FindingKind::WaterBreak), 0, "{}", brief(&r));
    if r.count(FindingKind::StepDown) > 0 {
        fixed(&mut doc, &SkyFixRequest::new(SkyFixKind::MatchEdge));
    }
    let after = shore(&doc);
    let moved = before.iter().zip(&after).filter(|(a, b)| a != b).count();
    assert!(before.iter().filter(|w| **w).count() > 500);
    assert!(moved * 50 < before.len(), "{moved} of {} points changed sides", before.len());
}

#[test]
fn the_maps_own_river_is_carried_on_to_its_edge_only_on_request() {
    let mut doc = build(&Setup::default());
    let last = river_box(&mut doc, DVec3::new(1024.0, -256.0, -8.0), DVec3::new(1792.0, 256.0, 8.0));
    let c = Setup::default().camera;
    river_box(&mut doc, c + DVec3::new(2048.0, -256.0, -90.0) / 16.0, c + DVec3::new(8000.0, 256.0, 8.0) / 16.0);
    doc.clear_history();
    let ends = |r: &SkyAlignReport| r.findings.iter().any(|f| f.notes.contains(&FindingNote::MapWaterEnds));
    let (_, r) = report(&doc);
    assert!(ends(&r), "{}", brief(&r));
    let (plan, after) = fixed(&mut doc, &SkyFixRequest::new(SkyFixKind::ExtendMapWater));
    assert_eq!((plan.create.len(), plan.moves.len(), plan.tiles.len()), (1, 0, 0));
    assert!(!ends(&after), "{}", brief(&after));
    let new = doc.scene().solids().iter().filter(|(id, n)| **id > last && n.bounds.center().z > -100.0).last().unwrap().1;
    assert_eq!((new.bounds.min.x, new.bounds.max.x, new.bounds.max.z), (1792.0, 2048.0, 8.0));
}

#[test]
fn a_new_tile_is_planted_like_its_neighbours() {
    let s = Setup { skip: vec![(6, 3)], ..Setup::default() };
    let mut doc = build(&s);
    for x in 0..16 {
        for y in 0..16 {
            let at = DVec3::new(2300.0 + f64::from(x) * 370.0, -5000.0 + f64::from(y) * 500.0, -4.0);
            // Not on the missing tile.
            if !((4096.0..6144.0).contains(&at.x) && (-2048.0..0.0).contains(&at.y)) {
                sky_tree(&mut doc, &s, at, "models/tree.mdl");
            }
        }
    }
    doc.clear_history();
    fixed(&mut doc, &SkyFixRequest::new(SkyFixKind::FillHoles));
    let vg = doc.visgroup_by_name("Sky alignment").unwrap();
    let tiles = doc.visgroup_members(vg);
    let req = SkyFixRequest { only: tiles.clone(), ..SkyFixRequest::new(SkyFixKind::PlantProps) };
    let (plan, after) = fixed(&mut doc, &req);
    // One tree per 370 x 500 units on 2048 x 2048.
    assert!((14..=32).contains(&plan.plant.len()), "{}", plan.plant.len());
    assert!(after.findings.is_empty(), "{}", brief(&after));
    assert_eq!(doc.visgroup_members(vg).len(), tiles.len() + plan.plant.len());
    let (scene, r) = report(&doc);
    assert!(plan_fix(&doc, &scene, &r, &req, &tree).plant.len() < plan.plant.len() / 2, "not planted twice");
}

#[test]
fn rock_painted_on_a_wall_does_not_stay_on_flat_ground() {
    // Steep faces of the sky ground are painted (255), flat ones are not; a wall stands at the east edge.
    let s = Setup {
        bump: |x, y| {
            let wall = if x > 1700.0 && x < 3600.0 && y.abs() < 1200.0 { 300.0 } else { 0.0 };
            wall + if x < -5000.0 && (y / 600.0).floor() as i64 % 2 == 0 { 900.0 } else { 0.0 }
        },
        ..Setup::default()
    };
    let mut doc = build(&s);
    let ids: Vec<Id> = doc.scene().solids().iter().filter(|(_, n)| n.has_disp() && n.bounds.center().z < -5000.0).map(|x| *x.0).collect();
    for id in &ids {
        let node = doc.scene().solid(*id).unwrap();
        let mesh = node.disp_mesh(0).unwrap().clone();
        let mut d = (**node.solid.sides[0].disp.as_ref().unwrap()).clone();
        let n = mesh.row_len;
        d.alphas = (0..n * n)
            .map(|i| {
                let near = |j: usize| (mesh.positions[i].z - mesh.positions[j].z).abs() > 8.0;
                let (r, c) = (i / n, i % n);
                let steep = (r > 0 && near(i - n)) || (r + 1 < n && near(i + n)) || (c > 0 && near(i - 1)) || (c + 1 < n && near(i + 1));
                if steep { 255.0 } else { 0.0 }
            })
            .collect();
        doc.set_disp_data("paint", vec![(FaceRef::new(*id, 0), d)]).unwrap();
    }
    doc.clear_history();
    let painted = |doc: &Document| -> f64 {
        ids.iter()
            .flat_map(|id| {
                let m = doc.scene().solid(*id).unwrap().disp_mesh(0).unwrap().clone();
                let at = |p: DVec3| (p - s.camera) * 16.0;
                m.positions
                    .iter()
                    .zip(&m.alphas)
                    .filter(|(p, _)| { let q = at(**p); q.x > 2000.0 && q.x < 2400.0 && q.y.abs() < 1000.0 })
                    .map(|(_, a)| *a)
                    .collect::<Vec<_>>()
            })
            .sum()
    };
    let before = painted(&doc);
    fixed(&mut doc, &SkyFixRequest::new(SkyFixKind::MatchEdge));
    let after = painted(&doc);
    assert!(before > 1.0 && after < before * 0.6, "{before} -> {after}");
}

#[test]
fn a_fine_tile_against_a_coarse_one_shows_its_cracks() {
    let mut doc = build(&Setup::default());
    // The same tile again with power 4 instead of 3: its extra vertices lie on the line of the coarse edge.
    let id = *doc
        .scene()
        .solids()
        .iter()
        .find(|(_, n)| {
            n.has_disp() && n.bounds.center().z < -5000.0 && n.bounds.min.x > 200.0 && n.bounds.min.y > 200.0
        })
        .unwrap()
        .0;
    let f = FaceRef::new(id, 0);
    doc.resample_displacements(&[f], 4).expect("resample");
    let (_, r) = report(&doc);
    assert!(r.findings.is_empty(), "{}", brief(&r));
    let mut d = (**doc.scene().solid(id).unwrap().solid.sides[0].disp.as_ref().unwrap()).clone();
    d.distances[5] += 0.5; // a vertex the coarse neighbour does not have, 8 world units up
    doc.set_disp_data("open", vec![(f, d)]).unwrap();
    let (_, r) = report(&doc);
    let s = r.worst(FindingKind::UnsewnSkySeam).unwrap_or_else(|| panic!("{}", brief(&r)));
    assert!((s.value - 8.0).abs() < 0.1 && s.severity == FindingSeverity::Low, "{s:?}");
}

#[test]
fn a_cluster_on_a_slope_goes_down_until_its_lowest_foot_stands() {
    // Sky hill rising east of the map: 1 in 2.
    let s = Setup { bump: |x, _| ((x - 3000.0) * 0.5).max(0.0), ..Setup::default() };
    let mut doc = build(&s);
    let wide = |m: &str, _: u32| {
        // Two trees 640 world units apart.
        let tree = |x: f64| {
            let p = |dx: f64, dy: f64, z: f64| DVec3::new(x + dx, dy, z);
            [p(-1.0, 0.0, 0.0), p(1.0, 0.0, 0.0), p(0.0, 1.0, 40.0)]
        };
        m.contains("cluster").then(|| PropShape { tris: vec![tree(-20.0), tree(20.0)] })
    };
    let id = sky_tree(&mut doc, &s, DVec3::new(5000.0, 0.0, 996.0), "models/cluster.mdl");
    doc.clear_history();
    let opts = SkyAlignOptions::default();
    let run = |doc: &Document| {
        let scene = collect(doc, &opts, &[], &water_by_name).unwrap();
        let r = analyse(&scene, &opts, &wide, &AtomicBool::new(false)).unwrap();
        (scene, r)
    };
    let (scene, r) = run(&doc);
    let f = r.worst(FindingKind::FloatingSkyProp).unwrap_or_else(|| panic!("{}", brief(&r)));
    assert!(f.objects == [ObjRef::Entity(id)] && f.value > 150.0 && f.world_pos.x < 5000.0, "{f:?}");
    let plan = plan_fix(&doc, &scene, &r, &SkyFixRequest::new(SkyFixKind::DropProps), &wide);
    doc.apply_sky_fix(&plan, "drop", None).unwrap();
    let (_, after) = run(&doc);
    assert_eq!(
        after.count(FindingKind::FloatingSkyProp) + after.count(FindingKind::SunkSkyProp),
        0,
        "{}",
        brief(&after)
    );
}

#[test]
fn placed_instances_count_and_cancel_works() {
    let mut doc = build(&Setup { skip: vec![(6, 3)], ..Setup::default() });
    // The missing tile, placed by an instance.
    let full = build(&Setup::default());
    let k = 1.0 / 16.0;
    let spot = DVec3::new(5120.0, -1024.0, 0.0) * k + DVec3::new(0.0, 0.0, CAM_Z);
    let solid = full
        .scene()
        .solids()
        .values()
        .find(|n| n.has_disp() && Aabb::new(spot, spot).expand(20.0).contains_point(n.bounds.center().with_z(CAM_Z)))
        .expect("tile")
        .solid
        .clone();
    let e = doc.create_point_entity("func_instance", spot, &[]).unwrap();
    let opts = SkyAlignOptions::default();
    let placed = PlacedInstance { entity: e, solids: vec![solid], entities: Vec::new() };
    let scene = collect(&doc, &opts, &[placed], &water_by_name).unwrap();
    let cancel = AtomicBool::new(false);
    let r = analyse(&scene, &opts, &tree, &cancel).unwrap();
    assert!(r.findings.is_empty(), "{}", brief(&r));
    cancel.store(true, Ordering::Relaxed);
    assert_eq!(analyse(&scene, &opts, &tree, &cancel).unwrap_err(), SkyAlignError::Cancelled);
}

#[test]
fn names_round_trip() {
    for k in FindingKind::ALL {
        assert_eq!(FindingKind::parse(k.name()), Some(k));
    }
    for k in SkyFixKind::ALL {
        assert_eq!(SkyFixKind::parse(k.name()), Some(k));
    }
}

/// Real maps, read only: `CSEET_SKY_MAPS=<a.vmf;b.vmf> cargo test -p hp-editor sky_align_on_vmf -- --ignored --nocapture`.
#[test]
#[ignore]
fn sky_align_on_vmf() {
    let Ok(list) = std::env::var("CSEET_SKY_MAPS") else { return };
    for path in list.split(';').filter(|p| !p.is_empty()) {
        let doc = Document::from_map(hp_vmf::load(std::path::Path::new(path)).expect("vmf"));
        let opts = SkyAlignOptions::default();
        let t = std::time::Instant::now();
        let scene = match collect(&doc, &opts, &[], &water_by_name) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("== {path}: {e}");
                continue;
            }
        };
        let copy = t.elapsed().as_millis();
        let r = match analyse(&scene, &opts, &|_, _| None, &AtomicBool::new(false)) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("== {path}: {e}");
                continue;
            }
        };
        eprintln!("== {path}\ncopy {copy} ms, analysis {} ms\n{:?}\nroom {:?}", r.stats.elapsed_ms, r.stats, r.room);
        for k in FindingKind::ALL {
            let n = r.count(k);
            if n > 0 {
                eprintln!("  {}: {n}", k.name());
                for f in r.findings.iter().filter(|f| f.kind == k).take(12) {
                    eprintln!(
                        "    {} at {:.0} value {:.0} extent {:.0} .. {:.0} objects {}",
                        f.severity.name(),
                        f.world_pos,
                        f.value,
                        f.extent.min,
                        f.extent.max,
                        f.objects.len()
                    );
                }
            }
        }
    }
}
