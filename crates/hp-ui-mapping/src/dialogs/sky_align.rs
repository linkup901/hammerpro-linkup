//! CSEET: the Sky alignment window (Map > Lighting > Sky alignment, MCP `show_sky_alignment`): does the 3D skybox
//! continue the map? One sentence, then the findings by kind. A click flies to the spot at player height, looking
//! out of the map. The check runs on its own thread (`hp_app::sky_align`), what is shown lives in
//! `state.runtime.sky_align` (`hp_app::sky_view`), so the overlay, the window and the MCP tool agree.

use std::sync::Arc;

use egui::{RichText, Ui};
use hp_app::settings::{TOLERANCE_MAX, TOLERANCE_MIN};
use hp_app::{AppState, Severity, sky_view, t, tf, theme};
use hp_editor::sky_align::{
    Finding, FindingKind, FindingNote, FindingSeverity, SkyAlignReport, SkyFixKind, SkyFixRequest, SkyFixSkip,
};
use hp_editor::{ObjRef, SelectOp};

use crate::util::{escape_pressed, icon_title};

/// Rows drawn per kind; the rest is a number (Next still reaches them).
const ROWS: usize = 60;

#[derive(Default)]
pub(crate) struct SkyAlignDialog {
    /// The kind whose list is open; follows the chosen finding.
    open: Option<FindingKind>,
    shown: Option<usize>,
}

fn severity_mark(s: FindingSeverity) -> (&'static str, egui::Color32, &'static str) {
    match s {
        FindingSeverity::High => ("\u{25CF}\u{25CF}\u{25CF}", theme::error(), t!("skywin.high")),
        FindingSeverity::Medium => ("\u{25CF}\u{25CF}", theme::warning(), t!("skywin.medium")),
        FindingSeverity::Low => ("\u{25CF}", egui::Color32::GRAY, t!("skywin.low")),
    }
}

fn note_text(n: FindingNote) -> &'static str {
    t!(&format!("skywin.note.{}", n.name()))
}

fn skip_text(s: SkyFixSkip) -> &'static str {
    t!(&format!("skywin.skip.{}", s.name()))
}

fn fix_name(k: SkyFixKind) -> &'static str {
    t!(&format!("skywin.fix.{}", k.name()))
}

fn fix_tip(k: SkyFixKind) -> &'static str {
    t!(&format!("skywin.fix.{}.tip", k.name()))
}

/// Selects the sky room objects of a finding.
pub(crate) fn select_objects(state: &mut AppState, f: &Finding) {
    let scene = state.doc.scene();
    let objs: Vec<ObjRef> = f
        .objects
        .iter()
        .copied()
        .filter(|o| match o {
            ObjRef::Solid(id) => scene.solid(*id).is_some(),
            ObjRef::Entity(id) => scene.entity(*id).is_some(),
        })
        .collect();
    state.doc.select(&objs, SelectOp::Replace);
}

pub(crate) fn preview(state: &mut AppState, kind: SkyFixKind, only: Vec<ObjRef>) {
    let request = SkyFixRequest { only, ..SkyFixRequest::new(kind) };
    if sky_view::preview_fix(state, request).is_none() {
        state.notify(Severity::Info, sky_view::changed_text());
    }
}

pub(crate) fn apply(state: &mut AppState) -> usize {
    match sky_view::apply_preview(state) {
        Ok(n) => {
            state.notify(Severity::Success, tf!("skywin.applied", n));
            n
        }
        Err(e) => {
            state.notify(Severity::Error, tf!("skywin.failed", e));
            0
        }
    }
}

/// The findings by kind: the kind with the worst finding first, as the report sorts them.
fn groups(report: &SkyAlignReport) -> Vec<(FindingKind, Vec<usize>)> {
    let mut out: Vec<(FindingKind, Vec<usize>)> = Vec::new();
    for (i, f) in report.findings.iter().enumerate() {
        match out.iter_mut().find(|(k, _)| *k == f.kind) {
            Some((_, list)) => list.push(i),
            None => out.push((f.kind, vec![i])),
        }
    }
    let worst = |list: &[usize]| list.iter().map(|i| report.findings[*i].severity).max();
    out.sort_by_key(|(_, list)| std::cmp::Reverse(worst(list)));
    for (_, list) in &mut out {
        list.sort_by(|a, b| {
            let (a, b) = (&report.findings[*a], &report.findings[*b]);
            b.severity.cmp(&a.severity).then(b.value.abs().total_cmp(&a.value.abs()))
        });
    }
    out
}

impl SkyAlignDialog {
    pub(crate) fn show(&mut self, ctx: &egui::Context, state: &mut AppState) {
        sky_view::tick(state, ctx);
        if !state.ui.show_sky_align {
            return;
        }
        let mut open = true;
        let response = hp_app::chrome::Window::new(icon_title("\u{26F0}", sky_view::title()))
            .id(egui::Id::unique("hp_sky_align_window"))
            .default_pos(ctx.content_rect().center_top() + egui::vec2(24.0, 150.0))
            .open(&mut open)
            .default_size([500.0, 620.0])
            .resizable(true)
            .collapsible(true)
            .show(ctx, |ui| self.ui(ui, state));
        if let Some(r) = &response
            && escape_pressed(ctx, &r.response)
        {
            open = false;
        }
        if !open {
            sky_view::cancel_fix(state);
            state.runtime.render.game_look = false;
            state.ui.show_sky_align = false;
        }
    }

    fn ui(&mut self, ui: &mut Ui, state: &mut AppState) {
        let report = state.runtime.sky_align.report.clone();
        self.head(ui, state, report.as_ref());
        ui.separator();
        view_switches(ui, state);
        walk(ui, state);
        ui.separator();
        if state.runtime.sky_align.preview.is_none() && report.is_some() {
            repair_all_row(ui, state);
        }
        fix_bar(ui, state);
        let Some(report) = report else { return };
        ui.horizontal_wrapped(|ui| {
            let any = !report.findings.is_empty();
            if ui.add_enabled(any, egui::Button::new(t!("skywin.previous"))).clicked() {
                sky_view::step_finding(state, -1);
            }
            if ui.add_enabled(any, egui::Button::new(t!("skywin.next"))).clicked() {
                sky_view::step_finding(state, 1);
            }
            if let Some(i) = state.runtime.sky_align.selected {
                ui.label(tf!("skywin.of", i + 1, report.findings.len()));
                if ui.button(t!("skywin.close_up")).on_hover_text(t!("skywin.close_up_tip")).clicked() {
                    sky_view::go_to_finding(state, i, true);
                }
            }
        });
        let selected = state.runtime.sky_align.selected;
        let moved = selected != self.shown;
        if moved {
            self.shown = selected;
            self.open = selected.and_then(|i| report.findings.get(i)).map(|f| f.kind).or(self.open);
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (kind, list) in groups(&report) {
                self.group(ui, state, &report, kind, &list, moved);
            }
        });
    }

    fn head(&self, ui: &mut Ui, state: &mut AppState, report: Option<&Arc<SkyAlignReport>>) {
        let rt = &state.runtime.sky_align;
        let running = rt.running();
        match (report, rt.error) {
            (Some(r), _) => ui.label(RichText::new(sky_view::summary(r)).strong()),
            (None, Some(e)) => ui.label(RichText::new(sky_view::error_text(e)).strong()),
            (None, None) => ui.label(RichText::new(t!("skywin.first")).weak()),
        };
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(!running, egui::Button::new(t!("skywin.refresh"))).clicked() {
                state.runtime.sky_align.refresh = true;
            }
            let s = &mut state.settings.sky_align;
            let mut changed = ui.checkbox(&mut s.live, t!("skywin.live")).on_hover_text(t!("skywin.live_tip")).changed();
            ui.label(t!("skywin.tolerance")).on_hover_text(t!("skywin.tolerance_tip"));
            let drag = egui::DragValue::new(&mut s.tolerance).range(TOLERANCE_MIN..=TOLERANCE_MAX).speed(0.5).max_decimals(0);
            changed |= ui.add(drag).on_hover_text(t!("skywin.tolerance_tip")).changed();
            state.settings_dirty |= changed;
        });
        if running {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t!("skywin.running"));
            });
        } else if report.is_some() && sky_view::out_of_date(state) && !sky_view::fix_shown(state) {
            ui.label(RichText::new(t!("skywin.old")).color(theme::warning()));
        } else if let Some(r) = report {
            let s = &r.stats;
            ui.label(RichText::new(tf!("skywin.stats", s.edge_ok + s.edge_open, s.edge_closed, s.elapsed_ms)).weak().small());
        }
    }

    fn group(
        &mut self,
        ui: &mut Ui,
        state: &mut AppState,
        report: &SkyAlignReport,
        kind: FindingKind,
        list: &[usize],
        moved: bool,
    ) {
        let title = format!("{} ({})", sky_view::kind_name(kind), list.len());
        let id = ui.scope_id().with(("sky_align_kind", kind.name()));
        let mut head = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, self.open.is_none());
        if moved && self.open == Some(kind) {
            head.set_open(true);
        }
        head.show_header(ui, |ui| {
            ui.label(RichText::new(title).strong());
            for fix in sky_view::fixes_for(kind) {
                if ui.small_button(fix_name(*fix)).on_hover_text(fix_tip(*fix)).clicked() {
                    preview(state, *fix, Vec::new());
                }
            }
        })
        .body(|ui| {
            let chosen = state.runtime.sky_align.selected;
            let far = chosen.and_then(|c| list.iter().position(|i| *i == c)).filter(|p| *p >= ROWS);
            for i in list.iter().take(ROWS).chain(far.map(|p| &list[p])) {
                row(ui, state, &report.findings[*i], *i, chosen == Some(*i), moved);
            }
            if list.len() > ROWS {
                ui.label(RichText::new(tf!("skywin.more", list.len() - ROWS)).weak());
            }
        });
    }
}

fn row(ui: &mut Ui, state: &mut AppState, f: &Finding, index: usize, chosen: bool, moved: bool) {
    ui.horizontal(|ui| {
        let (mark, color, tip) = severity_mark(f.severity);
        ui.add_sized([26.0, 14.0], egui::Label::new(RichText::new(mark).color(color).small())).on_hover_text(tip);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let some = !f.objects.is_empty();
            if ui.add_enabled(some, egui::Button::new(t!("skywin.select")).small()).on_hover_text(t!("skywin.select_tip")).clicked() {
                select_objects(state, f);
            }
            // Changes the playable map, so it is offered for this finding only and never with the others.
            if f.notes.contains(&FindingNote::MapWaterEnds) {
                let fix = SkyFixKind::ExtendMapWater;
                if ui.small_button(fix_name(fix)).on_hover_text(fix_tip(fix)).clicked() {
                    preview(state, fix, Vec::new());
                }
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let label = egui::Button::selectable(chosen, sky_view::describe(state, f)).truncate();
                let r = ui.add(label).on_hover_ui(|ui| {
                    ui.label(t!("skywin.go_tip"));
                    ui.label(tip);
                    for n in &f.notes {
                        ui.label(RichText::new(note_text(*n)).weak());
                    }
                    let p = f.world_pos;
                    ui.label(RichText::new(format!("{:.0} {:.0} {:.0}", p.x, p.y, p.z)).weak());
                });
                if r.clicked() {
                    sky_view::go_to_finding(state, index, false);
                }
                if chosen && moved {
                    r.scroll_to_me(None);
                }
            });
        });
    });
}

fn view_switches(ui: &mut Ui, state: &mut AppState) {
    ui.checkbox(&mut state.runtime.render.game_look, t!("skywin.game_look")).on_hover_text(t!("skywin.game_look_tip"));
    let s = &mut state.settings.sky_align;
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        changed |= ui.checkbox(&mut s.in_place, t!("skywin.in_place")).on_hover_text(t!("skywin.in_place_tip")).changed();
        ui.add_enabled_ui(s.in_place, |ui| {
            ui.spacing_mut().slider_width = 70.0;
            ui.label(t!("skywin.opacity"));
            changed |= ui.add(egui::Slider::new(&mut s.in_place_opacity, 0.1..=1.0).show_value(false)).changed();
            ui.label(t!("skywin.tint"));
            changed |= ui.add(egui::Slider::new(&mut s.in_place_tint, 0.0..=1.0).show_value(false)).changed();
        });
    });
    changed |= ui.checkbox(&mut s.overlay, t!("skywin.keep_overlay")).on_hover_text(t!("skywin.keep_overlay_tip")).changed();
    state.settings_dirty |= changed;
}

fn walk(ui: &mut Ui, state: &mut AppState) {
    let n = state.runtime.sky_align.stops.len();
    ui.horizontal_wrapped(|ui| {
        ui.label(t!("skywin.walk")).on_hover_text(t!("skywin.walk_tip"));
        ui.add_enabled_ui(n > 0, |ui| {
            if ui.button("\u{25C0}").on_hover_text(t!("skywin.walk_back")).clicked() {
                state.runtime.sky_align.playing = false;
                sky_view::step_walk(state, -1);
            }
            let playing = state.runtime.sky_align.playing;
            let (icon, tip) = if playing { ("\u{23F8}", t!("skywin.walk_pause")) } else { ("\u{25B6}", t!("skywin.walk_play")) };
            if ui.button(icon).on_hover_text(tip).clicked() {
                state.runtime.sky_align.playing = !playing && sky_view::step_walk(state, 1);
            }
            if ui.button("\u{25B6}\u{25B6}").on_hover_text(t!("skywin.walk_on")).clicked() {
                state.runtime.sky_align.playing = false;
                sky_view::step_walk(state, 1);
            }
        });
        if let Some(i) = state.runtime.sky_align.stop {
            let rt = &state.runtime.sky_align;
            let side = rt.stops.get(i).and_then(|s| rt.report.as_ref()?.samples.get(*s)).map(|s| sky_view::side_name(s.outward));
            ui.label(tf!("skywin.stop", i + 1, n, side.unwrap_or_default()));
        }
        let secs = &mut state.settings.sky_align.walk_seconds;
        let drag = egui::DragValue::new(secs).range(0.5..=30.0).speed(0.05).max_decimals(1).suffix(" s");
        if ui.add(drag).on_hover_text(t!("skywin.walk_seconds_tip")).changed() {
            state.settings_dirty = true;
        }
    });
}

/// "Repair everything" and "Plant the new ground".
fn repair_all_row(ui: &mut Ui, state: &mut AppState) {
    ui.horizontal_wrapped(|ui| {
        let button = egui::Button::new(RichText::new(t!("skywin.repair_all")).strong());
        if ui.add(button).on_hover_text(t!("skywin.repair_all_tip")).clicked()
            && let Err(e) = sky_view::preview_all(state)
        {
            state.notify(Severity::Error, tf!("skywin.failed", e));
        }
        let plant = &mut state.settings.sky_align.plant;
        if ui.checkbox(plant, t!("skywin.plant")).on_hover_text(t!("skywin.plant_tip")).changed() {
            state.settings_dirty = true;
        }
        if ui.small_button(fix_name(SkyFixKind::PlantProps)).on_hover_text(fix_tip(SkyFixKind::PlantProps)).clicked() {
            preview(state, SkyFixKind::PlantProps, Vec::new());
        }
    });
}

/// The previewed fix: what it would do, Apply and Cancel.
fn fix_bar(ui: &mut Ui, state: &mut AppState) {
    let Some(p) = state.runtime.sky_align.preview.clone() else { return };
    let mut done = false;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        let title = if p.all.is_some() { t!("skywin.repair_all") } else { fix_name(p.request.kind) };
        ui.label(RichText::new(title).strong());
        if p.changes() == 0 {
            ui.label(t!("skywin.nothing"));
        } else if let Some(all) = &p.all {
            // The repairs run in rounds: one line per repair.
            for kind in SkyFixKind::ALL {
                let n: usize = all.steps.iter().filter(|(k, _)| *k == kind).map(|(_, n)| n).sum();
                if n > 0 {
                    ui.label(RichText::new(format!("{}: {n}", fix_name(kind).trim_end_matches('.'))).weak().small());
                }
            }
            if let (Some(b), Some(a)) = (&all.before, &all.after) {
                ui.label(tf!("skywin.all_result", sky_view::visible_count(b), sky_view::visible_count(a)));
            }
        } else {
            if p.request.kind == SkyFixKind::ExtendMapWater {
                ui.label(RichText::new(t!("skywin.playable")).color(ui.visuals().warn_fg_color));
            }
            ui.label(tf!("skywin.plan", p.plan.moves.len(), p.plan.tiles.len(), p.plan.create.len() + p.plan.plant.len(), p.plan.remove.len()));
        }
        let mut why: Vec<(SkyFixSkip, usize)> = Vec::new();
        for (_, s) in &p.plan.skipped {
            match why.iter_mut().find(|(w, _)| w == s) {
                Some((_, n)) => *n += 1,
                None => why.push((*s, 1)),
            }
        }
        for (s, n) in why {
            ui.label(RichText::new(tf!("skywin.skipped", n, skip_text(s))).weak().small());
        }
        if p.changes() > 0 {
            ui.horizontal(|ui| {
                let shown = sky_view::fix_shown(state);
                for (on, label) in [(false, t!("skywin.before")), (true, t!("skywin.with_fix"))] {
                    if ui.selectable_label(shown == on, label).on_hover_text(t!("skywin.compare_tip")).clicked()
                        && let Err(e) = sky_view::show_fix(state, on)
                    {
                        state.notify(Severity::Error, tf!("skywin.failed", e));
                    }
                }
            });
        }
        ui.horizontal(|ui| {
            if p.changes() > 0 && ui.button(RichText::new(t!("skywin.apply")).strong()).on_hover_text(t!("skywin.apply_tip")).clicked() {
                apply(state);
            }
            done = ui.button(t!("common.cancel")).clicked();
        });
    });
    if done {
        sky_view::cancel_fix(state);
    }
    ui.separator();
}

#[cfg(test)]
mod tests {
    use glam::DVec3;
    use hp_app::runtime::CheckKey;
    use hp_app::testing::{run_ctx, test_state};
    use hp_editor::sky_align::{EdgeSample, EdgeStatus, SkyAlignStats, SkySpace};

    use super::*;

    fn finding(kind: FindingKind, severity: FindingSeverity, x: f64, value: f64) -> Finding {
        let p = DVec3::new(x, 0.0, 0.0);
        Finding {
            kind,
            severity,
            world_pos: p,
            sky_pos: p / 16.0,
            extent: hp_geom::Aabb::new(p - DVec3::splat(8.0), p + DVec3::splat(8.0)),
            value,
            objects: vec![ObjRef::Solid(2), ObjRef::Entity(999_999)],
            notes: vec![FindingNote::VisibilityGuess, FindingNote::OriginOnly],
        }
    }

    fn report() -> SkyAlignReport {
        let samples = (0..20)
            .map(|i| EdgeSample {
                world_pos: DVec3::new(f64::from(i) * 128.0, 0.0, 0.0),
                outward: DVec3::Y,
                world_z: Some(0.0),
                sky_z: Some(50.0),
                delta: Some(50.0),
                status: EdgeStatus::StepUp,
                visible: true,
            })
            .collect();
        SkyAlignReport {
            camera: 1,
            space: SkySpace { camera: DVec3::ZERO, scale: 16.0 },
            room: None,
            footprint: Vec::new(),
            samples,
            findings: FindingKind::ALL
                .into_iter()
                .map(|k| finding(k, FindingSeverity::Low, 0.0, 10.0))
                .chain((0..80).map(|i| finding(FindingKind::FloatingSkyProp, FindingSeverity::High, f64::from(i) * 600.0, f64::from(i))))
                .collect(),
            stats: SkyAlignStats { edge_step: 128.0, ..Default::default() },
        }
    }

    fn put(state: &mut AppState) {
        let key = CheckKey {
            map: state.sidecar.serial(),
            revision: state.doc.scene_revision(),
            camera: None,
            tolerance: state.settings.sky_align.tolerance(),
        };
        sky_view::set_result(state, None, key, Ok(report()));
    }

    #[test]
    fn groups_have_the_worst_kind_and_the_worst_finding_first() {
        let r = report();
        let g = groups(&r);
        assert_eq!(g.len(), FindingKind::ALL.len());
        assert_eq!((g[0].0, g[0].1.len()), (FindingKind::FloatingSkyProp, 81));
        assert_eq!(r.findings[g[0].1[0]].value, 79.0);
    }

    #[test]
    fn the_window_draws_every_state_in_every_language() {
        let _lang = crate::lang_lock();
        crate::register_translations();
        let mut state = test_state();
        let mut d = SkyAlignDialog::default();
        run_ctx(&mut state, |ctx, state| d.show(ctx, state));
        assert!(state.runtime.sky_align.key.is_none(), "closed: nothing is checked");
        state.ui.show_sky_align = true;
        run_ctx(&mut state, |ctx, state| d.show(ctx, state));
        put(&mut state);
        for lang in [hp_app::i18n::Lang::En, hp_app::i18n::Lang::Fr, hp_app::i18n::Lang::Ru, hp_app::i18n::Lang::En] {
            hp_app::i18n::set_lang(lang);
            assert!(sky_view::step_finding(&mut state, 1));
            run_ctx(&mut state, |ctx, state| d.show(ctx, state));
        }
        assert_eq!(state.runtime.sky_align.selected, Some(3));
        assert!(state.ui.show_sky_align);
        let f = report().findings[0].clone();
        select_objects(&mut state, &f);
        assert_eq!(state.doc.selected_objects(), vec![ObjRef::Solid(2)], "objects that are gone are left out");
    }

    #[test]
    fn every_code_has_a_text_in_three_languages() {
        crate::register_translations();
        let mut keys: Vec<String> = Vec::new();
        keys.extend(SkyFixKind::ALL.iter().flat_map(|k| [format!("skywin.fix.{}", k.name()), format!("skywin.fix.{}.tip", k.name())]));
        for n in [
            FindingNote::OriginOnly,
            FindingNote::VisibilityGuess,
            FindingNote::MayBeOnPurpose,
            FindingNote::NoGroundBelow,
            FindingNote::CameraAnglesIgnored,
            FindingNote::BadScale,
            FindingNote::ContinuesTheEdge,
            FindingNote::InWater,
            FindingNote::AtTheEdge,
            FindingNote::GroundOverWater,
            FindingNote::MapWaterEnds,
        ] {
            keys.push(format!("skywin.note.{}", n.name()));
        }
        for s in [
            SkyFixSkip::NoConstantOffset,
            SkyFixSkip::NotADisplacement,
            SkyFixSkip::NoGroundBelow,
            SkyFixSkip::NoModel,
            SkyFixSkip::InInstance,
            SkyFixSkip::NoTileFits,
            SkyFixSkip::NotABox,
            SkyFixSkip::NoSensibleGround,
            SkyFixSkip::NothingToCopy,
        ] {
            keys.push(format!("skywin.skip.{}", s.name()));
        }
        for k in keys {
            assert!(hp_app::i18n::has_key(&k) && hp_app::i18n::has_translation(&k, hp_app::i18n::Lang::Ru), "{k}");
        }
    }
}
