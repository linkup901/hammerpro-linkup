//! CSEET: repeat any model along its own axes (the scale handles' "Repeat instead of scale"), through MCP.

use hp_app::AppState;
use hp_editor::ObjRef;
use hp_mcp::protocol::ToolResult;
use hp_tools_select::repeat::apply::{self as rapply, Planned, Source};
use hp_tools_select::repeat::{AxisRange, MAX_GAP, MAX_JITTER, MAX_PER_AXIS, RepeatOptions, SkinMode};
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, Outcome, R, undo_label, v3};

const AXES: [&str; 3] = ["x", "y", "z"];
const SKINS: [&str; 3] = ["same", "cycle", "random"];

domain! { "repeat";
    repeat_model: Edit, "Repeat a model along its axes",
        "Repeat a prop (prop_static, prop_dynamic, prop_physics or any point entity with a .mdl model; ids \
        default to the selection, one prop or one repeat group) along world axes instead of stretching it, like \
        dragging a 2D scale handle with Transform > Repeat instead of scale. The step is the model's own length \
        along the local axis that best matches each world axis (render bounds times modelscale, or the mesh \
        tiling length when its end faces match), plus gap; keep_level true flattens the X and Y steps onto the XY plane so a pitched model repeats \
        level. Give axis with count (pieces including the original, \
        negative toward negative coordinates) or length (units), or counts [x, y, z] for a grid. The copies are \
        separate entities grouped with the source in the visgroup \"Repeated: <model>\" and linked to it, so \
        reflow_repeat or a new drag re-flows them. One undo step. The answer has the steps (length, step, \
        bounds or mesh), the ranges, the copy ids, the engine budget (static props or edicts, with exceeded) \
        and with merge true the ids to pass to combine_props (prop_static only). dry_run returns every \
        position and changes nothing.",
        {
            "ids": target_ids(),
            "axis": choice("World axis to repeat along (with count or length).", &AXES),
            "count": integer("Pieces along axis including the original; negative goes toward negative coordinates.", -i64::from(MAX_PER_AXIS), i64::from(MAX_PER_AXIS)),
            "length": number("Length to fill along axis in units (negative: the other way).", -131_072.0, 131_072.0),
            "counts": { "type": "array", "minItems": 3, "maxItems": 3, "items": { "type": "integer", "minimum": -i64::from(MAX_PER_AXIS), "maximum": i64::from(MAX_PER_AXIS) }, "description": "Pieces along x, y and z (a grid); 1 or 0 leaves an axis alone." },
            "gap": number("Added to the step; negative overlaps (default the setting selection.repeat_gap).", -MAX_GAP, MAX_GAP),
            "skins": choice("Skins of the copies (default selection.repeat_skins).", &SKINS),
            "flip": boolean("Turn about half of the copies by 180 degrees (default selection.repeat_flip)."),
            "jitter": number("Largest random yaw change in degrees (default selection.repeat_jitter_deg).", 0.0, MAX_JITTER),
            "keep_keyvalues": boolean("Copies keep every keyvalue of the source (default selection.repeat_keep_keyvalues)."),
            "merge": boolean("Answer the ids to merge with combine_props (default selection.repeat_merge)."),
            "keep_level": boolean("Keep level: step X and Y along the model axis flattened onto the XY plane, one horizontal footprint apart, so pitched or rolled copies stay at the source's height (default selection.repeat_keep_level; false: the model's own turned axis; a near-vertical axis keeps its own axis)."),
            "seed": integer("Seed of the random variations.", 0, i64::from(u32::MAX)),
            "dry_run": boolean("Only return the positions (default false)."),
        }, [];
    reflow_repeat: Edit, "Re-flow a repeated model",
        "Rebuild the copies of a repeat group (id: the source or any copy, default the selection) from the \
        source as it is now: after moving, turning or editing the source, or with new counts [x, y, z] or \
        options (gap, skins, flip, jitter, keep_keyvalues, merge, keep_level, seed). Unchanged values keep the group's \
        stored ones. One undo step. dry_run returns the positions and changes nothing.",
        {
            "id": integer("Source or copy of the repeat group (default: the selection).", 1, i64::from(u32::MAX)),
            "counts": { "type": "array", "minItems": 3, "maxItems": 3, "items": { "type": "integer", "minimum": -i64::from(MAX_PER_AXIS), "maximum": i64::from(MAX_PER_AXIS) }, "description": "New pieces along x, y and z." },
            "gap": number("Added to the step; negative overlaps.", -MAX_GAP, MAX_GAP),
            "skins": choice("Skins of the copies.", &SKINS),
            "flip": boolean("Turn about half of the copies by 180 degrees."),
            "jitter": number("Largest random yaw change in degrees.", 0.0, MAX_JITTER),
            "keep_keyvalues": boolean("Copies keep every keyvalue of the source."),
            "merge": boolean("Answer the ids to merge with combine_props."),
            "keep_level": boolean("Keep level: X and Y steps flattened onto the XY plane (same height)."),
            "seed": integer("Seed of the random variations.", 0, i64::from(u32::MAX)),
            "dry_run": boolean("Only return the positions (default false)."),
        }, [];
}

fn options(a: &Args<'_>, mut o: RepeatOptions) -> R<RepeatOptions> {
    if let Some(g) = a.opt_f64("gap", -MAX_GAP, MAX_GAP)? {
        o.gap = g;
    }
    if let Some(s) = a.opt_enum("skins", &SKINS)? {
        o.skins = SkinMode::from_id(&s).unwrap_or_default();
    }
    if let Some(b) = a.opt_bool("flip")? {
        o.flip = b;
    }
    if let Some(j) = a.opt_f64("jitter", 0.0, MAX_JITTER)? {
        o.jitter_deg = j;
    }
    if let Some(b) = a.opt_bool("keep_keyvalues")? {
        o.keep_keyvalues = b;
    }
    if let Some(b) = a.opt_bool("merge")? {
        o.merge = b;
    }
    if let Some(b) = a.opt_bool("keep_level")? {
        o.keep_level = b;
    }
    if let Some(s) = a.opt_u64("seed", 0, u64::from(u32::MAX))? {
        o.seed = s;
    }
    Ok(o.clamped())
}

fn counts(a: &Args<'_>) -> R<Option<[AxisRange; 3]>> {
    let Some(v) = a.get("counts") else { return Ok(None) };
    let list = v.as_array().filter(|l| l.len() == 3).ok_or("counts must be [x, y, z]")?;
    let mut out = [AxisRange::default(); 3];
    for (k, c) in list.iter().enumerate() {
        let n = c.as_i64().filter(|n| n.abs() <= i64::from(MAX_PER_AXIS)).ok_or("counts must be whole numbers")?;
        out[k] = AxisRange::from_count(n as i32);
    }
    Ok(Some(out))
}

fn source_from(state: &AppState, objs: &[ObjRef]) -> R<Source> {
    rapply::find(&state.doc, objs)
        .ok_or_else(|| "select one model entity (a prop with a .mdl model) or one repeat group".to_owned())
}

fn report(p: &Planned, ids: Option<&[u32]>, dry: bool) -> Value {
    let names = ["x", "y", "z"];
    let steps: Vec<Value> = p
        .steps
        .iter()
        .map(|s| {
            json!({
                "axis": names[s.world],
                "model_axis": names[s.local],
                "direction": v3(s.dir),
                "model_length": r3(s.length),
                "step": r3(s.step),
                "world_step": r3(s.proj),
                "from": s.source.id(),
                "pieces": p.ranges[s.world].count(),
            })
        })
        .collect();
    let mut body = json!({
        "source": p.source,
        "model": p.info.model,
        "class": p.info.class,
        "steps": steps,
        "ranges": p.ranges.iter().map(|r| json!([r.lo, r.hi])).collect::<Vec<_>>(),
        "pieces": hp_tools_select::repeat::total_count(&p.ranges),
        "label": p.label(),
        "budget": {
            "kind": p.budget.kind.id(),
            "used": p.budget.used,
            "after": p.budget.after(),
            "max": p.budget.max,
            "exceeded": p.budget.exceeded(),
        },
        "options": {
            "gap": p.options.gap, "skins": p.options.skins.id(), "flip": p.options.flip,
            "jitter": p.options.jitter_deg, "keep_keyvalues": p.options.keep_keyvalues,
            "merge": p.options.merge, "seed": p.options.seed, "keep_level": p.options.keep_level,
        },
    });
    if dry {
        body["dry_run"] = json!(true);
        body["positions"] = p
            .placements
            .iter()
            .map(|q| json!({ "index": q.index, "origin": v3(q.origin), "angles": v3(q.angles), "skin": q.skin }))
            .collect();
    }
    if let Some(ids) = ids {
        body["copies"] = json!(ids);
        if p.options.merge {
            let mut all = vec![p.source];
            all.extend_from_slice(ids);
            body["merge"] = if p.info.class.eq_ignore_ascii_case("prop_static") && all.len() >= 2 {
                json!({ "next_tool": "combine_props", "ids": all })
            } else {
                json!({ "skipped": "only two or more prop_static can be combined" })
            };
        }
    }
    if p.budget.exceeded() {
        body["warning"] = json!(format!(
            "the repeat passes the {} limit: {} of {}",
            p.budget.kind.id(),
            p.budget.after(),
            p.budget.max
        ));
    }
    body
}

fn r3(x: f64) -> f64 {
    let r = (x * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

fn run(state: &mut AppState, tool: &str, src: &Source, ranges: [AxisRange; 3], o: RepeatOptions, dry: bool) -> R<Outcome> {
    if dry {
        let p = rapply::plan(state, src, ranges, o)?;
        return Ok(ToolResult::json(report(&p, None, true)).into());
    }
    if super::tools::busy(state) {
        return Err("Hammer Pro is in the middle of another edit (a drag in a view?); try again".to_owned());
    }
    let (p, ids) = rapply::apply(state, src, ranges, o, &undo_label(tool))?;
    Ok(ToolResult::json(report(&p, Some(&ids), false)).into())
}

fn repeat_model(state: &mut AppState, a: &Args<'_>) -> R<Outcome> {
    let objs: Vec<ObjRef> = if a.get("ids").is_some() {
        a.ids("ids")?.into_iter().map(ObjRef::Entity).collect()
    } else {
        state.doc.selected_objects()
    };
    let src = source_from(state, &objs)?;
    let seed = if src.uid.is_some() {
        src.meta.options.seed
    } else {
        hp_app::settings::SelectionSettings::random_seed() & u64::from(u32::MAX) | 1
    };
    let o = options(a, rapply::options_from_settings(state, seed))?;
    let mut ranges = src.meta.ranges;
    match (counts(a)?, a.opt_enum("axis", &AXES)?) {
        (Some(c), None) => ranges = c,
        (None, Some(axis)) => {
            let w = AXES.iter().position(|x| *x == axis).unwrap_or(0);
            let count = a.opt_f64("count", -f64::from(MAX_PER_AXIS), f64::from(MAX_PER_AXIS))?;
            let length = a.opt_f64("length", -131_072.0, 131_072.0)?;
            ranges[w] = match (count, length) {
                (Some(c), None) if c.fract() == 0.0 => AxisRange::from_count(c as i32),
                (None, Some(l)) => {
                    let info = rapply::frame(state, src.id)?;
                    let steps = hp_tools_select::repeat::steps_for(&info.frame, &o);
                    let n = ((l.abs() / steps[w].proj).round() as i32).max(1);
                    AxisRange::from_count(if l < 0.0 { -n } else { n })
                }
                _ => return Err("give count (a whole number) or length with axis".to_owned()),
            };
        }
        (Some(_), Some(_)) => return Err("give axis or counts, not both".to_owned()),
        (None, None) => return Err("give axis with count or length, or counts [x, y, z]".to_owned()),
    }
    run(state, "repeat_model", &src, ranges, o, a.opt_bool("dry_run")?.unwrap_or(false))
}

fn reflow_repeat(state: &mut AppState, a: &Args<'_>) -> R<Outcome> {
    let objs: Vec<ObjRef> = match a.opt_u64("id", 1, u64::from(u32::MAX))? {
        Some(id) => vec![ObjRef::Entity(id as u32)],
        None => state.doc.selected_objects(),
    };
    let src = source_from(state, &objs)?;
    if src.uid.is_none() {
        return Err("this prop is not repeated yet: use repeat_model".to_owned());
    }
    let o = options(a, src.meta.options.clone())?;
    let ranges = counts(a)?.unwrap_or(src.meta.ranges);
    run(state, "reflow_repeat", &src, ranges, o, a.opt_bool("dry_run")?.unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch::mcp::semantic_tests::{call, err, ok};

    fn drum(state: &mut AppState, class: &str) -> u32 {
        state
            .doc
            .create_point_entity(
                class,
                glam::DVec3::ZERO,
                &[("model".to_owned(), "models/props_c17/oil_drum001a.mdl".to_owned())],
            )
            .unwrap()
    }

    #[test]
    fn repeat_model_dry_run_apply_reflow_and_undo() {
        let mut state = hp_app::testing::test_state();
        let id = drum(&mut state, "prop_static");
        let before = state.doc.scene().entities().len();
        let d = ok(&mut state, "repeat_model", json!({ "ids": [id], "axis": "x", "count": 4, "dry_run": true }));
        assert_eq!(d["positions"].as_array().unwrap().len(), 3);
        assert_eq!(d["positions"][2]["origin"][0].as_f64().unwrap(), 96.0);
        assert_eq!(d["steps"][0]["step"].as_f64().unwrap(), 32.0);
        assert_eq!(d["steps"][0]["from"], "bounds");
        assert_eq!(state.doc.scene().entities().len(), before, "a dry run changes nothing");

        let neg = ok(&mut state, "repeat_model", json!({ "ids": [id], "axis": "y", "length": -100, "dry_run": true }));
        assert_eq!(neg["ranges"][1], json!([-2, 0]));

        let r = ok(&mut state, "repeat_model", json!({ "ids": [id], "counts": [3, 2, 1], "gap": 8, "merge": true }));
        let copies = r["copies"].as_array().unwrap().len();
        assert_eq!(copies, 5);
        assert_eq!(r["merge"]["next_tool"], "combine_props");
        assert_eq!(r["merge"]["ids"].as_array().unwrap().len(), 6);
        assert_eq!(state.doc.scene().entities().len(), before + 5);

        let copy = r["copies"][0].as_u64().unwrap();
        let f = ok(&mut state, "reflow_repeat", json!({ "id": copy, "counts": [2, 1, 1] }));
        assert_eq!(f["copies"].as_array().unwrap().len(), 1);
        assert_eq!(f["options"]["gap"].as_f64().unwrap(), 8.0, "stored options are kept");
        assert_eq!(state.doc.scene().entities().len(), before + 1);
        assert!(state.doc.undo());
        assert_eq!(state.doc.scene().entities().len(), before + 5, "a re-flow is one undo step");

        let plain = drum(&mut state, "prop_dynamic");
        let e = err(&mut state, "reflow_repeat", json!({ "id": plain }));
        assert!(e.contains("not repeated"), "{e}");
        let e = err(&mut state, "repeat_model", json!({ "ids": [id], "axis": "x" }));
        assert!(e.contains("count"), "{e}");
        let r = call(&mut state, "repeat_model", json!({ "ids": [id], "axis": "x", "counts": [1, 1, 1] }));
        assert!(r.is_error);
    }

    /// Repeats stock Half-Life 2 models (a fence section, a pipe, a crate) on a new map and checks that the
    /// copies line up: the touching end faces of two neighbours must meet with no gap or overlap. Set
    /// HP_REPEAT_GAME (the hl2 folder), HP_REPEAT_OUT (folder for the VMF copy and the JSON report) and
    /// optionally HP_REPEAT_MODELS (comma separated model paths).
    #[test]
    #[ignore = "needs the Half-Life 2 content: see the doc comment"]
    fn stock_models_repeat_without_gaps() {
        use glam::DVec3;
        let var = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("set {k}"));
        let mut state = hp_app::testing::test_state();
        state.settings.game.game = "repeattest".to_owned();
        state.settings.game.game_dirs.insert("repeattest".to_owned(), std::path::PathBuf::from(var("HP_REPEAT_GAME")));
        let mut assets = hp_assets::AssetManager::new(&state.settings);
        assert!(assets.wait_until_mounted(std::time::Duration::from_secs(300)), "the game did not mount");
        state.assets = Box::new(assets);
        let out = std::path::PathBuf::from(var("HP_REPEAT_OUT"));
        std::fs::create_dir_all(&out).unwrap();
        let models = std::env::var("HP_REPEAT_MODELS").unwrap_or_else(|_| {
            "models/props_c17/fence01a.mdl,models/props_pipes/pipe01_straight01_long.mdl,models/props_junk/wood_crate001a.mdl"
                .to_owned()
        });
        let ctx = egui::Context::default();
        let mut report = Vec::new();
        for (i, model) in models.split(',').map(str::trim).enumerate() {
            let origin = DVec3::new(0.0, 512.0 * i as f64, 0.0);
            let id = state
                .doc
                .create_point_entity("prop_static", origin, &[("model".to_owned(), model.to_owned()), ("angles".to_owned(), "0 0 0".to_owned())])
                .unwrap();
            // Wait for the model to load.
            let t0 = std::time::Instant::now();
            while matches!(state.assets.model_info(model), hp_app::state::ModelState::Loading) && t0.elapsed().as_secs() < 60 {
                state.assets.begin_frame(&ctx, None);
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            // Repeat along the long axis of the model (the angles are 0, so model and world axes agree).
            let long = match state.assets.model_info(model) {
                hp_app::state::ModelState::Ready(i) => {
                    let s = i.bounds_max - i.bounds_min;
                    if s.x >= s.y && s.x >= s.z { 0 } else if s.y >= s.z { 1 } else { 2 }
                }
                _ => 0,
            };
            let axis = ["x", "y", "z"][long];
            let r = call(&mut state, "repeat_model", json!({ "ids": [id], "axis": axis, "count": 4 }));
            if r.is_error {
                report.push(json!({ "model": model, "error": r.first_text() }));
                continue;
            }
            let b: Value = serde_json::from_str(r.first_text()).unwrap();
            let copies: Vec<u32> = b["copies"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u32).collect();
            let x_step = b["steps"][long]["step"].as_f64().unwrap();
            let local = ["x", "y", "z"].iter().position(|a| b["steps"][long]["model_axis"] == *a).unwrap();
            // Line-up check on the mesh: the far end face of a piece against the near end face of the next.
            let mesh = hp_app::foliage::model_info(state.assets.fs(), model).and_then(|m| m.mesh.clone());
            let mut seam = Value::Null;
            if let Some(mesh) = mesh {
                let verts: Vec<DVec3> = mesh.used_vertices().to_vec();
                let (lo, hi) = verts.iter().fold((f64::MAX, f64::MIN), |(a, c), v| (a.min(v[local]), c.max(v[local])));
                // In the world (angles 0): the next piece starts one step further.
                let far_end = hi;
                let next_near_end = lo + x_step;
                let end_face = |at: f64| -> Vec<DVec3> { verts.iter().copied().filter(|v| (v[local] - at).abs() < 0.05).collect() };
                let a = end_face(hi);
                let c: Vec<DVec3> = end_face(lo).into_iter().map(|v| { let mut d = DVec3::ZERO; d[long] = x_step; v + d }).collect();
                let near = |from: &[DVec3], to: &[DVec3]| {
                    from.iter().map(|p| to.iter().map(|q| p.distance(*q)).fold(f64::MAX, f64::min)).fold(0.0, f64::max)
                };
                seam = json!({
                    "mesh_length": hi - lo,
                    "gap": next_near_end - far_end,
                    "end_faces_match": !a.is_empty() && !c.is_empty() && near(&a, &c) < 0.05,
                    "end_face_vertices": [a.len(), c.len()],
                    "end_face_max_distance": if a.is_empty() || c.is_empty() { Value::Null } else { json!(near(&a, &c).max(near(&c, &a))) },
                });
            }
            let origins: Vec<Value> = copies
                .iter()
                .map(|c| v3(state.doc.scene().entity(*c).unwrap().entity.origin().unwrap()))
                .collect();
            report.push(json!({ "model": model, "axis": axis, "steps": b["steps"], "copies": copies.len(), "origins": origins, "seam": seam }));
        }
        let vmf = out.join("repeat_stock_models.vmf");
        state.doc.save(&vmf).unwrap();
        std::fs::write(out.join("repeat_stock_models.json"), serde_json::to_string_pretty(&report).unwrap()).unwrap();
    }

    #[test]
    fn dynamic_props_count_against_edicts() {
        let mut state = hp_app::testing::test_state();
        let id = drum(&mut state, "prop_physics");
        let d = ok(&mut state, "repeat_model", json!({ "ids": [id], "counts": [40, 40, 2], "dry_run": true }));
        assert_eq!(d["budget"]["kind"], "edicts");
        let (used, after, max) =
            (d["budget"]["used"].as_u64().unwrap(), d["budget"]["after"].as_u64().unwrap(), d["budget"]["max"].as_u64().unwrap());
        assert_eq!(after, used + 3199);
        assert!(max == 2048 || max == 8192, "{max}");
        assert_eq!(d["budget"]["exceeded"], after > max);
        assert_eq!(d.get("warning").is_some(), after > max);
    }
}
