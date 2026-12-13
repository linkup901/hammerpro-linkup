use hp_app::layout::{LayoutPreset, collapsible_groups};
use hp_app::{AppState, t};
use hp_mcp::protocol::ToolResult;
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, R};

const PRESETS: &[&str] = &["hammerpro", "hammer", "hammerpp", "hammerppdark", "custom"];

domain! { "layout";
    get_layout: Read, "GUI layout",
        "The CSEET GUI layout (Settings > Interface): preset (hammerpro, hammer for classic Hammer, hammerpp, hammerppdark for Hammer++ with the dark theme, or \
        custom after a hand change), base (the preset that reset goes back to), hammerpp_only (\"Show only \
        Hammer++ features\": the extras groups are folded), hammer_grey (the Windows grey look), the folded and \
        open group ids, the keymap preset and camera controls, the theme and the 2D/3D background and selection \
        colours.",
        {}, [];
    set_layout: Editor, "Switch the GUI layout",
        "Apply a layout preset live, like Settings > Interface or the first-run setup: menus, toolbar order, \
        tool palette, 2x2 views (3D top-left, Top, Front, Side), dock, status bar, colours, theme, shortcuts and \
        camera controls. preset custom keeps the current layout and marks it custom. reset true applies the base \
        preset again (\"Reset layout to preset\") and folds the groups. hammer_grey turns the grey look on or off.",
        {
            "preset": choice("Layout preset.", PRESETS),
            "reset": boolean("Apply the base preset again and fold the extras groups."),
            "hammer_grey": boolean("The Windows grey look of Hammer (light theme)."),
        }, [];
    list_layout_groups: Read, "Collapsible extras groups",
        "Every collapsible group of Hammer Pro / CSEET-only GUI: id (stable), label, place (tool_palette, toolbar, \
        dock, status_bar, menu_bar), widget_id (egui id salt of its checkbox), open (drawn now), and its tools, \
        actions and widgets (toolbar item, dock tab, status segment or menu ids).",
        {}, [];
    set_layout_group: Editor, "Open or fold an extras group",
        "Open (open true) or fold (open false) one collapsible group by id (list_layout_groups). Folding a group \
        while every group is shown turns on hammerpp_only with the other groups open. The layout becomes custom.",
        {
            "id": string("Group id, like extras.spline_tools."),
            "open": boolean("Show the group."),
        }, ["id", "open"];
    set_hammerpp_only: Editor, "Show only Hammer++ features",
        "Turn the \"Show only Hammer++ features\" switch on or off: on folds every extras group that was not \
        opened again by hand, so the editor looks like Hammer++.",
        {
            "on": boolean("Show only Hammer++ features."),
        }, ["on"];
}

fn layout_json(state: &AppState) -> Value {
    let s = &state.settings;
    let l = &s.layout;
    let (open, folded): (Vec<&str>, Vec<&str>) =
        collapsible_groups().iter().map(|g| g.id).partition(|id| l.group_shown(id));
    json!({
        "preset": l.preset.id(),
        "preset_label": t!(l.preset.label_key()),
        "base": l.reset_target().id(),
        "hammerpp_only": l.hammerpp_only,
        "hammer_grey": l.hammer_grey,
        "open_groups": open,
        "folded_groups": folded,
        "keymap_preset": format!("{:?}", s.workflow.keymap_preset),
        "nav_scheme": format!("{:?}", s.workflow.nav_scheme),
        "theme": format!("{:?}", s.ui.theme),
        "quadrants": s.ui.quadrants,
        "background_2d": s.view.background_2d,
        "background_3d": s.view.background_3d,
        "selection_color": s.view.selection_color,
        "toolbar_order": s.workflow.toolbar_order,
    })
}

fn get_layout(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    Ok(ToolResult::json(layout_json(state)))
}

fn set_layout(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let preset = a.opt_enum("preset", PRESETS)?;
    let reset = a.opt_bool("reset")?.unwrap_or(false);
    let grey = a.opt_bool("hammer_grey")?;
    if preset.is_none() && !reset && grey.is_none() {
        return Err("give preset, reset or hammer_grey".to_owned());
    }
    if let Some(p) = preset.as_deref().and_then(LayoutPreset::from_id) {
        hp_ui_shell::layout::apply_layout(state, p);
    }
    if reset {
        hp_ui_shell::layout::reset_layout(state);
    }
    if let Some(on) = grey {
        hp_ui_shell::layout::set_hammer_grey(state, on);
    }
    Ok(ToolResult::json(layout_json(state)))
}

fn list_layout_groups(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    let l = &state.settings.layout;
    let groups: Vec<Value> = collapsible_groups()
        .iter()
        .map(|g| {
            json!({
                "id": g.id,
                "label": t!(g.label_key),
                "place": g.place.id(),
                "widget_id": g.widget_id(),
                "open": l.group_shown(g.id),
                "tools": g.tools.iter().map(|t| format!("{t:?}")).collect::<Vec<_>>(),
                "actions": g.actions.iter().map(|a| a.id()).collect::<Vec<_>>(),
                "widgets": g.widgets,
            })
        })
        .collect();
    Ok(ToolResult::json(json!({ "hammerpp_only": l.hammerpp_only, "groups": groups })))
}

fn set_layout_group(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = a.str("id", 64)?;
    let open = a.opt_bool("open")?.unwrap_or(true);
    if !hp_ui_shell::layout::set_group_open(state, id, open) {
        let ids: Vec<&str> = collapsible_groups().iter().map(|g| g.id).collect();
        return Err(format!("unknown group {id} (expected: {})", ids.join(", ")));
    }
    Ok(ToolResult::json(layout_json(state)))
}

fn set_hammerpp_only(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let on = a.opt_bool("on")?.unwrap_or(true);
    hp_ui_shell::layout::set_hammerpp_only(state, on);
    Ok(ToolResult::json(layout_json(state)))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::semantic_tests::ok;

    #[test]
    fn layout_tools() {
        let _lang = hp_app::testing::lang_lock();
        let mut s = hp_app::testing::test_state();
        assert_eq!(ok(&mut s, "get_layout", json!({}))["preset"], "hammerpro");
        let v = ok(&mut s, "set_layout", json!({ "preset": "hammerpp" }));
        assert_eq!(v["preset"], "hammerpp");
        assert_eq!(v["hammerpp_only"], true);
        assert_eq!(v["background_2d"], json!([0, 0, 0]));
        let g = ok(&mut s, "list_layout_groups", json!({}));
        assert!(g["groups"].as_array().unwrap().iter().any(|g| g["id"] == "extras.spline_tools" && g["open"] == false));
        let v = ok(&mut s, "set_layout_group", json!({ "id": "extras.spline_tools", "open": true }));
        assert_eq!(v["preset"], "custom");
        assert!(v["open_groups"].as_array().unwrap().contains(&json!("extras.spline_tools")));
        let v = ok(&mut s, "set_layout", json!({ "reset": true }));
        assert_eq!(v["preset"], "hammerpp");
        let v = ok(&mut s, "set_hammerpp_only", json!({ "on": false }));
        assert_eq!(v["hammerpp_only"], false);
        assert_eq!(v["folded_groups"], json!([]));
        let v = ok(&mut s, "set_layout", json!({ "preset": "hammerppdark" }));
        assert_eq!(v["preset"], "hammerppdark");
        assert_eq!(v["hammer_grey"], false);
        assert_eq!(v["hammerpp_only"], true);
        assert_eq!(v["theme"], "Dark");
        ok(&mut s, "set_layout_group", json!({ "id": "extras.spline_tools", "open": true }));
        let v = ok(&mut s, "set_layout", json!({ "reset": true }));
        assert_eq!(v["preset"], "hammerppdark");
        assert_eq!(v["theme"], "Dark", "reset keeps it dark");
        assert_eq!(ok(&mut s, "get_layout", json!({}))["base"], "hammerppdark");
        ok(&mut s, "set_layout", json!({ "preset": "hammerpro" }));
        hp_app::theme::set_hammer_grey(false);
    }
}
