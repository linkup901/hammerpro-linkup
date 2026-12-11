//! CSEET: the Review panel. Lists the proposals of the open map (automatic fixes and AI edits staged for
//! review, see `hp_app::review`): a before/after ghost in the views and a highlighted selection (Preview), the
//! counts, the evidence picture of the 3D view, and Approve (all or the ticked changes, one undo step) or
//! Reject. The decisions of the map are listed under History.

use std::collections::HashMap;

use egui::{RichText, Ui};
use hp_app::automation::{self as auto, Scope};
use hp_app::review::{self, Proposal};
use hp_app::{AppState, Severity, t, tf};
use hp_editor::proposal::ItemChange;

use crate::dialogs::MapDialog;

/// Changes listed per proposal at most (the rest are counted).
const MAX_ROWS: usize = 300;
/// Decisions shown under History.
const HISTORY_ROWS: usize = 30;

pub(crate) fn dialogs() -> Vec<Box<dyn MapDialog>> {
    vec![Box::new(ReviewPanel::default())]
}

#[derive(Default)]
pub(crate) struct ReviewPanel {
    notes: HashMap<u64, String>,
    textures: HashMap<u64, egui::TextureHandle>,
}

enum Choice {
    Preview(u64),
    Approve(u64, bool),
    Reject(u64),
    Tick(u64, usize, bool),
    TickAll(u64, bool),
}

pub(crate) fn counts_text(p: &Proposal) -> String {
    let c = p.staged.counts();
    tf!("review.counts", p.staged.items.len(), c.added, c.removed, c.changed)
}

fn change_text(c: ItemChange) -> &'static str {
    match c {
        ItemChange::Added => t!("review.added"),
        ItemChange::Removed => t!("review.removed"),
        ItemChange::Changed => t!("review.changed"),
    }
}

fn when_text(secs: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let ago = now.saturating_sub(secs);
    if ago < 60 {
        t!("review.just_now").to_owned()
    } else if ago < 3600 {
        tf!("review.minutes_ago", ago / 60)
    } else if ago < 86_400 {
        tf!("review.hours_ago", ago / 3600)
    } else {
        tf!("review.days_ago", ago / 86_400)
    }
}

impl ReviewPanel {
    fn thumbnail(&mut self, ui: &mut Ui, p: &Proposal) {
        let Some(ev) = &p.evidence else {
            ui.label(RichText::new(t!("review.no_evidence")).weak().small());
            return;
        };
        if ev.rgba.len() != (ev.width as usize) * (ev.height as usize) * 4 || ev.width == 0 {
            return;
        }
        let tex = self.textures.entry(p.id).or_insert_with(|| {
            let img = egui::ColorImage::from_rgba_unmultiplied([ev.width as usize, ev.height as usize], &ev.rgba);
            ui.ctx().load_texture(format!("hp_review_evidence_{}", p.id), img, egui::TextureOptions::LINEAR)
        });
        let size = egui::vec2(ev.width as f32, ev.height as f32) * (200.0 / ev.width as f32);
        let r = ui.add(egui::Image::new((tex.id(), size)));
        if let Some(f) = &ev.file {
            r.on_hover_text(f.display().to_string());
        }
    }

    fn proposal_ui(&mut self, ui: &mut Ui, p: &Proposal, selected: bool, out: &mut Vec<Choice>) {
        let head = format!("{} · {}", p.title, counts_text(p));
        egui::CollapsingHeader::new(RichText::new(head).strong())
            .id_salt(("hp_review_p", p.id))
            .default_open(selected)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(hp_app::i18n::tr(&p.source.label_key())).small());
                    ui.label(RichText::new(format!("· {} · {}", p.tool, when_text(p.created))).weak().small());
                });
                ui.horizontal(|ui| {
                    self.thumbnail(ui, p);
                    ui.vertical(|ui| {
                        if ui.add(egui::Button::selectable(selected, t!("review.preview"))).on_hover_text(t!("review.preview_tip")).clicked() {
                            out.push(Choice::Preview(p.id));
                        }
                        let ticked = p.checked.iter().filter(|c| **c).count();
                        let all = ticked == p.checked.len();
                        let label = if all { t!("review.approve").to_owned() } else { tf!("review.approve_some", ticked) };
                        if ui.add_enabled(ticked > 0, egui::Button::new(label)).on_hover_text(t!("review.approve_tip")).clicked() {
                            out.push(Choice::Approve(p.id, false));
                        }
                        if ui.button(t!("review.reject")).on_hover_text(t!("review.reject_tip")).clicked() {
                            out.push(Choice::Reject(p.id));
                        }
                    });
                });
                let note = self.notes.entry(p.id).or_default();
                ui.add(egui::TextEdit::singleline(note).hint_text(t!("review.note_hint")).desired_width(f32::INFINITY));
                egui::CollapsingHeader::new(t!("review.changes")).id_salt(("hp_review_items", p.id)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui.small_button(t!("review.tick_all")).clicked() {
                            out.push(Choice::TickAll(p.id, true));
                        }
                        if ui.small_button(t!("review.tick_none")).clicked() {
                            out.push(Choice::TickAll(p.id, false));
                        }
                    });
                    egui::ScrollArea::vertical().max_height(220.0).id_salt(("hp_review_scroll", p.id)).show(ui, |ui| {
                        for (i, item) in p.staged.items.iter().enumerate().take(MAX_ROWS) {
                            let mut on = p.checked.get(i).copied().unwrap_or(false);
                            let text = format!("{} · {}", change_text(item.change()), item.label());
                            let r = ui.checkbox(&mut on, text);
                            let details = item.details();
                            let r = if details.is_empty() { r } else { r.on_hover_text(details.join("\n")) };
                            if r.changed() {
                                out.push(Choice::Tick(p.id, i, on));
                            }
                        }
                        if p.staged.items.len() > MAX_ROWS {
                            ui.weak(tf!("review.more", p.staged.items.len() - MAX_ROWS));
                        }
                    });
                });
            });
    }

    fn apply(&mut self, state: &mut AppState, choices: Vec<Choice>) {
        for c in choices {
            let r = match c {
                Choice::Preview(id) => review::preview(state, id).map(|_| ()),
                Choice::Tick(id, i, on) => review::set_checked(state, id, &[i], on),
                Choice::TickAll(id, on) => {
                    let n = review::get(state, id).map_or(0, |p| p.checked.len());
                    let all: Vec<usize> = (0..n).collect();
                    review::set_checked(state, id, &all, on)
                }
                Choice::Approve(id, force) => {
                    let note = self.notes.remove(&id).unwrap_or_default();
                    self.textures.remove(&id);
                    review::approve(state, id, None, force, &note).map(|a| {
                        let msg = if a.report.conflicts.is_empty() {
                            tf!("review.approved", a.report.applied)
                        } else {
                            tf!("review.approved_conflicts", a.report.applied, a.report.conflicts.len())
                        };
                        state.notify(Severity::Info, msg);
                    })
                }
                Choice::Reject(id) => {
                    let note = self.notes.remove(&id).unwrap_or_default();
                    self.textures.remove(&id);
                    review::reject(state, id, &note).map(|_| ())
                }
            };
            if let Err(e) = r {
                state.notify(Severity::Warning, e);
            }
        }
    }

    pub(crate) fn body(&mut self, ui: &mut Ui, state: &mut AppState) {
        let mut on = review::staging_on(state);
        if ui.checkbox(&mut on, t!("review.stage_toggle")).on_hover_text(t!("review.stage_toggle_tip")).changed() {
            let v = if on { "on" } else { "off" };
            if let Err(e) = auto::edit(state, Scope::Global, |l| auto::set(l, auto::STAGE_FOR_REVIEW, "enabled", v)) {
                state.notify(Severity::Warning, e);
            }
        }
        let list: Vec<Proposal> = review::pending(state).cloned().collect();
        let selected = state.runtime.review.selected;
        let mut choices = Vec::new();
        if list.is_empty() {
            ui.weak(t!("review.empty"));
        } else {
            ui.horizontal(|ui| {
                ui.label(tf!("review.pending", list.len()));
                if ui.button(t!("review.approve_all")).on_hover_text(t!("review.approve_all_tip")).clicked() {
                    choices.extend(list.iter().map(|p| Choice::Approve(p.id, false)));
                }
                if ui.button(t!("review.reject_all")).clicked() {
                    choices.extend(list.iter().map(|p| Choice::Reject(p.id)));
                }
            });
            egui::ScrollArea::vertical().max_height(480.0).id_salt("hp_review_list").show(ui, |ui| {
                for p in &list {
                    self.proposal_ui(ui, p, selected == Some(p.id), &mut choices);
                    ui.separator();
                }
            });
        }
        let ids: Vec<u64> = list.iter().map(|p| p.id).collect();
        self.textures.retain(|id, _| ids.contains(id));
        self.apply(state, choices);
        egui::CollapsingHeader::new(t!("review.history")).id_salt("hp_review_history").show(ui, |ui| {
            let log = review::history(state);
            if log.is_empty() {
                ui.weak(t!("review.history_empty"));
            }
            for d in log.iter().rev().take(HISTORY_ROWS) {
                let what = format!("{} · {} · {}/{} · {}", d.decision, d.title, d.applied, d.items, when_text(d.when));
                let r = ui.label(RichText::new(what).small());
                if !d.note.is_empty() {
                    r.on_hover_text(&d.note);
                }
            }
        });
    }
}

impl MapDialog for ReviewPanel {
    fn show(&mut self, ctx: &egui::Context, state: &mut AppState) {
        if !state.runtime.review.show_panel {
            return;
        }
        let mut open = true;
        egui::Window::new(t!("review.title"))
            .id(egui::Id::unique("hp_review_panel"))
            .open(&mut open)
            .default_width(380.0)
            .resizable(true)
            .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-16.0, 64.0))
            .show(ctx, |ui| self.body(ui, state));
        if !open {
            state.runtime.review.show_panel = false;
            state.runtime.review.selected = None;
            state.runtime.review.serial += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::DVec3;
    use hp_app::testing::{run_ctx, test_state};
    use hp_editor::{ObjRef, Owner};

    use super::*;

    #[test]
    fn the_panel_lists_previews_and_decides() {
        let _lang = crate::lang_lock();
        crate::register_translations();
        let mut state = test_state();
        let bounds = hp_geom::Aabb::new(DVec3::ZERO, DVec3::splat(64.0));
        let a = state.doc.create_primitive(&hp_geom::PrimitiveParams { bounds, ..Default::default() }, Owner::World).unwrap()[0];
        auto::edit(&mut state, Scope::Global, |l| auto::set(l, auto::STAGE_FOR_REVIEW, "enabled", "on")).unwrap();
        let (_, id) = review::run_fix(&mut state, review::Source::RepairIds, "test", "Nudge", |s| {
            s.doc.translate(&[ObjRef::Solid(a)], DVec3::X)
        });
        let id = id.unwrap();
        assert!(state.runtime.review.show_panel);
        let mut panel = ReviewPanel::default();
        run_ctx(&mut state, |ctx, state| panel.show(ctx, state));
        let p = review::get(&state, id).unwrap().clone();
        assert_eq!(counts_text(&p), "Changes: 1 (0 added, 0 removed, 1 changed)");
        panel.apply(&mut state, vec![Choice::Preview(id)]);
        assert_eq!(state.runtime.review.selected, Some(id));
        panel.apply(&mut state, vec![Choice::TickAll(id, false), Choice::Approve(id, false)]);
        assert!(review::get(&state, id).is_some(), "nothing ticked: not approved");
        panel.apply(&mut state, vec![Choice::TickAll(id, true), Choice::Approve(id, false)]);
        assert!(review::get(&state, id).is_none());
        assert_eq!(state.doc.scene().solid_bounds(a).unwrap().min.x, 1.0);
        run_ctx(&mut state, |ctx, state| panel.show(ctx, state));
    }
}
