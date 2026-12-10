//! CSEET: draws the guided tour (spotlight + callout with Next / Back / Skip), the "take a tour?" card shown
//! after the setup assistant, Help > Tutorials, and the first-open overlay hints.

use egui::{Align2, Color32, Context, Id, Order, Rect, RichText, Stroke, Ui, vec2};
use hp_app::actions::shortcut_label;
use hp_app::anchors;
use hp_app::i18n::lang;
use hp_app::tour::{self, Move};
use hp_app::view_overlays;
use hp_app::{AppState, t, tf};

use crate::common::Check;

/// Frames a target may be missing before its step is skipped (the target may appear after `open`).
const MISSING_FRAMES: u32 = 8;
/// Re-check the overlay hints every this many frames.
const HINT_EVERY: u64 = 20;

/// What the tour wants the shell to open (settings pages are the shell's).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Open {
    Settings(String),
}

#[derive(Debug, Default)]
pub struct TourUi {
    first_run_was_open: bool,
    missing: u32,
    hint: Option<&'static str>,
    last_hint_check: u64,
}

impl TourUi {
    /// Call once per frame after the other dialogs. Returns a settings page to open, if a step asks for one.
    pub fn show(&mut self, ctx: &Context, state: &mut AppState) -> Option<Open> {
        if self.first_run_was_open && !state.ui.show_first_run {
            offer_after_setup(state);
        }
        self.first_run_was_open = state.ui.show_first_run;
        offer_window(ctx, state);
        let open = self.run(ctx, state);
        if state.ui.tour.track.is_none() && !state.ui.tour.offer && !state.ui.show_first_run {
            self.hints(ctx, state);
        }
        open
    }

    fn run(&mut self, ctx: &Context, state: &mut AppState) -> Option<Open> {
        let (track, step) = tour::current(state)?;
        let mut open = None;
        let key = (track.id.clone(), state.ui.tour.step);
        if state.ui.tour.opened.as_ref() != Some(&key) {
            state.ui.tour.opened = Some(key);
            self.missing = 0;
            open = run_open(state, step.open.as_deref());
        }
        let target = match step.target.as_deref() {
            Some(id) => match anchors::lookup(ctx, id) {
                Some(r) => Some(r),
                None => {
                    self.missing += 1;
                    if self.missing > MISSING_FRAMES {
                        self.missing = 0;
                        let m = if state.ui.tour.dir < 0 && state.ui.tour.step > 0 { Move::Back } else { Move::Next };
                        tour::step(state, m);
                    }
                    ctx.request_repaint();
                    return open;
                }
            },
            None => None,
        };
        let Some(body) = tour::step_body(step, lang()) else {
            tour::step(state, Move::Next);
            return open;
        };
        let body = tour::expand_keys(state, body);
        let title = step.title.get(lang()).to_owned();
        let n = state.ui.tour.step + 1;
        let len = track.steps.len();
        spotlight(ctx, target);
        let screen = ctx.content_rect();
        let width = 360.0_f32.min(screen.width() - 16.0);
        let pos = match target {
            Some(r) if r.bottom() + 220.0 < screen.bottom() => egui::pos2(r.left().max(8.0), r.bottom() + 10.0),
            Some(r) if r.top() - 220.0 > screen.top() => egui::pos2(r.left().max(8.0), r.top() - 230.0),
            Some(r) => egui::pos2((r.right() + 10.0).min(screen.right() - width - 8.0), r.top().max(8.0)),
            None => screen.center() - vec2(width / 2.0, 110.0),
        };
        let pos = egui::pos2(pos.x.min(screen.right() - width - 8.0).max(8.0), pos.y.max(8.0));
        let mut moved = None;
        egui::Area::new(Id::unique("cseet_tour_callout"))
            .order(Order::Tooltip)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).inner_margin(12.0).show(ui, |ui| {
                    ui.set_width(width);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&title).strong().size(15.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(tf!("tour.step_of", n, len)).small().weak());
                        });
                    });
                    ui.label(RichText::new(track.title.get(lang())).small().weak());
                    ui.add_space(4.0);
                    ui.label(&body);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.add_enabled(n > 1, egui::Button::new(t!("tour.back"))).clicked() {
                            moved = Some(Move::Back);
                        }
                        let next = if n >= len { t!("tour.finish") } else { t!("tour.next") };
                        if ui.button(RichText::new(next).strong()).clicked() {
                            moved = Some(Move::Next);
                        }
                        if ui.button(t!("tour.skip")).clicked() {
                            moved = Some(Move::Skip);
                        }
                        let mut dont = state.settings.tour.dont_offer;
                        if ui.checkbox(&mut dont, t!("tour.dont_show")).changed() {
                            state.settings.tour.dont_offer = dont;
                            state.settings_dirty = true;
                        }
                    });
                });
            });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            moved = Some(Move::Skip);
        }
        if let Some(m) = moved {
            tour::step(state, m);
        }
        open
    }

    fn hints(&mut self, ctx: &Context, state: &mut AppState) {
        if state.settings.tour.no_hints {
            self.hint = None;
            return;
        }
        let frame = ctx.cumulative_frame_nr();
        if self.hint.is_none() && frame.saturating_sub(self.last_hint_check) >= HINT_EVERY {
            self.last_hint_check = frame;
            self.hint = view_overlays::pending_hints(state).first().map(|i| i.id);
        }
        let Some(item) = self.hint.and_then(view_overlays::find) else { return };
        let screen = ctx.content_rect();
        let mut done = false;
        egui::Area::new(Id::unique("cseet_overlay_hint"))
            .order(Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, vec2(-16.0, -40.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).inner_margin(10.0).show(ui, |ui| {
                    ui.set_max_width(340.0_f32.min(screen.width() - 32.0));
                    ui.label(RichText::new(t!("overlays.hint_title")).strong());
                    ui.label(hint_text(state, item));
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(t!("overlays.hint_ok")).clicked() {
                            done = true;
                        }
                        if ui.button(t!("overlays.hint_hide")).clicked() {
                            item.set(state, false);
                            done = true;
                        }
                        if ui.button(t!("overlays.hint_open")).clicked() {
                            state.ui.show_overlays_panel = true;
                            done = true;
                        }
                        let mut no = state.settings.tour.no_hints;
                        if ui.checkbox(&mut no, t!("overlays.no_hints")).changed() {
                            state.settings.tour.no_hints = no;
                            done = true;
                        }
                    });
                });
            });
        if done {
            state.settings.tour.hints_seen.insert(item.id.to_owned());
            state.settings_dirty = true;
            self.hint = None;
        }
    }
}

/// "These show arrows from ... Toggle: View > Show / hide > I/O lines (shortcut)".
pub fn hint_text(state: &AppState, item: &view_overlays::OverlayItem) -> String {
    let tip = item.tip();
    let mut chars = tip.chars();
    let tip = match chars.next() {
        Some(c) => c.to_lowercase().chain(chars).collect::<String>(),
        None => String::new(),
    };
    let mut text = tf!("overlays.hint", tip, item.label());
    if let Some(sc) = item.shortcut(state) {
        text.push_str(&format!(" ({})", shortcut_label(&sc)));
    }
    text
}

fn run_open(state: &mut AppState, open: Option<&str>) -> Option<Open> {
    match open? {
        "overlays_panel" => state.ui.show_overlays_panel = true,
        "problems" => state.ui.show_problems = true,
        other => {
            if let Some(page) = other.strip_prefix("settings:") {
                return Some(Open::Settings(page.to_owned()));
            }
            log::debug!("tour: unknown open hook {other}");
        }
    }
    None
}

fn spotlight(ctx: &Context, target: Option<Rect>) {
    let screen = ctx.content_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(Order::Foreground, Id::unique("cseet_tour_dim")));
    let dim = Color32::from_black_alpha(130);
    match target {
        Some(r) => {
            let r = r.expand(4.0).intersect(screen);
            painter.rect_filled(Rect::from_min_max(screen.min, egui::pos2(screen.right(), r.top())), 0.0, dim);
            painter.rect_filled(Rect::from_min_max(egui::pos2(screen.left(), r.bottom()), screen.max), 0.0, dim);
            painter.rect_filled(Rect::from_min_max(egui::pos2(screen.left(), r.top()), egui::pos2(r.left(), r.bottom())), 0.0, dim);
            painter.rect_filled(Rect::from_min_max(egui::pos2(r.right(), r.top()), egui::pos2(screen.right(), r.bottom())), 0.0, dim);
            painter.rect_stroke(r, 4.0, Stroke::new(2.5, hp_app::theme::warning()), egui::StrokeKind::Outside);
        }
        None => {
            painter.rect_filled(screen, 0.0, dim);
        }
    }
}

fn offer_after_setup(state: &mut AppState) {
    let s = &state.settings.tour;
    if !s.dont_offer && !s.offered && state.ui.tour.track.is_none() {
        state.ui.tour.offer = true;
        state.settings.tour.offered = true;
        state.settings_dirty = true;
    }
}

fn offer_window(ctx: &Context, state: &mut AppState) {
    if !state.ui.tour.offer {
        return;
    }
    let mut open = true;
    egui::Window::new(t!("tour.offer_title"))
        .id(Id::unique("cseet_tour_offer"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.label(t!("tour.offer_body"));
            ui.add_space(6.0);
            track_buttons(ui, state, true);
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(t!("tour.not_now")).clicked() {
                    state.ui.tour.offer = false;
                }
                let mut dont = state.settings.tour.dont_offer;
                if ui.checkbox(&mut dont, t!("tour.dont_show")).changed() {
                    state.settings.tour.dont_offer = dont;
                    state.settings_dirty = true;
                }
            });
        });
    if !open {
        state.ui.tour.offer = false;
    }
}

fn track_buttons(ui: &mut Ui, state: &mut AppState, big: bool) {
    for (id, at, len, done) in tour::progress(state) {
        let Some(track) = tour::tours().track(&id) else { continue };
        let title = track.title.get(lang()).to_owned();
        let label = if done { format!("{title}  ({})", t!("tour.done_mark")) } else { title };
        let r = if big { ui.button(RichText::new(&label).strong()) } else { ui.button(&label) };
        let r = r.on_hover_text(track.summary.get(lang()));
        if r.clicked() {
            let _ = tour::start(state, &id, false);
            ui.close();
        }
        if at > 0 && !done && ui.small_button(tf!("tour.resume", at + 1, len)).clicked() {
            let _ = tour::start(state, &id, true);
            ui.close();
        }
    }
}

/// Help > Tutorials.
pub fn tutorials_menu(ui: &mut Ui, state: &mut AppState) {
    crate::menu::submenu(ui, t!("tour.menu"), |ui| {
        ui.set_min_width(300.0);
        track_buttons(ui, state, false);
        ui.separator();
        if crate::menu::menu_entry(ui, t!("tour.reset_hints"), None, true, Check::None).clicked() {
            state.settings.tour.hints_seen.clear();
            state.settings.tour.no_hints = false;
            state.settings_dirty = true;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tour_offer_after_setup_and_steps_with_ui() {
        let _g = crate::tests::lang_guard();
        crate::register_translations();
        let mut state = hp_app::testing::test_state();
        let mut ui = TourUi::default();
        state.ui.show_first_run = true;
        hp_app::testing::run_ctx(&mut state, |ctx, state| {
            ui.show(ctx, state);
        });
        state.ui.show_first_run = false;
        hp_app::testing::run_ctx(&mut state, |ctx, state| {
            ui.show(ctx, state);
        });
        assert!(state.ui.tour.offer && state.settings.tour.offered);
        state.ui.tour.offer = false;
        hp_app::tour::start(&mut state, "hammerpp", false).unwrap();
        // "views" targets the viewports anchor, which nobody draws here: the step is skipped after a few frames.
        hp_app::tour::step(&mut state, Move::Next);
        assert_eq!(hp_app::tour::current(&state).unwrap().1.id, "views");
        for _ in 0..6 {
            hp_app::testing::run_ctx(&mut state, |ctx, state| {
                ui.show(ctx, state);
            });
        }
        assert_ne!(hp_app::tour::current(&state).map(|c| c.1.id.as_str()), Some("views"));
        // A step with an `open` hook opens what it talks about.
        state.ui.show_overlays_panel = false;
        hp_app::tour::start(&mut state, "turn_off", false).unwrap();
        while hp_app::tour::current(&state).is_some_and(|c| c.1.id != "hints") {
            hp_app::tour::step(&mut state, Move::Next);
        }
        hp_app::testing::run_ctx(&mut state, |ctx, state| {
            ui.show(ctx, state);
        });
        assert!(state.ui.show_overlays_panel);
    }

    #[test]
    fn hint_text_names_the_toggle() {
        let _g = crate::tests::lang_guard();
        crate::register_translations();
        hp_app::i18n::set_lang(hp_app::i18n::Lang::En);
        let state = hp_app::testing::test_state();
        let text = hint_text(&state, view_overlays::find("io_lines").unwrap());
        assert!(text.starts_with("These show arrows from the selected entity"), "{text}");
        assert!(text.contains("View > Show / hide > I/O lines"), "{text}");
    }
}
