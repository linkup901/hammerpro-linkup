use glam::DVec3;
use hp_vmf::{Connection, Entity, Map, Solid};

use super::{box_sides, cube, vmf};
use crate::{Document, FaceRef, ObjRef, Owner, Problem, ProblemContext, Severity};

fn find<'a>(problems: &'a [Problem], code: &str) -> Option<&'a Problem> {
    problems.iter().find(|p| p.code == code)
}

#[test]
fn empty_map() {
    let doc = Document::new_empty();
    let p = doc.check_problems(None);
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].code, "empty_map");
}

#[test]
fn detects_and_fixes() {
    let mut doc = Document::new_empty();
    let room = doc
        .create_solid(box_sides(DVec3::splat(-512.0), DVec3::splat(512.0), "DEV/DEV_MEASUREGENERIC01"), Owner::World)
        .expect("room");
    let trig = doc
        .create_solid(box_sides(DVec3::ZERO, DVec3::splat(32.0), "TOOLS/TOOLSTRIGGER"), Owner::World)
        .expect("trigger");
    let relay = doc.create_point_entity("logic_relay", DVec3::ZERO, &[]).expect("relay");
    doc.add_connection(&[relay], &Connection::parse("OnTrigger", "nobody,Kill,,0,-1")).expect("output");
    doc.add_connection(&[relay], &Connection::parse("OnTrigger", "!self,Kill,,0,-1")).expect("output");
    let lost = doc.create_point_entity("info_target", DVec3::new(2000.0, 0.0, 0.0), &[]).expect("outside");
    let far = doc.create_point_entity("info_target", DVec3::new(20000.0, 0.0, 0.0), &[]).expect("far");
    let weird = doc.create_point_entity("weird_class", DVec3::ZERO, &[]).expect("weird");
    let empty_door = doc.create_point_entity("func_door", DVec3::ZERO, &[]).expect("door");
    let mut s = doc.scene().solid(room).expect("room").solid.clone();
    s.sides[0].uaxis.axis = DVec3::Z;
    s.sides[0].vaxis.axis = DVec3::Z;
    doc.update_solid(room, s);

    let class_exists = |c: &str| c != "weird_class";
    let problems = doc.check_problems(Some(&class_exists));
    assert!(problems.windows(2).all(|w| w[0].severity >= w[1].severity));
    let p = find(&problems, "missing_output_target").expect("output");
    assert_eq!(p.objects, vec![ObjRef::Entity(relay)]);
    assert!(p.message.contains("nobody"));
    assert_eq!(find(&problems, "unknown_class").expect("class").objects, vec![ObjRef::Entity(weird)]);
    assert_eq!(find(&problems, "brush_entity_without_solids").expect("door").objects, vec![ObjRef::Entity(empty_door)]);
    assert_eq!(find(&problems, "tool_texture_on_world").expect("tool").objects, vec![ObjRef::Solid(trig)]);
    assert_eq!(find(&problems, "entity_outside_map").expect("outside").objects, vec![ObjRef::Entity(lost)]);
    assert_eq!(find(&problems, "entity_out_of_bounds").expect("bounds").objects, vec![ObjRef::Entity(far)]);
    assert!(find(&problems, "no_player_spawn").is_some());
    assert_eq!(find(&problems, "invalid_texture_axes").expect("axes").faces, vec![FaceRef::new(room, 0)]);
    assert_eq!(find(&problems, "brush_entity_without_solids").map(|p| p.severity), Some(Severity::Error));

    let before = vmf(&doc);
    let fixable: Vec<Problem> = problems.iter().filter(|p| p.fixable).cloned().collect();
    let n = doc.fix_problems(&fixable).expect("fix");
    assert_eq!(n, fixable.len());
    assert_eq!(doc.undo_label(), Some("Fix problems"));
    let after = doc.check_problems(Some(&class_exists));
    for code in ["missing_output_target", "brush_entity_without_solids", "invalid_texture_axes"] {
        assert!(find(&after, code).is_none(), "{code} still reported");
    }
    assert_eq!(doc.scene().entity(relay).expect("relay").entity.connections.len(), 1);
    assert!(doc.undo());
    assert_eq!(vmf(&doc), before, "fixes are one undo step");
    let unfixable = find(&problems, "no_player_spawn").expect("spawn").clone();
    assert!(!doc.fix_problem(&unfixable).expect("no fix"));
    let mut bogus = unfixable;
    bogus.fixable = true;
    bogus.code = "bogus";
    assert!(doc.fix_problem(&bogus).is_err());
    let never_brush = |_: &str| Some(false);
    let ctx = ProblemContext { class_exists: None, is_brush_class: Some(&never_brush) };
    assert!(find(&doc.check_problems_with(&ctx), "brush_entity_without_solids").is_none());
}

#[test]
fn structural_problems() {
    let mut map = Map::new_empty();
    let mut bad = Solid { id: 2, sides: cube(DVec3::ZERO, 16.0), ..Solid::default() };
    bad.sides.truncate(3);
    let mut wedge = Solid { id: 3, sides: cube(DVec3::new(100.0, 0.0, 0.0), 16.0), ..Solid::default() };
    let mut ids = 100u32;
    let w = hp_geom::make_primitive(
        &hp_geom::PrimitiveParams {
            kind: hp_geom::Primitive::Wedge,
            bounds: hp_geom::Aabb::new(DVec3::new(100.0, 0.0, 0.0), DVec3::new(164.0, 64.0, 64.0)),
            ..hp_geom::PrimitiveParams::default()
        },
        &mut || {
            ids += 1;
            ids
        },
    )
    .expect("wedge");
    wedge.sides = w.into_iter().next().expect("one solid");
    let geom = hp_geom::build_solid(&wedge.sides);
    let tri = geom.faces.iter().find(|f| f.vertices.len() == 3).expect("triangle").side_index;
    wedge.sides[tri].disp = Some(Box::new(hp_vmf::DispInfo::new_flat(2, DVec3::ZERO, DVec3::Z)));
    let mut good = Solid { id: 4, sides: cube(DVec3::new(0.0, 100.0, 0.0), 16.0), ..Solid::default() };
    good.editor.group_id = Some(777);
    good.editor.visgroup_ids = vec![55];
    map.world.solids = vec![bad, wedge, good];
    let mut e = Entity { id: 4, classname: "info_player_start".into(), ..Entity::default() };
    e.set("origin", "0 100 8");
    map.entities = vec![e];
    let mut doc = Document::from_map(map);
    let problems = doc.check_problems(None);
    assert_eq!(find(&problems, "invalid_solid").expect("invalid").objects, vec![ObjRef::Solid(2)]);
    assert_eq!(find(&problems, "disp_not_quad").expect("disp").faces, vec![FaceRef::new(3, tri)]);
    assert!(find(&problems, "duplicate_object_id").is_some());
    assert!(find(&problems, "duplicate_side_id").is_some());
    assert_eq!(find(&problems, "missing_group").expect("group").objects, vec![ObjRef::Solid(4)]);
    assert_eq!(find(&problems, "missing_visgroup").expect("visgroup").objects, vec![ObjRef::Solid(4)]);
    assert!(find(&problems, "no_player_spawn").is_none());
    let fixable: Vec<Problem> = problems.iter().filter(|p| p.fixable).cloned().collect();
    doc.fix_problems(&fixable).expect("fix");
    let after = doc.check_problems(None);
    for code in [
        "invalid_solid",
        "disp_not_quad",
        "duplicate_object_id",
        "duplicate_side_id",
        "missing_group",
        "missing_visgroup",
    ] {
        assert!(find(&after, code).is_none(), "{code} still reported: {after:?}");
    }
    assert_eq!(doc.scene().entities().len(), 1);
    assert_ne!(doc.scene().entities().keys().next().copied(), Some(4));
}

struct InstanceNames(Vec<String>);

impl crate::limits::checks::CheckKnowledge for InstanceNames {
    fn extra_target_names(&self) -> &[String] {
        &self.0
    }
}

#[test]
fn outputs_aimed_at_instance_contents_are_not_missing() {
    use crate::limits::checks::{CheckOptions, NoKnowledge, check_snapshot};
    use crate::limits::snapshot::MapSnapshot;

    let mut doc = Document::new_empty();
    doc.create_solid(box_sides(DVec3::splat(-512.0), DVec3::splat(512.0), "DEV/DEV_MEASUREGENERIC01"), Owner::World)
        .expect("room");
    let relay = doc.create_point_entity("logic_relay", DVec3::ZERO, &[("parentname".into(), "Room-Lift".into())]);
    let relay = relay.expect("relay");
    for target in ["room-door", "ROOM-LIGHT*", "nobody"] {
        let c = Connection::parse("OnTrigger", &format!("{target},Open,,0,-1"));
        doc.add_connection(&[relay], &c).expect("output");
    }
    let snap = MapSnapshot::capture(&doc);
    let opts = CheckOptions::default();
    let plain = check_snapshot(&snap, &NoKnowledge, &opts);
    let p = find(&plain, "missing_output_target").expect("missing");
    assert_eq!(p.args, vec!["nobody".to_owned(), "room-door".to_owned(), "room-light*".to_owned()]);
    assert!(find(&plain, "missing_target").is_some(), "parentname of an instance entity");
    let names = InstanceNames(vec!["room-door".into(), "room-lift".into(), "room-light_1".into()]);
    let known = check_snapshot(&snap, &names, &opts);
    let p = find(&known, "missing_output_target").expect("missing").clone();
    assert_eq!(p.args, vec!["nobody".to_owned()]);
    assert!(p.message.contains("nobody") && !p.message.contains("room-door"));
    assert!(find(&known, "missing_target").is_none());
    assert!(doc.fix_problem(&p).expect("fix"));
    let targets: Vec<String> =
        doc.scene().entity(relay).expect("relay").entity.connections.iter().map(|c| c.target.clone()).collect();
    assert_eq!(targets, vec!["room-door".to_owned(), "ROOM-LIGHT*".to_owned()]);
    let mut bare = p;
    bare.args.clear();
    assert!(doc.fix_problem(&bare).expect("fix"));
    assert!(doc.scene().entity(relay).expect("relay").entity.connections.is_empty());
}

#[test]
fn a_displacement_power_the_game_cannot_build_is_reported_and_fixed() {
    let mut doc = Document::new_empty();
    let id = doc.create_solid(cube(DVec3::ZERO, 64.0), Owner::World).expect("solid");
    doc.create_displacements(&[FaceRef::new(id, 0)], 2).expect("displacement");
    assert!(find(&doc.check_problems(None), "disp_not_quad").is_none());
    doc.edit_solid(id, |s| {
        if let Some(d) = s.sides[0].disp.as_deref_mut() {
            d.power = 7;
        }
    })
    .expect("edit");
    let problems = doc.check_problems(None);
    let p = find(&problems, "disp_not_quad").expect("reported").clone();
    assert_eq!(p.faces, vec![FaceRef::new(id, 0)]);
    assert!(doc.fix_problem(&p).expect("fix"));
    assert!(!doc.scene().solid(id).expect("solid").has_disp(), "the broken displacement is removed: the brush is back");
}

#[test]
fn a_dispinfo_the_editor_cannot_read_is_reported_and_removed() {
    let mut map = Map::default();
    map.world.solids = vec![Solid { id: 2, sides: cube(DVec3::ZERO, 64.0), ..Solid::default() }];
    map.world.solids[0].sides[0].extra_blocks.push(hp_kv::Block::new("dispinfo"));
    let mut doc = Document::from_map(map);
    let p = find(&doc.check_problems(None), "disp_not_quad").expect("reported").clone();
    assert_eq!(p.faces, vec![FaceRef::new(2, 0)]);
    assert!(doc.fix_problem(&p).expect("fix"));
    assert!(doc.scene().solid(2).expect("solid").solid.sides[0].extra_blocks.is_empty());
}

#[test]
fn integrity_checks_and_fixes() {
    let mut doc = Document::new_empty();
    // A 3 x 3 field of displacements with one material and one texture alignment.
    let mut tops = Vec::new();
    for i in 0..3 {
        for j in 0..3 {
            let min = DVec3::new(f64::from(i) * 1024.0, f64::from(j) * 1024.0, -64.0);
            let id = doc
                .create_solid(box_sides(min, min + DVec3::new(1024.0, 1024.0, 64.0), "NATURE/GRASS"), Owner::World)
                .expect("ground");
            tops.push(FaceRef::new(id, 0));
        }
    }
    assert_eq!(doc.create_displacements(&tops, 2).expect("disp"), 9);
    // A solid with an extra plane that builds no face.
    let mut sides = box_sides(DVec3::new(0.0, 0.0, 512.0), DVec3::new(64.0, 64.0, 576.0), "DEV/DEV_MEASUREGENERIC01");
    let mut extra = sides[0].clone();
    for p in &mut extra.plane {
        p.z += 100.0;
    }
    sides.push(extra);
    let loose = doc.create_solid(sides, Owner::World).expect("loose");
    // Two entities parented to each other, and one parented to a shared name.
    let kv = |k: &str, v: &str| (k.to_owned(), v.to_owned());
    let a = doc
        .create_point_entity("info_target", DVec3::ZERO, &[kv("targetname", "a"), kv("parentname", "b")])
        .expect("a");
    let b = doc
        .create_point_entity("info_target", DVec3::ZERO, &[kv("targetname", "b"), kv("parentname", "a")])
        .expect("b");
    doc.create_point_entity("info_target", DVec3::ZERO, &[kv("targetname", "twin")]).expect("t1");
    doc.create_point_entity("info_target", DVec3::ZERO, &[kv("targetname", "twin")]).expect("t2");
    let child = doc.create_point_entity("info_target", DVec3::ZERO, &[kv("parentname", "twin")]).expect("child");
    // One displacement whose start position is off its corners.
    let mut s = doc.scene().solid(tops[0].solid).expect("s").solid.clone();
    s.sides[0].disp.as_mut().expect("disp").start_position += DVec3::new(300.0, 0.0, 0.0);
    doc.update_solid(tops[0].solid, s);

    let p = doc.check_problems(None);
    let tiling = find(&p, "terrain_tiling").expect("tiling");
    assert_eq!(tiling.severity, Severity::Info);
    assert_eq!(tiling.faces.len(), 9);
    assert!(tiling.manual_fix_only());
    assert_eq!(find(&p, "solid_unused_plane").expect("plane").faces, vec![FaceRef::new(loose, 6)]);
    let cycle = find(&p, "parent_cycle").expect("cycle");
    assert_eq!(cycle.objects.len(), 2);
    assert!(cycle.objects.contains(&ObjRef::Entity(a)) && cycle.objects.contains(&ObjRef::Entity(b)));
    assert_eq!(find(&p, "parent_ambiguous").expect("ambiguous").objects, vec![ObjRef::Entity(child)]);
    assert_eq!(find(&p, "disp_start_mismatch").expect("start").faces, vec![tops[0]]);
    assert!(find(&p, "disp_info_mismatch").is_none());

    let chosen: Vec<Problem> = p
        .iter()
        .filter(|x| matches!(x.code, "solid_unused_plane" | "parent_cycle" | "disp_start_mismatch" | "terrain_tiling"))
        .cloned()
        .collect();
    assert_eq!(doc.fix_problems(&chosen).expect("fix"), 4);
    let after = doc.check_problems(None);
    for code in ["solid_unused_plane", "parent_cycle", "disp_start_mismatch", "terrain_tiling"] {
        assert!(find(&after, code).is_none(), "{code} still reported");
    }
    assert_eq!(doc.scene().solid(loose).expect("loose").solid.sides.len(), 6);
    assert!(doc.undo());
    assert!(find(&doc.check_problems(None), "terrain_tiling").is_some());
}
/// CSEET real-map runner for the integrity checks: `CSEET_INTEG_VMF=<copy.vmf> cargo test --release -p hp-editor
/// integrity_on_vmf -- --ignored --nocapture`. Reads the VMF only, prints one line per check, then runs Repair ids
/// in memory and prints what it did (nothing is written).
#[test]
#[ignore]
fn integrity_on_vmf() {
    let Some(path) = std::env::var_os("CSEET_INTEG_VMF") else { return };
    let text = std::fs::read_to_string(&path).expect("vmf");
    let mut doc = Document::from_map(hp_vmf::parse(&text).expect("parse"));
    let t = std::time::Instant::now();
    let p = doc.check_problems(None);
    println!("checks took {:.0} ms, {} problems", t.elapsed().as_secs_f64() * 1e3, p.len());
    for code in [
        "renumbered_ids",
        "duplicate_object_id",
        "duplicate_side_id",
        "invalid_solid",
        "solid_unused_plane",
        "disp_not_quad",
        "disp_info_mismatch",
        "disp_start_mismatch",
        "missing_output_target",
        "missing_target",
        "parent_cycle",
        "parent_ambiguous",
        "overlay_missing_faces",
        "terrain_tiling",
    ] {
        let found: Vec<&Problem> = p.iter().filter(|x| x.code == code).collect();
        let objects: usize = found.iter().map(|x| x.objects.len()).sum();
        let faces: usize = found.iter().map(|x| x.faces.len()).sum();
        println!("CHECK {code}: problems={} objects={objects} faces={faces}", found.len());
        for x in
            found.iter().filter(|x| matches!(x.code, "terrain_tiling" | "parent_cycle" | "parent_ambiguous")).take(6)
        {
            println!("    {}", x.message);
        }
    }
    let r = doc.repair_ids().expect("repair");
    let after = doc.check_problems(None);
    println!(
        "REPAIR sides={} objects={} references={} left_dup_side={} left_dup_obj={}",
        r.sides,
        r.objects,
        r.references,
        after.iter().any(|x| x.code == "duplicate_side_id"),
        after.iter().any(|x| x.code == "duplicate_object_id"),
    );
}
