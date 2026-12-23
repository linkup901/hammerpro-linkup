//! CSEET: the Map assets side of the window links (`hp_app::links`). Map information > Models and the Models
//! group of this tab list the same models with different columns (counts, limits and flags there; files,
//! sources and pack ticks here), so each row can jump to the other list. Kept here so `view.rs` only carries
//! two one-line hooks.

use egui::Ui;
use hp_app::{AppState, links, t};
use hp_fs::deps::DepKind;

use super::MapAssetsPanel;
use super::model::{AssetTree, Group, Item, Show};

fn slot() -> egui::Id {
    egui::Id::unique("hp_cseet_map_assets_show_in_models")
}

/// Row menu of a model: "Show in Models". A row is drawn without the app state, so the request waits in
/// the egui memory until `take` runs (the next frame).
pub(super) fn row_menu(ui: &mut Ui, tree: &AssetTree, item: Item) {
    if !matches!(tree.kind(item), DepKind::Model) {
        return;
    }
    if ui.button(t!("links.show_in_models")).on_hover_text(t!("links.show_in_models_tip")).clicked() {
        let name = tree.name(item).to_owned();
        ui.ctx().data_mut(|d| d.insert_temp(slot(), name));
        ui.close();
    }
}

/// Start of the tab's frame: hands a "Show in Models" click to Map information and takes the model that
/// Map information (or MCP `model_inventory` `show_in`) asked this tab to show.
pub(super) fn take(panel: &mut MapAssetsPanel, ctx: &egui::Context, state: &mut AppState) {
    if let Some(model) = ctx.data_mut(|d| d.remove_temp::<String>(slot())) {
        links::show_model_in_inventory(state, &model);
    }
    if let Some(model) = state.ui.links.map_assets_model.take() {
        panel.focus_model(&model);
    }
}

impl MapAssetsPanel {
    /// Lists `model` whatever the filters were: every source, the Models group on and open, the search set
    /// to its path, and its row expanded so its files show.
    pub fn focus_model(&mut self, model: &str) {
        let key = links::model_key(model);
        self.filter.show = Show::All;
        self.filter.groups[Group::Models.index()] = true;
        self.collapsed[Group::Models.index()] = false;
        if let Some(tree) = &self.tree
            && let Some(e) = tree.entries.iter().find(|e| tree.name(e.item).eq_ignore_ascii_case(&key))
        {
            self.expanded.insert(tree.name(e.item).to_owned());
        }
        self.filter.text = key;
        self.rows_dirty = true;
    }

    /// The search text of the list (tests and the links).
    pub fn filter_text(&self) -> &str {
        &self.filter.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tab_takes_the_model_and_hands_back_a_row_click() {
        let _lang = crate::lang_lock();
        crate::register_translations();
        let mut state = hp_app::testing::test_state();
        let mut panel = MapAssetsPanel::new();
        panel.filter.show = Show::Missing;
        panel.filter.groups = [false; 5];
        panel.collapsed = [true; 5];
        links::show_model_in_assets(&mut state, "Models\\Props\\Crate.MDL");
        assert_eq!(state.ui.right_tab, hp_app::state::RightTab::Package(crate::mapassets::TAB), "same tab id");
        hp_app::testing::run_ui(&mut state, |ui, state| take(&mut panel, ui.ctx(), state));
        assert!(state.ui.links.map_assets_model.is_none(), "taken once");
        assert_eq!(panel.filter_text(), "models/props/crate.mdl");
        assert_eq!(panel.filter.show, Show::All);
        assert!(panel.filter.groups[Group::Models.index()] && !panel.collapsed[Group::Models.index()]);
        assert!(panel.rows_dirty);
        // A "Show in Models" click of a row reaches Map information on the next frame.
        hp_app::testing::run_ui(&mut state, |ui, state| {
            ui.ctx().data_mut(|d| d.insert_temp(slot(), "models/props/crate.mdl".to_owned()));
            take(&mut panel, ui.ctx(), state);
        });
        assert!(state.ui.show_map_info);
        assert_eq!(state.ui.links.map_info_model.as_deref(), Some("models/props/crate.mdl"));
    }
}