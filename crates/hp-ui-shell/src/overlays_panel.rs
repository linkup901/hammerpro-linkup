//! CSEET: View > Show / hide ("What's on screen"): every overlay the views draw, grouped, with a checkbox, a
//! one-line explanation, its shortcut, and a Hammer++ defaults button.

use egui::{Context, RichText, Ui};
use hp_app::actions::shortcut_label;
use hp_app::anchors;
use hp_app::view_overlays::{self, OverlayGroup, OverlayItem};
use hp_app::{AppState, t, tf};

#[derive(Debug, Default)]
pub struct OverlaysPanel {
    filter: String,
    note: Option<String>,
}

fn matches(item: &OverlayItem, filter: &str) -> bool {
    let f = filter.trim().to_lowercase();
    f.is_empty()
        || item.label().to_lowercase().contains(&f)
        || item.tip().to_lowercase().contains(&f)
        || item.id.contains(&f)
}

impl OverlaysPanel {
    pub fn show(&mut self, ctx: &Context, state: &mut AppState) {
        if !state.ui.show_overlays_panel {
            return;
        }
        let mut open = true;
        let r = egui::Window::new(t!("overlays.title"))
            .id(egui::Id::unique("cseet_overlays_panel"))
            .open(&mut open)
            .default_width(460.0)
            .default_height(560.0)
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| self.contents(ui, state));
        if let Some(r) = r {
            anchors::record(ctx, anchors::OVERLAYS_PANEL, r.response.rect);
        }
        if !open {
            state.ui.show_overlays_panel = false;
        }
    }

    pub fn contents(&mut self, ui: &mut Ui, state: &mut AppState) {
        ui.label(RichText::new(t!("overlays.intro")).weak());
        ui.horizontal_wrapped(|ui| {
            let b = ui.button(t!("overlays.hammerpp_defaults")).on_hover_text(t!("overlays.hammerpp_defaults_tip"));
            anchors::record(ui.ctx(), anchors::OVERLAYS_HAMMERPP_DEFAULTS, b.rect);
            if b.clicked() {
                let n = view_overlays::apply_hammerpp_defaults(state);
                self.note = Some(tf!("overlays.changed", n));
            }
            // Placeholder for cseet-layout: enabled once that branch registers its hook.
            let hook = view_overlays::hammerpp_only_hook();
            let mut only = hook.is_some_and(|(get, _)| get(state));
            let c = ui
                .add_enabled(hook.is_some(), egui::Checkbox::new(&mut only, t!("overlays.hammerpp_only")))
                .on_hover_text(t!("overlays.hammerpp_only_tip"))
                .on_disabled_hover_text(t!("overlays.hammerpp_only_tip"));
            anchors::record(ui.ctx(), anchors::OVERLAYS_HAMMERPP_ONLY, c.rect);
            if c.changed()
                && let Some((_, set)) = hook
            {
                set(state, only);
                state.settings_dirty = true;
            }
        });
        ui.horizontal_wrapped(|ui| {
            let mut no_hints = state.settings.tour.no_hints;
            let c = ui.checkbox(&mut no_hints, t!("overlays.no_hints")).on_hover_text(t!("overlays.no_hints_tip"));
            anchors::record(ui.ctx(), anchors::OVERLAYS_NO_HINTS, c.rect);
            if c.changed() {
                state.settings.tour.no_hints = no_hints;
                state.settings_dirty = true;
            }
            if ui.small_button(t!("overlays.reset_hints")).clicked() {
                state.settings.tour.hints_seen.clear();
                state.settings.tour.no_hints = false;
                state.settings_dirty = true;
            }
            ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(t!("overlays.filter")).desired_width(140.0));
        });
        if let Some(note) = &self.note {
            ui.label(RichText::new(note).small().weak());
        }
        ui.separator();
        let only_hpp = view_overlays::hammerpp_only_hook().is_some_and(|(get, _)| get(state));
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for group in OverlayGroup::ALL {
                let items: Vec<&OverlayItem> = view_overlays::items()
                    .iter()
                    .filter(|i| i.group == group && matches(i, &self.filter) && (!only_hpp || i.in_hammerpp))
                    .collect();
                if items.is_empty() {
                    continue;
                }
                egui::CollapsingHeader::new(RichText::new(t!(group.label_key())).strong())
                    .id_salt(("cseet_overlay_group", group.label_key()))
                    .default_open(true)
                    .show(ui, |ui| {
                        for item in items {
                            row(ui, state, item);
                        }
                    });
            }
        });
    }
}

fn row(ui: &mut Ui, state: &mut AppState, item: &OverlayItem) {
    let r = ui
        .vertical(|ui| {
            ui.horizontal(|ui| {
                let mut on = item.is_on(state);
                let c = ui.add_enabled(item.enabled(state), egui::Checkbox::new(&mut on, item.label()));
                if c.changed() {
                    item.set(state, on);
                }
                if let Some(sc) = item.shortcut(state) {
                    ui.label(RichText::new(shortcut_label(&sc)).small().weak());
                }
                if !item.in_hammerpp {
                    ui.label(RichText::new(t!("overlays.hammer_pro")).small().color(crate::common::accent_text(ui.visuals())));
                }
            });
            ui.label(RichText::new(item.tip()).small().weak());
        })
        .response;
    anchors::record(ui.ctx(), &item.anchor(), r.rect);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_lists_every_overlay_and_defaults_button_works() {
        let _g = crate::tests::lang_guard();
        crate::register_translations();
        let mut state = hp_app::testing::test_state();
        state.ui.show_overlays_panel = true;
        state.settings.view.show_fps = true;
        let mut panel = OverlaysPanel::default();
        hp_app::testing::run_ctx(&mut state, |ctx, state| panel.show(ctx, state));
        hp_app::testing::run_ctx(&mut state, |ctx, state| {
            panel.show(ctx, state);
            assert!(anchors::lookup(ctx, anchors::OVERLAYS_PANEL).is_some());
            assert!(anchors::lookup(ctx, anchors::OVERLAYS_HAMMERPP_DEFAULTS).is_some());
            assert!(anchors::lookup(ctx, anchors::OVERLAYS_NO_HINTS).is_some());
            assert!(anchors::lookup(ctx, "overlay.io_lines").is_some());
        });
        assert!(state.ui.show_overlays_panel);
        view_overlays::apply_hammerpp_defaults(&mut state);
        assert!(!state.settings.view.show_fps);
        let f = view_overlays::find("io_lines").unwrap();
        assert!(matches(f, "i/o") && matches(f, "") && !matches(f, "zzzz"));
    }
}
