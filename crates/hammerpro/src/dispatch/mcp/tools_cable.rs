//! Combine cables: one compiled tube model per cable along a spline (floor or air), through MCP.

use glam::DVec3;
use hp_app::AppState;
use hp_app::runtime::CombineRequest;
use hp_editor::Id;
use hp_mcp::protocol::ToolResult;
use hp_tools_create::spline::apply as sapply;
use hp_tools_create::spline::build::Plan;
use hp_tools_create::spline::cable_compile::{self as ccomp, CableBuild};
use hp_tools_create::spline::model::{CableStyle, MAX_POINTS, Mode};
use hp_tools_create::spline::{SplineMeta, SplinePoint, store};
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{ApplyFn, Args, Outcome, R, Worker, undo_label, v3};

const SURFACES: [&str; 2] = ["floor", "air"];

domain! { "cables";
    create_cable: Edit, "Create a Combine cable",
        "Create a Combine cable: a thick tube compiled into one prop_static model, placed at the mean of the \
        points in the visgroup \"Combine cables\". The cable is an editable spline (edit_cable, the Spline tool \
        in cable mode, style combine); editing it rebuilds the model. surface floor: points are socket, socket \
        exit, two or more floor points, exit, socket; the floor run gets a gentle sideways wave (floor_wave) and \
        socket drops, hugs the floor height (floor_z, default: the surface under the floor points) and is lifted \
        over earlier floor cables of the same floor (lift_crossings). surface air: straight runs between the \
        points with rounded corners and sag on level runs. The default material is a generated dark rubber \
        packed with the model. compile (default true) runs the model compiler (the same path as combine_props) \
        and exports under models/ of the game folder or the Combine props export folder. dry_run returns the \
        routed path and the triangle count and changes nothing.",
        {
            "points": { "type": "array", "minItems": 2, "maxItems": MAX_POINTS, "items": { "description": "[x, y, z]" }, "description": "Guide points in order (a floor cable needs at least 6)." },
            "surface": choice("floor (default) or air.", &SURFACES),
            "radius": number("Tube radius (default 4).", 0.5, 2048.0),
            "segments": integer("Sides of the tube (default 8).", 3, 32),
            "floor_z": number("Floor height of a floor cable (default: the surface under the floor points).", -65536.0, 65536.0),
            "floor_auto": boolean("true: the floor height is picked from the surface under the floor points again."),
            "floor_wave": number("Sideways wave of the floor run (default 14).", 0.0, 64.0),
            "sag": number("Sag of level air runs (default 10).", 0.0, 512.0),
            "lift_crossings": boolean("Lift a floor cable over earlier cables of the same floor (default true)."),
            "material": string("Material (default: the generated dark rubber hammerpro/cables/rubber)."),
            "model": string("Model path under models/ (default hammerpro/cables/<map>_cable_<id>)."),
            "compile": boolean("Compile the model now (default true)."),
            "dry_run": boolean("Only return the path and triangle count (default false)."),
        }, ["points"];
    edit_cable: Edit, "Edit a Combine cable",
        "Change a Combine cable (found from its spline anchor, its prop or any object of the spline; default the \
        selection) and rebuild its model in one undo step: new points and any create_cable option. dry_run \
        returns the new path and triangle count and changes nothing.",
        {
            "id": integer("The cable's spline anchor or prop (default: the selection).", 1, i64::from(u32::MAX)),
            "points": { "type": "array", "minItems": 2, "maxItems": MAX_POINTS, "items": { "description": "[x, y, z]" }, "description": "Replace every point." },
            "surface": choice("floor or air.", &SURFACES),
            "radius": number("Tube radius.", 0.5, 2048.0),
            "segments": integer("Sides of the tube.", 3, 32),
            "floor_z": number("Floor height of a floor cable.", -65536.0, 65536.0),
            "floor_auto": boolean("true: the floor height is picked from the surface under the floor points."),
            "floor_wave": number("Sideways wave of the floor run.", 0.0, 64.0),
            "sag": number("Sag of level air runs.", 0.0, 512.0),
            "lift_crossings": boolean("Lift over earlier floor cables."),
            "material": string("Material."),
            "model": string("Model path under models/."),
            "compile": boolean("Compile the model now (default true)."),
            "dry_run": boolean("Only return the path and triangle count (default false)."),
        }, [];
    rebuild_cable: Edit, "Rebuild Combine cables",
        "Re-route and recompile Combine cables: one (id) or every cable of the map (all: true, in creation \
        order, so lifts over earlier floor cables follow their latest shape). One undo step for the props; the \
        models are compiled one after the other. dry_run lists paths and triangle counts only.",
        {
            "id": integer("The cable's spline anchor or prop (default: the selection).", 1, i64::from(u32::MAX)),
            "all": boolean("Every Combine cable of the map."),
            "compile": boolean("Compile the models (default true)."),
            "dry_run": boolean("Only return the paths and triangle counts (default false)."),
        }, [];
    import_cables: Edit, "Import Combine cables",
        "Read a cable routes file (a JSON list of {name, surface floor or other, guides [[x,y,z],...], radius, \
        floor_z, floor_wave, sag}) into editable Combine cable splines, one per route, in order (floor cables \
        are lifted over the earlier ones). Models are named <folder>/<route name>. One undo step. dry_run \
        returns the routes with their triangle counts and changes nothing.",
        {
            "path": string("Absolute path of the routes JSON file."),
            "routes": { "type": "array", "description": "The routes inline instead of path." },
            "folder": string("Model folder under models/ (default hammerpro/cables)."),
            "compile": boolean("Compile the models (default true)."),
            "dry_run": boolean("Only return the routes and triangle counts (default false)."),
        }, [];
}

fn r3(x: f64) -> f64 {
    let r = (x * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

fn points_of(v: &Value) -> R<Vec<SplinePoint>> {
    let list = v.as_array().ok_or("points must be a list of [x, y, z]")?;
    if list.len() < 2 || list.len() > MAX_POINTS {
        return Err(format!("give 2 to {MAX_POINTS} points"));
    }
    list.iter()
        .enumerate()
        .map(|(i, p)| {
            let a = p.as_array().filter(|a| a.len() == 3).ok_or_else(|| format!("point {} is not [x, y, z]", i + 1))?;
            let c: Vec<f64> = a.iter().filter_map(Value::as_f64).filter(|x| x.is_finite()).collect();
            if c.len() != 3 {
                return Err(format!("point {} is not [x, y, z]", i + 1));
            }
            Ok(SplinePoint::new(DVec3::new(c[0], c[1], c[2])))
        })
        .collect()
}

fn apply_options(a: &Args<'_>, m: &mut SplineMeta) -> R<()> {
    m.mode = Mode::Cable;
    m.cable = CableStyle::Combine;
    if let Some(v) = a.get("points") {
        m.points = points_of(v)?;
    }
    if let Some(s) = a.opt_enum("surface", &SURFACES)? {
        m.set_option("cable_surface", &s)?;
    }
    if let Some(x) = a.opt_f64("radius", 0.5, 2048.0)? {
        m.radius = x;
    }
    if let Some(n) = a.opt_u64("segments", 3, 32)? {
        m.sides = n as u32;
    }
    if let Some(z) = a.opt_f64("floor_z", -65536.0, 65536.0)? {
        m.floor_z = Some(z);
    }
    if a.opt_bool("floor_auto")? == Some(true) {
        m.floor_z = None;
    }
    if let Some(x) = a.opt_f64("floor_wave", 0.0, 64.0)? {
        m.floor_wave = x;
    }
    if let Some(x) = a.opt_f64("sag", 0.0, 512.0)? {
        m.sag = x;
    }
    if let Some(b) = a.opt_bool("lift_crossings")? {
        m.lift_crossings = b;
    }
    if let Some(s) = a.opt_str("material", 128)? {
        m.set_option("cable_material", s)?;
    }
    if let Some(s) = a.opt_str("model", 128)? {
        m.set_option("cable_model", s)?;
    }
    Ok(())
}

fn find_cable(state: &AppState, a: &Args<'_>) -> R<Id> {
    let anchor = match a.opt_u64("id", 1, u64::from(u32::MAX))? {
        Some(id) => {
            let id = id as u32;
            let scene = state.doc.scene();
            let obj = if scene.entity(id).is_some() {
                hp_editor::ObjRef::Entity(id)
            } else if scene.solid(id).is_some() {
                hp_editor::ObjRef::Solid(id)
            } else {
                return Err(format!("no object {id}"));
            };
            store::anchor_of(&state.doc, obj).ok_or_else(|| format!("object {id} is not part of a cable"))?
        }
        None => store::selected_anchor(&state.doc).ok_or("select a cable or give its id")?,
    };
    let entry = store::read(&state.doc, anchor).ok_or("the spline data is damaged")?;
    if !is_cable(&entry.meta) {
        return Err(format!("spline {anchor} is not a Combine cable (mode cable, style combine)"));
    }
    Ok(anchor)
}

fn is_cable(m: &SplineMeta) -> bool {
    m.mode == Mode::Cable && m.cable == CableStyle::Combine
}

fn plan_json(state: &AppState, anchor: Option<Id>, plan: &Plan, m: &SplineMeta) -> Value {
    let Some(c) = &plan.cable else { return json!({}) };
    let uid = anchor.and_then(|a| store::anchor_uid(&state.doc, a)).unwrap_or_else(|| store::next_uid(&state.doc));
    json!({
        "model": format!("models/{}.mdl", ccomp::model_name(&state.doc, m, &uid)),
        "origin": v3(c.origin),
        "triangles": c.mesh.len(),
        "path_points": c.path.len(),
        "length": r3(plan.length),
        "surface": c.surface.name(),
        "floor_z": c.floor_z.map(r3),
        "notes": plan.notes,
        "path": c.path.iter().map(|p| v3(*p)).collect::<Vec<_>>(),
    })
}

fn dry(state: &mut AppState, anchor: Option<Id>, m: &SplineMeta) -> R<Value> {
    let exclude = sapply::excluded_solids(&state.doc, anchor);
    let plan = sapply::plan_for_anchor(&state.doc, anchor, m, Default::default(), &exclude).map_err(|e| e.to_string())?;
    Ok(plan_json(state, anchor, &plan, m))
}

/// Regenerates splines (None: a new one) inside one undo step; returns the cable builds.
fn generate(state: &mut AppState, tool: &str, items: Vec<(Option<Id>, SplineMeta)>) -> R<Vec<(CableBuild, Value)>> {
    if super::tools::busy(state) {
        return Err("Hammer Pro is in the middle of another edit (a drag in a view?); try again".to_owned());
    }
    state.doc.begin(undo_label(tool));
    let mut out = Vec::with_capacity(items.len());
    for (anchor, m) in items {
        let done = match sapply::generate_with(state, anchor, &m, Default::default()) {
            Ok(d) => d,
            Err(e) => {
                state.doc.cancel();
                return Err(e.to_string());
            }
        };
        let Some(build) = done.cable else {
            state.doc.cancel();
            return Err("the spline made no cable".to_owned());
        };
        let info = json!({
            "anchor": done.applied.anchor,
            "prop": build.prop,
            "model": build.model_path(),
            "origin": v3(build.origin),
            "triangles": build.tris.len(),
            "notes": done.plan.notes,
        });
        out.push((build, info));
    }
    state.doc.commit();
    Ok(out)
}

/// Compiles the cable models one after the other on a worker, through the Combine props build.
fn finish(state: &mut AppState, tool: &'static str, built: Vec<(CableBuild, Value)>, compile: bool) -> R<Outcome> {
    let infos: Vec<Value> = built.iter().map(|(_, v)| v.clone()).collect();
    let mut body = json!({ "cables": infos, "count": built.len() });
    if !compile || built.is_empty() {
        body["compiled"] = json!(false);
        return Ok(ToolResult::json(body).into());
    }
    let skip = |body: &mut Value, why: &str| {
        body["compiled"] = json!(false);
        body["compile_skipped"] = json!(why);
    };
    if hp_compile::sandbox::is_sandboxed() {
        skip(&mut body, "automated runs do not compile models");
        return Ok(ToolResult::json(body).into());
    }
    let Some(fs) = state.assets.fs().cloned() else {
        skip(&mut body, "the game content is not loaded (set the game folder in Settings > Game)");
        return Ok(ToolResult::json(body).into());
    };
    let exe = match hp_app::model_compiler::resolve(&state.settings) {
        Ok(e) => e,
        Err(e) => {
            skip(&mut body, &e);
            return Ok(ToolResult::json(body).into());
        }
    };
    let args = state.settings.compile.model_compiler_args.clone();
    let requests: Vec<Box<CombineRequest>> = built.iter().map(|(b, _)| Box::new(ccomp::request(state, b))).collect();
    Ok(Worker::spawn_then(tool, move || {
        let mut results = Vec::new();
        let mut done = Vec::new();
        for request in requests {
            let model = request.creation.model.clone();
            let (lines, r) = crate::dispatch::combine::build_blocking(&fs, request, &exe, &args);
            match r {
                Ok((request, prepared)) => {
                    results.push(json!({ "model": format!("models/{model}.mdl"), "ok": true,
                        "exported_to": prepared.game_dir.display().to_string() }));
                    done.push((lines, request, prepared));
                }
                Err((_, e)) => {
                    let tail: Vec<String> = lines.iter().rev().take(20).rev().map(|(_, l)| l.clone()).collect();
                    results.push(json!({ "model": format!("models/{model}.mdl"), "ok": false, "error": e, "log": tail }));
                }
            }
        }
        let failed = results.iter().filter(|r| r["ok"] == false).count();
        let apply: ApplyFn = Box::new(move |state: &mut AppState| {
            for (lines, request, prepared) in &done {
                for (s, line) in lines {
                    state.console.push(*s, line.clone());
                }
                let _ = crate::dispatch::combine::apply(state, request, prepared);
            }
            body["compiled"] = json!(failed == 0);
            body["compile"] = Value::Array(results);
            Some(if failed == 0 {
                ToolResult::json(body)
            } else {
                ToolResult::error(format!("{tool}: {failed} model(s) failed to compile\n{body}"))
            })
        });
        (ToolResult::error(format!("{tool}: not applied")), Some(apply))
    }))
}

fn create_cable(state: &mut AppState, a: &Args<'_>) -> R<Outcome> {
    let mut m = SplineMeta { radius: 4.0, ..SplineMeta::default() };
    apply_options(a, &mut m)?;
    let m = m.clamped();
    if a.opt_bool("dry_run")?.unwrap_or(false) {
        let mut body = dry(state, None, &m)?;
        body["dry_run"] = json!(true);
        return Ok(ToolResult::json(body).into());
    }
    let built = generate(state, "create_cable", vec![(None, m)])?;
    finish(state, "create_cable", built, a.opt_bool("compile")?.unwrap_or(true))
}

fn edit_cable(state: &mut AppState, a: &Args<'_>) -> R<Outcome> {
    let anchor = find_cable(state, a)?;
    let mut m = store::read(&state.doc, anchor).ok_or("the spline data is damaged")?.meta;
    apply_options(a, &mut m)?;
    let m = m.clamped();
    if a.opt_bool("dry_run")?.unwrap_or(false) {
        let mut body = dry(state, Some(anchor), &m)?;
        body["dry_run"] = json!(true);
        return Ok(ToolResult::json(body).into());
    }
    let built = generate(state, "edit_cable", vec![(Some(anchor), m)])?;
    finish(state, "edit_cable", built, a.opt_bool("compile")?.unwrap_or(true))
}

fn rebuild_cable(state: &mut AppState, a: &Args<'_>) -> R<Outcome> {
    let anchors: Vec<Id> = if a.opt_bool("all")?.unwrap_or(false) {
        let mut list: Vec<store::SplineEntry> = store::list(&state.doc).into_iter().filter(|e| is_cable(&e.meta)).collect();
        list.sort_by_key(|e| (e.uid.parse::<u64>().unwrap_or(u64::MAX), e.anchor));
        list.into_iter().map(|e| e.anchor).collect()
    } else {
        vec![find_cable(state, a)?]
    };
    if anchors.is_empty() {
        return Err("the map has no Combine cable".to_owned());
    }
    let items: Vec<(Option<Id>, SplineMeta)> = anchors
        .iter()
        .filter_map(|id| store::read(&state.doc, *id).map(|e| (Some(*id), e.meta)))
        .collect();
    if a.opt_bool("dry_run")?.unwrap_or(false) {
        let mut out = Vec::new();
        for (anchor, m) in &items {
            let mut v = dry(state, *anchor, m)?;
            v["anchor"] = json!(anchor);
            v.as_object_mut().map(|o| o.remove("path"));
            out.push(v);
        }
        return Ok(ToolResult::json(json!({ "dry_run": true, "cables": out })).into());
    }
    let built = generate(state, "rebuild_cable", items)?;
    finish(state, "rebuild_cable", built, a.opt_bool("compile")?.unwrap_or(true))
}

fn import_cables(state: &mut AppState, a: &Args<'_>) -> R<Outcome> {
    let text = match (a.opt_str("path", 1024)?, a.get("routes")) {
        (Some(p), None) => {
            let path = local_path(p)?;
            if !path.is_absolute() {
                return Err("path must be an absolute file path".to_owned());
            }
            let meta = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if meta.len() > 16 * 1024 * 1024 {
                return Err("the routes file is larger than 16 MB".to_owned());
            }
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?
        }
        (None, Some(v)) => v.to_string(),
        _ => return Err("give path or routes (one of them)".to_owned()),
    };
    let folder = a.opt_str("folder", 128)?.unwrap_or(hp_tools_create::spline::combine_cable::MODEL_FOLDER);
    let routes = ccomp::import_routes(&text, folder)?;
    if a.opt_bool("dry_run")?.unwrap_or(false) {
        let mut out = Vec::new();
        for r in &routes {
            let mut v = dry(state, None, &r.meta)?;
            v["name"] = json!(r.name);
            v.as_object_mut().map(|o| o.remove("path"));
            out.push(v);
        }
        return Ok(ToolResult::json(json!({ "dry_run": true, "count": out.len(), "routes": out })).into());
    }
    let items = routes.into_iter().map(|r| (None, r.meta)).collect();
    let built = generate(state, "import_cables", items)?;
    finish(state, "import_cables", built, a.opt_bool("compile")?.unwrap_or(true))
}

#[cfg(test)]
mod tests {
    use crate::dispatch::mcp::tools::run as run_tool;
    use super::*;

    fn call(state: &mut AppState, name: &str, v: Value) -> ToolResult {
        match run_tool(state, name, &v) {
            Outcome::Done(r) => r,
            Outcome::Worker(w) => w.wait(state, std::time::Duration::from_secs(600)),
            other => panic!("unexpected {other:?}"),
        }
    }

    fn body(r: &ToolResult) -> Value {
        assert!(!r.is_error, "{}", r.first_text());
        serde_json::from_str(&r.first_text()).unwrap()
    }

    const FLOOR: &str = "[[0,0,40],[0,0,24],[0,8,4],[96,8,4],[96,64,4],[104,64,24],[104,64,40]]";

    #[test]
    fn cables_are_created_edited_rebuilt_imported_and_undone() {
        let mut state = hp_app::testing::test_state();
        let before = state.doc.scene().entities().len();
        let pts: Value = serde_json::from_str(FLOOR).unwrap();
        let d = body(&call(&mut state, "create_cable", json!({ "points": pts, "floor_z": 0, "dry_run": true })));
        assert!(d["triangles"].as_u64().unwrap() > 100 && d["path"].as_array().unwrap().len() > 20);
        assert_eq!(state.doc.scene().entities().len(), before, "a dry run changes nothing");

        let c = body(&call(&mut state, "create_cable", json!({ "points": pts, "floor_z": 0, "compile": false })));
        let prop = c["cables"][0]["prop"].as_u64().unwrap() as u32;
        let anchor = c["cables"][0]["anchor"].as_u64().unwrap() as u32;
        let e = &state.doc.scene().entity(prop).unwrap().entity;
        assert_eq!(e.classname, "prop_static");
        assert!(e.get("model").unwrap().starts_with("models/hammerpro/cables/"));
        let vg = state.doc.scene().visgroups().iter().find(|g| g.name == "Combine cables").map(|g| g.id).unwrap();
        assert!(state.doc.visgroup_members(vg).contains(&hp_editor::ObjRef::Entity(prop)));

        // A second floor cable that crosses the first one is lifted over it.
        let cross = json!([[48,-40,40],[48,-40,24],[48,-32,4],[48,100,4],[56,100,4],[56,100,24],[56,108,40]]);
        let lifted = body(&call(&mut state, "create_cable", json!({ "points": cross, "floor_z": 0, "dry_run": true })));
        let top = lifted["path"].as_array().unwrap().iter().map(|p| p[2].as_f64().unwrap()).fold(0.0, f64::max);
        let flat = body(&call(&mut state, "create_cable",
            json!({ "points": cross, "floor_z": 0, "dry_run": true, "lift_crossings": false })));
        let top_flat = flat["path"].as_array().unwrap().iter().filter(|p| p[1].as_f64().unwrap() > 0.0 && p[1].as_f64().unwrap() < 80.0)
            .map(|p| p[2].as_f64().unwrap()).fold(0.0, f64::max);
        assert!(top > top_flat + 4.0, "lifted {top} vs flat {top_flat}");

        let ed = body(&call(&mut state, "edit_cable", json!({ "id": prop, "radius": 2, "compile": false })));
        assert_eq!(ed["cables"][0]["anchor"].as_u64().unwrap() as u32, anchor);
        let entry = store::read(&state.doc, anchor).unwrap();
        assert_eq!(entry.meta.radius, 2.0);
        state.doc.undo();
        assert_eq!(store::read(&state.doc, anchor).unwrap().meta.radius, 4.0, "undo restores the cable");

        let air = json!([[0,0,300],[64,0,300],[128,64,300]]);
        let r = body(&call(&mut state, "create_cable", json!({ "points": air, "surface": "air", "sag": 12, "compile": false })));
        assert_eq!(r["count"], 1);
        let all = body(&call(&mut state, "rebuild_cable", json!({ "all": true, "dry_run": true })));
        assert_eq!(all["cables"].as_array().unwrap().len(), 2);

        let routes = json!([
            { "name": "a b", "surface": "floor", "floor_z": 0, "radius": 4, "floor_wave": 8, "guides": pts },
            { "name": "c", "surface": "ceiling", "radius": 3, "sag": 6, "guides": air }
        ]);
        let im = body(&call(&mut state, "import_cables", json!({ "routes": routes, "compile": false })));
        assert_eq!(im["count"], 2);
        assert_eq!(im["cables"][0]["model"], "models/hammerpro/cables/a_b.mdl");
        let refused = call(&mut state, "import_cables", json!({}));
        assert!(refused.is_error);
        let not_cable = call(&mut state, "edit_cable", json!({ "id": 999_999 }));
        assert!(not_cable.is_error);
    }

    /// Imports the reference routes into a copy of a map, rebuilds some cables with the real model
    /// compiler and compares the compiled models with reference models. Set HP_CABLE_MAP (a VMF copy),
    /// HP_CABLE_ROUTES (routes JSON), HP_CABLE_GAME (game folder with the reference models),
    /// HP_CABLE_REF (folder of the reference .mdl files), HP_CABLE_OUT (export folder),
    /// HP_CABLE_REPORT (JSON report path) and optionally HP_CABLE_NAMES (comma separated routes).
    #[test]
    #[ignore = "needs a map copy, a game folder and studiomdl: see the doc comment"]
    fn reference_routes_compile_and_match_the_reference_models() {
        let var = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("set {k}"));
        let mut state = hp_app::testing::test_state();
        state.settings.game.game = "cabletest".to_owned();
        state.settings.game.game_dirs.insert("cabletest".to_owned(), std::path::PathBuf::from(var("HP_CABLE_GAME")));
        state.settings.lab.combine_export_dir = var("HP_CABLE_OUT");
        if let Ok(exe) = std::env::var("HP_CABLE_STUDIOMDL") {
            state.settings.compile.model_compiler = Some(std::path::PathBuf::from(exe));
        }
        let mut assets = hp_assets::AssetManager::new(&state.settings);
        assert!(assets.wait_until_mounted(std::time::Duration::from_secs(300)), "the game did not mount");
        state.assets = Box::new(assets);
        assert!(state.assets.fs().is_some(), "no game content");
        let map = std::path::PathBuf::from(var("HP_CABLE_MAP"));
        state.doc = hp_editor::Document::open(&map).expect("open the map copy");
        let names = std::env::var("HP_CABLE_NAMES")
            .unwrap_or_else(|_| "srv_feed_w0,srv_feed_e0,srv_tap_5700_5000,lab2_cell_e0,srv_trunk_0".to_owned());
        let names: Vec<&str> = names.split(',').collect();
        let t0 = std::time::Instant::now();
        let im = body(&call(&mut state, "import_cables",
            json!({ "path": var("HP_CABLE_ROUTES"), "folder": "hammerpro/cables_test", "compile": false })));
        let import_secs = t0.elapsed().as_secs_f64();
        let mut report = json!({ "imported": im["count"], "import_seconds": import_secs, "cables": [] });
        for name in &names {
            let info = im["cables"].as_array().unwrap().iter()
                .find(|c| c["model"].as_str().unwrap().ends_with(&format!("/{name}.mdl"))).unwrap().clone();
            let r = body(&call(&mut state, "rebuild_cable", json!({ "id": info["anchor"] })));
            let exported = std::path::PathBuf::from(r["compile"][0]["exported_to"].as_str().unwrap());
            let load = |root: &std::path::Path, model: &str| {
                hp_mdl::load_from(model, |p| std::fs::read(root.join(p)).ok(), &hp_mdl::LoadOptions::default())
                    .unwrap_or_else(|e| panic!("{model}: {e}"))
            };
            let ours = load(&exported, &format!("models/hammerpro/cables_test/{name}.mdl"));
            let reference_root = std::path::PathBuf::from(var("HP_CABLE_REF"));
            let theirs = hp_mdl::load_from(&format!("{name}.mdl"), |p| {
                let file = std::path::Path::new(p).file_name()?.to_owned();
                std::fs::read(reference_root.join(file)).ok()
            }, &hp_mdl::LoadOptions::default()).unwrap_or_else(|e| panic!("reference {name}: {e}"));
            let verts = |m: &hp_mdl::Model| -> Vec<DVec3> {
                m.meshes.iter().flat_map(|mesh| mesh.vertices.iter().map(|v| DVec3::new(f64::from(v.pos[0]), f64::from(v.pos[1]), f64::from(v.pos[2])))).collect()
            };
            // World positions: model vertices plus the prop origin (ours: the mean of the guides; the
            // reference: the origin stored in the routes file).
            let routes: Value = serde_json::from_str(&std::fs::read_to_string(var("HP_CABLE_ROUTES")).unwrap()).unwrap();
            let route = routes.as_array().unwrap().iter().find(|r| r["name"] == *name).unwrap();
            let ro = route["origin"].as_array().unwrap();
            let ref_origin = DVec3::new(ro[0].as_f64().unwrap(), ro[1].as_f64().unwrap(), ro[2].as_f64().unwrap());
            let our_origin = {
                let e = &state.doc.scene().entity(r["cables"][0]["prop"].as_u64().unwrap() as u32).unwrap().entity;
                e.origin().unwrap()
            };
            let a: Vec<DVec3> = verts(&ours).into_iter().map(|p| p + our_origin).collect();
            let b: Vec<DVec3> = verts(&theirs).into_iter().map(|p| p + ref_origin).collect();
            let bounds = |v: &[DVec3]| v.iter().fold((DVec3::splat(f64::MAX), DVec3::splat(f64::MIN)), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
            let (alo, ahi) = bounds(&a);
            let (blo, bhi) = bounds(&b);
            // Nearest-vertex distance both ways (vertex order can differ after the compiler welds).
            let near = |from: &[DVec3], to: &[DVec3]| from.iter().map(|p| to.iter().map(|q| p.distance(*q)).fold(f64::MAX, f64::min)).fold(0.0, f64::max);
            let dev = near(&a, &b).max(near(&b, &a));
            let e = &state.doc.scene().entity(r["cables"][0]["prop"].as_u64().unwrap() as u32).unwrap().entity;
            report["cables"].as_array_mut().unwrap().push(json!({
                "name": name, "model": r["cables"][0]["model"], "triangles": r["cables"][0]["triangles"],
                "vertices": [a.len(), b.len()], "max_vertex_deviation": dev,
                "bounds_ours": [v3(alo), v3(ahi)], "bounds_reference": [v3(blo), v3(bhi)],
                "bounds_deviation": (alo - blo).abs().max_element().max((ahi - bhi).abs().max_element()),
                "prop_origin": e.get("origin"), "reference_origin": v3(ref_origin), "exported_to": exported.display().to_string(),
            }));
        }
        std::fs::write(var("HP_CABLE_REPORT"), serde_json::to_string_pretty(&report).unwrap()).unwrap();
    }
}
