//! CSEET: links between windows that show the same data from two sides, so one feature does not have to
//! live in two places: Budget panel <-> Map information > Limits, Map information > Models <-> Map assets,
//! the edict advice of Map information <-> the edict optimizer's fixes in Check for problems.
//!
//! A link is a request kept in `state.ui.links`; the window it points at takes it on its next frame. The
//! buttons and the MCP tools (`set_budget_panel` `open_limits`, `model_inventory` `show_in`,
//! `model_fix_problems` `show`) call the same functions.

use crate::state::{AppState, RightTab};

/// Dock tab of the Budget panel (`hammerpro::dispatch::budget::TAB`).
pub const BUDGET_TAB: &str = "budget";
/// Dock tab of Map assets (`hp_ui_mapping::mapassets::TAB`).
pub const MAP_ASSETS_TAB: &str = "map_assets";
/// Code prefix of the edict optimizer's problems.
pub const EDICT_CODES: &str = "edict_";

/// Requests waiting for their window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Links {
    /// Map information opens on its Limits tab.
    pub map_info_limits: bool,
    /// Map information opens on its Models tab, filtered to this model path.
    pub map_info_model: Option<String>,
    /// The Map assets tab lists this model (every source, Models group, filtered to its path).
    pub map_assets_model: Option<String>,
    /// Check for problems lists only the problems whose code starts with this prefix.
    pub problems_code: Option<String>,
}

/// A model path as both lists write it: forward slashes, lower case, no surrounding space.
pub fn model_key(model: &str) -> String {
    model.trim().replace('\\', "/").to_ascii_lowercase()
}

/// Budget panel -> Map information > Limits.
pub fn open_limits(state: &mut AppState) {
    state.ui.show_map_info = true;
    state.ui.links.map_info_limits = true;
}

/// Map information > Limits -> Budget panel (shown and brought to the front of the dock).
pub fn open_budget(state: &mut AppState) {
    if !state.settings.budget.show_panel {
        state.settings.budget.show_panel = true;
        state.settings_dirty = true;
    }
    state.ui.right_tab = RightTab::Package(BUDGET_TAB);
}

/// Map information > Models -> Map assets: the files, sources and pack tick of one model.
pub fn show_model_in_assets(state: &mut AppState, model: &str) {
    if !state.settings.content.show_map_assets {
        state.settings.content.show_map_assets = true;
        state.settings_dirty = true;
    }
    state.ui.right_tab = RightTab::Package(MAP_ASSETS_TAB);
    state.ui.links.map_assets_model = Some(model_key(model));
}

/// Map assets -> Map information > Models: the count, classes, static prop share and flags of one model.
pub fn show_model_in_inventory(state: &mut AppState, model: &str) {
    state.ui.show_map_info = true;
    state.ui.links.map_info_limits = false;
    state.ui.links.map_info_model = Some(model_key(model));
}

/// Opens Check for problems listing only the problems whose code starts with `prefix`.
pub fn show_problems_with_code(state: &mut AppState, prefix: &str) {
    state.ui.show_problems = true;
    state.ui.links.problems_code = Some(prefix.trim().to_ascii_lowercase());
}

/// Map information > Limits (edict advice) -> the edict optimizer's fixes.
pub fn show_edict_fixes(state: &mut AppState) {
    show_problems_with_code(state, EDICT_CODES);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_set_the_window_and_the_request() {
        let mut s = crate::testing::test_state();
        assert_eq!(s.ui.links, Links::default());
        open_limits(&mut s);
        assert!(s.ui.show_map_info && s.ui.links.map_info_limits);
        s.settings.budget.show_panel = false;
        s.settings_dirty = false;
        open_budget(&mut s);
        assert!(s.settings.budget.show_panel && s.settings_dirty);
        assert_eq!(s.ui.right_tab, RightTab::Package(BUDGET_TAB));
        s.settings.content.show_map_assets = false;
        show_model_in_assets(&mut s, " Models\\Props\\Crate.MDL ");
        assert!(s.settings.content.show_map_assets);
        assert_eq!(s.ui.right_tab, RightTab::Package(MAP_ASSETS_TAB));
        assert_eq!(s.ui.links.map_assets_model.as_deref(), Some("models/props/crate.mdl"));
        show_model_in_inventory(&mut s, "models/a.mdl");
        assert!(!s.ui.links.map_info_limits, "the newer request wins");
        assert_eq!(s.ui.links.map_info_model.as_deref(), Some("models/a.mdl"));
        s.ui.show_problems = false;
        show_edict_fixes(&mut s);
        assert!(s.ui.show_problems);
        assert_eq!(s.ui.links.problems_code.as_deref(), Some(EDICT_CODES));
    }
}