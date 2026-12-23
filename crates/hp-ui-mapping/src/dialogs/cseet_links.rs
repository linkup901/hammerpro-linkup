//! CSEET: the Map information side of the window links (`hp_app::links`): the requests it takes and the
//! buttons it shows. Kept here so `mapinfo.rs` only carries one-line hooks.

use egui::Ui;
use hp_app::{AppState, links, t, tf};

use super::mapinfo::{InfoTab, MapInfoDialog};
use super::model_inventory::Show;

/// Takes the waiting requests for Map information: its Limits tab, or its Models tab on one model.
pub(crate) fn take_map_info(d: &mut MapInfoDialog, state: &mut AppState) {
    if std::mem::take(&mut state.ui.links.map_info_limits) {
        d.tab = InfoTab::Limits;
    }
    if let Some(model) = state.ui.links.map_info_model.take() {
        d.tab = InfoTab::Models;
        d.models.show = Show::All;
        d.models.filter = model;
    }
}

/// Limits tab: the same limits as a docked panel with pins, history and biggest users.
pub(crate) fn budget_button(ui: &mut Ui, state: &mut AppState) {
    if ui.button(t!("links.open_budget")).on_hover_text(t!("links.open_budget_tip")).clicked() {
        links::open_budget(state);
    }
}

/// The edict optimizer's suggestions that are listed now (not the ignored ones).
pub(crate) fn edict_fixes(state: &AppState) -> usize {
    let rt = &state.runtime.health;
    rt.problems.iter().filter(|p| p.code.starts_with(links::EDICT_CODES) && !rt.is_ignored(p)).count()
}

/// Under the edict advice: opens Check for problems on the edict optimizer's suggestions, where each one
/// can be fixed. Shown when there is advice or a suggestion; greyed out when no suggestion is listed.
pub(crate) fn edict_fixes_button(ui: &mut Ui, state: &mut AppState, advice: bool) {
    let n = edict_fixes(state);
    if n == 0 && !advice {
        return;
    }
    let tip = if n == 0 { t!("links.no_edict_fixes") } else { t!("links.show_edict_fixes_tip") };
    if ui
        .add_enabled(n > 0, egui::Button::new(tf!("links.show_edict_fixes", n)))
        .on_hover_text(tip)
        .on_disabled_hover_text(tip)
        .clicked()
    {
        links::show_edict_fixes(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_information_takes_its_requests() {
        let _lang = crate::lang_lock();
        crate::register_translations();
        let mut state = hp_app::testing::test_state();
        let mut d = MapInfoDialog::default();
        links::open_limits(&mut state);
        hp_app::testing::run_ctx(&mut state, |ctx, state| d.show(ctx, state));
        assert_eq!(d.tab, InfoTab::Limits);
        assert!(!state.ui.links.map_info_limits, "taken once");
        d.models.show = Show::Missing;
        links::show_model_in_inventory(&mut state, "Models\\Props\\Crate.mdl");
        hp_app::testing::run_ctx(&mut state, |ctx, state| d.show(ctx, state));
        assert_eq!(d.tab, InfoTab::Models);
        assert_eq!((d.models.show, d.models.filter.as_str()), (Show::All, "models/props/crate.mdl"));
        assert!(state.ui.links.map_info_model.is_none());
        // The buttons draw in both states and in French.
        for lang in [hp_app::i18n::Lang::En, hp_app::i18n::Lang::Fr] {
            hp_app::i18n::set_lang(lang);
            hp_app::testing::run_ui(&mut state, |ui, state| {
                budget_button(ui, state);
                edict_fixes_button(ui, state, true);
                edict_fixes_button(ui, state, false);
            });
        }
        hp_app::i18n::set_lang(hp_app::i18n::Lang::En);
        for text in [
            t!("links.open_budget"),
            t!("links.open_budget_tip"),
            t!("links.show_edict_fixes"),
            t!("links.show_edict_fixes_tip"),
            t!("links.no_edict_fixes"),
            t!("links.open_limits"),
            t!("links.open_limits_tip"),
            t!("links.show_in_assets"),
            t!("links.show_in_assets_tip"),
            t!("links.show_in_models"),
            t!("links.show_in_models_tip"),
            t!("links.code_filter"),
            t!("links.code_filter_tip"),
        ] {
            assert!(!text.starts_with("links."), "{text} has no text");
        }
    }

    #[test]
    fn the_edict_button_counts_the_optimizer_suggestions() {
        let mut state = hp_app::testing::test_state();
        assert_eq!(edict_fixes(&state), 0);
        let kv = vec![("spawnflags".to_owned(), "1".to_owned())];
        for _ in 0..2 {
            let id = state.doc.create_point_entity("logic_auto", glam::DVec3::ZERO, &kv).expect("logic_auto");
            let c = hp_vmf::Connection {
                output: "OnMapSpawn".into(),
                target: "x".into(),
                input: "Enable".into(),
                ..Default::default()
            };
            state.doc.add_connection(&[id], &c).expect("connection");
        }
        hp_app::runtime::HealthRuntime::check_now(&mut state);
        assert!(edict_fixes(&state) >= 1, "two mergeable logic_auto are a suggestion");
        links::show_edict_fixes(&mut state);
        let mut d = super::super::problems::ProblemsDialog::default();
        d.show_info = false;
        let _lang = crate::lang_lock();
        crate::register_translations();
        hp_app::testing::run_ctx(&mut state, |ctx, state| d.show(ctx, state));
        assert!(d.show_info, "the suggestions are Info rows: the link turns them on");
        assert!(state.ui.links.problems_code.is_none());
        d.update_rows(&state);
        let rt = &state.runtime.health;
        assert!(!d.rows.is_empty());
        assert!(d.rows.iter().all(|&i| rt.problems[i].code.starts_with(links::EDICT_CODES)));
        // Clearing the chip lists everything again.
        d.code_filter.prefixes.clear();
        d.update_rows(&state);
        assert!(d.rows.len() >= rt.problems.iter().filter(|p| p.code.starts_with(links::EDICT_CODES)).count());
    }
}