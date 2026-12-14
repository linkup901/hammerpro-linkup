use egui::{RichText, Ui};
use hp_app::extend::{StatusContext, StatusSegment, StatusSide, status_order};
use hp_app::i18n::TrTable;
use hp_app::{Action, AppState, t, tf};

pub(super) fn segments() -> Vec<Box<dyn StatusSegment>> {
    vec![Box::new(DeformStatus)]
}

/// CSEET Deform mode: progress of the running background bake (click: open the Deform panel).
struct DeformStatus;

impl StatusSegment for DeformStatus {
    fn id(&self) -> &'static str {
        "deform_bake"
    }

    fn side(&self) -> StatusSide {
        StatusSide::Right
    }

    fn order(&self) -> i32 {
        status_order::CONTENT + 21
    }

    fn ui(&mut self, ui: &mut Ui, state: &mut AppState, _cx: &mut StatusContext) {
        let Some(s) = state.runtime.lab.deform.status.iter().find(|s| s.running).cloned() else { return };
        ui.separator();
        let text = tf!("shell.deform.progress", s.stage, format!("{:.0}", s.seconds));
        let bar = hp_app::widgets::progress_bar(s.fraction.clamp(0.0, 1.0)).text(RichText::new(text).small()).desired_width(190.0);
        if ui.add(bar).interact(egui::Sense::click()).on_hover_text(t!("shell.deform.open")).clicked() {
            state.request(Action::DeformMode);
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }
}

pub(crate) const TR: TrTable = &[
    ("shell.deform.progress", "Deform bake: {0} ({1} s)", "Cuisson de déformation : {0} ({1} s)"),
    ("shell.deform.open", "Open the Deform mode panel", "Ouvrir le panneau Mode déformation"),
];
