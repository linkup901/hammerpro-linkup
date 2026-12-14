//! CSEET: the 2D scale handles repeat a selected prop instead of stretching it ("Repeat instead of scale"
//! in the Transform menu, hold A to swap during a drag). Copies are added and removed live while dragging
//! (through the live transform transaction) and the release writes them as one undo step.

use hp_app::settings::ScaleRepeat;
use hp_app::{AppState, Severity, t, tf};
use hp_editor::ObjRef;
use hp_geom::Aabb;

use super::{Drag, RepeatDrag, SelectTool};
use crate::repeat::{self, apply, ranges_after_drag};

/// Whether the prop class can be stretched by the engine (the game's FGD gives it a modelscale key).
pub(crate) fn can_stretch(state: &AppState, class: &str) -> bool {
    state
        .assets
        .fgd()
        .and_then(|f| f.class(class))
        .is_some_and(|c| c.property("modelscale").is_some())
}

/// The repeat part of a scale drag: set when the selection is one model entity or one repeat group.
pub(crate) fn repeat_drag(state: &AppState, objs: &[ObjRef]) -> Option<RepeatDrag> {
    let source = apply::find(&state.doc, objs)?;
    let class = state.doc.scene().entity(source.id)?.entity.classname.clone();
    let seed = if source.uid.is_some() {
        source.meta.options.seed
    } else {
        hp_app::settings::SelectionSettings::random_seed() | 1
    };
    Some(RepeatDrag { source, can_stretch: can_stretch(state, &class), seed })
}

impl SelectTool {
    /// Whether this drag repeats: the setting (Auto: when the engine cannot stretch the prop), swapped
    /// while the hold key is down. Shift (clone) keeps the plain scale.
    pub(super) fn repeats(&self, state: &AppState, d: &Drag) -> bool {
        match &d.repeat {
            Some(r) if !d.is_clone() => state.settings.selection.scale_repeat.repeats(r.can_stretch) != self.repeat_hold,
            _ => false,
        }
    }

    pub(super) fn apply_repeat(
        &self,
        state: &mut AppState,
        d: &Drag,
        new_bounds: &Aabb,
    ) -> Result<(), hp_editor::EditError> {
        let Some(r) = &d.repeat else { return Ok(()) };
        let invalid = |e: String| hp_editor::EditError::Invalid(e);
        let options = apply::options_from_settings(state, r.seed);
        let info = apply::frame(state, r.source.id).map_err(invalid)?;
        let steps = repeat::steps_for(&info.frame, &options);
        let ranges = ranges_after_drag(
            r.source.meta.ranges,
            &steps,
            (d.bounds.min, d.bounds.max),
            (new_bounds.min, new_bounds.max),
        );
        let p = apply::plan(state, &r.source, ranges, options).map_err(invalid)?;
        let over = p.budget.exceeded();
        let mut text = format!("{}  ({})", p.label(), repeat::total_count(&p.ranges));
        if over {
            text.push_str(&format!("  {} {}/{}", p.budget.kind.id(), p.budget.after(), p.budget.max));
        }
        *self.repeat_label.borrow_mut() = Some((text, over));
        let ids = state.doc.transaction(repeat::UNDO_REPEAT, |doc| apply::write(doc, &p))?;
        let mut all = vec![r.source.id];
        all.extend(ids);
        *self.repeat_ids.borrow_mut() = all;
        Ok(())
    }

    /// After the release: limit warning, merge request, status line.
    pub(super) fn finish_repeat(&mut self, state: &mut AppState) {
        let label = self.repeat_label.borrow_mut().take();
        let ids = std::mem::take(&mut *self.repeat_ids.borrow_mut());
        if let Some((text, over)) = &label {
            if *over {
                state.notify(Severity::Warning, tf!("seltool.repeat.over_limit", text));
            } else {
                state.notify(Severity::Info, tf!("seltool.repeat.done", text));
            }
        }
        if state.settings.selection.repeat_merge && ids.len() >= 2 {
            if let Err(e) = apply::request_merge(state, &ids) {
                state.notify(Severity::Warning, tf!("seltool.repeat.merge_failed", e));
            }
        }
    }

    /// "Repeat instead of scale" and its options, in the Transform menu next to the scale handles.
    pub(super) fn repeat_options_ui(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        ui.separator();
        let heading = hp_app::widgets::menu_heading(ui, t!("seltool.repeat"));
        let _ = heading;
        let tip = tf!("seltool.repeat_tip", repeat::HOLD_KEY_LABEL);
        let s = &mut state.settings.selection;
        let mut dirty = false;
        let r = ui.horizontal(|ui| {
            for (mode, key) in [
                (ScaleRepeat::Auto, "seltool.repeat.auto"),
                (ScaleRepeat::Repeat, "seltool.repeat.on"),
                (ScaleRepeat::Scale, "seltool.repeat.off"),
            ] {
                if ui.add(egui::Button::selectable(s.scale_repeat == mode, t!(key))).on_hover_text(&tip).clicked() {
                    s.scale_repeat = mode;
                    dirty = true;
                }
            }
        });
        hp_app::anchors::record(ui.ctx(), hp_app::anchors::SELTOOL_REPEAT, r.response.rect);
        ui.horizontal(|ui| {
            ui.label(t!("seltool.repeat.gap")).on_hover_text(t!("seltool.repeat.gap_tip"));
            dirty |= ui
                .add(egui::DragValue::new(&mut s.repeat_gap).range(-repeat::MAX_GAP..=repeat::MAX_GAP).speed(0.5))
                .on_hover_text(t!("seltool.repeat.gap_tip"))
                .changed();
        });
        ui.horizontal(|ui| {
            ui.label(t!("seltool.repeat.skins")).on_hover_text(t!("seltool.repeat.skins_tip"));
            for m in repeat::SkinMode::ALL {
                let on = repeat::SkinMode::from_id(&s.repeat_skins).unwrap_or_default() == m;
                if ui.add(egui::Button::selectable(on, t!(m.label_key()))).on_hover_text(t!("seltool.repeat.skins_tip")).clicked() {
                    s.repeat_skins = m.id().to_owned();
                    dirty = true;
                }
            }
        });
        dirty |= ui
            .checkbox(&mut s.repeat_keep_level, t!("seltool.repeat.keep_level"))
            .on_hover_text(t!("seltool.repeat.keep_level_tip"))
            .changed();
        dirty |= ui.checkbox(&mut s.repeat_flip, t!("seltool.repeat.flip")).on_hover_text(t!("seltool.repeat.flip_tip")).changed();
        ui.horizontal(|ui| {
            ui.label(t!("seltool.repeat.jitter")).on_hover_text(t!("seltool.repeat.jitter_tip"));
            dirty |= ui
                .add(egui::DragValue::new(&mut s.repeat_jitter_deg).range(0.0..=repeat::MAX_JITTER).speed(0.25).suffix("\u{b0}"))
                .on_hover_text(t!("seltool.repeat.jitter_tip"))
                .changed();
        });
        dirty |= ui
            .checkbox(&mut s.repeat_keep_keyvalues, t!("seltool.repeat.keep"))
            .on_hover_text(t!("seltool.repeat.keep_tip"))
            .changed();
        dirty |= ui.checkbox(&mut s.repeat_merge, t!("seltool.repeat.merge")).on_hover_text(t!("seltool.repeat.merge_tip")).changed();
        if dirty {
            state.settings_dirty = true;
        }
    }

    /// The live label while a repeat drag runs.
    pub(crate) fn repeat_text(&self) -> Option<(String, bool)> {
        let d = self.drag.as_ref()?;
        d.repeat.as_ref()?;
        self.repeat_label.borrow().clone()
    }
}
