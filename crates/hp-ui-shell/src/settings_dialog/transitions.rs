//! CSEET: Settings > Transitions : the switches of transition sync (the "looks like it follows" prompt and
//! the live pair checks) and the compare radius. The map order itself is in Map information > Transitions.

use egui::RichText;
use hp_app::extend::{SettingsPage, page_order};
use hp_app::i18n::TrTable;
use hp_app::settings::TransitionSettings;
use hp_app::{AppState, t};

use crate::common::heading;

pub(super) fn pages() -> Vec<Box<dyn SettingsPage>> {
    vec![Box::new(TransitionsPage)]
}

struct TransitionsPage;

impl SettingsPage for TransitionsPage {
    fn id(&self) -> &'static str {
        "transitions"
    }

    fn label(&self) -> String {
        t!("shell.transitions.page").to_owned()
    }

    fn order(&self) -> i32 {
        page_order::COMPILE + 12
    }

    fn ui(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        heading(ui, t!("shell.transitions.heading"));
        ui.label(t!("shell.transitions.intro"));
        ui.add_space(6.0);
        let tr = &mut state.settings.transitions;
        let mut changed = false;
        changed |= ui
            .checkbox(&mut tr.suggest_pairs, t!("shell.transitions.suggest"))
            .on_hover_text(t!("shell.transitions.suggest_tip"))
            .changed();
        ui.label(RichText::new(t!("shell.transitions.suggest_note")).small().weak());
        ui.add_space(4.0);
        changed |= ui
            .checkbox(&mut tr.live_pair_checks, t!("shell.transitions.live"))
            .on_hover_text(t!("shell.transitions.live_tip"))
            .changed();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(t!("shell.transitions.radius"));
            let mut radius = tr.radius();
            let reply = ui
                .add(egui::DragValue::new(&mut radius).range(64.0..=32768.0).speed(16.0))
                .on_hover_text(t!("shell.transitions.radius_tip"));
            if reply.changed() {
                tr.radius = radius;
                changed = true;
            }
        });
        if changed {
            state.settings_dirty = true;
            state.runtime.health.recheck = true;
            // The settings are saved by a frame a moment later: make sure one comes, also in an idle editor.
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(2200));
        }
        ui.add_space(8.0);
        ui.label(RichText::new(t!("shell.transitions.copies_note")).small().weak());
        ui.label(RichText::new(t!("shell.transitions.saved_note")).small().weak());
    }

    fn reset(&mut self, state: &mut AppState) {
        // The map order and the answers of each game are kept: only the switches and the radius go back.
        let d = TransitionSettings::default();
        let tr = &mut state.settings.transitions;
        tr.suggest_pairs = d.suggest_pairs;
        tr.live_pair_checks = d.live_pair_checks;
        tr.radius = d.radius;
        state.settings_dirty = true;
        state.runtime.health.recheck = true;
    }
}

pub(crate) const TR: TrTable = &[
    ("shell.transitions.page", "Transitions", "Transitions"),
    ("shell.transitions.heading", "Transition sync", "Synchro de transition"),
    (
        "shell.transitions.intro",
        "Transition sync compares the area around a level change with the next map. The map order and the answers for each pair are in Map > Map information > Transitions.",
        "La synchro de transition compare la zone autour d'un changement de niveau avec la map suivante. L'ordre des maps et les réponses pour chaque paire sont dans Map > Informations sur la map > Transitions.",
    ),
    (
        "shell.transitions.suggest",
        "Suggest map pairs (the \"looks like it follows\" prompt)",
        "Proposer des paires de maps (la question « semble suivre »)",
    ),
    (
        "shell.transitions.suggest_tip",
        "Off: the prompt at the bottom right never appears, for any map. Pairs can still be confirmed in Map information > Transitions. \"Don't ask again\" in the prompt turns this off.",
        "Désactivé : la question en bas à droite n'apparaît plus, pour aucune map. Les paires peuvent toujours être confirmées dans Informations sur la map > Transitions. « Ne plus demander » dans la question désactive ce réglage.",
    ),
    (
        "shell.transitions.suggest_note",
        "The prompt also waits for its interval in Checks and automation (\"Transition sync prompt\") and for Quiet mode to be off. A choice made there for \"This map\" only counts for that map.",
        "La question attend aussi son intervalle dans Vérifications et automatisation (« Proposition de synchronisation des transitions ») et que le mode silencieux soit désactivé. Un choix fait là pour « Cette map » ne vaut que pour cette map.",
    ),
    (
        "shell.transitions.live",
        "Check confirmed pairs against the next map (live checks)",
        "Vérifier les paires confirmées avec la map suivante (vérifications en direct)",
    ),
    (
        "shell.transitions.live_tip",
        "Reads the next map of each confirmed pair in the background and lists changelevel problems in Check for problems (missing map, missing landmark, no way back, landmark angles). It never shows a popup.",
        "Lit en arrière-plan la map suivante de chaque paire confirmée et liste les problèmes de changelevel dans Vérifier les problèmes (map absente, landmark absent, pas de retour, angles du landmark). N'affiche jamais de fenêtre.",
    ),
    ("shell.transitions.radius", "Compare radius:", "Rayon de comparaison :"),
    (
        "shell.transitions.radius_tip",
        "How far around the landmark Compare looks, in units",
        "Distance autour du landmark que Comparer examine, en unités",
    ),
    (
        "shell.transitions.copies_note",
        "Review copies, backups, autosaves, compile folders and test copies of a mod are never offered as a pair (the ignore lists of Settings > Game).",
        "Les copies de relecture, sauvegardes, enregistrements automatiques, dossiers de compilation et copies de test d'un mod ne sont jamais proposés comme paire (les listes d'exclusion de Paramètres > Jeu).",
    ),
    (
        "shell.transitions.saved_note",
        "Changes are saved within a few seconds. With several Hammer Pro windows open, each one saves its own copy of the settings and the last save wins: change this in every open window, or close the others first.",
        "Les changements sont enregistrés en quelques secondes. Avec plusieurs fenêtres Hammer Pro ouvertes, chacune enregistre sa propre copie des paramètres et le dernier enregistrement l'emporte : changez ce réglage dans chaque fenêtre ouverte, ou fermez d'abord les autres.",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_draws_resets_and_is_translated() {
        let _g = crate::tests::lang_guard();
        crate::register_translations();
        let mut state = hp_app::testing::test_state();
        let mut page = TransitionsPage;
        for lang in [hp_app::i18n::Lang::Fr, hp_app::i18n::Lang::Ru, hp_app::i18n::Lang::En] {
            hp_app::i18n::set_lang(lang);
            hp_app::testing::run_ui(&mut state, |ui, state| page.ui(ui, state));
        }
        assert_eq!(page.label(), "Transitions");
        assert_eq!(super::super::page_section(page.id()), super::super::PageSection::Compile);
        assert!(
            super::super::page_tables(page.id()).iter().any(|t| t.iter().any(|(k, _, _)| *k == "shell.transitions.suggest")),
            "the page search finds its texts"
        );
        for (key, _, _) in TR {
            assert!(hp_app::i18n::has_translation(key, hp_app::i18n::Lang::Ru), "missing Russian text {key}");
        }
        // Reset turns both switches back on and keeps the map order and its answers.
        state.settings.transitions.suggest_pairs = false;
        state.settings.transitions.live_pair_checks = false;
        state.settings.transitions.radius = 2048.0;
        state.settings.transitions.order_mut("hl2").set_maps(["a".to_owned(), "b".to_owned()]);
        state.settings_dirty = false;
        page.reset(&mut state);
        let tr = &state.settings.transitions;
        assert!(tr.suggest_pairs && tr.live_pair_checks);
        assert_eq!(tr.radius, 1024.0);
        assert_eq!(tr.order("hl2").map(|o| o.maps.len()), Some(2));
        assert!(state.settings_dirty);
    }

    #[test]
    fn the_settings_dialog_lists_the_page() {
        assert!(super::super::package_pages().iter().any(|p| p.id() == "transitions"));
    }
}
