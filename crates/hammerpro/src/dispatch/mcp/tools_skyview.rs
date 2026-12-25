//! CSEET: `show_sky_alignment`: the Sky alignment window, its overlay, "3D skybox in place" and the camera spots of
//! the check, so that an AI can take the same views as the user (then `screenshot_view` or `screenshot_window`).
//! The check itself and its fixes: the sky alignment tools of `tools_skyalign`.

use hp_app::{AppState, sky_view};
use hp_editor::sky_align::{SkyFixKind, SkyFixRequest};
use hp_mcp::protocol::ToolResult;
use serde_json::json;

use super::semantic::*;
use super::tools::{Args, R, v3};

const MAX_INDEX: i64 = 1_000_000;
const PREVIEWS: [&str; 11] =
    ["none", "all", "plant_props", "extend_map_water", "match_water", "offset_ground", "offset_camera", "match_edge", "drop_props", "remove_inside_props", "fill_holes"];

domain! { "sky alignment view";
    show_sky_alignment: Editor, "Show the sky alignment check",
        "Shows how well the 3D skybox continues the map, for looking at it with screenshot_view: opens (or closes) \
        the Sky alignment window, switches the coloured edge marks and the 3D skybox drawn in its real place around \
        the map, and flies the 3D camera to a finding or to a stop of the walk around the map's edge (player height, \
        looking out). Checks the map first when it changed. Returns the summary, the finding or the stop, the \
        camera, and how many findings and stops there are. Indices start at 0; findings are in the order of the \
        report, worst first.",
        {
            "open": boolean("Open or close the window (left out: as it is, opened when nothing else is given)."),
            "overlay": boolean("Keep the marks on without the window."),
            "game_look": boolean("Show the 3D views as in the game, to judge the seam: no tool brushes, helpers or marks, the 3D skybox behind the world, map and sky_camera fog."),
            "sky_in_place": boolean("Draw the 3D skybox at its real size around the map instead of as a background."),
            "finding": integer("Fly to this finding.", 0, MAX_INDEX),
            "close_up": boolean("With finding: fly close to it with the 3D skybox in place (default false: from the map's edge at player height)."),
            "edge_position": integer("Fly to this stop of the walk around the edge.", 0, MAX_INDEX),
            "preview_fix": choice("Plan this repair and draw it as green lines (all: run every repair and show the result); nothing is kept (none: drop the planned repair).", &PREVIEWS),
            "with_fix": boolean("Compare: show the map with the planned repair (true) or as it was (false), from the same camera. Nothing is kept: closing the window or none takes it out."),
        }, [];
}

fn show_sky_alignment(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let finding = a.opt_u64("finding", 0, MAX_INDEX as u64)?.map(|i| i as usize);
    let stop = a.opt_u64("edge_position", 0, MAX_INDEX as u64)?.map(|i| i as usize);
    if finding.is_some() && stop.is_some() {
        return Err("give finding or edge_position, not both".to_owned());
    }
    let (open, overlay, in_place) = (a.opt_bool("open")?, a.opt_bool("overlay")?, a.opt_bool("sky_in_place")?);
    let close_up = a.opt_bool("close_up")?.unwrap_or(false);
    let fix = a.opt_enum("preview_fix", &PREVIEWS)?;
    let with_fix = a.opt_bool("with_fix")?;
    if fix.is_some() {
        sky_view::cancel_fix(state);
    }
    let report = sky_view::ensure(state).map_err(|e| sky_view::error_text(e).to_owned())?;
    let stops = state.runtime.sky_align.stops.len();
    if finding.is_some_and(|i| i >= report.findings.len()) {
        return Err(format!("there are {} findings (0 is the first)", report.findings.len()));
    }
    if stop.is_some_and(|i| i >= stops) {
        return Err(format!("the walk has {stops} stops (0 is the first)"));
    }
    let nothing_else = a.get("game_look").is_none() && fix.is_none() && with_fix.is_none() && overlay.is_none() && in_place.is_none() && finding.is_none() && stop.is_none();
    if let Some(on) = open.or(nothing_else.then_some(true)) {
        state.ui.show_sky_align = on;
    }
    let s = &mut state.settings.sky_align;
    let before = *s;
    s.overlay = overlay.unwrap_or(s.overlay);
    s.in_place = in_place.unwrap_or(s.in_place);
    state.settings_dirty |= state.settings.sky_align != before;
    state.runtime.sky_align.playing = false;
    if let Some(on) = a.opt_bool("game_look")? {
        state.runtime.render.game_look = on;
    }
    let mut out = json!({
        "summary": sky_view::summary(&report),
        "findings": report.findings.len(),
        "edge_positions": stops,
    });
    if let Some(i) = finding {
        sky_view::go_to_finding(state, i, close_up);
        let f = &report.findings[i];
        out["finding"] = json!({
            "index": i, "kind": f.kind.name(), "severity": f.severity.name(), "value": f.value,
            "text": sky_view::describe(state, f), "world_pos": v3(f.world_pos), "sky_pos": v3(f.sky_pos),
        });
    }
    if let Some(i) = stop {
        sky_view::go_to_stop(state, i);
        let s = &report.samples[state.runtime.sky_align.stops[i]];
        out["edge"] = json!({
            "index": i, "world_pos": v3(s.world_pos), "step": s.delta, "fits": s.status == hp_editor::sky_align::EdgeStatus::Ok,
        });
    }
    if let Some(kind) = fix.as_deref().and_then(SkyFixKind::parse) {
        // The plan lives as long as the window or the marks are on.
        state.ui.show_sky_align |= !state.settings.sky_align.overlay;
        sky_view::preview_fix(state, SkyFixRequest::new(kind));
    }
    if fix.as_deref() == Some("all") {
        state.ui.show_sky_align |= !state.settings.sky_align.overlay;
        sky_view::preview_all(state)?;
    }
    if let Some(on) = with_fix {
        if state.runtime.sky_align.preview.is_none() {
            return Err("plan a repair first with preview_fix".to_owned());
        }
        sky_view::show_fix(state, on)?;
    }
    if let Some(p) = &state.runtime.sky_align.preview {
        out["planned_fix"] = json!({
            "kind": if p.all.is_some() { "all" } else { p.request.kind.name() }, "changes": p.changes(), "skipped": p.plan.skipped.len(),
            "shown": sky_view::fix_shown(state),
        });
    }
    let c = &state.cameras.cam3d;
    out["camera_3d"] = json!({ "position": v3(c.pos), "yaw": c.yaw_deg, "pitch": c.pitch_deg });
    out["open"] = json!(state.ui.show_sky_align);
    out["overlay"] = json!(sky_view::overlay_on(state));
    out["game_look"] = json!(state.runtime.render.game_look);
    out["sky_in_place"] = json!(state.settings.sky_align.in_place);
    Ok(ToolResult::json(out))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::semantic_tests::{err, ok};

    #[test]
    fn the_tool_opens_the_window_and_flies_there() {
        let mut s = hp_app::testing::test_state();
        s.doc = hp_editor::Document::new_empty();
        assert!(err(&mut s, "show_sky_alignment", json!({})).contains("sky_camera"));
        s.doc = hp_editor::Document::from_map(hp_vmf::parse(&hp_app::sky_view::sample_vmf(210.0)).expect("vmf"));
        let r = ok(&mut s, "show_sky_alignment", json!({}));
        assert_eq!((&r["open"], &r["overlay"]), (&json!(true), &json!(true)), "{r}");
        let r = ok(&mut s, "show_sky_alignment", json!({ "open": false, "sky_in_place": true }));
        assert_eq!((&r["open"], &r["overlay"], &r["sky_in_place"]), (&json!(false), &json!(false), &json!(true)));
        assert!(s.sky_in_place());
        err(&mut s, "show_sky_alignment", json!({ "finding": 999_999 }));
        err(&mut s, "show_sky_alignment", json!({ "finding": 0, "edge_position": 0 }));
        if r["edge_positions"].as_u64().unwrap() > 0 {
            let e = ok(&mut s, "show_sky_alignment", json!({ "edge_position": 0 }));
            assert!(e["edge"]["world_pos"].is_array(), "{e}");
            assert_eq!(e["open"], false, "the window stays as it is");
        }
    }
}
