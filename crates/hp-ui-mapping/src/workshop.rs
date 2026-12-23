//! CSEET: Prep for Workshop, a tab of the Release window (File > Publish). Pick a Workshop target and a scope, run
//! the audit (read only, in the background), read the report, answer decisions with buttons, apply the automatic
//! fixes to a staging copy (dry run first) and keep the checklist. Nothing here uploads or publishes.
//!
//! The audit resolves what the maps need with Hammer Pro's own dependency resolver and honours the ticks of the
//! Map assets tab ("pack only ticked entries"): an unticked entry is left out on purpose. The audit's own tick
//! suggestions (with reasons) can be applied to the open map's Map assets ticks, where the user confirms them.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use egui::{RichText, Ui};
use hp_app::{AppState, t, tf};
use hp_workshop::{self as ws, Action, AuditOptions, Checklist, FixOptions, Severity};

use std::collections::HashSet;
use std::path::PathBuf;

use hp_fs::deps::DependencyGraph;

/// The tab id of Prep for Workshop in the Release window (`open_release_window`, `Action::ShowWorkshop`).
pub const TAB: &str = "workshop";

/// Where the audit finds the Map assets ticks of each audited map: the open map's own, and for every other map
/// the saved ticks of `<vmf folder>/<map>.vmf`.
#[derive(Clone, Debug, Default)]
pub struct TickSource {
    pub open: Option<(String, HashSet<String>)>,
    pub vmf_dirs: Vec<PathBuf>,
}

impl TickSource {
    /// The open map's ticks, plus its folder as the first place to look for the other maps' VMFs.
    pub fn of(state: &AppState, vmf_dirs: &[PathBuf]) -> TickSource {
        let mut src = TickSource { open: None, vmf_dirs: vmf_dirs.to_vec() };
        if let Some(vmf) = state.doc.path() {
            if let Some(stem) = vmf.file_stem() {
                src.open = Some((stem.to_string_lossy().to_ascii_lowercase(), crate::mapassets::unchecked_entries(state)));
            }
            if let Some(dir) = vmf.parent().filter(|d| !src.vmf_dirs.iter().any(|v| v == d)) {
                src.vmf_dirs.push(dir.to_path_buf());
            }
        }
        src
    }

    /// The unticked entry names of one map (empty when its VMF is not found).
    pub fn unchecked(&self, map: &str) -> HashSet<String> {
        if let Some((open, set)) = &self.open {
            if open.eq_ignore_ascii_case(map) {
                return set.clone();
            }
        }
        self.vmf_dirs
            .iter()
            .map(|d| d.join(format!("{map}.vmf")))
            .find(|p| p.is_file())
            .map(|vmf| crate::mapassets::unchecked_of_map(&vmf))
            .unwrap_or_default()
    }

    /// The files of `graph` that map's ticks leave out, expanded the way the Map assets tab and the compile do.
    pub fn left_out(&self, map: &str, graph: &DependencyGraph) -> HashSet<String> {
        crate::mapassets::unticked_files(graph, &self.unchecked(map))
    }
}

/// The Workshop audit with the Map assets ticks honoured (the editor and the MCP tools both run this).
pub fn run_audit(opts: &AuditOptions, ticks: &TickSource) -> Result<ws::Report, String> {
    ws::run_audit_with(opts, &|map, graph| ticks.left_out(map, graph))
}

/// Writes the audit's tick suggestions into the open map's Map assets ticks. Returns (unticked, ticked).
pub fn apply_ticks(state: &mut AppState, ticks: &[ws::Tick]) -> (usize, usize) {
    let mut set = crate::mapassets::unchecked_entries(state);
    let (mut off, mut on) = (0, 0);
    for t in ticks {
        if t.ship {
            on += usize::from(set.remove(&t.file));
        } else {
            off += usize::from(set.insert(t.file.clone()));
        }
    }
    if off + on > 0 {
        crate::mapassets::set_unchecked_entries(state, &set);
    }
    (off, on)
}

fn panel() -> std::sync::MutexGuard<'static, WorkshopPanel> {
    static P: std::sync::OnceLock<std::sync::Mutex<WorkshopPanel>> = std::sync::OnceLock::new();
    P.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner())
}

/// The Prep for Workshop tab of the Release window.
pub(crate) fn tab_ui(ui: &mut Ui, state: &mut AppState) {
    let mut p = panel();
    egui::ScrollArea::vertical().id_salt("cseet_workshop_tab").auto_shrink([false, false]).show(ui, |ui| p.body(ui, state));
}

/// The Release window for a game other than Garry's Mod: the build, addon and publish tabs are Garry's Mod only,
/// Prep for Workshop works for every game.
pub(crate) fn other_game_ui(ui: &mut Ui, state: &mut AppState) {
    ui.label(RichText::new(t!("workshop.other_game")).weak());
    ui.separator();
    tab_ui(ui, state);
}

/// Shown under the release checklist: where the Workshop rules stand (the second checklist, per target).
pub(crate) fn rules_section(ui: &mut Ui, state: &mut AppState) {
    egui::Panel::bottom("cseet_workshop_rules").resizable(false).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.strong(t!("workshop.rules_title"));
            match ws::session().report.as_ref() {
                Some(r) => {
                    let (b, w, i) = r.counts();
                    ui.label(format!("{}: {}", r.target_name, tf!("workshop.counts", b, w, i)));
                }
                None => {
                    ui.weak(t!("workshop.rules_none"));
                }
            }
            if ui.button(t!("workshop.open_tab")).clicked() {
                state.runtime.content.release_tab = Some(TAB);
            }
        });
    });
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
    vmf_dirs: String,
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

    fn run_audit(&mut self, state: &AppState) {
        let dirs: Vec<PathBuf> =
            self.vmf_dirs.split([';', '\n']).map(str::trim).filter(|d| !d.is_empty()).map(PathBuf::from).collect();
        let ticks = TickSource::of(state, &dirs);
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
            let r = run_audit(&opts, &ticks);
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
        ui.horizontal(|ui| {
            ui.label(t!("workshop.vmf_dirs"));
            ui.add(egui::TextEdit::singleline(&mut self.vmf_dirs).hint_text(t!("workshop.vmf_dirs_hint")));
        });
        let running = self.running.load(Ordering::SeqCst);
        if ui.add_enabled(!running, egui::Button::new(t!("workshop.run"))).clicked() {
            self.run_audit(state);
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
        if !report.ticks.is_empty() || !report.left_out.is_empty() {
            ui.separator();
            egui::CollapsingHeader::new(tf!("workshop.ticks_title", report.ticks.len(), report.left_out.len()))
                .id_salt("ws_ticks")
                .show(ui, |ui| {
                    ui.label(RichText::new(t!("workshop.ticks_hint")).small().weak());
                    for tk in report.ticks.iter().take(40) {
                        let what = if tk.ship { t!("workshop.tick_ship") } else { t!("workshop.tick_leave") };
                        ui.label(RichText::new(format!("{what}: {}  ({})", tk.file, tk.reason)).small());
                    }
                    if report.ticks.len() > 40 {
                        ui.weak(format!("+{}", report.ticks.len() - 40));
                    }
                    ui.horizontal(|ui| {
                        let can = state.doc.path().is_some() && !report.ticks.is_empty();
                        if ui.add_enabled(can, egui::Button::new(t!("workshop.ticks_apply"))).clicked() {
                            let (off, on) = apply_ticks(state, &report.ticks);
                            self.message = tf!("workshop.ticks_applied", off, on);
                        }
                        if ui.button(t!("workshop.ticks_open")).clicked() {
                            state.request(hp_app::Action::ShowMapAssets);
                        }
                    });
                });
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

#[cfg(test)]
mod tests {
    use hp_app::testing::{run_ctx, test_state};

    use super::*;

    #[test]
    fn the_window_draws_with_and_without_a_report() {
        let _lang = crate::lang_lock();
        crate::register_translations();
        let mut state = test_state();
        let show = |ctx: &egui::Context, state: &mut AppState| {
            egui::Window::new("release").show(ctx, |ui| {
                other_game_ui(ui, state);
                rules_section(ui, state);
            });
        };
        run_ctx(&mut state, show);
        hp_app::i18n::set_lang(hp_app::i18n::Lang::Fr);
        run_ctx(&mut state, show);
        hp_app::i18n::set_lang(hp_app::i18n::Lang::En);
    }

    #[test]
    fn tick_suggestions_go_to_the_open_maps_map_assets_ticks() {
        let mut state = test_state();
        let ticks = vec![
            ws::Tick { file: "materials/a.vtf".into(), ship: false, reason: "r".into() },
            ws::Tick { file: "materials/b.vtf".into(), ship: false, reason: "r".into() },
        ];
        assert_eq!(apply_ticks(&mut state, &ticks), (2, 0));
        assert!(crate::mapassets::unchecked_entries(&state).contains("materials/a.vtf"));
        let back = vec![ws::Tick { file: "materials/a.vtf".into(), ship: true, reason: "r".into() }];
        assert_eq!(apply_ticks(&mut state, &back), (0, 1));
        let src = TickSource::of(&state, &[]);
        let left = src.open.as_ref().map(|(_, s)| s.clone()).unwrap_or_else(|| crate::mapassets::unchecked_entries(&state));
        assert!(left.contains("materials/b.vtf") && !left.contains("materials/a.vtf"));
        assert!(src.unchecked("a_map_with_no_vmf_anywhere").is_empty());
    }
}