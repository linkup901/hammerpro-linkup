//! CSEET: the `lightingorigin` line of the entity properties: its Remove button and its notes.

use egui::{Label, RichText, Ui};
use hp_app::runtime::light_origin;
use hp_app::{Severity, t, tf, theme};
use hp_editor::Id;

use crate::cx::Cx;
use crate::edit::Op;
use crate::view::{Agg, EntityView, PropRow};
use crate::widgets::side_button;

fn is_light_row(cx: &Cx, view: &EntityView, row: &PropRow) -> bool {
    row.key.eq_ignore_ascii_case(light_origin::KEY)
        && !view.classes.is_empty()
        && cx.fgd.is_some_and(|f| view.classes.iter().all(|c| light_origin::reader(f, c).is_some()))
}

pub(crate) fn can_remove(cx: &Cx, view: &EntityView, row: &PropRow) -> bool {
    let filled = match &row.agg {
        Agg::Value(v) => !v.trim().is_empty(),
        Agg::Mixed => true,
        Agg::Absent => false,
    };
    filled && is_light_row(cx, view, row)
}

pub(crate) fn remove_button(ui: &mut Ui, view: &EntityView, ops: &mut Vec<Op>) {
    if side_button(ui, "×", false).on_hover_text(t!("light_origin.remove_tip")).clicked() {
        ops.push(Op::RemoveLightOrigin { ids: view.target.ids().to_vec() });
    }
}

pub(crate) fn remove(cx: &mut Cx, ids: &[Id]) {
    match light_origin::remove(cx.doc, ids) {
        Ok(r) => {
            if let Some(text) = light_origin::removed_text(&r) {
                cx.notify(Severity::Info, text);
            }
        }
        Err(e) => cx.notify(Severity::Error, tf!("entities.edit_failed", e)),
    }
}

/// What the point does or misses, under its line.
pub(crate) fn notes(ui: &mut Ui, cx: &Cx, view: &EntityView, row: &PropRow) {
    if !is_light_row(cx, view, row) {
        return;
    }
    let Some(fgd) = cx.fgd else { return };
    let ids = view.target.ids();
    let mut note = |text: &str, warn: bool| {
        let rich = RichText::new(text).small();
        let rich = if warn { rich.color(theme::warning()) } else { rich.weak() };
        ui.add(Label::new(rich).wrap());
    };
    let wrong = light_origin::wrong_target(cx.doc, fgd, ids);
    if let Some(text) = &wrong {
        note(text, true);
    }
    if !cx.runtime.entities.key_selected(light_origin::KEY) {
        return;
    }
    if wrong.is_none() && light_origin::vertex_hides_point(cx.doc, fgd, ids) {
        note(t!("light_origin.vertex_on"), true);
    }
    note(t!("light_origin.drag"), false);
}
