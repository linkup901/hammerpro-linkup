use hp_app::layout::{LayoutLevel, LayoutPreset, NAME_SIZES, collapsible_groups};
use hp_app::{AppState, t};
use hp_mcp::protocol::ToolResult;
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, R};

const PRESETS: &[&str] = &["hammerpro", "hammer", "hammerpp", "hammerppdark", "custom"];
const LEVELS: &[&str] = &["beginner", "hammerpp", "advanced"];
const AUTO: &[&str] = &["auto", "on", "off"];
const TABS: &[&str] = &["everyday", "precision", "terrain", "light", "scenes", "checks"];

domain! { "layout";
    get_layout: Read, "GUI layout",
        "The CSEET GUI layout (Settings > Interface): preset (hammerpro, hammer for classic Hammer, hammerpp, hammerppdark for Hammer++ with the dark theme, or \
        custom after a hand change), base (the preset that reset goes back to), hammerpp_only (\"Show only \
        Hammer++ features\": the extras groups are folded), hammer_grey (the Windows grey look), the folded and \
        open group ids, the keymap preset and camera controls, the theme and the 2D/3D background and selection \
        colours. Also level (what is shown: beginner, hammerpp or advanced), icon_names and name_size (the short \
        names under the icons), hover_help, original_icons and properties_popup (auto, on or off, with \
        original_icons_on and properties_popup_on for what that means now), hammer_dock and toolbar_tab.",
        {}, [];
    set_layout: Editor, "Switch the GUI layout",
        "Apply a layout preset live, like Settings > Interface or the first-run setup: menus, toolbar order, \
        tool palette, 2x2 views (3D top-left, Top, Front, Side), dock, status bar, colours, theme, shortcuts and \
        camera controls. preset custom keeps the current layout and marks it custom. reset true applies the base \
        preset again (\"Reset layout to preset\") and folds the groups. hammer_grey turns the grey look on or off. \
        level only shows and hides things (Beginner, Hammer++, Advanced): shortcuts, camera and colours stay. The \
        other options are those of Settings > Interface. A preset is applied first, then the options.",
        {
            "preset": choice("Layout preset.", PRESETS),
            "reset": boolean("Apply the base preset again and fold the extras groups."),
            "hammer_grey": boolean("The Windows grey look of Hammer (light theme)."),
            "level": choice("How much is shown.", LEVELS),
            "icon_names": boolean("Short names under the icons of the tool palette and the toolbar."),
            "name_size": integer("Size of the names: 6, 7 or 8.", 6, 8),
            "hover_help": boolean("The box that explains an icon when the mouse rests on it."),
            "original_icons": choice("The icons of the user's own Hammer. auto: only in Beginner.", AUTO),
            "hammer_dock": boolean("The right side like Hammer++."),
            "properties_popup": choice("Entity properties in their own window. auto: not in Advanced.", AUTO),
            "toolbar_tab": choice("The toolbar tab of Advanced.", TABS),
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

fn auto_id(v: Option<bool>) -> &'static str {
    match v {
        None => "auto",
        Some(true) => "on",
        Some(false) => "off",
    }
}

fn opt_auto(a: &Args<'_>, key: &str) -> R<Option<Option<bool>>> {
    Ok(a.opt_enum(key, AUTO)?.map(|v| match v.as_str() {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }))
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
        "level": l.level().id(),
        "icon_names": l.icon_names,
        "name_size": l.name_size,
        "hover_help": l.hover_help,
        "original_icons": auto_id(l.original_icons),
        "original_icons_on": l.use_original_icons(),
        "hammer_dock": l.hammer_dock,
        "properties_popup": auto_id(l.properties_popup),
        "properties_popup_on": l.use_properties_popup(),
        "toolbar_tab": l.toolbar_tab,
    })
}

fn get_layout(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    Ok(ToolResult::json(layout_json(state)))
}

fn set_layout(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let preset = a.opt_enum("preset", PRESETS)?;
    let reset = a.opt_bool("reset")?.unwrap_or(false);
    let grey = a.opt_bool("hammer_grey")?;
    let level = a.opt_enum("level", LEVELS)?.as_deref().and_then(LayoutLevel::from_id);
    let tab = a.opt_enum("toolbar_tab", TABS)?;
    let names = a.opt_bool("icon_names")?;
    let size = a.opt_u64("name_size", u64::from(NAME_SIZES[0]), u64::from(NAME_SIZES[2]))?;
    let help = a.opt_bool("hover_help")?;
    let icons = opt_auto(a, "original_icons")?;
    let dock = a.opt_bool("hammer_dock")?;
    let popup = opt_auto(a, "properties_popup")?;
    let options = names.is_some() || size.is_some() || help.is_some() || icons.is_some() || dock.is_some();
    let options = options || popup.is_some();
    if preset.is_none() && !reset && grey.is_none() && level.is_none() && tab.is_none() && !options {
        return Err("give preset, reset, hammer_grey, level, toolbar_tab or an option".to_owned());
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
    if let Some(level) = level {
        hp_ui_shell::layout::set_level(state, level);
    }
    if let Some(tab) = tab {
        hp_ui_shell::toolbar::set_tab(state, &tab);
    }
    if options {
        let l = &mut state.settings.layout;
        l.icon_names = names.unwrap_or(l.icon_names);
        l.name_size = size.and_then(|n| u8::try_from(n).ok()).unwrap_or(l.name_size);
        l.hover_help = help.unwrap_or(l.hover_help);
        l.original_icons = icons.unwrap_or(l.original_icons);
        l.hammer_dock = dock.unwrap_or(l.hammer_dock);
        l.properties_popup = popup.unwrap_or(l.properties_popup);
        state.settings_dirty = true;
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
    fn the_level_and_the_icon_options() {
        let _lang = hp_app::testing::lang_lock();
        let mut s = hp_app::testing::test_state();
        let v = ok(&mut s, "get_layout", json!({}));
        assert_eq!(
            (&v["level"], &v["original_icons"], &v["name_size"]),
            (&json!("advanced"), &json!("auto"), &json!(7))
        );
        let keys = v["keymap_preset"].clone();
        let v = ok(&mut s, "set_layout", json!({ "level": "beginner" }));
        assert_eq!(v["level"], "beginner");
        assert_eq!(v["keymap_preset"], keys, "a level keeps the shortcuts");
        assert_eq!((&v["original_icons_on"], &v["properties_popup_on"]), (&json!(true), &json!(true)));
        let v = ok(
            &mut s,
            "set_layout",
            json!({ "level": "advanced", "toolbar_tab": "scenes", "icon_names": false, "name_size": 8, "hover_help": false,
                "original_icons": "on", "hammer_dock": false, "properties_popup": "off" }),
        );
        assert_eq!((&v["level"], &v["toolbar_tab"]), (&json!("advanced"), &json!("scenes")));
        assert_eq!((&v["icon_names"], &v["name_size"], &v["hover_help"]), (&json!(false), &json!(8), &json!(false)));
        assert_eq!((&v["original_icons"], &v["properties_popup"]), (&json!("on"), &json!("off")));
        assert_eq!(v["hammer_dock"], false);
        assert!(s.settings_dirty);
        for tab in super::TABS {
            assert!(hp_ui_shell::toolbar::set_tab(&mut s, tab), "{tab}");
        }
        assert_eq!(super::TABS.len(), hp_ui_shell::toolbar::TABS.len() + 1);
    }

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
