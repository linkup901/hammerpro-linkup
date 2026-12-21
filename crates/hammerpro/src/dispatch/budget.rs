//! CSEET: the Budget panel (View > Budget) and the in-game performance budget (View > Diagnostics >
//! Performance budget overlay, Map > Performance heatmap). The work is in `hp_app::budget`; this package
//! docks the panel, runs the per-frame tick and handles the actions.

use hp_app::Action;
use hp_app::state::RightTab;

use super::{DockTab, Package};
use crate::app::HammerProApp;

pub(crate) const TAB: &str = "budget";

pub(crate) struct Budget;

const HANDLED: &[Action] = &[Action::ShowBudget, Action::TogglePerfOverlay, Action::SampleBudgetHeatmap];

impl Package for Budget {
    fn handled(&self) -> &'static [Action] {
        HANDLED
    }

    fn handle(&self, app: &mut HammerProApp, ctx: &egui::Context, action: Action) -> bool {
        let state = &mut app.state;
        match action {
            Action::ShowBudget => {
                let tab = RightTab::Package(TAB);
                let s = &mut state.settings.budget;
                if s.show_panel && state.ui.right_tab == tab {
                    s.show_panel = false;
                } else {
                    s.show_panel = true;
                    state.ui.right_tab = tab;
                }
                state.settings_dirty = true;
            }
            Action::TogglePerfOverlay => {
                state.settings.budget.perf_overlay = !state.settings.budget.perf_overlay;
                state.settings_dirty = true;
            }
            Action::SampleBudgetHeatmap => {
                state.runtime.budget.heat_request = true;
                state.runtime.budget.wanted_until = Some(std::time::Instant::now() + hp_app::budget::MCP_WANT);
                if !state.settings.budget.heat_view {
                    state.settings.budget.heat_view = true;
                    state.settings_dirty = true;
                }
            }
            _ => return false,
        }
        ctx.request_repaint();
        true
    }

    fn tick(&self, app: &mut HammerProApp, ctx: &egui::Context) {
        if hp_app::budget::tick(&mut app.state) {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    fn dock_tabs(&self, app: &HammerProApp, tabs: &mut Vec<DockTab>) {
        if app.state.settings.budget.show_panel {
            tabs.push(DockTab { id: TAB, label: hp_app::t!("action.show_budget").to_owned() });
        }
    }

    fn dock_ui(&self, app: &mut HammerProApp, ui: &mut egui::Ui, id: &'static str) -> bool {
        if id != TAB {
            return false;
        }
        hp_ui_mapping::budget_panel::panel_ui(ui, &mut app.state);
        true
    }
}