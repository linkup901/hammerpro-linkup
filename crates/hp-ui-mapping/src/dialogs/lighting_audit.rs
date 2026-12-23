//! CSEET: the Lighting audit window (Map > Lighting > Lighting audit, MCP `show_lighting_audit`): one place
//! for the lighting checks, by section. Lamps and wasted lights are Optimize the map's (the window links to it
//! and offers its merge fix); switch groups, light usage, glow sprites and tonemap are the lighting audit's
//! (`hp_editor::light_audit`). The numbers are `hp_app::lighting_audit::summary`, the same the MCP tool
//! `lighting_audit` returns. Every fix is one undo step.

use std::time::{Duration, Instant};

use egui::{RichText, Ui};
use hp_app::lighting_audit::{self as shared, Summary};
use hp_app::review::{self, Source};
use hp_app::{Action, AppState, Severity, t, tf, theme};
use hp_editor::light_audit::SwitchableLevel;
use hp_editor::optimize::Topic;
use hp_editor::optimize::lights::LightFix;
use hp_editor::{EditResult, Id, ObjRef};

use crate::util::{escape_pressed, icon_title};

const REFRESH_EVERY: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(crate) struct LightingAuditDialog {
    pub(crate) summary: Option<Summary>,
    computed: Option<Instant>,
}

fn select(state: &mut AppState, ids: &[Id]) {
    let objs: Vec<ObjRef> = ids.iter().map(|i| ObjRef::Entity(*i)).collect();
    state.doc.set_selection(&objs);
    state.request(Action::Center2dOnSelection);
    state.request(Action::Center3dOnSelection);
}

fn finish(state: &mut AppState, r: EditResult<usize>) -> usize {
    match r {
        Ok(n) => {
            state.notify(Severity::Success, tf!("lightaudit.done", n));
            state.runtime.health.recheck = true;
            n
        }
        Err(e) => {
            state.notify(Severity::Error, tf!("lightaudit.failed", e));
            0
        }
    }
}

fn run(state: &mut AppState, tool: &str, f: impl FnOnce(&mut AppState) -> EditResult<usize>) -> usize {
    let (r, _) = review::run_fix(state, Source::Lighting, tool, "Lighting audit", f);
    finish(state, r)
}

/// Merges the lights on top of each other (Optimize the map's merge fix). Returns the changes made.
pub(crate) fn merge_lights(state: &mut AppState) -> usize {
    let fixes = state.doc.light_merge_fixes();
    if fixes.is_empty() {
        return 0;
    }
    run(state, "audit_lights", |s| s.doc.apply_light_fixes(&fixes))
}

/// Harmonize switch groups (mismatched lights take their group's setup) or write the assumed falloff.
pub(crate) fn fix_switch_groups(state: &mut AppState, harmonize: bool, falloff: bool) -> usize {
    let report = state.doc.light_consistency();
    let fixes = state.doc.light_consistency_fixes(&report, harmonize, falloff);
    if fixes.is_empty() {
        return 0;
    }
    run(state, "light_consistency", |s| s.doc.set_entity_values("Fix lights", &fixes))
}

pub(crate) fn add_glows(state: &mut AppState) -> usize {
    let opts = state.doc.light_audit_settings().glow;
    let list = shared::glow_suggestions(state, &opts, &[]);
    if list.is_empty() {
        return 0;
    }
    run(state, "glow_sprites", |s| s.doc.add_glows(&list, &opts).map(|ids| ids.len()))
}

pub(crate) fn strip_glows(state: &mut AppState) -> usize {
    let tag = state.doc.light_audit_settings().glow.tag_key;
    if state.doc.tagged_entities(&tag).is_empty() {
        return 0;
    }
    run(state, "glow_sprites", |s| s.doc.strip_tagged(&tag))
}

/// One line of a section: a count, a Select button for its objects and an optional fix button. Returns true
/// when the fix was clicked.
fn row(ui: &mut Ui, state: &mut AppState, text: String, ids: &[Id], fix: Option<(&str, &str)>) -> bool {
    let mut clicked = false;
    ui.horizontal_wrapped(|ui| {
        let text = if ids.is_empty() { RichText::new(text).weak() } else { RichText::new(text) };
        ui.label(text);
        if ids.is_empty() {
            return;
        }
        if ui.small_button(t!("lightaudit.select")).clicked() {
            select(state, ids);
        }
        if let Some((label, tip)) = fix {
            clicked = ui.small_button(label).on_hover_text(tip).clicked();
        }
    });
    clicked
}

fn section(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    egui::CollapsingHeader::new(RichText::new(title).strong()).default_open(true).show(ui, body);
}

/// The line the Optimize window shows under its Lights topic: where the other lighting checks are.
pub(crate) fn optimize_link(ui: &mut Ui, state: &mut AppState) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(t!("lightaudit.optimize_link")).weak().small());
        if ui.small_button(Action::LightingAudit.label()).clicked() {
            state.request(Action::LightingAudit);
        }
    });
}

impl LightingAuditDialog {
    fn refresh(&mut self, ctx: &egui::Context, state: &AppState) {
        let stale = self
            .summary
            .as_ref()
            .is_none_or(|s| s.revision != state.doc.scene_revision() || s.rt_glow != shared::rt_glow_on(state));
        if !stale {
            return;
        }
        // While the map changes every frame (a drag), recount twice a second at most.
        if self.summary.is_some() && self.computed.is_some_and(|at| at.elapsed() < REFRESH_EVERY) {
            ctx.request_repaint_after(REFRESH_EVERY);
            return;
        }
        self.summary = Some(shared::summary(state));
        self.computed = Some(Instant::now());
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context, state: &mut AppState) {
        if !state.ui.show_lighting_audit {
            self.summary = None;
            return;
        }
        self.refresh(ctx, state);
        let mut open = true;
        let response = hp_app::chrome::Window::new(icon_title("\u{1F4A1}", t!("lightaudit.title")))
            .id(egui::Id::unique("hp_lighting_audit_window"))
            .default_pos(crate::util::centered_pos(ctx, egui::vec2(560.0, 600.0)))
            .open(&mut open)
            .default_size([560.0, 600.0])
            .resizable(true)
            .collapsible(true)
            .show(ctx, |ui| self.ui(ui, state));
        if let Some(r) = &response
            && escape_pressed(ctx, &r.response)
        {
            open = false;
        }
        if !open {
            state.ui.show_lighting_audit = false;
        }
    }
    fn ui(&mut self, ui: &mut Ui, state: &mut AppState) {
        let Some(s) = self.summary.clone() else { return };
        ui.label(RichText::new(t!("lightaudit.intro")).weak().small());
        ui.separator();
        let mut changed = 0;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            section(ui, t!("lightaudit.sec.fixtures"), |ui| {
                let found = state
                    .runtime
                    .optimize
                    .report
                    .as_ref()
                    .map(|r| r.findings.iter().filter(|f| f.topic == Topic::Lights).count());
                match found {
                    Some(n) => ui.label(tf!("lightaudit.fixtures_found", n)),
                    None => ui.label(RichText::new(t!("lightaudit.fixtures_none")).weak()),
                };
                if ui.button(Action::ShowOptimize.label()).on_hover_text(t!("lightaudit.fixtures_tip")).clicked() {
                    state.request(Action::ShowOptimize);
                }
                let ids: Vec<Id> = s
                    .merges
                    .iter()
                    .flat_map(|f| match f {
                        LightFix::Merge { keep, remove, .. } => vec![*keep, *remove],
                        _ => Vec::new(),
                    })
                    .collect();
                let fix = Some((t!("lightaudit.merge"), t!("lightaudit.merge_tip")));
                if row(ui, state, tf!("lightaudit.mergeable", s.merges.len()), &ids, fix) {
                    changed += merge_lights(state);
                }
            });
            section(ui, t!("lightaudit.sec.groups"), |ui| {
                let c = &s.consistency;
                ui.label(tf!("lightaudit.groups", c.lights, c.groups));
                let mut odd: Vec<Id> = c.mismatches.iter().map(|m| m.id).collect();
                odd.sort_unstable();
                odd.dedup();
                let fix = Some((t!("lightaudit.harmonize"), t!("lightaudit.harmonize_tip")));
                if row(ui, state, tf!("lightaudit.mismatched", odd.len()), &odd, fix) {
                    changed += fix_switch_groups(state, true, false);
                }
                let fix = Some((t!("lightaudit.write_falloff"), t!("lightaudit.write_falloff_tip")));
                if row(ui, state, tf!("lightaudit.no_falloff", c.no_falloff.len()), &c.no_falloff, fix) {
                    changed += fix_switch_groups(state, false, true);
                }
                row(ui, state, tf!("lightaudit.constant_only", c.constant_only.len()), &c.constant_only, None);
                row(ui, state, tf!("lightaudit.black", c.black.len()), &c.black, None);
                row(ui, state, tf!("lightaudit.bad_cones", c.bad_cones.len()), &c.bad_cones, None);
            });
            section(ui, t!("lightaudit.sec.usage"), |ui| {
                let u = &s.usage;
                let color = match u.switchable_level() {
                    SwitchableLevel::Ok => ui.visuals().text_color(),
                    SwitchableLevel::Near => theme::warning(),
                    SwitchableLevel::Over => theme::error(),
                };
                ui.label(RichText::new(tf!("lightaudit.switchable", u.switchable_names, u.limit, u.named_lights)).color(color));
                ui.label(RichText::new(tf!("lightaudit.switchable_thresholds", u.limit * 3 / 4, u.limit)).weak().small());
                ui.label(RichText::new(tf!("lightaudit.styled", u.styled_unnamed)).weak());
                row(ui, state, tf!("lightaudit.dim", u.dim.len()), &u.dim, None);
                let far: Vec<Id> = u.expensive.iter().map(|x| x.0).collect();
                row(ui, state, tf!("lightaudit.expensive", far.len()), &far, None);
                let risk: Vec<Id> = u.style_risk.iter().map(|x| x.0).collect();
                row(ui, state, tf!("lightaudit.style_risk", risk.len()), &risk, None);
            });
            section(ui, t!("lightaudit.sec.lightmaps"), |ui| {
                ui.label(RichText::new(t!("lightaudit.lightmaps")).weak());
                ui.horizontal_wrapped(|ui| {
                    for a in [Action::MapInfo, Action::SelectTinyLightmapFaces] {
                        if ui.button(a.label()).clicked() {
                            state.request(a);
                        }
                    }
                });
            });
            section(ui, t!("lightaudit.sec.glow"), |ui| {
                let props: Vec<Id> = s.glow.iter().map(|g| g.prop).collect();
                let fix = Some((t!("lightaudit.glow_add"), t!("lightaudit.glow_add_tip")));
                if row(ui, state, tf!("lightaudit.glow_missing", props.len()), &props, fix) {
                    changed += add_glows(state);
                }
                let tagged = state.doc.tagged_entities(&s.glow_options.tag_key);
                let fix = Some((t!("lightaudit.glow_strip"), t!("lightaudit.glow_strip_tip")));
                if row(ui, state, tf!("lightaudit.glow_tagged", tagged.len()), &tagged, fix) {
                    changed += strip_glows(state);
                }
                if s.double_glow {
                    ui.label(RichText::new(format!("\u{26A0} {}", t!("lightaudit.double_glow"))).color(theme::warning()));
                }
            });
            section(ui, t!("lightaudit.sec.tonemap"), |ui| {
                let tm = &s.tonemap;
                ui.label(tf!("lightaudit.tonemap", tm.controllers.len(), tm.issues.len()));
                for issue in &tm.issues {
                    row(ui, state, issue.message.clone(), &issue.objects, None);
                }
            });
        });
        if changed > 0 {
            self.summary = None;
        }
    }
}
#[cfg(test)]
mod tests {
    use glam::DVec3;
    use hp_app::testing::{run_ctx, test_state};

    use super::*;

    fn kv(k: &str, v: &str) -> (String, String) {
        (k.to_owned(), v.to_owned())
    }

    fn lit_state() -> AppState {
        let mut s = test_state();
        for (x, l) in [(0.0, "255 255 255 200"), (8.0, "255 255 255 120")] {
            s.doc.create_point_entity("light", DVec3::new(9000.0 + x, 0.0, 64.0), &[kv("_light", l), kv("_quadratic_attn", "1")]).unwrap();
        }
        for (x, l) in [(0.0, "255 200 150 300"), (600.0, "255 200 150 300"), (1200.0, "40 40 255 300")] {
            let keys = [kv("_light", l), kv("targetname", "hall"), kv("_quadratic_attn", "1")];
            s.doc.create_point_entity("light", DVec3::new(x, 9000.0, 64.0), &keys).unwrap();
        }
        s.doc.create_point_entity("light", DVec3::new(0.0, -9000.0, 64.0), &[kv("_light", "255 255 255 200")]).unwrap();
        s.doc.create_point_entity("prop_static", DVec3::new(-9000.0, 0.0, 0.0), &[kv("model", "models/props/wall_sconce01.mdl")]).unwrap();
        s
    }

    #[test]
    fn window_draws_every_section_and_follows_the_map() {
        let _lang = crate::lang_lock();
        crate::register_translations();
        let mut state = lit_state();
        let base = shared::summary(&state);
        let mut d = LightingAuditDialog::default();
        run_ctx(&mut state, |ctx, state| d.show(ctx, state));
        assert!(d.summary.is_none(), "closed: nothing is counted");
        state.ui.show_lighting_audit = true;
        state.settings.compile.raytracing.on = true;
        state.settings.compile.raytracing.glow = true;
        for lang in [hp_app::i18n::Lang::En, hp_app::i18n::Lang::Fr, hp_app::i18n::Lang::En] {
            hp_app::i18n::set_lang(lang);
            run_ctx(&mut state, |ctx, state| d.show(ctx, state));
        }
        let s = d.summary.clone().expect("summary");
        assert_eq!((s.merges.len(), s.consistency.mismatches.len()), (base.merges.len(), base.consistency.mismatches.len()));
        assert!(!s.merges.is_empty() && !s.consistency.mismatches.is_empty() && s.usage.switchable_names >= 1);
        assert!(s.double_glow && !s.glow.is_empty());
        assert!(state.ui.show_lighting_audit);
        state.settings.compile.raytracing.glow = false;
        d.computed = None;
        run_ctx(&mut state, |ctx, state| d.show(ctx, state));
        assert!(!d.summary.as_ref().unwrap().double_glow, "the warning follows the compile options");
        state.ui.show_lighting_audit = false;
        run_ctx(&mut state, |ctx, state| d.show(ctx, state));
        assert!(d.summary.is_none());
    }

    #[test]
    fn fix_buttons_are_one_undo_step_each() {
        crate::register_translations();
        let mut state = lit_state();
        let step = |state: &mut AppState, f: fn(&mut AppState) -> usize| {
            let (undo, _) = state.doc.history_len();
            let n = f(state);
            assert_eq!(state.doc.history_len().0, undo + 1, "one undo step");
            n
        };
        assert!(step(&mut state, merge_lights) >= 2, "a light re-valued, a light deleted");
        assert!(shared::summary(&state).merges.is_empty());
        assert_eq!(merge_lights(&mut state), 0, "nothing left: no undo step");
        assert!(step(&mut state, |s| fix_switch_groups(s, true, false)) >= 1);
        assert!(shared::summary(&state).consistency.mismatches.is_empty());
        assert!(step(&mut state, |s| fix_switch_groups(s, false, true)) >= 1);
        assert!(shared::summary(&state).consistency.no_falloff.is_empty());
        let wanted = shared::summary(&state).glow.len();
        assert!(wanted >= 1);
        assert_eq!(step(&mut state, add_glows), wanted);
        assert!(shared::summary(&state).glow.is_empty(), "a second run adds nothing");
        assert_eq!(add_glows(&mut state), 0);
        assert!(step(&mut state, strip_glows) >= wanted);
        assert_eq!(shared::summary(&state).glow.len(), wanted);
    }
}