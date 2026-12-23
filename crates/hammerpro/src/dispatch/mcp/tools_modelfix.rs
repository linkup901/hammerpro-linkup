//! CSEET: MCP control of the Map Audit Tool ports: model fixer, edict optimizer and Hammer UV.

use hp_app::AppState;
use hp_editor::model_fix::{EdictConversion, FixPreview};
use hp_editor::{FaceRef, Problem};
use hp_mcp::protocol::ToolResult;
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, R, edit, obj_json};

const MODEL_CODES: &[&str] =
    &["static_physics_model", "static_not_staticprop", "physics_no_collision", "bad_skin", "bad_body", "missing_model"];
const UV_CODES: &[&str] = &["texture_seam"];

domain! { "model fixer and edicts";
    model_fix_problems: Read, "Model fixer, edict and Hammer UV problems",
        "The problems of the model fixer (prop_static with a physics or non-$staticprop model, physics prop \
        without collision, bad skin or body index, missing model with the closest mounted models), the edict \
        optimizer suggestions (prop_dynamic or prop_physics to prop_static, func_brush/func_wall to func_detail, \
        unused light names, merged logic_auto) with the edicts each saves and the count before and after, and \
        the Hammer UV texture seams. Each has its index in get_problems (for model_fix_apply and fix_problems), \
        its code, message, objects, whether it can be fixed and whether Fix all leaves it out. show also opens \
        Check for problems listing only these problems (with kind edicts: the Show fixes button next to the \
        edict advice of Map information > Limits).",
        {
            "kind": choice("Which problems (default all).", &["all", "models", "edicts", "uv"]),
            "show": boolean("Also open Check for problems on these problems only (default false)."),
            "limit": limit(), "offset": offset(),
        }, [];
    model_fix_apply: Edit, "Fix model, edict or Hammer UV problems",
        "Fixes chosen model fixer, edict optimizer or texture seam problems (indices of get_problems or \
        model_fix_problems, or codes), in one undo step; changed props go in the visgroup \"Model fixer\", \
        converted entities in \"Edict optimizer\". Edict conversions check every entity again (no referenced \
        name, outputs, parent or child). dry_run computes and returns the same result (each object's class, \
        keys and outputs before and after, faces retextured, edicts before and after) without changing the map.",
        {
            "indices": { "type": "array", "items": { "type": "integer", "minimum": 0 }, "maxItems": 10000, "description": "Indices from get_problems / model_fix_problems." },
            "codes": strings("Problem codes to fix (every problem with these codes, the manual-only ones included).", 32),
            "dry_run": boolean("Only report what the fix would do (default false)."),
        }, [];
    fit_face_texture: Edit, "Fit a face texture to three points",
        "Hammer UV: sets the texture axes, scale and shift of one face so three points (on its plane) get three \
        texture coordinates in texels. One undo step; dry_run returns the axes without changing the map.",
        {
            "solid": integer("Solid id.", 1, i64::from(u32::MAX)),
            "side": integer("Face index in the solid.", 0, 255),
            "points": { "type": "array", "items": vec3("Point."), "minItems": 3, "maxItems": 3, "description": "Three points of the face." },
            "texels": { "type": "array", "items": vec2("u v in texels."), "minItems": 3, "maxItems": 3, "description": "Texture coordinates of the points, in texels." },
            "dry_run": boolean("Only return the axes (default false)."),
        }, ["solid", "side", "points", "texels"];
    continue_texture: Edit, "Continue a face texture onto neighbours",
        "Hammer UV: continues the texture of one face across its shared edges onto the given faces (folded over \
        corners, the same mapping on the same plane), so shared vertices get one texture coordinate. One undo \
        step; dry_run returns the new axes without changing the map.",
        {
            "solid": integer("Solid id of the source face.", 1, i64::from(u32::MAX)),
            "side": integer("Face index of the source face.", 0, 255),
            "to": { "type": "array", "items": { "type": "array", "items": { "type": "integer", "minimum": 0 }, "minItems": 2, "maxItems": 2 }, "minItems": 1, "maxItems": 4096, "description": "Faces to change, as [solid id, face index]." },
            "dry_run": boolean("Only return the new axes (default false)."),
        }, ["solid", "side", "to"];
}

fn kind_of(code: &str) -> Option<&'static str> {
    if MODEL_CODES.contains(&code) {
        Some("models")
    } else if UV_CODES.contains(&code) {
        Some("uv")
    } else if EdictConversion::from_code(code).is_some() {
        Some("edicts")
    } else {
        None
    }
}

/// The code prefixes Check for problems lists for a kind (`hp_app::links::show_problems_with_code`).
fn shown_codes(kind: &str) -> String {
    let mut codes: Vec<&str> = Vec::new();
    if matches!(kind, "all" | "models") {
        codes.extend(MODEL_CODES);
    }
    if matches!(kind, "all" | "uv") {
        codes.extend(UV_CODES);
    }
    if matches!(kind, "all" | "edicts") {
        codes.push(hp_app::links::EDICT_CODES);
    }
    codes.join(",")
}

fn problem_json(i: usize, p: &Problem) -> Value {
    let mut v = json!({
        "index": i,
        "code": p.code,
        "severity": format!("{:?}", p.severity).to_ascii_lowercase(),
        "message": p.message,
        "objects": p.objects.iter().map(|o| obj_json(*o)).collect::<Vec<_>>(),
        "faces": p.faces.len(),
        "fixable": p.fixable,
        "manual_fix_only": p.manual_fix_only(),
    });
    if EdictConversion::from_code(p.code).is_some() {
        let n = |k: usize| p.arg(k).parse::<u64>().unwrap_or(0);
        v["edicts_saved"] = json!(n(1));
        v["edicts_now"] = json!(n(2));
        v["edicts_after"] = json!(n(3));
        v["entities_removed"] = json!(n(4));
    } else if p.code == "missing_model" {
        v["suggestions"] = json!(p.arg(3).split('|').filter(|s| !s.is_empty()).collect::<Vec<_>>());
    } else if MODEL_CODES.contains(&p.code) && !p.arg(2).is_empty() {
        v["model"] = json!(p.arg(1));
        if p.code.starts_with("bad_") {
            v["index_used"] = json!(p.arg(2));
            v["available"] = json!(p.arg(3));
        } else {
            v["fix_class"] = json!(p.arg(2));
        }
    }
    v
}

fn model_fix_problems(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let kind = a.opt_enum("kind", &["all", "models", "edicts", "uv"])?.unwrap_or_else(|| "all".to_owned());
    let limit = a.opt_u64("limit", 1, hp_mcp::tools::MAX_LIST as u64)?.unwrap_or(200) as usize;
    let offset = a.opt_u64("offset", 0, u64::from(u32::MAX))?.unwrap_or(0) as usize;
    if a.opt_bool("show")?.unwrap_or(false) {
        hp_app::links::show_problems_with_code(state, &shown_codes(&kind));
    }
    let (problems, source) = super::tools_health::current_problems(state);
    let all: Vec<Value> = problems
        .iter()
        .enumerate()
        .filter(|(_, p)| kind_of(p.code).is_some_and(|k| kind == "all" || k == kind))
        .map(|(i, p)| problem_json(i, p))
        .collect();
    let saved: u64 = all.iter().filter_map(|v| v.get("edicts_saved").and_then(Value::as_u64)).sum();
    let total = all.len();
    let page: Vec<Value> = all.into_iter().skip(offset).take(limit).collect();
    Ok(ToolResult::json(json!({
        "source": source,
        "total": total,
        "edicts_saved_by_all_suggestions": saved,
        "problems": page,
    })))
}

fn preview_json(p: &FixPreview) -> Value {
    json!({
        "fixed": p.fixed,
        "edicts_before": p.edicts_before,
        "edicts_after": p.edicts_after,
        "edicts_saved": p.edicts_before.saturating_sub(p.edicts_after),
        "changes": p.changes.iter().map(|c| json!({
            "object": obj_json(c.object),
            "class_before": c.class_before,
            "class_after": c.class_after,
            "deleted": c.class_before.is_some() && c.class_after.is_none(),
            "keys": c.keys.iter().map(|(k, x, y)| json!({ "key": k, "before": x, "after": y })).collect::<Vec<_>>(),
            "outputs_before": c.outputs_before,
            "outputs_after": c.outputs_after,
            "faces_retextured": c.faces,
        })).collect::<Vec<_>>(),
    })
}

fn model_fix_apply(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let codes = a.strings("codes", 32)?;
    let dry = a.opt_bool("dry_run")?.unwrap_or(false);
    let indices: Option<Vec<usize>> = match a.get("indices") {
        None => None,
        Some(v) => Some(
            v.as_array()
                .filter(|l| l.len() <= 10_000)
                .ok_or("indices must be an array of integers")?
                .iter()
                .map(|x| x.as_u64().map(|n| n as usize).ok_or("indices must be an array of integers"))
                .collect::<Result<_, _>>()?,
        ),
    };
    if indices.is_some() == !codes.is_empty() {
        return Err("give exactly one of indices or codes".to_owned());
    }
    let (problems, _) = super::tools_health::current_problems(state);
    let chosen: Vec<Problem> = match &indices {
        Some(ix) => {
            let mut out = Vec::new();
            for i in ix {
                let p = problems
                    .get(*i)
                    .ok_or_else(|| format!("index {i} does not exist ({} problems; list them again)", problems.len()))?;
                if kind_of(p.code).is_none() {
                    return Err(format!("index {i} is a {} problem: use fix_problems for it", p.code));
                }
                out.push(p.clone());
            }
            out
        }
        None => problems
            .into_iter()
            .filter(|p| kind_of(p.code).is_some() && codes.iter().any(|c| hp_editor::glob_match(c, p.code)))
            .collect(),
    };
    let fixable: Vec<Problem> = chosen.into_iter().filter(|p| p.fixable).collect();
    if fixable.is_empty() {
        return Ok(ToolResult::json(json!({ "fixed": 0, "note": "nothing fixable among these problems" })));
    }
    if super::tools::busy(state) {
        return Err("Hammer Pro is in the middle of another edit; try again".to_owned());
    }
    let preview = state.doc.preview_fixes(&fixable).map_err(|e| e.to_string())?;
    let mut out = preview_json(&preview);
    out["asked"] = json!(fixable.len());
    out["dry_run"] = json!(dry);
    if !dry {
        let n = edit(state, "model_fix_apply", |doc| doc.fix_problems(&fixable))?;
        state.runtime.health.recheck = true;
        out["fixed"] = json!(n);
    }
    Ok(ToolResult::json(out))
}

fn face_arg(a: &Args<'_>) -> R<FaceRef> {
    let solid = a.opt_u64("solid", 1, u64::from(u32::MAX))?.ok_or("solid is required")? as u32;
    let side = a.opt_u64("side", 0, 255)?.ok_or("side is required")? as usize;
    Ok(FaceRef::new(solid, side))
}

fn numbers(v: &Value, n: usize, what: &str) -> R<Vec<f64>> {
    let a = v.as_array().filter(|a| a.len() == n).ok_or_else(|| format!("{what} must have {n} numbers"))?;
    a.iter().map(|x| x.as_f64().filter(|f| f.is_finite()).ok_or_else(|| format!("{what} must hold numbers"))).collect()
}

fn run_uv(
    state: &mut AppState,
    tool: &str,
    dry: bool,
    faces: &[FaceRef],
    f: impl FnOnce(&mut hp_editor::Document) -> hp_editor::EditResult<usize>,
) -> R<ToolResult> {
    if dry {
        if super::tools::busy(state) {
            return Err("Hammer Pro is in the middle of another edit; try again".to_owned());
        }
        let mut shown: Vec<Value> = Vec::new();
        let n = {
            let faces = faces.to_vec();
            let mut out = 0;
            state
                .doc
                .dry_run(|doc| {
                    out = f(doc)?;
                    let tmp = AppStateFaces { doc };
                    shown = tmp.axes(&faces);
                    Ok(())
                })
                .map_err(|e| e.to_string())?;
            out
        };
        return Ok(ToolResult::json(json!({ "dry_run": true, "faces_changed": n, "faces": shown })));
    }
    let n = edit(state, tool, f)?;
    Ok(ToolResult::json(json!({ "dry_run": false, "faces_changed": n, "faces": AppStateFaces { doc: &state.doc }.axes(faces) })))
}

struct AppStateFaces<'a> {
    doc: &'a hp_editor::Document,
}

impl AppStateFaces<'_> {
    fn axes(&self, faces: &[FaceRef]) -> Vec<Value> {
        faces
            .iter()
            .filter_map(|f| {
                let s = self.doc.scene().solids().get(&f.solid)?.solid.sides.get(f.side)?;
                let ax = |t: &hp_vmf::TexAxis| json!({ "axis": [t.axis.x, t.axis.y, t.axis.z], "shift": t.shift, "scale": t.scale });
                Some(json!({ "solid": f.solid, "side": f.side, "uaxis": ax(&s.uaxis), "vaxis": ax(&s.vaxis), "rotation": s.rotation }))
            })
            .collect()
    }
}

fn fit_face_texture(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let face = face_arg(a)?;
    let dry = a.opt_bool("dry_run")?.unwrap_or(false);
    let pts = a.get("points").and_then(Value::as_array).filter(|l| l.len() == 3).ok_or("points needs 3 points")?;
    let tex = a.get("texels").and_then(Value::as_array).filter(|l| l.len() == 3).ok_or("texels needs 3 pairs")?;
    let mut p = [glam::DVec3::ZERO; 3];
    let mut t = [[0.0; 2]; 3];
    for i in 0..3 {
        let v = numbers(&pts[i], 3, "a point")?;
        p[i] = glam::DVec3::new(v[0], v[1], v[2]);
        let w = numbers(&tex[i], 2, "a texel pair")?;
        t[i] = [w[0], w[1]];
    }
    run_uv(state, "fit_face_texture", dry, &[face], |doc| doc.fit_face_texture(face, p, t).map(|()| 1))
}

fn continue_texture(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let from = face_arg(a)?;
    let dry = a.opt_bool("dry_run")?.unwrap_or(false);
    let list = a.get("to").and_then(Value::as_array).ok_or("to must be a list of [solid, face]")?;
    let mut to = Vec::with_capacity(list.len());
    for v in list {
        let n = numbers(v, 2, "a face")?;
        if n[0] < 1.0 || n[0] > f64::from(u32::MAX) || n[1] < 0.0 || n[1] > 255.0 {
            return Err("a face is [solid id, face index]".to_owned());
        }
        to.push(FaceRef::new(n[0] as u32, n[1] as usize));
    }
    let shown = to.clone();
    run_uv(state, "continue_texture", dry, &shown, |doc| doc.continue_texture(from, &to))
}


#[cfg(test)]
mod tests {
    use glam::DVec3;
    use hp_editor::Owner;
    use serde_json::json;

    use super::super::semantic_tests::{err, ok};

    fn box_sides(min: DVec3, max: DVec3, shift: f64) -> Vec<hp_vmf::Side> {
        use hp_vmf::{Side, TexAxis};
        let (x0, y0, z0) = (min.x, min.y, min.z);
        let (x1, y1, z1) = (max.x, max.y, max.z);
        let v = DVec3::new;
        let floor = (DVec3::X, DVec3::NEG_Y);
        let wall_y = (DVec3::X, DVec3::NEG_Z);
        let wall_x = (DVec3::Y, DVec3::NEG_Z);
        let faces = [
            ([v(x0, y1, z1), v(x1, y1, z1), v(x1, y0, z1)], floor),
            ([v(x0, y0, z0), v(x1, y0, z0), v(x1, y1, z0)], floor),
            ([v(x1, y1, z1), v(x0, y1, z1), v(x0, y1, z0)], wall_y),
            ([v(x1, y0, z0), v(x0, y0, z0), v(x0, y0, z1)], wall_y),
            ([v(x1, y1, z0), v(x1, y0, z0), v(x1, y0, z1)], wall_x),
            ([v(x0, y1, z1), v(x0, y0, z1), v(x0, y0, z0)], wall_x),
        ];
        faces
            .iter()
            .map(|(plane, (u, w))| Side {
                plane: *plane,
                material: "CONCRETE/A".to_owned(),
                uaxis: TexAxis { axis: *u, shift, scale: 0.25 },
                vaxis: TexAxis { axis: *w, shift: 0.0, scale: 0.25 },
                ..Default::default()
            })
            .collect()
    }

    #[test]
    fn list_dry_run_and_apply() {
        let mut s = hp_app::testing::test_state();
        let a = s.doc.create_solid(box_sides(DVec3::ZERO, DVec3::splat(64.0), 0.0), Owner::World).expect("a");
        s.doc.create_solid(box_sides(DVec3::new(64.0, 0.0, 0.0), DVec3::new(128.0, 64.0, 64.0), 7.0), Owner::World).expect("b");
        let kv = |k: &str, v: &str| vec![(k.to_owned(), v.to_owned())];
        for _ in 0..2 {
            let id = s.doc.create_point_entity("logic_auto", DVec3::ZERO, &kv("spawnflags", "1")).expect("e");
            let c = hp_vmf::Connection { output: "OnMapSpawn".into(), target: "x".into(), input: "Enable".into(), ..Default::default() };
            s.doc.add_connection(&[id], &c).expect("c");
        }
        let list = ok(&mut s, "model_fix_problems", json!({}));
        let codes: Vec<&str> = list["problems"].as_array().unwrap().iter().map(|p| p["code"].as_str().unwrap()).collect();
        assert!(codes.contains(&"texture_seam") && codes.contains(&"edict_merge_logic_auto"), "{list}");
        let uv = ok(&mut s, "model_fix_problems", json!({ "kind": "uv" }));
        assert_eq!(uv["total"], 1);
        assert!(!s.ui.show_problems && s.ui.links.problems_code.is_none(), "no show: no window");
        // show: Check for problems opens on the edict optimizer's suggestions only (the Show fixes link).
        let shown = ok(&mut s, "model_fix_problems", json!({ "kind": "edicts", "show": true }));
        assert!(shown["total"].as_u64().unwrap() >= 1, "{shown}");
        assert!(s.ui.show_problems);
        assert_eq!(s.ui.links.problems_code.as_deref(), Some(hp_app::links::EDICT_CODES));
        for code in ["edict_merge_logic_auto", "edict_brush_to_detail", "edict_light_name"] {
            assert!(super::EdictConversion::from_code(code).is_some(), "{code}");
            assert!(code.starts_with(hp_app::links::EDICT_CODES));
        }
        assert_eq!(super::shown_codes("uv"), "texture_seam");
        assert!(super::shown_codes("all").contains("missing_model") && super::shown_codes("all").ends_with("edict_"));
        s.ui.show_problems = false;
        s.ui.links.problems_code = None;
        let before = hp_vmf::write(&s.doc.to_map());
        let dry = ok(&mut s, "model_fix_apply", json!({ "codes": ["edict_merge_logic_auto", "texture_seam"], "dry_run": true }));
        assert_eq!(hp_vmf::write(&s.doc.to_map()), before, "dry run changed the map");
        assert!(dry["changes"].as_array().unwrap().iter().any(|c| c["deleted"] == true));
        assert!(dry["changes"].as_array().unwrap().iter().any(|c| c["faces_retextured"].as_u64().unwrap_or(0) > 0));
        let done = ok(&mut s, "model_fix_apply", json!({ "codes": ["texture_seam"] }));
        assert_eq!(done["fixed"], 1);
        assert_ne!(hp_vmf::write(&s.doc.to_map()), before);
        let fit = ok(
            &mut s,
            "fit_face_texture",
            json!({ "solid": a, "side": 0, "points": [[0,0,64],[64,0,64],[0,64,64]], "texels": [[0,0],[256,0],[0,256]], "dry_run": true }),
        );
        assert_eq!(fit["dry_run"], true);
        let wrap = ok(&mut s, "continue_texture", json!({ "solid": a, "side": 0, "to": [[a, 2], [a, 3]] }));
        assert!(wrap["faces"].as_array().unwrap().len() == 2);
        err(&mut s, "model_fix_apply", json!({}));
    }
}
