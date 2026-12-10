//! CSEET: the Smart ground suggestion. A small non-blocking window in the corner of the editor, shown when the
//! background analysis found props that Smart ground would seat on their slope: Preview (selects them and draws
//! where they would go), Smart ground (one undo step), Not now (asks again after the next edits) and Don't ask
//! for this map (kept in the map's sidecar).

use hp_app::runtime::{HealthRuntime, SmartOfferAction};
use hp_app::{AppState, t, tf};

use crate::dialogs::MapDialog;

pub(crate) fn dialogs() -> Vec<Box<dyn MapDialog>> {
    vec![Box::new(SmartGroundPrompt)]
}

pub(crate) struct SmartGroundPrompt;

pub(crate) fn prompt_text(n: usize) -> String {
    if n == 1 { t!("smartground.prompt_one").to_owned() } else { tf!("smartground.prompt", n) }
}

impl MapDialog for SmartGroundPrompt {
    fn show(&mut self, ctx: &egui::Context, state: &mut AppState) {
        let Some(offer) = state.runtime.health.smart_offer.as_ref() else { return };
        if offer.request.is_some() {
            return;
        }
        let n = offer.ids.len();
        let previewing = offer.previewing;
        let mut choice = None;
        egui::Window::new(t!("smartground.title"))
            .id(egui::Id::new("hp_smart_ground_prompt"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -48.0))
            .show(ctx, |ui| {
                ui.label(prompt_text(n));
                if previewing {
                    ui.label(egui::RichText::new(t!("smartground.preview_note")).weak());
                }
                ui.horizontal(|ui| {
                    if ui.button(t!("smartground.preview")).on_hover_text(t!("smartground.preview_tip")).clicked() {
                        choice = Some(SmartOfferAction::Preview);
                    }
                    if ui.button(t!("smartground.apply")).on_hover_text(t!("smartground.apply_tip")).clicked() {
                        choice = Some(SmartOfferAction::Apply);
                    }
                    if ui.button(t!("smartground.not_now")).clicked() {
                        choice = Some(SmartOfferAction::NotNow);
                    }
                    if ui.button(t!("smartground.never")).clicked() {
                        choice = Some(SmartOfferAction::Never);
                    }
                });
            });
        if let Some(c) = choice {
            HealthRuntime::answer_smart_offer(state, c);
        }
    }
}

#[cfg(test)]
mod tests {
    use hp_app::runtime::SmartOffer;
    use hp_app::testing::{run_ctx, test_state};

    use super::*;

    #[test]
    fn the_prompt_counts_the_props_and_records_the_answer() {
        let _lang = crate::lang_lock();
        crate::register_translations();
        let mut state = test_state();
        let mut w = SmartGroundPrompt;
        run_ctx(&mut state, |ctx, state| w.show(ctx, state));
        assert_eq!(prompt_text(3), "3 props could be smart grounded.");
        assert_eq!(prompt_text(1), "1 prop could be smart grounded.");
        state.runtime.health.smart_offer = Some(SmartOffer { ids: vec![4, 5], ..SmartOffer::default() });
        run_ctx(&mut state, |ctx, state| w.show(ctx, state));
        HealthRuntime::answer_smart_offer(&mut state, SmartOfferAction::Never);
        assert_eq!(state.runtime.health.smart_offer.as_ref().unwrap().request, Some(SmartOfferAction::Never));
        assert!(state.runtime.health.smart_mute.never);
    }
}
