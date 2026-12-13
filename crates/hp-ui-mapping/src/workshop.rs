//! CSEET: the Prep for Workshop window. Pick a Workshop target and a scope, run the audit (read only, in the
//! background), read the report, answer decisions with buttons, apply the automatic fixes to a staging copy
//! (dry run first) and keep the checklist. Nothing here uploads or publishes.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use egui::{RichText, Ui};
use hp_app::{AppState, t, tf};
use hp_workshop::{self as ws, Action, AuditOptions, Checklist, FixOptions, Severity};

use crate::dialogs::MapDialog;

pub(crate) fn dialogs() -> Vec<Box<dyn MapDialog>> {
    vec![Box::new(WorkshopPanel::default())]
}

#[derive(Default)]
pub(crate) struct WorkshopPanel {
    target: usize,
    mod_dir: String,
    campaign: bool,
    maps: String,
    prefix: String,
    staging: String,
    dry_run: bool,
    checklist_path: String,
    checklist: Option<Checklist>,
    message: String,
    running: Arc<AtomicBool>,
    init: bool,
}

impl WorkshopPanel {
    fn first_frame(&mut self, state: &AppState) {
        if self.init {
            return;
        }
        self.init = true;
        self.campaign = true;
        self.dry_run = true;
        if let Some(p) = state.settings.game.active_profile() {
            self.mod_dir = p.game_dir.display().to_string();
        }
    }

    fn run_audit(&mut self) {
        let Some(t) = ws::rules().get(self.target) else { return };
        let maps: Vec<String> = if self.campaign {
            Vec::new()
        } else {
            self.maps.split([',', ';', ' ', '\n']).map(str::trim).filter(|m| !m.is_empty()).map(str::to_owned).collect()
        };
        let opts = AuditOptions {
            target: t.id.clone(),
            mod_dir: self.mod_dir.trim().into(),
            maps,
            prefix: Some(self.prefix.trim().to_owned()).filter(|p| !p.is_empty()),
            ..Default::default()
        };
        let running = self.running.clone();
        running.store(true, Ordering::SeqCst);
        self.message = t!("workshop.running").to_owned();
        std::thread::spawn(move || {
            let r = ws::run_audit(&opts);
            let mut s = ws::session();
            match r {
                Ok(rep) => {
                    s.report = Some(rep);
                    s.last_options = Some(opts);
                }
                Err(e) => s.last_fix = Some(ws::FixResult { notes: vec![e], ..Default::default() }),
            }
            running.store(false, Ordering::SeqCst);
        });
    }

    fn body(&mut self, ui: &mut Ui, state: &mut AppState) {
        self.first_frame(state);
        ui.label(RichText::new(t!("workshop.never_upload")).small().weak());
        let targets = ws::rules();
        egui::ComboBox::from_label(t!("workshop.target"))
            .selected_text(targets.get(self.target).map_or("", |t| t.name.as_str()))
            .show_ui(ui, |ui| {
                for (i, tg) in targets.iter().enumerate() {
                    ui.selectable_value(&mut self.target, i, &tg.name);
                }
            });
        ui.horizontal(|ui| {
            ui.label(t!("workshop.mod_dir"));
            ui.text_edit_singleline(&mut self.mod_dir);
        });
        ui.horizontal(|ui| {
            ui.radio_value(&mut self.campaign, true, t!("workshop.scope_campaign"));
            ui.radio_value(&mut self.campaign, false, t!("workshop.scope_maps"));
        });
        if !self.campaign {
            ui.add(egui::TextEdit::singleline(&mut self.maps).hint_text(t!("workshop.maps_hint")));
        }
        ui.horizontal(|ui| {
            ui.label(t!("workshop.prefix"));
            ui.text_edit_singleline(&mut self.prefix);
        });
        let running = self.running.load(Ordering::SeqCst);
        if ui.add_enabled(!running, egui::Button::new(t!("workshop.run"))).clicked() {
            self.run_audit();
        }
        if running {
            ui.spinner();
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
        if !self.message.is_empty() && !running {
            ui.label(&self.message);
        }
        ui.separator();
        let mut s = ws::session();
        let Some(report) = s.report.clone() else {
            ui.weak(t!("workshop.no_report"));
            if let Some(f) = &s.last_fix {
                for n in &f.notes {
                    ui.colored_label(hp_app::theme::error(), tf!("workshop.error", n));
                }
            }
            return;
        };
        let (b, w, i) = report.counts();
        ui.heading(tf!("workshop.shape", report.shape.id()));
        ui.label(&report.shape_why);
        ui.label(tf!("workshop.counts", b, w, i));
        ui.label(tf!("workshop.size", report.shipped_files, report.shipped_bytes >> 20, report.unused_files, report.unused_bytes >> 20));
        let mut decide: Option<(String, String)> = None;
        egui::ScrollArea::vertical().max_height(360.0).id_salt("workshop_items").show(ui, |ui| {
            for it in &report.items {
                let color = match it.severity {
                    Severity::Blocker => hp_app::theme::error(),
                    Severity::Warning => hp_app::theme::warning(),
                    Severity::Info => ui.visuals().text_color(),
                };
                let done = self.checklist.as_ref().is_some_and(|c| c.is_done(&it.id, it.map.as_deref()));
                let mark = if done { "\u{2714} " } else { "" };
                egui::CollapsingHeader::new(RichText::new(format!("{mark}{}", it.title)).color(color))
                    .id_salt(format!("ws_{}_{:?}", it.id, it.map))
                    .show(ui, |ui| {
                        ui.label(RichText::new(&it.why).small());
                        match &it.action {
                            Action::Auto { fix } => {
                                ui.label(format!("{}: {fix}", t!("workshop.auto")));
                            }
                            Action::User { steps } => {
                                ui.label(t!("workshop.user"));
                                for st in steps {
                                    ui.label(format!("  \u{2022} {st}"));
                                }
                            }
                            Action::Decision { question, choices, default } => {
                                ui.label(format!("{}: {question}", t!("workshop.decision")));
                                let cur = s.decisions.get(&it.id).cloned().unwrap_or_else(|| default.clone());
                                ui.horizontal_wrapped(|ui| {
                                    for c in choices {
                                        if ui.selectable_label(*c == cur, c).clicked() {
                                            decide = Some((it.id.clone(), c.clone()));
                                        }
                                    }
                                });
                            }
                        }
                        for f in it.files.iter().take(30) {
                            ui.label(RichText::new(f).small().monospace());
                        }
                        if it.count > 30 {
                            ui.weak(format!("+{}", it.count - 30));
                        }
                    });
            }
        });
        if let Some((id, c)) = decide {
            s.decisions.insert(id, c);
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(t!("workshop.staging"));
            ui.text_edit_singleline(&mut self.staging);
        });
        ui.checkbox(&mut self.dry_run, t!("workshop.dry_run"));
        if ui.add_enabled(!self.staging.trim().is_empty(), egui::Button::new(t!("workshop.apply"))).clicked() {
            let opts = FixOptions { staging: self.staging.trim().into(), dry_run: self.dry_run, decisions: s.decisions.clone(), ..Default::default() };
            match ws::apply_fixes(&report, &opts) {
                Ok(r) => {
                    self.message = tf!("workshop.applied", r.copied_files, r.final_bytes >> 20);
                    s.last_fix = Some(r);
                }
                Err(e) => self.message = tf!("workshop.error", e),
            }
        }
        if let Some(f) = &s.last_fix {
            for n in &f.notes {
                ui.label(RichText::new(n).small());
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(t!("workshop.checklist"));
            ui.text_edit_singleline(&mut self.checklist_path);
        });
        let path = std::path::PathBuf::from(self.checklist_path.trim());
        ui.horizontal(|ui| {
            let ok = !self.checklist_path.trim().is_empty();
            if ui.add_enabled(ok, egui::Button::new(t!("workshop.sync"))).clicked() {
                let mut cl = Checklist::load(&path);
                for (k, v) in &s.decisions {
                    cl.decide(k, v);
                }
                cl.sync(&report);
                self.message = match cl.save(&path) {
                    Ok(()) => tf!("workshop.exported", path.display()),
                    Err(e) => tf!("workshop.error", e),
                };
                self.checklist = Some(cl);
            }
            if ui.add_enabled(ok && self.checklist.is_some(), egui::Button::new(t!("workshop.export"))).clicked() {
                if let Some(cl) = &self.checklist {
                    let md = path.with_extension("md");
                    self.message = match std::fs::write(&md, cl.to_markdown(&report)) {
                        Ok(()) => tf!("workshop.exported", md.display()),
                        Err(e) => tf!("workshop.error", e),
                    };
                }
            }
        });
        if let Some(cl) = self.checklist.as_mut() {
            let mut changed = false;
            egui::ScrollArea::vertical().max_height(200.0).id_salt("workshop_checklist").show(ui, |ui| {
                let keys: Vec<String> = cl.entries.keys().cloned().collect();
                for k in keys {
                    let (mut done, title) = cl.entries.get(&k).map(|e| (e.done, e.title.clone())).unwrap_or_default();
                    if ui.checkbox(&mut done, title).changed() {
                        let _ = cl.set(&k, done);
                        changed = true;
                    }
                }
            });
            if changed {
                let _ = cl.save(&path);
            }
        }
    }
}

impl MapDialog for WorkshopPanel {
    fn show(&mut self, ctx: &egui::Context, state: &mut AppState) {
        if !ws::session().show_window {
            return;
        }
        let mut open = true;
        egui::Window::new(t!("workshop.title"))
            .id(egui::Id::unique("cseet_workshop_panel"))
            .open(&mut open)
            .default_width(520.0)
            .resizable(true)
            .show(ctx, |ui| self.body(ui, state));
        if !open {
            ws::session().show_window = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use hp_app::testing::{run_ctx, test_state};

    use super::*;

    #[test]
    fn the_window_draws_with_and_without_a_report() {
        let _lang = crate::lang_lock();
        crate::register_translations();
        let mut state = test_state();
        let mut panel = WorkshopPanel::default();
        ws::session().show_window = true;
        run_ctx(&mut state, |ctx, state| panel.show(ctx, state));
        hp_app::i18n::set_lang(hp_app::i18n::Lang::Fr);
        run_ctx(&mut state, |ctx, state| panel.show(ctx, state));
        hp_app::i18n::set_lang(hp_app::i18n::Lang::En);
        ws::session().show_window = false;
    }
}