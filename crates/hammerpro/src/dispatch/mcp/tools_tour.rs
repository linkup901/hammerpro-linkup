//! CSEET: MCP control of View > Show / hide (every viewport overlay), the guided tutorials and the overlay hints.

use hp_app::AppState;
use hp_app::tour::{self, Move};
use hp_app::view_overlays::{self, OverlayItem};
use hp_mcp::protocol::ToolResult;
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, R};

domain! { "view overlays and tutorials";
    list_view_overlays: Read, "View overlays",
        "Every overlay and helper the 2D and 3D views can draw (View > Show / hide, \"What's on screen\"): id, \
        group, label, one-line explanation, whether it is on, whether it can be switched now, its shortcut, the \
        value Hammer++ starts with (null: not a Hammer++ overlay) and whether stock Hammer++ has it. Also \
        whether the Show / hide window is open and whether hints are off.",
        {}, [];
    set_view_overlay: Editor, "Show or hide a view overlay",
        "Switch one overlay by id (from list_view_overlays), exactly like its checkbox in View > Show / hide. \
        Overlays switched through a menu action change on the next frame.",
        {
            "id": string("Overlay id, for example io_lines, path_lines, radius_spheres, grid_1024, fps."),
            "on": boolean("Show (true) or hide (false)."),
        }, ["id", "on"];
    apply_hammerpp_overlay_defaults: Editor, "Hammer++ overlay defaults",
        "The Hammer++ defaults button of View > Show / hide: show what Hammer++ shows at start and hide the \
        Hammer Pro extras. Returns how many overlays changed.",
        {}, [];
    show_overlays_panel: Editor, "Open or close View > Show / hide",
        "Open or close the \"What's on screen\" window.",
        { "open": boolean("Open (default true) or close.") }, [];
    list_tutorials: Read, "Tutorials",
        "The guided tutorial tracks (Help > Tutorials) with their steps, the saved progress of each (step to \
        resume at, finished or not), the running track and step, and the tour and hint options.",
        {}, [];
    start_tutorial: Editor, "Start a tutorial",
        "Start a tutorial track (hammerpp, whats_new, turn_off) from its first step, or resume where it stopped. \
        Steps whose target widget is not on screen are skipped by the editor.",
        {
            "track": string("Track id from list_tutorials."),
            "resume": boolean("Resume at the saved step (default false: start over)."),
        }, ["track"];
    step_tutorial: Editor, "Move in the running tutorial",
        "Next, back, or skip (ends the tour and keeps its progress, like the Skip button). Returns the step \
        shown now, or running false when the tour ended.",
        { "move": choice("Where to go.", &["next", "back", "skip"]) }, ["move"];
    stop_tutorial: Editor, "Stop the tutorial",
        "End the running tutorial and keep its progress so it can resume.",
        {}, [];
    set_tutorial_options: Editor, "Tutorial and hint options",
        "Turn the first-open overlay hints on or off (\"No hints\"), show every hint again, and set \"Don't show \
        again\" for the tour offered after the setup assistant. Only the given options change.",
        {
            "hints": boolean("Show first-open overlay hints (false = No hints)."),
            "reset_hints": boolean("Forget which hints were shown, so each shows again."),
            "dont_offer": boolean("Don't offer the tour after the setup assistant."),
        }, [];
}

fn item_json(state: &AppState, item: &OverlayItem) -> Value {
    json!({
        "id": item.id,
        "group": format!("{:?}", item.group).to_lowercase(),
        "label": item.label(),
        "description": item.tip(),
        "on": item.is_on(state),
        "enabled": item.enabled(state),
        "shortcut": item.shortcut(state).map(|sc| hp_app::actions::shortcut_label(&sc)),
        "hammerpp_default": item.hammerpp,
        "in_hammerpp": item.in_hammerpp,
        "hint_shown": state.settings.tour.hints_seen.contains(item.id),
    })
}

fn list_view_overlays(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    let items: Vec<Value> = view_overlays::items().iter().map(|i| item_json(state, i)).collect();
    Ok(ToolResult::json(json!({
        "overlays": items,
        "panel_open": state.ui.show_overlays_panel,
        "hints": !state.settings.tour.no_hints,
        "hammerpp_only_available": view_overlays::hammerpp_only_hook().is_some(),
    })))
}

fn set_view_overlay(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = a.str("id", 64)?;
    let on = a.opt_bool("on")?.ok_or("on is required")?;
    let item = view_overlays::find(id).ok_or_else(|| format!("no overlay {id:?} (see list_view_overlays)"))?;
    if !item.enabled(state) {
        return Err(format!("{id} cannot be switched now"));
    }
    let before = item.is_on(state);
    item.set(state, on);
    Ok(ToolResult::json(json!({ "id": id, "was_on": before, "on": on, "changed": before != on })))
}

fn apply_hammerpp_overlay_defaults(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    let changed = view_overlays::apply_hammerpp_defaults(state);
    Ok(ToolResult::json(json!({ "changed": changed })))
}

fn show_overlays_panel(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    state.ui.show_overlays_panel = a.opt_bool("open")?.unwrap_or(true);
    Ok(ToolResult::json(json!({ "open": state.ui.show_overlays_panel })))
}

fn running_json(state: &AppState) -> Value {
    match tour::current(state) {
        Some((t, s)) => json!({
            "running": true,
            "track": t.id,
            "step": state.ui.tour.step,
            "steps": t.steps.len(),
            "step_id": s.id,
            "target": s.target,
            "title": s.title.get(hp_app::i18n::lang()),
            "body": tour::step_body(s, hp_app::i18n::lang()).map(|b| tour::expand_keys(state, b)),
        }),
        None => json!({ "running": false }),
    }
}

fn list_tutorials(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    let lang = hp_app::i18n::lang();
    let progress = tour::progress(state);
    let tracks: Vec<Value> = tour::tours()
        .tracks
        .iter()
        .map(|t| {
            let p = progress.iter().find(|p| p.0 == t.id);
            json!({
                "id": t.id,
                "title": t.title.get(lang),
                "summary": t.summary.get(lang),
                "steps": t.steps.iter().map(|s| json!({
                    "id": s.id,
                    "target": s.target,
                    "title": s.title.get(lang),
                    "requires": s.requires,
                    "feature_present": s.requires.as_deref().is_none_or(tour::has_feature),
                })).collect::<Vec<_>>(),
                "resume_at": p.map_or(0, |p| p.1),
                "done": p.is_some_and(|p| p.3),
            })
        })
        .collect();
    Ok(ToolResult::json(json!({
        "tracks": tracks,
        "current": running_json(state),
        "hints": !state.settings.tour.no_hints,
        "dont_offer": state.settings.tour.dont_offer,
        "offer_shown": state.ui.tour.offer,
    })))
}

fn start_tutorial(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let track = a.str("track", 64)?.to_owned();
    let resume = a.opt_bool("resume")?.unwrap_or(false);
    tour::start(state, &track, resume)?;
    Ok(ToolResult::json(running_json(state)))
}

fn step_tutorial(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    if state.ui.tour.track.is_none() {
        return Err("no tutorial is running (start_tutorial)".into());
    }
    let m = match a.opt_enum("move", &["next", "back", "skip"])?.as_deref() {
        Some("back") => Move::Back,
        Some("skip") => Move::Skip,
        _ => Move::Next,
    };
    tour::step(state, m);
    Ok(ToolResult::json(running_json(state)))
}

fn stop_tutorial(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    let was = state.ui.tour.track.clone();
    tour::stop(state);
    Ok(ToolResult::json(json!({ "stopped": was, "progress": state.settings.tour.progress })))
}

fn set_tutorial_options(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let t = &mut state.settings.tour;
    if let Some(h) = a.opt_bool("hints")? {
        t.no_hints = !h;
    }
    if a.opt_bool("reset_hints")?.unwrap_or(false) {
        t.hints_seen.clear();
    }
    if let Some(d) = a.opt_bool("dont_offer")? {
        t.dont_offer = d;
    }
    state.settings_dirty = true;
    let t = &state.settings.tour;
    Ok(ToolResult::json(json!({ "hints": !t.no_hints, "hints_seen": t.hints_seen, "dont_offer": t.dont_offer })))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::semantic_tests::ok;

    #[test]
    fn overlays_and_tutorials_over_mcp() {
        let _lang = hp_app::testing::lang_lock();
        let mut s = hp_app::testing::test_state();
        let v = ok(&mut s, "list_view_overlays", json!({}));
        assert!(v["overlays"].as_array().unwrap().iter().any(|o| o["id"] == "io_lines"));
        let v = ok(&mut s, "set_view_overlay", json!({ "id": "path_lines", "on": false }));
        assert_eq!(v["changed"], true);
        assert!(!s.settings.overlays.path_lines);
        ok(&mut s, "set_view_overlay", json!({ "id": "fps", "on": true }));
        assert!(ok(&mut s, "apply_hammerpp_overlay_defaults", json!({}))["changed"].as_u64().unwrap() >= 2);
        assert!(s.settings.overlays.path_lines && !s.settings.view.show_fps);
        ok(&mut s, "show_overlays_panel", json!({}));
        assert!(s.ui.show_overlays_panel);

        let v = ok(&mut s, "start_tutorial", json!({ "track": "hammerpp" }));
        assert_eq!(v["step_id"], "welcome");
        let v = ok(&mut s, "step_tutorial", json!({ "move": "next" }));
        assert_eq!(v["step"], 1);
        ok(&mut s, "stop_tutorial", json!({}));
        let v = ok(&mut s, "list_tutorials", json!({}));
        assert_eq!(v["current"]["running"], false);
        assert_eq!(v["tracks"][0]["resume_at"], 1);
        let v = ok(&mut s, "start_tutorial", json!({ "track": "hammerpp", "resume": true }));
        assert_eq!(v["step"], 1);
        assert_eq!(ok(&mut s, "step_tutorial", json!({ "move": "skip" }))["running"], false);

        ok(&mut s, "set_tutorial_options", json!({ "hints": false, "dont_offer": true }));
        assert!(s.settings.tour.no_hints && s.settings.tour.dont_offer);
        ok(&mut s, "set_tutorial_options", json!({ "hints": true }));
        assert!(!s.settings.tour.no_hints);
    }
}
