//! CSEET: the Budget panel and the in-game performance budget over MCP.

use glam::DVec3;
use hp_app::AppState;
use hp_app::budget;
use hp_editor::limits::Limit;
use hp_editor::limits::view_cost::{Metric, ViewCost, ViewPoint};
use hp_mcp::protocol::ToolResult;
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, R, obj_json};

domain! { "budget";
    get_budget_panel: Read, "Budget panel",
        "The Budget panel (View > Budget): every engine limit of the active limit profile (with a maximum), its \
        live estimate, the last compile's exact count when the BSP is known, the maximum, the share, its colour \
        (green, yellow from 80%, red over 100%, like the status bar gauge), whether it is pinned, its change since \
        the map was opened, its recent history (sparkline) and its biggest users. Also the panel's state (shown, \
        pins, only-above threshold, sort) and the 3D camera's performance estimate when the panel or overlay runs.",
        {
            "all": boolean("List every limit, ignoring the panel's only-above filter (default true)."),
            "top": integer("Biggest users listed per limit (default 5).", 0, 50),
        }, [];
    set_budget_panel: Editor, "Change the Budget panel",
        "Show or hide the Budget panel, pin or unpin limits (ids from get_budget_panel), set the only-above \
        threshold (percent, 0 lists every limit), sort by percent or engine order, expand a limit's biggest users, \
        select a limit's biggest users in the map. Saved in the settings (budget.*). open_limits opens Map \
        information on its Limits tab (the panel's button: the same limits as a list, see get_map_limits).",
        {
            "show": boolean("Show (true) or hide (false) the panel."),
            "pin": strings("Limit ids to pin.", 32),
            "unpin": strings("Limit ids to unpin.", 32),
            "min_percent": number("Only list limits at or above this percent (0: all).", 0.0, 150.0),
            "sort_by_percent": boolean("Sort by percent used (false: engine order)."),
            "expand": strings("Limit ids whose biggest users the panel lists.", 32),
            "select_users_of": string("Select the biggest users of this limit in the map."),
            "open_limits": boolean("Open Map information on its Limits tab."),
        }, [];
    get_view_cost: Read, "In-game cost of a view",
        "Estimated in-game cost of a view: visible world faces and triangles (PVS of the compiled BSP when known, \
        else frustum and distance with the fog controller's farz), static props and their triangles (LOD by \
        distance), dynamic and physics props, draw calls (unique world materials + meshes of visible props), \
        texture memory of the visible materials, switchable and dynamic lights reaching the view, particle \
        systems in range; each metric's level against the thresholds (ok, warn, over). Default: the 3D camera; \
        point (+ optional direction, or all_directions) for another spot. The scene is built in the background \
        from the live checks: call again when it answers building.",
        {
            "point": vec3("Eye position (default: the 3D camera)."),
            "direction": vec3("View direction (default: the 3D camera's, or +X with a point)."),
            "all_directions": boolean("Count everything around the eye, not just the view cone."),
            "fov": number("Vertical field of view in degrees (default: the 3D camera's).", 10.0, 170.0),
        }, [];
    get_cost_heatmap: Read, "Performance heatmap",
        "The performance heatmap (Map > Performance heatmap): eye-height samples over the map's floors on a grid, \
        each with the worst of four views, its worst metric and share of the red threshold. run starts sampling \
        in the background (low priority, like the live checks); call again for the result. worst lists the N \
        worst spots; jump moves the 3D camera to the worst spot of that rank (1 = worst).",
        {
            "run": boolean("Sample the map again now (background)."),
            "worst": integer("Worst spots listed (default 10).", 0, 500),
            "cells": boolean("Also list every sample (default false)."),
            "cell": number("Grid cell size in units for the next run (saved as budget.heat_cell).", 64.0, 16384.0),
            "jump": integer("Move the 3D camera to the worst spot of this rank.", 1, 500),
            "show": boolean("Colour the 2D top view by the heatmap."),
        }, [];
    set_perf_thresholds: Editor, "Performance budget thresholds",
        "Change the yellow (warn) and red (max) thresholds of the performance budget metrics (world_tris, \
        static_props, prop_tris, dynamic_props, draw_calls, texture_mb, lights, particles), reset them to the \
        SDK 2013 defaults, or switch the 3D overlay. Returns every threshold. Saved in the settings (budget.*).",
        {
            "metric": choice("Metric to change.", &["world_tris", "static_props", "prop_tris", "dynamic_props", "draw_calls", "texture_mb", "lights", "particles"]),
            "warn": number("Yellow from this value.", 0.0, 1.0e9),
            "max": number("Red from this value.", 0.0, 1.0e9),
            "reset": boolean("Back to the SDK 2013 defaults."),
            "overlay": boolean("Show the overlay in the 3D views."),
        }, [];
}

fn level_name(l: hp_editor::limits::view_cost::Level) -> &'static str {
    match l {
        hp_editor::limits::view_cost::Level::Ok => "ok",
        hp_editor::limits::view_cost::Level::Warn => "warn",
        hp_editor::limits::view_cost::Level::Over => "over",
    }
}

fn colour(f: f64) -> &'static str {
    if f > 1.0 {
        "red"
    } else if f >= hp_editor::limits::LIMIT_WARNING {
        "yellow"
    } else {
        "green"
    }
}

fn limit_ids(a: &Args<'_>, key: &str) -> R<Vec<Limit>> {
    let Some(v) = a.get(key) else { return Ok(Vec::new()) };
    let list = v.as_array().ok_or(format!("{key} must be an array of limit ids"))?;
    list.iter()
        .map(|x| {
            let s = x.as_str().unwrap_or("");
            Limit::from_id(s).ok_or(format!("unknown limit \"{s}\" (ids: {})", Limit::ALL.map(Limit::id).join(", ")))
        })
        .collect()
}

fn thresholds_json(state: &AppState) -> Value {
    let t = state.settings.budget.thresholds();
    Value::Object(
        Metric::ALL
            .into_iter()
            .map(|m| {
                let [w, x] = t.get(m);
                (m.id().to_owned(), json!({ "warn": w, "max": x }))
            })
            .collect(),
    )
}

fn cost_json(state: &AppState, v: &ViewPoint, c: &ViewCost) -> Value {
    let t = state.settings.budget.thresholds();
    let metrics: serde_json::Map<String, Value> = Metric::ALL
        .into_iter()
        .map(|m| {
            let val = c.value(m);
            let [w, x] = t.get(m);
            let level = level_name(t.level(m, val));
            (m.id().to_owned(), json!({ "value": (val * 10.0).round() / 10.0, "warn": w, "max": x, "level": level }))
        })
        .collect();
    json!({
        "eye": [v.eye.x, v.eye.y, v.eye.z],
        "direction": v.forward.map(|f| json!([f.x, f.y, f.z])),
        "visibility": c.source.id(),
        "metrics": metrics,
        "world_faces": c.world_faces,
        "world_tris": c.world_tris,
        "displacements": c.displacements,
        "displacement_tris": c.displacement_tris,
        "static_props": c.static_props,
        "static_prop_tris": c.static_prop_tris,
        "dynamic_props": c.dynamic_props,
        "physics_props": c.physics_props,
        "dynamic_prop_tris": c.dynamic_prop_tris,
        "draw_calls": c.draw_calls,
        "world_materials": c.world_materials,
        "texture_bytes": c.texture_bytes,
        "switchable_lights": c.switchable_lights,
        "dynamic_lights": c.dynamic_lights,
        "particles": c.particles,
        "unknown_models": c.unknown_models,
        "top_props": c.top_props.iter().map(|(o, n)| json!({ "object": obj_json(*o), "triangles": n })).collect::<Vec<_>>(),
        "lights": c.lights_seen.iter().map(|o| obj_json(*o)).collect::<Vec<_>>(),
        "particle_systems": c.particles_seen.iter().map(|o| obj_json(*o)).collect::<Vec<_>>(),
    })
}

fn panel_json(state: &AppState, all: bool, top: usize) -> Value {
    let s = &state.settings.budget;
    let rows: Vec<Value> = budget::rows(state, all)
        .iter()
        .map(|r| {
            json!({
                "limit": r.limit.id(),
                "estimated": r.used,
                "exact_last_compile": r.exact,
                "max": r.max,
                "fraction": (r.fraction * 1000.0).round() / 1000.0,
                "colour": colour(r.fraction),
                "bytes": r.limit.is_bytes(),
                "pinned": r.pinned,
                "since_open": r.delta,
                "history": r.history,
                "expanded": state.runtime.budget.expanded.contains(&r.limit),
                "top": r.top.iter().take(top).map(|(o, n)| json!({ "object": obj_json(*o), "uses": n })).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "shown": s.show_panel,
        "profile": state.runtime.health.profile.id(),
        "checking": state.runtime.health.checking,
        "up_to_date": state.runtime.health.checks.as_ref().is_some_and(|c| c.serial == state.doc.content_serial()),
        "pins": s.pins,
        "min_percent": s.min_percent,
        "sort_by_percent": s.sort_by_percent,
        "limits": rows,
        "view": state.runtime.budget.view.as_ref().map(|(v, c)| cost_json(state, v, c)),
        "overlay": s.perf_overlay,
    })
}

fn get_budget_panel(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let all = a.opt_bool("all")?.unwrap_or(true);
    let top = a.opt_u64("top", 0, 50)?.unwrap_or(5) as usize;
    if state.runtime.health.checks.is_none() {
        hp_app::runtime::HealthRuntime::check_now(state);
    }
    Ok(ToolResult::json(panel_json(state, all, top)))
}

fn set_budget_panel(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let pin = limit_ids(a, "pin")?;
    let unpin = limit_ids(a, "unpin")?;
    let expand = limit_ids(a, "expand")?;
    let select = match a.opt_str("select_users_of", 64)? {
        Some(s) => Some(Limit::from_id(s).ok_or(format!("unknown limit \"{s}\""))?),
        None => None,
    };
    let min = a.opt_f64("min_percent", 0.0, 150.0)?;
    let sort = a.opt_bool("sort_by_percent")?;
    let show = a.opt_bool("show")?;
    let s = &mut state.settings.budget;
    if let Some(show) = show {
        s.show_panel = show;
    }
    for l in pin {
        s.set_pinned(l.id(), true);
    }
    for l in unpin {
        s.set_pinned(l.id(), false);
    }
    if let Some(p) = min {
        s.min_percent = p as f32;
    }
    if let Some(b) = sort {
        s.sort_by_percent = b;
    }
    if show == Some(true) {
        state.ui.right_tab = hp_app::state::RightTab::Package("budget");
    }
    state.settings_dirty = true;
    for l in expand {
        state.runtime.budget.expanded.insert(l);
    }
    if state.runtime.health.checks.is_none() {
        hp_app::runtime::HealthRuntime::check_now(state);
    }
    let mut selected = 0;
    if let Some(l) = select {
        let objs: Vec<_> = state
            .runtime
            .health
            .checks
            .as_ref()
            .and_then(|c| c.limits.iter().find(|u| u.limit == l))
            .map(|u| u.top.iter().map(|(o, _)| *o).collect())
            .unwrap_or_default();
        budget::select(state, &objs);
        selected = objs.len();
    }
    let open_limits = a.opt_bool("open_limits")?.unwrap_or(false);
    if open_limits {
        hp_app::links::open_limits(state);
    }
    let mut out = panel_json(state, true, 5);
    out["selected"] = json!(selected);
    if open_limits {
        out["opened"] = json!("map_info_limits");
    }
    Ok(ToolResult::json(out))
}

fn get_view_cost(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let cam = state.cameras.cam3d;
    let point = a.opt_vec3("point")?;
    let dir = a.opt_vec3("direction")?;
    let fov = a.opt_f64("fov", 10.0, 170.0)?.unwrap_or(cam.fov_y_deg);
    let eye = point.unwrap_or(cam.pos);
    let forward = if a.opt_bool("all_directions")?.unwrap_or(false) {
        None
    } else {
        Some(dir.unwrap_or(if point.is_some() { DVec3::X } else { cam.forward() }).normalize_or(DVec3::X))
    };
    let v = ViewPoint { eye, forward, fov_y_deg: fov, aspect: 16.0 / 9.0 };
    match budget::view_cost_at(state, &v) {
        Ok(c) => {
            let scene = state.runtime.budget.scene.clone();
            let mut out = cost_json(state, &v, &c);
            out["building"] = json!(false);
            let h = &state.runtime.health;
            let compiled = h.vis.as_ref().zip(h.costs.as_ref()).and_then(|(vis, costs)| {
                let visible = vis.visible_from(vis.cluster_at(eye)?)?;
                Some(costs.cost(&visible))
            });
            out["compiled_pvs"] = compiled.map_or(Value::Null, |c| {
                json!({
                    "faces": c.faces,
                    "triangles": c.triangles,
                    "displacements": c.displacements,
                    "static_props": c.props,
                    "overlays": c.overlays,
                    "note": "Everything in the eye's PVS of the compiled BSP, in every direction, no back-face or distance cull. Displacements are not in the BSP leaf face lists, so they are not counted here: compare with world_tris - displacement_tris.",
                })
            });            out["scene"] = json!({
                "faces": scene.as_ref().map_or(0, |s| s.face_count()),
                "props": scene.as_ref().map_or(0, |s| s.prop_count()),
                "unknown_models": scene.as_ref().map_or(0, |s| s.unknown_models()),
                "farz": scene.as_ref().and_then(|s| s.farz),
                "compiled_visibility": scene.as_ref().is_some_and(|s| s.has_vis()),
                "up_to_date": scene.as_ref().is_some_and(|s| s.serial == state.doc.content_serial()),
            });
            Ok(ToolResult::json(out))
        }
        Err(note) => Ok(ToolResult::json(json!({ "building": true, "note": note }))),
    }
}

fn heat_cell_json(c: &hp_editor::limits::view_cost::HeatCell) -> Value {
    let values: serde_json::Map<String, Value> =
        Metric::ALL.iter().zip(c.values.iter()).map(|(m, v)| (m.id().to_owned(), json!((v * 10.0).round() / 10.0))).collect();
    json!({
        "eye": [c.eye.x.round(), c.eye.y.round(), c.eye.z.round()],
        "yaw": c.yaw,
        "score": (c.score * 1000.0).round() / 1000.0,
        "worst_metric": c.worst.id(),
        "values": values,
    })
}

fn get_cost_heatmap(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let worst = a.opt_u64("worst", 0, 500)?.unwrap_or(10) as usize;
    let cells = a.opt_bool("cells")?.unwrap_or(false);
    let jump = a.opt_u64("jump", 1, 500)?;
    if let Some(c) = a.opt_f64("cell", 64.0, 16384.0)? {
        state.settings.budget.heat_cell = c as f32;
        state.settings_dirty = true;
    }
    if let Some(show) = a.opt_bool("show")? {
        state.settings.budget.heat_view = show;
        state.settings_dirty = true;
    }
    state.runtime.budget.wanted_until = Some(std::time::Instant::now() + budget::MCP_WANT);
    if a.opt_bool("run")?.unwrap_or(false) {
        state.runtime.budget.heat_request = true;
    }
    let h = state.runtime.budget.heatmap.clone();
    if let (Some(rank), Some(h)) = (jump, &h) {
        let list = h.worst(rank as usize);
        let c = list.get(rank as usize - 1).ok_or(format!("the heatmap has {} samples", h.cells.len()))?;
        budget::jump_to(state, c.eye, c.yaw);
    }
    let b = &state.runtime.budget;
    Ok(ToolResult::json(json!({
        "running": b.heat_running() || b.heat_request,
        "scene_ready": b.scene.is_some(),
        "ready": h.is_some(),
        "up_to_date": h.is_some() && b.heatmap_serial == state.doc.content_serial(),
        "cell": h.as_ref().map(|h| h.cell),
        "samples": h.as_ref().map_or(0, |h| h.cells.len()),
        "worst": h.as_ref().map(|h| h.worst(worst).into_iter().map(heat_cell_json).collect::<Vec<_>>()),
        "cells": if cells { h.as_ref().map(|h| h.cells.iter().map(heat_cell_json).collect::<Vec<_>>()) } else { None },
        "shown_in_top_view": state.settings.budget.heat_view,
    })))
}

fn set_perf_thresholds(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let reset = a.opt_bool("reset")?.unwrap_or(false);
    let warn = a.opt_f64("warn", 0.0, 1.0e9)?;
    let max = a.opt_f64("max", 0.0, 1.0e9)?;
    let metric = a.opt_enum("metric", &Metric::ALL.map(Metric::id))?;
    let overlay = a.opt_bool("overlay")?;
    if metric.is_none() && (warn.is_some() || max.is_some()) {
        return Err("warn and max need a metric".into());
    }
    let s = &mut state.settings.budget;
    if reset {
        s.set_thresholds(&hp_editor::limits::view_cost::Thresholds::default());
    }
    if let Some(m) = metric {
        let m = Metric::from_id(&m).ok_or("unknown metric")?;
        s.set_metric(m, warn, max);
    }
    if let Some(o) = overlay {
        s.perf_overlay = o;
    }
    state.settings_dirty = true;
    Ok(ToolResult::json(json!({ "thresholds": thresholds_json(state), "overlay": state.settings.budget.perf_overlay })))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::semantic_tests::{err, ok};

    #[test]
    fn panel_view_cost_heatmap_and_thresholds() {
        let mut s = hp_app::testing::test_state();
        let p = ok(&mut s, "get_budget_panel", json!({}));
        assert!(p["limits"].as_array().unwrap().iter().any(|l| l["limit"] == "edicts"));
        let p = ok(&mut s, "set_budget_panel", json!({ "show": true, "pin": ["planes"], "min_percent": 120, "expand": ["brushsides"] }));
        assert_eq!(p["shown"], true);
        assert_eq!(p["limits"][0]["limit"], "planes");
        err(&mut s, "set_budget_panel", json!({ "pin": ["nope"] }));
        let start = std::time::Instant::now();
        let v = loop {
            hp_app::runtime::HealthRuntime::tick(&mut s);
            hp_app::budget::tick(&mut s);
            let v = ok(&mut s, "get_view_cost", json!({ "point": [0, 0, 64], "all_directions": true }));
            if v["building"] == false {
                break v;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(60));
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert!(v["metrics"]["draw_calls"]["level"].is_string());
        ok(&mut s, "get_cost_heatmap", json!({ "run": true, "cell": 256 }));
        let start = std::time::Instant::now();
        loop {
            hp_app::budget::tick(&mut s);
            let h = ok(&mut s, "get_cost_heatmap", json!({ "worst": 3 }));
            if h["ready"] == true {
                break;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(60));
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let t = ok(&mut s, "set_perf_thresholds", json!({ "metric": "draw_calls", "warn": 10, "max": 20, "overlay": true }));
        assert_eq!(t["thresholds"]["draw_calls"]["max"], 20.0);
        err(&mut s, "set_perf_thresholds", json!({ "warn": 3 }));
        let t = ok(&mut s, "set_perf_thresholds", json!({ "reset": true }));
        assert_eq!(t["thresholds"]["draw_calls"]["max"], 3000.0);
    }
}
