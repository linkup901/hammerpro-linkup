use hp_app::AppState;
use hp_app::runtime::DeformBakeRequest;
use hp_deform::params::{KEY, KEY_BAKED, KEY_MODEL};
use hp_deform::{Axis, DeformParams};
use hp_mcp::protocol::ToolResult;
use hp_ui_mapping::propper::deform_bake;
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{ApplyFn, Args, Outcome, R, Worker};
use crate::dispatch::deform as dfm;

domain! { "deform";
    set_deform: Edit, "Deform a prop",
        "CSEET Deform mode: bend, twist, taper and scale (per axis) one prop non-destructively. The deform is stored \
        on the prop (keyvalues cseet_deform = the parameters, cseet_deform_model = the original model) in one \
        undo step; the editor previews it at once on a sliced copy of the model (the vertex shader deforms it, \
        the 2D views, picking and the selection box use the same math on the CPU). Order: scale, then taper, \
        then twist, then bend, in the model's own axes, around center (default the model bounds center, at its bottom on \
        Z). axis is the length of the prop (default its longest side); bend_axis the side it bends toward \
        (\"+x\", \"-x\", \"+y\"... never the axis; default the thinnest side); bend the total angle in degrees \
        spread over the range; the parts outside the range stay straight and rigid (carried along the end \
        tangent). range [from, to] gives the range as fractions of the model length along the axis (0 = \
        min end, 1 = max end); lo and hi give it in model units relative to center instead. taper changes \
        the cross section linearly over the range (1 + taper at the end). twist turns the cross section \
        about the axis (degrees, right-handed about +axis), spread over the same range: nothing turns before \
        it, the part beyond it turns rigidly by the whole angle; it turns about the middle of the model's cross \
        section. cross_cuts (default false) also cuts a \
        twisted model along its widest cross axis so wide flat faces stay planar. The bend or twist is cut into segments of \
        at most tolerance degrees (default 7.5) and a chord error of at most sagitta units (default 0.25), \
        cuts snapped onto the model's own edge loops, within a triangle budget (raised tolerance and a \
        warning when over). By default (bake true) a background bake starts: slice, deform (normals by the \
        inverse-transpose Jacobian), collision cut and re-hulled per segment, studiomdl, export to \
        models/cseet_deform/<original>_<hash>.mdl under destination (default the game folder), then the prop \
        is swapped to the baked model (its own undo step). A new edit of the same prop cancels and restarts \
        its bake. preview_only shows the deform without changing the document (end it with set_deform \
        without preview_only or clear_deform). reset starts from the neutral deform instead of the stored one. \
        Answers the stored deform, the cut plan (planes, segments, effective tolerance, triangles before and \
        estimated after, budget) and the bake status.",
        {
            "id": integer("Prop entity id (default: the one selected prop).", 1, 4_294_967_295),
            "axis": choice("Deform axis of the model.", &["x", "y", "z"]),
            "bend_axis": choice("Side the bend turns toward.", &["+x", "-x", "+y", "-y", "+z", "-z", "x", "y", "z"]),
            "bend": number("Total bend angle in degrees over the range.", -360.0, 360.0),
            "twist": number("Total twist about the axis in degrees over the range (right-handed about +axis).", -1440.0, 1440.0),
            "cross_cuts": boolean("Twist only: also cut along the widest cross axis so wide flat faces stay planar (default false)."),
            "range": vec2("[from, to]: the range as fractions 0..1 of the model length along the axis."),
            "lo": number("Range start along the axis, model units from center.", -100_000.0, 100_000.0),
            "hi": number("Range end along the axis, model units from center.", -100_000.0, 100_000.0),
            "taper": number("Cross-section change over the range (0 none, -0.5 half size at the end).", -0.99, 10.0),
            "scale": vec3("Scale along the model's x, y and z."),
            "center": vec3("Deform origin in model space."),
            "tolerance": number("Most degrees of bend or twist per segment (default 7.5).", 0.5, 90.0),
            "sagitta": number("Most chord error in units at the outer radius (default 0.25, 0 off).", 0.0, 1000.0),
            "reset": boolean("Start from the neutral deform of the model instead of the stored one."),
            "preview_only": boolean("Only preview, do not change the document (default false)."),
            "bake": boolean("Start the background bake and swap the prop when done (default true)."),
            "destination": string("Absolute content folder for the baked model (default the game folder)."),
        }, [];
    get_deform: Read, "Read the deform of a prop",
        "CSEET Deform mode: the deform stored on a prop (parameters, original model, whether the prop uses its \
        baked model), what the editor preview shows (cut planes, reused loops, segments, effective tolerance, \
        triangles before and after, budget, deformed bounds), the budget readout of the Deform panel \
        (projected triangles against the budget, cut count, degrees per segment asked and used, collision \
        pieces, level ok / near / over, warnings) and the background bake (stage, progress, \
        triangles and collision pieces before and after, collision method, warnings, error, swapped).",
        {
            "id": integer("Prop entity id (default: the one selected prop).", 1, 4_294_967_295),
        }, [];
    clear_deform: Edit, "Remove the deform of a prop",
        "CSEET Deform mode: puts the original model back on the prop and removes the deform keyvalues \
        (cseet_deform, cseet_deform_model, cseet_deform_baked), one undo step. Baked model files stay on disk.",
        {
            "id": integer("Prop entity id (default: the one selected prop).", 1, 4_294_967_295),
        }, [];
    bake_deform: Edit, "Bake the deform of a prop",
        "CSEET Deform mode: (re)starts the background bake of a prop's stored deform (same as the bake that \
        set_deform starts). swap (default true) swaps the prop to the baked model when done, one undo step. \
        Poll get_deform for the progress.",
        {
            "id": integer("Prop entity id (default: the one selected prop).", 1, 4_294_967_295),
            "destination": string("Absolute content folder for the baked model (default the game folder)."),
            "swap": boolean("Swap the prop to the baked model when done (default true)."),
        }, [];
    deform_roundtrip: Editor, "Round-trip gate of a prop model",
        "CSEET Deform mode gate: reads the prop's original model natively (mdl/vvd/vtx/phy, like Combine \
        props), writes it back undeformed (SMD + QC) and compiles it with the configured model compiler into \
        destination (models/cseet_deform/<original>_roundtrip.mdl), then reads the compiled model back and \
        compares vertex and triangle counts and bounds with the original. pass is true when the triangles \
        match and the bounds agree within 0.05 units. Changes nothing in the map.",
        {
            "id": integer("Prop entity id (default: the one selected prop).", 1, 4_294_967_295),
            "destination": string("Absolute content folder for the round-trip model."),
        }, ["destination"];
    show_deform: Editor, "Show the Deform mode panel",
        "Opens or closes the Deform mode panel (Tools > Props > Deform mode): the deform of the selected prop \
        with live preview sliders, the cut and triangle budget and the bake progress.",
        {
            "open": boolean("Open (default true) or close the panel."),
        }, [];
}

fn target(state: &AppState, a: &Args<'_>) -> R<u32> {
    match a.opt_u64("id", 1, u64::from(u32::MAX))? {
        Some(id) => Ok(id as u32),
        None => hp_app::actions::selected_prop(state).ok_or_else(|| "give id or select one prop".to_owned()),
    }
}

fn params_json(p: &DeformParams) -> Value {
    json!({
        "axis": p.axis.name(),
        "bend_axis": format!("{}{}", if p.bend_negative { "-" } else { "+" }, p.bend_axis.name()),
        "bend": p.bend,
        "twist": p.twist,
        "cross_cuts": p.cross_cuts,
        "twist_pivot": p.twist_pivot.to_array(),
        "lo": p.lo,
        "hi": p.hi,
        "taper": p.taper,
        "scale": p.scale.to_array(),
        "center": p.center.to_array(),
        "tolerance": p.tolerance,
        "sagitta": p.sagitta,
        "keyvalue": p.to_kv(),
    })
}

fn deform_json(state: &AppState, id: u32) -> R<Value> {
    let e = dfm::prop(state, id)?;
    let stored = dfm::stored(&e);
    let mut v = json!({
        "id": id,
        "model": e.get("model").unwrap_or_default(),
        "original_model": dfm::original(&e),
        "deform": stored.as_ref().map(params_json),
        "baked": dfm::is_baked(&e),
        "baked_hash": e.get(KEY_BAKED),
        "keys": {
            KEY: e.get(KEY),
            KEY_MODEL: e.get(KEY_MODEL),
        },
    });
    if let Some(info) = state.assets.deform_preview_info(id) {
        v["preview"] = json!({
            "planes": info.planes,
            "cross_planes": info.cross_planes,
            "segments": info.segments,
            "reused_loops": info.reused_loops,
            "effective_tolerance": info.effective_tolerance,
            "reason": info.reason,
            "triangles_before": info.triangles_before,
            "triangles_after": info.triangles_after,
            "estimate": info.estimate,
            "budget": info.budget,
            "over_budget": info.over_budget,
            "bounds": info.bounds.map(|(a, b)| json!([a, b])),
        });
    }
    if let (Some(p), Some(fs)) = (stored.as_ref(), state.assets.fs())
        && !dfm::is_baked(&e)
        && let Ok(src) = deform_bake::load_source(fs, &dfm::original(&e), &e)
    {
        let pos: Vec<glam::DVec3> = src.mesh.verts.iter().map(|v| v.pos).collect();
        let plan = hp_deform::plan_cuts(p, &pos, &src.mesh.tris, 0);
        let pieces = deform_bake::projected_pieces(&src, p.axis.unit(), &plan, dfm::MAX_PIECES);
        v["plan"] = json!({
            "planes": plan.planes,
            "cross_axis": plan.cross_axis.and_then(Axis::from_index).map(Axis::name),
            "cross_planes": plan.cross_planes,
            "collision_pieces": { "before": pieces.0, "cut": pieces.1, "kept": pieces.2, "max": dfm::MAX_PIECES },
            "segments": plan.segments,
            "reused_loops": plan.reused,
            "effective_tolerance": plan.effective_tolerance,
            "reason": plan.reason,
            "triangles": plan.triangles,
            "estimate": plan.estimate,
            "budget": plan.budget,
            "over_budget": plan.over_budget,
            "warning": plan.over_budget.then(|| format!(
                "over the triangle budget ({}): tolerance raised to {:.1} degrees", plan.budget, plan.effective_tolerance)),
        });
    }
    let budget = crate::dispatch::deform_panel::budget_readout(
        state.assets.deform_preview_info(id).as_ref(),
        v["plan"]["collision_pieces"]["cut"].as_u64().map(|n| n as usize),
    );
    if let Some(b) = budget {
        v["budget"] = budget_json(&b);
    }
    if let Some(s) = dfm::status_of(state, id) {
        v["bake"] = json!({
            "model": s.model,
            "stage": s.stage,
            "progress": s.fraction,
            "running": s.running,
            "swapped": s.swapped,
            "error": s.error,
            "triangles_before": s.triangles_before,
            "triangles_after": s.triangles_after,
            "pieces_before": s.pieces_before,
            "pieces_after": s.pieces_after,
            "collision": s.collision,
            "warnings": s.warnings,
            "destination": s.destination.as_ref().map(|d| d.display().to_string()),
            "seconds": s.seconds,
        });
    }
    Ok(v)
}

fn budget_json(b: &crate::dispatch::deform_panel::BudgetReadout) -> Value {
    json!({
        "projected_triangles": b.projected,
        "triangles_before": b.before,
        "budget": b.budget,
        "fraction": b.fraction,
        "cut_planes": b.planes,
        "cross_planes": b.cross_planes,
        "segments": b.segments,
        "degrees_per_segment": b.effective,
        "tolerance_asked": b.tolerance,
        "tolerance_raised": b.raised,
        "collision_pieces": b.pieces,
        "max_collision_pieces": dfm::MAX_PIECES,
        "level": b.level.name(),
        "warnings": b.warnings,
    })
}

fn destination(a: &Args<'_>) -> R<Option<std::path::PathBuf>> {
    match a.opt_str("destination", 1024)? {
        None => Ok(None),
        Some(d) => {
            let p = local_path(d)?;
            if !p.is_absolute() {
                return Err("destination must be an absolute folder".to_owned());
            }
            Ok(Some(p))
        }
    }
}

fn set_deform(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = target(state, a)?;
    let e = dfm::prop(state, id)?;
    let bounds = dfm::model_bounds(state, &e)?;
    let mut p = match dfm::stored(&e) {
        Some(p) if a.opt_bool("reset")? != Some(true) => p,
        _ => DeformParams::for_bounds(bounds.0, bounds.1),
    };
    if let Some(axis) = a.opt_enum("axis", &["x", "y", "z"])? {
        let ax = Axis::parse(&axis).unwrap_or_default();
        if ax != p.axis {
            p.axis = ax;
            let i = ax.index();
            p.lo = bounds.0[i] - p.center[i];
            p.hi = bounds.1[i] - p.center[i];
            if p.bend_axis == ax {
                p.bend_axis = Axis::from_index((i + 1) % 3).unwrap_or(Axis::X);
            }
            p.twist_pivot = p.middle_pivot(bounds.0, bounds.1);
        }
    }
    if let Some(b) = a.opt_enum("bend_axis", &["+x", "-x", "+y", "-y", "+z", "-z", "x", "y", "z"])? {
        p.bend_negative = b.starts_with('-');
        p.bend_axis = Axis::parse(b.trim_start_matches(['+', '-'])).unwrap_or(Axis::X);
        if p.bend_axis == p.axis {
            return Err("bend_axis must differ from axis".to_owned());
        }
    }
    if a.get("axis").is_some() || a.get("bend_axis").is_some() {
        p.center_on_bend_axis(bounds.0, bounds.1);
    }
    if let Some(v) = a.opt_f64("bend", -360.0, 360.0)? {
        p.bend = v;
    }
    if let Some(v) = a.opt_f64("twist", -1440.0, 1440.0)? {
        p.twist = v;
    }
    if let Some(v) = a.opt_bool("cross_cuts")? {
        p.cross_cuts = v;
    }
    if p.has_twist() {
        p.ensure_twist_pivot(bounds.0, bounds.1);
    }
    if let Some(r) = a.get("range") {
        let arr: Vec<f64> = r.as_array().map(|x| x.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
        if arr.len() != 2 || arr.iter().any(|f| !(0.0..=1.0).contains(f)) {
            return Err("range must be [from, to] with fractions from 0 to 1".to_owned());
        }
        p.set_range_fraction(bounds.0, bounds.1, arr[0], arr[1]);
    }
    if let Some(v) = a.opt_f64("lo", -100_000.0, 100_000.0)? {
        p.lo = v;
    }
    if let Some(v) = a.opt_f64("hi", -100_000.0, 100_000.0)? {
        p.hi = v;
    }
    if let Some(v) = a.opt_f64("taper", -0.99, 10.0)? {
        p.taper = v;
    }
    if let Some(v) = a.opt_vec3("scale")? {
        if v.min_element() < 0.01 || v.max_element() > 100.0 {
            return Err("scale must be from 0.01 to 100 on each axis".to_owned());
        }
        p.scale = v;
    }
    if let Some(v) = a.opt_vec3("center")? {
        p.center = v;
    }
    if let Some(v) = a.opt_f64("tolerance", 0.5, 90.0)? {
        p.tolerance = v;
    }
    if let Some(v) = a.opt_f64("sagitta", 0.0, 1000.0)? {
        p.sagitta = v;
    }
    let p = p.clamped();
    if a.opt_bool("preview_only")? == Some(true) {
        state.assets.set_deform_preview(id, Some(p));
        let mut v = deform_json(state, id)?;
        v["previewing"] = params_json(&p);
        return Ok(ToolResult::json(v));
    }
    let bake = a.opt_bool("bake")?.unwrap_or(true);
    let request = bake.then(|| -> R<DeformBakeRequest> { Ok(DeformBakeRequest { prop: id, destination: destination(a)?, swap: true }) });
    let request = request.transpose()?;
    dfm::set_deform(state, id, p, request)?;
    Ok(ToolResult::json(deform_json(state, id)?))
}

fn get_deform(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = target(state, a)?;
    Ok(ToolResult::json(deform_json(state, id)?))
}

fn clear_deform(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = target(state, a)?;
    let cleared = dfm::clear_deform(state, id)?;
    let mut v = deform_json(state, id)?;
    v["cleared"] = json!(cleared);
    Ok(ToolResult::json(v))
}

fn bake_deform(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = target(state, a)?;
    let e = dfm::prop(state, id)?;
    if dfm::stored(&e).is_none() {
        return Err(format!("prop {id} has no deform (set_deform first)"));
    }
    if hp_compile::sandbox::is_sandboxed() {
        return Err("automated runs do not compile models".to_owned());
    }
    let swap = a.opt_bool("swap")?.unwrap_or(true);
    dfm::request_bake(state, DeformBakeRequest { prop: id, destination: destination(a)?, swap });
    let mut v = deform_json(state, id)?;
    v["queued"] = json!(true);
    Ok(ToolResult::json(v))
}

fn deform_roundtrip(state: &mut AppState, a: &Args<'_>) -> R<Outcome> {
    let id = target(state, a)?;
    let e = dfm::prop(state, id)?;
    let dest = destination(a)?.ok_or("destination is required")?;
    if hp_compile::sandbox::is_sandboxed() {
        return Err("automated runs do not compile models".to_owned());
    }
    let fs = state.assets.fs().cloned().ok_or("the game content is not loaded")?;
    let exe = dfm::model_compiler(state)?;
    let args = state.settings.compile.model_compiler_args.clone();
    Ok(Worker::spawn_then("deform_roundtrip", move || {
        let original = dfm::original(&e);
        let src = match deform_bake::load_source(&fs, &original, &e) {
            Ok(s) => s,
            Err(err) => return (ToolResult::error(format!("deform_roundtrip: {err}")), None),
        };
        let started = std::time::Instant::now();
        let (lines, built) = dfm::bake_blocking(&fs, &e, None, dest.clone(), None, &exe, &args, None, None);
        let (plan, _) = match built {
            Ok(b) => b,
            Err(err) => {
                let tail: Vec<String> = lines.iter().rev().take(30).rev().map(|(_, l)| l.clone()).collect();
                return (ToolResult::error(format!("deform_roundtrip: {err}\n{}", tail.join("\n"))), None);
            }
        };
        let back = deform_bake::with_folder(&fs, &dest).and_then(|f| deform_bake::model_stats(&f, &format!("models/{}.mdl", plan.model)));
        let orig_stats = deform_bake::model_stats(&fs, &original);
        let (back, orig_stats) = match (back, orig_stats) {
            (Ok(b), Ok(o)) => (b, o),
            (Err(err), _) | (_, Err(err)) => return (ToolResult::error(format!("deform_roundtrip: {err}")), None),
        };
        let d = |x: (glam::DVec3, glam::DVec3), y: (glam::DVec3, glam::DVec3)| {
            (x.0 - y.0).abs().max_element().max((x.1 - y.1).abs().max_element())
        };
        let bounds_error = d(back.bounds, orig_stats.bounds);
        let pass = back.triangles == orig_stats.triangles && bounds_error <= 0.05;
        let b = |x: (glam::DVec3, glam::DVec3)| json!([x.0.to_array(), x.1.to_array()]);
        let body = json!({
            "pass": pass,
            "original": original,
            "roundtrip_model": format!("models/{}.mdl", plan.model),
            "exported_to": dest.display().to_string(),
            "compiler": exe.display().to_string(),
            "decompiler": "hp_mdl (native mdl/vvd/vtx/phy reader, as Combine props)",
            "original_stats": { "vertices": orig_stats.vertices, "triangles": orig_stats.triangles, "bounds": b(orig_stats.bounds), "materials": orig_stats.materials },
            "roundtrip_stats": { "vertices": back.vertices, "triangles": back.triangles, "bounds": b(back.bounds), "materials": back.materials },
            "source_triangles": src.triangles(),
            "bounds_error": bounds_error,
            "collision_pieces": [plan.pieces_before, plan.pieces_after],
            "seconds": started.elapsed().as_secs_f32(),
        });
        let apply: ApplyFn = Box::new(move |state: &mut AppState| {
            for (s, line) in lines {
                state.console.push(s, line);
            }
            None
        });
        (ToolResult::json(body), Some(apply))
    }))
}

fn show_deform(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let open = a.opt_bool("open")?.unwrap_or(true);
    state.runtime.lab.deform.panel_open = open;
    Ok(ToolResult::json(json!({ "open": open })))
}
