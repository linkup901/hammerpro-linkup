//! CSEET: the Smart Seamless window: survey and smart sew of displacement joins (vbsp neighbour rules), and
//! smart tiling with stock shaders (variant tiling, road solver, overlays).

use egui::{RichText, Ui};
use hp_app::{AppState, Severity, t, tf};
use hp_editor::seamless::tiling::TilingFix;
use hp_editor::seamless::{SewConfig, SewReport, SurveyReport};
use hp_editor::{FaceRef, ObjRef, Problem, SelectOp};

use crate::util::{escape_pressed, icon_title};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SeamlessTab {
    #[default]
    Sewing,
    Tiling,
}

#[derive(Default)]
pub(crate) struct SeamlessDialog {
    pub(crate) tab: SeamlessTab,
    pub(crate) survey: Option<SurveyReport>,
    pub(crate) report: Option<SewReport>,
    /// A plan that needs the user's go-ahead for large base moves.
    pub(crate) confirm: Option<SewReport>,
    pub(crate) only_selection: bool,
    pub(crate) hold_selection: bool,
    pub(crate) tiling_selection: bool,
}

fn selected_solids(state: &AppState) -> Vec<hp_editor::Id> {
    let mut ids: Vec<hp_editor::Id> = state
        .doc
        .selected_objects()
        .into_iter()
        .filter_map(|o| match o {
            ObjRef::Solid(id) => Some(id),
            _ => None,
        })
        .chain(state.doc.selected_faces().iter().map(|f| f.solid))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn selected_faces(state: &AppState) -> Vec<FaceRef> {
    let mut faces = state.doc.selected_faces();
    for o in state.doc.selected_objects() {
        if let ObjRef::Solid(id) = o
            && let Some(n) = state.doc.scene().solid(id)
        {
            faces.extend((0..n.solid.sides.len()).map(|i| FaceRef::new(id, i)));
        }
    }
    faces
}

/// Runs one tiling fix with the settings; `faces` limits it (None: the whole map).
pub(crate) fn run_tiling(state: &mut AppState, fix: TilingFix, faces: Option<Vec<FaceRef>>, problem: Option<&Problem>) {
    let cfg = match state.settings.seamless.tiling_config() {
        Ok(c) => c,
        Err(e) => {
            state.notify(Severity::Error, tf!("seamless.table_error", e));
            return;
        }
    };
    let staged = hp_app::review::staging_on(state) && hp_app::review::begin(state, hp_app::review::Source::SmartSeamless, "seamless_tiling");
    let r = match (problem, fix) {
        (Some(p), _) => state.doc.fix_terrain_tiling(p, fix, &cfg),
        (None, TilingFix::Variants) => state.doc.apply_variant_tiling(&cfg, faces.as_deref()),
        (None, TilingFix::Roads) => state.doc.apply_road_solver(&cfg, faces.as_deref()),
        (None, TilingFix::Overlays) => state.doc.apply_tiling_overlays(&cfg, faces.as_deref()),
        (None, TilingFix::Blend) => state.doc.apply_blend_noise(&cfg, faces.as_deref()),
        (None, TilingFix::Quick) => {
            let f = faces.unwrap_or_default();
            state.doc.vary_texture_alignment(&f, cfg.seed).map(|n| hp_editor::seamless::tiling::TilingReport {
                changed_faces: n,
                ..Default::default()
            })
        }
    };
    if staged {
        hp_app::review::finish(state, fix_name(fix));
    }
    match r {
        Ok(rep) => {
            let n = rep.changed_faces + rep.overlays.as_ref().map_or(0, |o| o.placed);
            if n == 0 {
                let why = match (&rep.overlays, &rep.roads) {
                    (Some(o), _) if !o.missing_materials.is_empty() && o.placed == 0 => t!("seamless.overlay_no_materials").to_owned(),
                    _ if fix == TilingFix::Variants && cfg.variants.families.is_empty() => t!("seamless.no_table").to_owned(),
                    _ => t!("seamless.nothing").to_owned(),
                };
                state.notify(Severity::Info, why);
            } else {
                state.notify(Severity::Success, tf!("seamless.tiling_done", fix_name(fix), n));
            }
            state.runtime.health.recheck = true;
        }
        Err(e) => state.notify(Severity::Error, tf!("seamless.failed", e)),
    }
}

pub(crate) fn fix_name(f: TilingFix) -> &'static str {
    match f {
        TilingFix::Variants => t!("seamless.fix.variants"),
        TilingFix::Roads => t!("seamless.fix.roads"),
        TilingFix::Overlays => t!("seamless.fix.overlays"),
        TilingFix::Quick => t!("seamless.fix.quick"),
        TilingFix::Blend => t!("seamless.fix.blend"),
    }
}

pub(crate) fn fix_tip(f: TilingFix) -> &'static str {
    match f {
        TilingFix::Variants => t!("seamless.fix.variants_tip"),
        TilingFix::Roads => t!("seamless.fix.roads_tip"),
        TilingFix::Overlays => t!("seamless.fix.overlays_tip"),
        TilingFix::Quick => t!("seamless.fix.quick_tip"),
        TilingFix::Blend => t!("seamless.fix.blend_tip"),
    }
}

impl SeamlessDialog {
    fn config(&self, state: &AppState, allow: bool) -> SewConfig {
        let mut c = state.settings.seamless.sew_config();
        c.allow_large_base_moves = allow;
        if self.only_selection {
            c.only = Some(selected_solids(state));
        }
        if self.hold_selection {
            c.hold = selected_solids(state);
        }
        c
    }

    pub(crate) fn survey(&mut self, state: &AppState) {
        self.survey = Some(state.doc.seamless_survey(&self.config(state, false)));
    }

    pub(crate) fn sew(&mut self, state: &mut AppState, allow: bool) {
        let cfg = self.config(state, allow);
        if !allow {
            let (_, plan) = state.doc.smart_sew_plan(&cfg);
            if plan.needs_confirmation() {
                self.confirm = Some(plan);
                return;
            }
        }
        let (sewn, _) = hp_app::review::run_fix(state, hp_app::review::Source::SmartSeamless, "smart_sew", "Smart Seamless", |s| {
            s.doc.smart_sew(&cfg)
        });
        match sewn {
            Ok(rep) => {
                if rep.applied {
                    state.notify(
                        Severity::Success,
                        tf!("seamless.sewn", rep.before.unlinked, rep.after.unlinked, rep.before.linkable, rep.after.linkable),
                    );
                } else {
                    state.notify(Severity::Info, t!("seamless.nothing"));
                }
                self.survey = Some(rep.after.clone());
                self.report = Some(rep);
                state.runtime.health.recheck = true;
            }
            Err(e) => state.notify(Severity::Error, tf!("seamless.failed", e)),
        }
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context, state: &mut AppState) {
        if !state.ui.show_seamless {
            return;
        }
        let mut open = true;
        let response = hp_app::chrome::Window::new(icon_title("🧵", t!("seamless.title")))
            .id(egui::Id::unique("hp_seamless_window"))
            .default_pos(crate::util::centered_pos(ctx, egui::vec2(640.0, 520.0)))
            .open(&mut open)
            .default_size([640.0, 520.0])
            .resizable(true)
            .collapsible(true)
            .show(ctx, |ui| self.ui(ui, state));
        if let Some(r) = &response
            && escape_pressed(ctx, &r.response)
        {
            open = false;
        }
        if !open {
            state.ui.show_seamless = false;
        }
        self.confirm_ui(ctx, state);
    }

    fn confirm_ui(&mut self, ctx: &egui::Context, state: &mut AppState) {
        let Some(plan) = &self.confirm else { return };
        let (units, mv) = (plan.snap.needs_confirmation.len(), plan.largest_base_move());
        let mut answer = None;
        egui::Modal::new(egui::Id::unique("hp_seamless_confirm")).show(ctx, |ui| {
            ui.label(RichText::new(t!("seamless.confirm_title")).strong());
            ui.label(tf!("seamless.confirm_body", units, format!("{mv:.0}")));
            ui.horizontal(|ui| {
                if ui.button(t!("seamless.confirm_allow")).clicked() {
                    answer = Some(true);
                }
                if ui.button(t!("seamless.confirm_skip")).on_hover_text(t!("seamless.confirm_skip_tip")).clicked() {
                    answer = Some(false);
                }
                if ui.button(t!("common.cancel")).clicked() {
                    answer = Some(false);
                    self.confirm = None;
                }
            });
        });
        match answer {
            Some(true) => {
                self.confirm = None;
                self.sew(state, true);
            }
            Some(false) if self.confirm.is_some() => {
                self.confirm = None;
                // Sew without the large base moves (they stay flagged).
                let cfg = self.config(state, false);
                let (sewn, _) = hp_app::review::run_fix(
                    state,
                    hp_app::review::Source::SmartSeamless,
                    "smart_sew",
                    "Smart Seamless",
                    |s| s.doc.smart_sew(&cfg),
                );
                match sewn {
                    Ok(rep) => {
                        self.survey = Some(rep.after.clone());
                        self.report = Some(rep);
                        state.runtime.health.recheck = true;
                    }
                    Err(e) => state.notify(Severity::Error, tf!("seamless.failed", e)),
                }
            }
            _ => {}
        }
    }

    fn ui(&mut self, ui: &mut Ui, state: &mut AppState) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, SeamlessTab::Sewing, t!("seamless.tab_sewing"));
            ui.selectable_value(&mut self.tab, SeamlessTab::Tiling, t!("seamless.tab_tiling"));
        });
        ui.separator();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match self.tab {
            SeamlessTab::Sewing => self.sewing_ui(ui, state),
            SeamlessTab::Tiling => self.tiling_ui(ui, state),
        });
    }

    fn sewing_ui(&mut self, ui: &mut Ui, state: &mut AppState) {
        ui.label(t!("seamless.sewing_intro"));
        let s = &mut state.settings.seamless;
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut s.do_snap, t!("seamless.do_snap")).on_hover_text(t!("seamless.do_snap_tip"));
            ui.checkbox(&mut s.do_repatch, t!("seamless.do_repatch")).on_hover_text(t!("seamless.do_repatch_tip"));
            ui.checkbox(&mut s.do_filler, t!("seamless.do_filler")).on_hover_text(t!("seamless.do_filler_tip"));
            ui.checkbox(&mut s.do_sew, t!("seamless.do_sew")).on_hover_text(t!("seamless.do_sew_tip"));
        });
        ui.horizontal(|ui| {
            ui.label(t!("seamless.band_max"));
            ui.add(egui::DragValue::new(&mut s.band_max).range(2..=6));
            ui.label(t!("seamless.max_base_move")).on_hover_text(t!("seamless.max_base_move_tip"));
            ui.add(egui::DragValue::new(&mut s.max_base_move).range(0.0..=4096.0).suffix(" u"));
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut s.use_visgroup, t!("seamless.visgroup"));
            ui.add_enabled(s.use_visgroup, egui::TextEdit::singleline(&mut s.visgroup).desired_width(220.0));
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.only_selection, t!("seamless.only_selection")).on_hover_text(t!("seamless.only_selection_tip"));
            ui.checkbox(&mut self.hold_selection, t!("seamless.hold_selection")).on_hover_text(t!("seamless.hold_selection_tip"));
        });
        ui.horizontal(|ui| {
            if ui.button(t!("seamless.survey")).on_hover_text(t!("seamless.survey_tip")).clicked() {
                self.survey(state);
            }
            if ui.button(RichText::new(t!("seamless.sew")).strong()).on_hover_text(t!("seamless.sew_tip")).clicked() {
                self.sew(state, false);
            }
        });
        ui.separator();
        if let Some(sv) = self.survey.clone() {
            ui.label(tf!("seamless.survey_line", sv.displacements, sv.linkable, sv.unlinked, sv.open_linkable, sv.holes));
            if let Some(rep) = &self.report {
                ui.label(tf!(
                    "seamless.report_line",
                    rep.solids_changed.len(),
                    rep.solids_added.len(),
                    rep.solids_removed.len(),
                    rep.resolvers.iter().map(|(r, n)| format!("{} {n}", r.name())).collect::<Vec<_>>().join(", ")
                ));
                if !rep.reverted.is_empty() {
                    ui.colored_label(hp_app::theme::warning(), tf!("seamless.reverted", rep.reverted.join("; ")));
                }
                for op in rep.ops.iter().take(20) {
                    ui.label(RichText::new(format!("• {}: {}", op.0, op.1)).small());
                }
            }
            if !sv.flagged.is_empty() {
                ui.label(RichText::new(tf!("seamless.flagged", sv.flagged.len())).strong());
                for f in sv.flagged.iter().take(200) {
                    ui.horizontal(|ui| {
                        if ui.small_button(t!("problems.goto")).clicked() {
                            state.doc.select(&[ObjRef::Solid(f.solid_a), ObjRef::Solid(f.solid_b)], SelectOp::Replace);
                            state.request(hp_app::actions::Action::Center3dOnSelection);
                        }
                        ui.label(format!("{} / {}  {}  {:.1} u", f.solid_a, f.solid_b, f.class.name(), f.gap))
                            .on_hover_text(&f.note);
                    });
                }
            }
        }
    }

    fn tiling_ui(&mut self, ui: &mut Ui, state: &mut AppState) {
        ui.label(t!("seamless.tiling_intro"));
        let s = &mut state.settings.seamless;
        ui.label(RichText::new(t!("seamless.variant_table")).strong()).on_hover_text(t!("seamless.variant_table_tip"));
        ui.add(egui::TextEdit::multiline(&mut s.variant_table).code_editor().desired_rows(5).desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            ui.label(t!("seamless.road_keywords"));
            ui.add(egui::TextEdit::singleline(&mut s.road_keywords).desired_width(260.0));
        });
        ui.label(RichText::new(t!("seamless.overlay_types")).strong()).on_hover_text(t!("seamless.overlay_types_tip"));
        ui.add(egui::TextEdit::multiline(&mut s.overlay_types).code_editor().desired_rows(5).desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            ui.label(t!("seamless.overlay_share"));
            ui.add(egui::Slider::new(&mut s.overlay_share, 0.0..=1.0));
            ui.label(t!("seamless.seed"));
            ui.add(egui::DragValue::new(&mut s.seed));
        });
        if let Err(e) = s.tiling_config() {
            ui.colored_label(hp_app::theme::warning(), tf!("seamless.table_error", e));
        }
        ui.checkbox(&mut self.tiling_selection, t!("seamless.tiling_selection"));
        ui.horizontal_wrapped(|ui| {
            for fix in [TilingFix::Blend, TilingFix::Variants, TilingFix::Roads, TilingFix::Overlays] {
                if ui.button(fix_name(fix)).on_hover_text(fix_tip(fix)).clicked() {
                    let faces = self.tiling_selection.then(|| selected_faces(state));
                    run_tiling(state, fix, faces, None);
                }
            }
        });
        ui.label(RichText::new(t!("seamless.shader_hook")).small().weak());
    }
}

/// The terrain_tiling chooser of the problems list: returns the fix picked in the menu.
pub(crate) fn tiling_menu(ui: &mut Ui) -> Option<TilingFix> {
    let mut out = None;
    ui.menu_button(format!("{} ▾", t!("problems.fix")), |ui| {
        for fix in TilingFix::ALL {
            if ui.button(fix_name(fix)).on_hover_text(fix_tip(fix)).clicked() {
                out = Some(fix);
                ui.close();
            }
        }
    });
    out
}
