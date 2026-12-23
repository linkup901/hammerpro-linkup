//! CSEET: Smart ground on real meshes: synthetic ramps of 15, 30 and 45 degrees.

use glam::{DVec2, DVec3};
use hp_app::AppState;
use hp_shape::{ModelShape, TriMesh};
use serde_json::json;

use super::place_world::pin_shape;
use super::semantic_tests::ok;

/// A tree: root flare of radius `r` (2 units thick) under a trunk of radius 8, 400 tall.
fn tree(path: &str, r: f64) -> ModelShape {
    let mut m = TriMesh::convex_box(DVec3::new(-r, -r, 0.0), DVec3::new(r, r, 2.0), 0);
    m.append(&TriMesh::convex_box(DVec3::new(-8.0, -8.0, 2.0), DVec3::new(8.0, 8.0, 400.0), 0));
    ModelShape { path: path.to_owned(), render: m, ..ModelShape::default() }
}

fn small(path: &str) -> ModelShape {
    let m = TriMesh::convex_box(DVec3::new(-8.0, -8.0, 0.0), DVec3::new(8.0, 8.0, 12.0), 0);
    ModelShape { path: path.to_owned(), render: m, ..ModelShape::default() }
}

/// A ramp model, 2048 wide, sloping down toward +x by `deg` through z = 0 at x = 0.
fn ramp(path: &str, deg: f64) -> ModelShape {
    let t = deg.to_radians().tan();
    let p = |x: f64, y: f64, z: f64| DVec3::new(x, y, z);
    let (x0, x1, y0, y1) = (-1024.0, 1024.0, -1024.0, 1024.0);
    let bottom = -1024.0 * t - 64.0;
    let top = |x: f64| -x * t;
    let mut m = TriMesh::new();
    let a = [p(x0, y0, bottom), p(x1, y0, bottom), p(x1, y0, top(x1)), p(x0, y0, top(x0))];
    let b = a.map(|v| v + DVec3::new(0.0, y1 - y0, 0.0));
    m.add_polygon_facing(&a, DVec3::NEG_Y, 0);
    m.add_polygon_facing(&b, DVec3::Y, 0);
    m.add_polygon_facing(&[a[0], a[1], b[1], b[0]], DVec3::NEG_Z, 0);
    m.add_polygon_facing(&[a[3], a[2], b[2], b[3]], DVec3::new(t, 0.0, 1.0), 0);
    m.add_polygon_facing(&[a[1], a[2], b[2], b[1]], DVec3::X, 0);
    m.add_polygon_facing(&[a[0], a[3], b[3], b[0]], DVec3::NEG_X, 0);
    m.closed = true;
    ModelShape { path: path.to_owned(), render: m, ..ModelShape::default() }
}

fn prop(s: &mut AppState, model: &str, origin: [f64; 3]) -> u64 {
    let r = ok(
        s,
        "create_entity",
        json!({ "classname": "prop_static", "origin": origin, "keyvalues": { "model": model } }),
    );
    r["id"].as_u64().unwrap()
}

fn key(s: &AppState, id: u64, k: &str) -> DVec3 {
    let e = s.doc.scene().entity(id as u32).unwrap();
    let v: Vec<f64> = e.entity.get(k).unwrap_or("0 0 0").split_whitespace().filter_map(|x| x.parse().ok()).collect();
    DVec3::new(v[0], v[1], v[2])
}

/// A fresh map (no floor brush) with a ramp of `deg` degrees.
fn slope_map(deg: f64) -> (AppState, String) {
    let g = format!("models/hp_test/sg_ramp_{deg}.mdl");
    pin_shape(&g, 0, ramp(&g, deg));
    let mut s = hp_app::testing::test_state();
    s.doc = hp_editor::Document::new_empty();
    s.doc.set_path(Some(std::path::PathBuf::from(format!("smart_ground_test_{deg}.vmf"))));
    prop(&mut s, &g, [0.0, 0.0, 0.0]);
    (s, g)
}

#[test]
fn lean_on_15_30_and_45_degree_ramps() {
    let t = "models/hp_test/sg_tree50.mdl";
    pin_shape(t, 0, tree(t, 50.0));
    for (deg, lean) in [(15.0, 5.0), (30.0, 6.0), (45.0, 6.0)] {
        let (mut s, _) = slope_map(deg);
        let x = 100.0;
        let ground = -x * f64::tan(f64::to_radians(deg));
        let id = prop(&mut s, t, [x, 0.0, ground]);
        let before = s.doc.history_len();
        let dry = ok(&mut s, "smart_ground", json!({ "ids": [id], "dry_run": true }));
        assert_eq!(s.doc.history_len().0, before.0, "dry run: no step");
        assert_eq!(dry["mode"], "lean", "{dry}");
        let m = &dry["moves"][0];
        assert_eq!(m["kind"], "tall", "{dry}");
        assert!((m["base_radius"].as_f64().unwrap() - 50.0 * 2f64.sqrt()).abs() < 0.2, "{dry}");
        let r = ok(&mut s, "smart_ground", json!({ "ids": [id] }));
        assert_eq!(s.doc.history_len().0, before.0 + 1, "one undo step");
        assert_eq!(r["moves"], dry["moves"], "the dry run gives the same moves");
        // The base radius of the box flare is its corner distance; the ring of a plane measures the plane's slope.
        let rr = 50.0 * 2f64.sqrt();
        let slope = m["slope"].as_f64().unwrap();
        assert!((slope - deg).abs() < 0.3, "{deg}: {m}");
        assert!((m["lean"].as_f64().unwrap() - lean).abs() < 0.1, "{deg}: {m}");
        let want = ground - rr * (slope - m["lean"].as_f64().unwrap()).to_radians().tan() - 6.0;
        let o = key(&s, id, "origin");
        assert!((o.z - want).abs() <= 0.11, "{deg}: {o} vs {want}");
        let a = key(&s, id, "angles");
        let up = glam::DMat3::from_quat(hp_geom::angles_to_quat(a)) * DVec3::Z;
        assert!(up.x > 0.0 && (up.z.acos().to_degrees() - lean).abs() < 0.1, "{deg}: leans downhill: {a}");
        let vg = s.doc.visgroup_by_name(super::place_smart::SMART_VISGROUP).expect("visgroup");
        assert_eq!(s.doc.visgroup_members(vg), [hp_editor::ObjRef::Entity(id as u32)]);
        // Nothing of the base hangs on the downhill side.
        let tt = f64::to_radians(deg).tan();
        let hang = hp_editor::smart_ground::base_overhang(o, a, rr, 0.0, |p: DVec2| Some(-p.x * tt)).unwrap();
        assert!(hang <= 0.0, "{deg}: {hang}");
        // A second run leaves it alone (it leans now).
        let again = ok(&mut s, "smart_ground", json!({ "ids": [id] }));
        assert_eq!(again["moved"], 0, "{again}");
        assert_eq!(again["skipped"]["already_leaning"], 1, "{again}");
    }
}

#[test]
fn upright_and_flat_modes_and_small_props() {
    let t = "models/hp_test/sg_tree40.mdl";
    let c = "models/hp_test/sg_small.mdl";
    pin_shape(t, 0, tree(t, 40.0));
    pin_shape(c, 0, small(c));
    let (mut s, _) = slope_map(30.0);
    let tt = 30f64.to_radians().tan();
    let id = prop(&mut s, t, [0.0, 200.0, 0.0]);
    let small_id = prop(&mut s, c, [0.0, -200.0, 20.0]);
    let far = prop(&mut s, t, [300.0, 0.0, 200.0]);
    let r = ok(&mut s, "smart_ground", json!({ "ids": [id, small_id, far], "mode": "upright", "visgroup": false }));
    assert_eq!(r["props"], 3, "{r}");
    assert_eq!(r["skipped"]["off_surface"], 1, "{r}");
    assert_eq!(r["flat_lowered"], 1, "the small prop gets the flat drop: {r}");
    let rr = 40.0 * 2f64.sqrt();
    let o = key(&s, id, "origin");
    assert!((o.z - (-rr * tt - 6.0)).abs() <= 0.11, "{o}");
    assert_eq!(key(&s, id, "angles"), DVec3::ZERO, "upright");
    assert!(key(&s, small_id, "origin").z < 20.0 - 1.0, "dropped");
    assert!((key(&s, far, "origin").z - 200.0).abs() < 1e-9, "far from the surface: left alone");
    assert!(s.doc.visgroup_by_name(super::place_smart::SMART_VISGROUP).is_none(), "visgroup off");
    // Flat mode on a tree: the plain drop onto the highest point under its base, no lean, no sink.
    let id2 = prop(&mut s, t, [-300.0, 0.0, 400.0]);
    let r = ok(&mut s, "smart_ground", json!({ "ids": [id2], "mode": "flat" }));
    assert_eq!((r["smart"].as_u64(), r["flat_lowered"].as_u64()), (Some(0), Some(1)), "{r}");
    assert_eq!(key(&s, id2, "angles"), DVec3::ZERO);
    let err = super::semantic_tests::err(&mut s, "smart_ground", json!({ "ids": [id2], "mode": "sideways" }));
    assert!(err.contains("unknown mode"), "{err}");
}

#[test]
fn the_suggestion_is_controlled_through_mcp() {
    let mut s = hp_app::testing::test_state();
    let r = ok(&mut s, "smart_ground_prompt", json!({}));
    assert_eq!((r["open"].as_bool(), r["interval_minutes"].as_u64(), r["mode"].as_str()), (Some(false), Some(15), Some("lean")), "{r}");
    let r = ok(&mut s, "smart_ground_prompt", json!({ "ask_for_this_map": false, "check_now": true }));
    assert_eq!((r["ask_for_this_map"].as_bool(), r["check_now"].as_bool()), (Some(false), Some(true)), "{r}");
    let saved: hp_app::runtime::SmartGroundMute = s.sidecar.get();
    assert!(saved.never);
    let e = super::semantic_tests::err(&mut s, "smart_ground_prompt", json!({ "answer": "apply" }));
    assert!(e.contains("no Smart ground suggestion"), "{e}");
    s.runtime.health.smart_offer = Some(hp_app::runtime::SmartOffer { ids: vec![7], ..Default::default() });
    let r = ok(&mut s, "smart_ground_prompt", json!({ "answer": "not_now", "ask_for_this_map": true }));
    assert_eq!(r["pending_answer"], "NotNow", "{r}");
    assert_eq!(r["ask_for_this_map"], true, "{r}");
    // set_setting is applied by the app on its next frame; the keys exist and are writable.
    let all = ok(&mut s, "get_settings", json!({}));
    for k in ["smart_ground_interval", "drop_mode", "smart_ground_visgroup", "smart_tall_ratio"] {
        assert!(all.to_string().contains(k), "{k} is not in get_settings");
    }
    s.settings.placement.smart_ground_interval = 30;
    s.settings.placement.drop_mode = "upright".to_owned();
    let r = ok(&mut s, "smart_ground_prompt", json!({}));
    assert_eq!((r["interval_minutes"].as_u64(), r["mode"].as_str()), (Some(30), Some("upright")), "{r}");
}

#[test]
fn the_check_flags_props_whose_base_hangs_off_a_slope() {
    let t = "models/hp_test/sg_tree_check.mdl";
    pin_shape(t, 0, tree(t, 20.0));
    let (mut s, _) = slope_map(30.0);
    // Dropped flat: its flare rests on the uphill edge and hangs on the downhill side.
    let id = prop(&mut s, t, [0.0, 0.0, 20.0 * 30f64.to_radians().tan()]);
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let scan = |s: &AppState| super::run_map_scan(super::prepare_map_scan(s), None, &cancel).expect("scan");
    let p = scan(&s);
    let hang: Vec<_> = p.iter().filter(|p| p.code == "prop_base_overhang").collect();
    assert_eq!(hang.len(), 1, "{p:?}");
    assert_eq!(hang[0].objects, vec![hp_editor::ObjRef::Entity(id as u32)]);
    ok(&mut s, "smart_ground", json!({ "ids": [id] }));
    let p = scan(&s);
    assert!(p.iter().all(|p| p.code != "prop_base_overhang"), "seated: {p:?}");
}

/// Validation on a real map with its game content mounted from the user's settings: runs Smart ground (Lean by
/// default) on every prop of `CSEET_SG_BEFORE` (a copy from before a hand-made slope pass) and compares the
/// props whose model contains `CSEET_SG_MATCH` with the same entities in `CSEET_SG_AFTER` (the reference).
/// `CSEET_SG_BEFORE=<a.vmf> CSEET_SG_AFTER=<b.vmf> [CSEET_SG_MATCH=tree] [CSEET_SG_MODE=lean] [CSEET_SG_OUT=<csv>]
/// cargo test --release -p hammerpro smart_ground_on_vmf -- --ignored --nocapture`. Reads the VMFs only.
#[test]
#[ignore]
fn smart_ground_on_vmf() {
    let Some(before) = std::env::var_os("CSEET_SG_BEFORE") else { return };
    let after = std::env::var_os("CSEET_SG_AFTER").expect("CSEET_SG_AFTER");
    let pat = std::env::var("CSEET_SG_MATCH").unwrap_or_default().to_ascii_lowercase();
    let mode = std::env::var("CSEET_SG_MODE")
        .ok()
        .and_then(|m| hp_editor::smart_ground::SmartMode::parse(&m))
        .unwrap_or_default();
    let settings_path = std::path::PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("HammerPro/settings.toml");
    let settings = hp_app::settings::Settings::load_or_default(&settings_path);
    let profile = settings.game.active_profile().expect("a game in the settings");
    let opts = hp_fs::MountOptions { extra_game_dirs: settings.game.extra_game_dirs.clone(), ..hp_fs::MountOptions::default() };
    let fs = hp_fs::GameFs::for_game(&profile, &opts).expect("mount");
    let load = |p: &std::ffi::OsStr| {
        let text = std::fs::read_to_string(p).expect("vmf");
        hp_editor::Document::from_map(hp_vmf::parse(&text).expect("parse"))
    };
    let mut s = hp_app::testing::test_state_with_assets(hp_app::testing::MockAssets::with_fs(fs.clone()));
    s.settings.game = settings.game.clone();
    s.doc = load(&before);
    let reference = load(&after);
    let props: Vec<hp_editor::ObjRef> = s
        .doc
        .scene()
        .entities()
        .keys()
        .copied()
        .filter(|id| super::place_scan::prop_entity(&s, *id))
        .map(hp_editor::ObjRef::Entity)
        .collect();
    let t = std::time::Instant::now();
    let r = super::place_smart::smart_ground(&mut s, &props, mode, 0.5, true, None, "Smart ground").expect("smart ground");
    eprintln!(
        "{} props, {} moves ({} on slopes, {} leaned), skipped {:?}, in {} ms",
        r.checked,
        r.moves.len(),
        r.smart_moves(),
        r.leaned(),
        r.skipped,
        t.elapsed().as_millis()
    );
    let mut radii: std::collections::BTreeMap<String, (f64, f64, usize, &'static str)> = Default::default();
    for m in &r.moves {
        let e = radii.entry(m.model.clone()).or_insert((m.radius, m.height, 0, m.kind.name()));
        e.2 += 1;
    }
    for (k, (rad, h, n, kind)) in &radii {
        if pat.is_empty() || k.to_ascii_lowercase().contains(&pat) {
            eprintln!("  {k}: {kind}, base radius {rad:.1}, height {h:.0}, {n} moves");
        }
    }
    let planned: std::collections::HashMap<u32, &super::place_smart::SmartMove> = r.moves.iter().map(|m| (m.id, m)).collect();
    let mut dz = Vec::new();
    let mut dang = Vec::new();
    let mut csv = String::from("id,model,before_z,smart_z,reference_z,dz,smart_angles,reference_angles,angle_diff\n");
    let mut unmoved = 0;
    for id in props.iter().filter_map(|o| if let hp_editor::ObjRef::Entity(i) = o { Some(*i) } else { None }) {
        let Some(e) = s.doc.scene().entity(id) else { continue };
        let model = e.entity.get("model").unwrap_or_default().to_ascii_lowercase();
        if !pat.is_empty() && !model.contains(&pat) {
            continue;
        }
        let Some(re) = reference.scene().entity(id) else { continue };
        let (Some(o0), Some(o1)) = (e.entity.origin(), re.entity.origin()) else { continue };
        if (o0.truncate() - o1.truncate()).length() > 0.5 || o0.z < -5000.0 {
            continue;
        }
        let ang = |e: &hp_vmf::Entity| {
            let v: Vec<f64> = e.get("angles").unwrap_or("0 0 0").split_whitespace().filter_map(|x| x.parse().ok()).collect();
            glam::DVec3::new(v.first().copied().unwrap_or(0.0), v.get(1).copied().unwrap_or(0.0), v.get(2).copied().unwrap_or(0.0))
        };
        let a0 = ang(&e.entity);
        let a1 = ang(&re.entity);
        let (z, a) = match planned.get(&id) {
            Some(m) => (m.to.z, m.angles_to),
            None => {
                unmoved += 1;
                (o0.z, a0)
            }
        };
        let up = |a: glam::DVec3| glam::DMat3::from_quat(hp_geom::angles_to_quat(a)) * glam::DVec3::Z;
        let da = up(a).angle_between(up(a1)).to_degrees();
        let d = z - o1.z;
        dz.push(d.abs());
        dang.push(da);
        csv.push_str(&format!(
            "{id},{model},{:.1},{:.1},{:.1},{:.2},{} {} {},{} {} {},{:.2}\n",
            o0.z, z, o1.z, d, a.x, a.y, a.z, a1.x, a1.y, a1.z, da
        ));
    }
    let stats = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        let med = if v.is_empty() { 0.0 } else { v[v.len() / 2] };
        let p90 = if v.is_empty() { 0.0 } else { v[(v.len() * 9 / 10).min(v.len() - 1)] };
        (med, p90, v.last().copied().unwrap_or(0.0))
    };
    let n = dz.len();
    let within1 = dz.iter().filter(|d| **d <= 1.0).count();
    let (zm, z90, zx) = stats(&mut dz);
    let (am, a90, ax) = stats(&mut dang);
    eprintln!(
        "compared {n} props matching '{pat}' ({unmoved} not moved by Smart ground): |dz| median {zm:.2}, p90 {z90:.2}, max {zx:.2} units, {within1} within 1 unit; up-axis difference median {am:.2}, p90 {a90:.2}, max {ax:.2} degrees"
    );
    if let Some(out) = std::env::var_os("CSEET_SG_OUT") {
        std::fs::write(out, csv).expect("csv");
    }
}

/// The one "Drop to ground" command (the Settle floating objects action with a selection).
#[test]
fn drop_to_ground_on_a_selection_leans_props_and_settles_the_rest_in_one_step() {
    use hp_editor::ObjRef;
    use hp_editor::smart_ground::SmartMode;
    let t = "models/hp_test/sg_tree45.mdl";
    let c = "models/hp_test/sg_small_drop.mdl";
    pin_shape(t, 0, tree(t, 45.0));
    pin_shape(c, 0, small(c));
    let (mut s, _) = slope_map(30.0);
    s.settings.placement.set_drop_mode(SmartMode::Lean);
    let tt = 30f64.to_radians().tan();
    let tree_id = prop(&mut s, t, [100.0, 300.0, -100.0 * tt]);
    let crate_id = prop(&mut s, c, [0.0, -300.0, 30.0]);
    let r = ok(&mut s, "create_brush", json!({ "min": [-232, -32, 300], "max": [-168, 32, 316], "material": "dev/dev_measuregeneric01b" }));
    let brush = r["solid_ids"][0].as_u64().unwrap() as u32;
    let brush_z = |s: &AppState| s.doc.scene().solid(brush).unwrap().bounds.min.z;
    let objs = [ObjRef::Entity(tree_id as u32), ObjRef::Entity(crate_id as u32), ObjRef::Solid(brush)];
    let before = s.doc.history_len();
    let rep = crate::dispatch::smart_ground::drop_selection(&mut s, &objs, "Drop to ground").expect("drop");
    assert_eq!(s.doc.history_len().0, before.0 + 1, "one undo step for props and brushes");
    assert_eq!(s.doc.undo_label(), Some("Drop to ground"));
    assert_eq!((rep.props.checked, rep.props.leaned(), rep.props.flat.floating), (2, 1, 1), "{rep:?}");
    assert_eq!(rep.others.floating, 1, "the brush gets the flat settle: {rep:?}");
    assert_ne!(key(&s, tree_id, "angles"), DVec3::ZERO, "the tree leans");
    assert!(key(&s, crate_id, "origin").z < 29.0, "the small prop is dropped flat");
    assert_eq!(key(&s, crate_id, "angles"), DVec3::ZERO);
    assert!(brush_z(&s) < 299.0, "the brush came down: {}", brush_z(&s));
    let text = crate::dispatch::smart_ground::drop_text(&rep);
    assert!(!text.is_empty());
    s.doc.undo();
    assert_eq!(key(&s, tree_id, "angles"), DVec3::ZERO, "one undo restores everything");
    assert!((key(&s, crate_id, "origin").z - 30.0).abs() < 1e-9);
    assert!((brush_z(&s) - 300.0).abs() < 1e-9);
    // Flat mode: no lean, no Smart grounded visgroup.
    s.doc.redo();
    s.doc.undo();
    s.settings.placement.set_drop_mode(SmartMode::Flat);
    let rep = crate::dispatch::smart_ground::drop_selection(&mut s, &objs[..2], "Drop to ground").expect("drop");
    assert_eq!(rep.props.smart_moves(), 0, "{rep:?}");
    assert_eq!(key(&s, tree_id, "angles"), DVec3::ZERO);
    assert!(s.doc.visgroup_by_name(super::place_smart::SMART_VISGROUP).is_none());
}

#[test]
fn drop_to_ground_honours_the_grounding_tolerance_and_makes_no_empty_step() {
    use hp_editor::ObjRef;
    let c = "models/hp_test/sg_small_tol.mdl";
    pin_shape(c, 0, small(c));
    let mut s = hp_app::testing::test_state();
    s.settings.placement.set_drop_mode(hp_editor::smart_ground::SmartMode::Flat);
    let close = prop(&mut s, c, [-100.0, 0.0, 3.0]);
    let high = prop(&mut s, c, [100.0, 0.0, 10.0]);
    let objs = [ObjRef::Entity(close as u32), ObjRef::Entity(high as u32)];
    s.settings.placement.ground_tolerance = 4.0;
    let before = s.doc.history_len();
    let rep = crate::dispatch::smart_ground::drop_selection(&mut s, &objs[..1], "Drop to ground").expect("drop");
    assert_eq!(rep.moved(), 0, "3 units up, tolerance 4: {rep:?}");
    assert_eq!(s.doc.history_len(), before, "nothing moved: no undo step");
    let rep = crate::dispatch::smart_ground::drop_selection(&mut s, &objs, "Drop to ground").expect("drop");
    assert_eq!(rep.moved(), 1, "{rep:?}");
    assert!((key(&s, close, "origin").z - 3.0).abs() < 1e-9, "within the tolerance: left alone");
    assert!(key(&s, high, "origin").z.abs() < 0.011, "beyond it: on the floor");
    s.settings.placement.ground_tolerance = 0.5;
    let rep = crate::dispatch::smart_ground::drop_selection(&mut s, &objs, "Drop to ground").expect("drop");
    assert_eq!(rep.moved(), 1, "{rep:?}");
    assert!(key(&s, close, "origin").z.abs() < 0.011);
}

/// MCP: the retired `drop_to_ground` is `smart_ground` in flat mode (alias).
#[test]
fn mcp_drop_to_ground_is_smart_ground_flat() {
    let c = "models/hp_test/sg_small_alias.mdl";
    pin_shape(c, 0, small(c));
    let mut s = hp_app::testing::test_state();
    s.settings.placement.set_drop_mode(hp_editor::smart_ground::SmartMode::Lean);
    let a = prop(&mut s, c, [-100.0, 0.0, 25.0]);
    let b = prop(&mut s, c, [100.0, 0.0, 25.0]);
    let old = ok(&mut s, "drop_to_ground", json!({ "ids": [a] }));
    let new = ok(&mut s, "smart_ground", json!({ "ids": [b], "mode": "flat", "visgroup": false }));
    assert_eq!(old["renamed_to"], "smart_ground", "{old}");
    assert_eq!(old["mode"], "flat", "whatever the Drop to ground mode of the settings: {old}");
    for k in ["mode", "props", "moved", "smart", "leaned", "flat_lowered", "flat_lifted", "visgroup", "dry_run"] {
        assert_eq!(old[k], new[k], "{k}: {old} vs {new}");
    }
    assert_eq!((old["lowered"].as_u64(), old["lifted"].as_u64()), (Some(1), Some(0)), "the old keys stay: {old}");
    assert!((key(&s, a, "origin").z - key(&s, b, "origin").z).abs() < 1e-9);
    assert!(s.doc.visgroup_by_name(super::place_smart::SMART_VISGROUP).is_none());
    // The action id is an alias too.
    assert_eq!(hp_app::Action::from_id("drop_to_ground"), Some(hp_app::Action::SettleFloating));
}