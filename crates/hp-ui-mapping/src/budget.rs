//! CSEET: the budget-near-limit popup. Shown when an edit raised a limit that is already near its
//! maximum (see `hp_editor::limits::budget`). It names each limit and how much the edit added, and
//! can be muted for the open map ("Don't show again for this map") or for an hour.

use egui::RichText;
use hp_app::runtime::HealthRuntime;
use hp_app::{AppState, t, tf, theme};
use hp_editor::limits::budget::BudgetRise;

use crate::dialogs::MapDialog;

pub(crate) fn dialogs() -> Vec<Box<dyn MapDialog>> {
    vec![Box::new(BudgetPopup::default())]
}

#[derive(Default)]
pub(crate) struct BudgetPopup {
    never: bool,
    snooze: bool,
}

pub(crate) fn rise_text(r: &BudgetRise) -> String {
    let pct = (r.fraction() * 100.0).round() as u64;
    tf!("budget.rise", crate::dialogs::limit_name(r.limit.id()), r.delta(), r.after, r.max, pct)
}

impl MapDialog for BudgetPopup {
    fn show(&mut self, ctx: &egui::Context, state: &mut AppState) {
        if state.runtime.health.budget_popup.is_empty() {
            return;
        }
        let rises = state.runtime.health.budget_popup.clone();
        let mut close = false;
        egui::Window::new(t!("budget.title"))
            .id(egui::Id::new("hp_budget_popup"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(RichText::new(t!("budget.intro")).strong());
                for r in &rises {
                    ui.label(RichText::new(rise_text(r)).color(theme::warning()));
                }
                ui.separator();
                ui.checkbox(&mut self.never, t!("budget.never"));
                ui.checkbox(&mut self.snooze, t!("budget.snooze"));
                if ui.button(t!("budget.ok")).clicked() {
                    close = true;
                }
            });
        if close {
            HealthRuntime::dismiss_budget(state, self.never, self.snooze);
            *self = Self::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use hp_app::testing::{run_ctx, test_state};
    use hp_editor::limits::Limit;

    use super::*;

    #[test]
    fn popup_draws_names_the_limit_and_delta() {
        let _lang = crate::lang_lock();
        crate::register_translations();
        let mut state = test_state();
        let mut w = BudgetPopup::default();
        run_ctx(&mut state, |ctx, state| w.show(ctx, state));
        let r = BudgetRise { limit: Limit::Displacements, before: 1940, after: 1947, max: 2048 };
        assert_eq!(rise_text(&r), "Displacements: +7 (now 1947 of 2048, 95%)");
        state.runtime.health.budget_popup = vec![r];
        run_ctx(&mut state, |ctx, state| w.show(ctx, state));
        HealthRuntime::dismiss_budget(&mut state, true, false);
        assert!(state.runtime.health.budget_popup.is_empty());
        assert!(state.runtime.health.budget_mute.never);
    }
}
