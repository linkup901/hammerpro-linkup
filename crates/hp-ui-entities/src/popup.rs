//! Object Properties: the entity panel arranged like the window of Hammer++. The editing itself is the panel's.

use egui::{Align, FontId, Key, Layout, Rect, RichText, ScrollArea, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2};
use hp_app::{Action, AppState, t, tf, theme};
use hp_fgd::{PropertyType, ResolvedFgd};

use crate::cx::Cx;
use crate::edit::Op;
use crate::io_ui::IoAction;
use crate::panel::{EntityPanel, EntityTab, Parts};
use crate::smartedit::{choice_label, prop_help};
use crate::values::{choice_index, format_angles, parse_angles, parse_bool};
use crate::view::{Agg, EntityView, PropRow};
use crate::widgets::{CLICK, content_width, icon, search_box, side_menu_button, yaw_dial};

const SIZE: [i32; 2] = [650, 404];
const MIN_SIZE: [f32; 2] = [520.0, 330.0];
const ROW: f32 = 18.0;
const FOOTER: f32 = 32.0;
const COMMENTS: f32 = 84.0;
const GAP: f32 = 12.0;

#[derive(Default)]
pub(crate) struct PopupState {
    last: Option<Rect>,
    moved: bool,
}

impl EntityPanel {
    /// Shows Object Properties while `ui.show_properties` is on.
    pub fn popup(&mut self, ctx: &egui::Context, state: &mut AppState) {
        self.popup_with_fgd(ctx, state, None);
    }

    pub fn popup_with_fgd(&mut self, ctx: &egui::Context, state: &mut AppState, fgd: Option<&ResolvedFgd>) {
        if !state.settings.layout.use_properties_popup() {
            state.ui.show_properties = false;
        }
        if !state.ui.show_properties {
            self.popup.last = None;
            return;
        }
        let text_focus = ctx.text_edit_focused();
        let toggled = take_shortcut(ctx, state);
        let screen = ctx.content_rect();
        let [x, y, w, h] = state.settings.layout.properties_rect.unwrap_or([
            (screen.center().x - SIZE[0] as f32 / 2.0) as i32,
            (screen.center().y - SIZE[1] as f32 / 2.0) as i32,
            SIZE[0],
            SIZE[1],
        ]);
        let (mut open, mut close) = (true, false);
        let shown = hp_app::chrome::Window::new(title(state))
            .id(egui::Id::unique("hp_ui_entities.object_properties"))
            .open(&mut open)
            .default_pos(pos2(x as f32, y as f32))
            .default_size(vec2(w as f32, h as f32))
            .min_size(MIN_SIZE)
            .collapsible(false)
            .resizable(true)
            .show(ctx, |ui| {
                let rect = ui.available_rect_before_wrap();
                let mut inner = ui.new_child(UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min)));
                inner.shrink_clip_rect(rect.expand(2.0));
                close = self.draw(&mut inner, state, fgd, true);
                ui.advance_cursor_after_rect(rect);
            });
        if let Some(r) = &shown {
            self.remember_place(ctx, state, r.response.rect);
        }
        let layer = shown.as_ref().map(|r| r.response.layer_id);
        let escape = state.pick.is_none() && crate::dialogs::escape_closes(ctx, layer, text_focus);
        if !open || close || toggled || escape {
            self.finish_edits(state, fgd);
            state.ui.show_properties = false;
            self.popup.last = None;
        }
    }

    /// Saves the place once the mouse lets go of the window.
    fn remember_place(&mut self, ctx: &egui::Context, state: &mut AppState, rect: Rect) {
        let down = ctx.input(|i| i.pointer.any_down());
        let changed = self.popup.last.is_some_and(|l| l != rect);
        self.popup.last = Some(rect);
        if down {
            self.popup.moved |= changed;
        } else if std::mem::take(&mut self.popup.moved) {
            state.settings.layout.properties_rect =
                Some([rect.left(), rect.top(), rect.width(), rect.height()].map(|v| v.round() as i32));
            state.settings_dirty = true;
        }
    }
}

fn title(state: &AppState) -> String {
    let summary = crate::view::SelectionSummary::of(&state.doc);
    let class = |id: &hp_editor::Id| state.doc.scene().entity(*id).map(|n| n.entity.classname.as_str());
    let first = summary.entities.first().and_then(class);
    match first {
        Some(c) if summary.entities.iter().all(|id| class(id).is_some_and(|o| o.eq_ignore_ascii_case(c))) => {
            tf!("entities.popup.title", c)
        }
        _ if summary.is_empty() => t!("entities.popup.title_map").to_owned(),
        _ => {
            let n = summary.entities.len() + summary.world_solids.len();
            tf!("entities.popup.title", tf!("entities.popup.title_many", n))
        }
    }
}

/// The shortcut that opened the window closes it again, also while a field is being typed in.
fn take_shortcut(ctx: &egui::Context, state: &AppState) -> bool {
    let Some(sc) = state.keys.shortcut(Action::Properties) else { return false };
    ctx.input_mut(|i| {
        let before = i.events.len();
        i.events.retain(|e| {
            !matches!(e, egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. }
                if *key == sc.logical_key && modifiers.matches_exact(sc.modifiers))
        });
        i.events.len() != before
    })
}

pub(crate) fn body(
    ui: &mut Ui,
    cx: &mut Cx,
    p: &mut Parts<'_>,
    move_shortcut: Option<&str>,
    ops: &mut Vec<Op>,
    close: &mut bool,
) -> Option<IoAction> {
    tabs(ui, p);
    let all = ui.available_rect_before_wrap();
    let page = all.with_max_y((all.bottom() - FOOTER).max(all.top() + 80.0));
    let line = ui.visuals().widgets.noninteractive.bg_stroke;
    ui.painter().rect_stroke(page, 0.0, line, StrokeKind::Inside);
    let mut inner = ui.new_child(UiBuilder::new().max_rect(page.shrink(9.0)).layout(Layout::top_down(Align::Min)));
    inner.shrink_clip_rect(page.shrink(2.0));
    let mut go_to = None;
    match *p.tab {
        EntityTab::Properties | EntityTab::Raw => class_info(&mut inner, cx, p, move_shortcut, ops),
        tab => {
            if tab == EntityTab::Visgroups {
                crate::display_color::section(&mut inner, cx.doc, cx.settings, cx.settings_dirty, ops);
                inner.separator();
            }
            go_to = p.content(&mut inner, cx, ops);
        }
    }
    let foot = Rect::from_min_max(pos2(all.left(), page.bottom() + 6.0), all.max);
    let layout = Layout::right_to_left(Align::Min);
    ui.scope_builder(UiBuilder::new().max_rect(foot).layout(layout), |ui| {
        let size = vec2(62.0, 0.0);
        *close = ui.add(egui::Button::new(t!("common.close")).min_size(size)).clicked();
        // The click takes the focus from the field, and that applies its text.
        ui.add(egui::Button::new(t!("entities.popup.apply")).min_size(size))
            .on_hover_text(t!("entities.popup.apply_tip"));
    });
    go_to
}

fn tabs(ui: &mut Ui, p: &mut Parts<'_>) {
    let world = p.view.target.is_world();
    let count = |n: usize, plain: &str, counted: String| if n == 0 { plain.to_owned() } else { counted };
    let (outs, ins) = (p.view.conns.len(), p.view.inputs.len());
    let list = [
        (EntityTab::Properties, t!("entities.popup.class_info").to_owned(), true),
        (EntityTab::Outputs, count(outs, t!("entities.popup.outputs"), tf!("entities.tab_outputs", outs)), !world),
        (EntityTab::Inputs, count(ins, t!("entities.popup.inputs"), tf!("entities.tab_inputs", ins)), !world),
        (EntityTab::Model, t!("entities.tab_model").to_owned(), !world && p.has_model()),
        (EntityTab::Flags, t!("entities.tab_flags").to_owned(), !world),
        (EntityTab::Visgroups, t!("entities.popup.visgroup").to_owned(), !world),
    ];
    let invalid = p.view.conns.iter().any(|c| c.issues.any());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 1.0;
        for (tab, label, enabled) in list {
            let on = *p.tab == tab || (tab == EntityTab::Properties && *p.tab == EntityTab::Raw);
            let warn = (tab == EntityTab::Outputs && invalid).then(theme::warning);
            let tab_button = |ui: &mut Ui| hp_app::widgets::page_tab(ui, on, &label, warn);
            if ui.add_enabled_ui(enabled, tab_button).inner.clicked() && !on {
                *p.tab = tab;
            }
        }
    });
    // The page starts right under its tab.
    ui.add_space(-ui.spacing().item_spacing.y);
}

fn class_info(ui: &mut Ui, cx: &mut Cx, p: &mut Parts<'_>, move_shortcut: Option<&str>, ops: &mut Vec<Op>) {
    let all = ui.available_rect_before_wrap();
    let right_w = (all.width() * 0.375).clamp(200.0, 320.0);
    let split = all.right() - right_w;
    let column = |r: Rect| UiBuilder::new().max_rect(r).layout(Layout::top_down(Align::Min));
    let mut left = ui.new_child(column(all.with_max_x(split - GAP)));
    keyvalues(&mut left, cx, p, move_shortcut, ops);
    let mut right = ui.new_child(column(all.with_min_x(split)));
    editor(&mut right, cx, p, ops);
    ui.advance_cursor_after_rect(all);
}

fn keyvalues(ui: &mut Ui, cx: &mut Cx, p: &mut Parts<'_>, move_shortcut: Option<&str>, ops: &mut Vec<Op>) {
    let view = p.view;
    let world = view.target.is_world();
    ui.horizontal(|ui| {
        ui.label(t!("entities.popup.class"));
        if world {
            ui.label(RichText::new("worldspawn").strong());
        } else {
            let width = ui.available_width();
            crate::panel::class_picker(ui, cx, view, width, ops);
        }
    });
    if !world {
        crate::panel::header_notes(ui, cx, view, move_shortcut, ops);
    }
    crate::panel::real_dims_row(ui, cx);
    ui.horizontal(|ui| {
        ui.label(t!("entities.popup.keyvalues"));
        for (action, text, enabled) in [
            (Action::CopyKeyvalues, t!("entities.popup.copy"), !world),
            (Action::PasteKeyvalues, t!("entities.popup.paste"), !world && cx.runtime.entities.clipboard.is_some()),
        ] {
            let button = ui.add_enabled(enabled, egui::Button::new(text)).on_hover_text(action.label());
            if button.clicked() {
                cx.request(action);
            }
        }
        side_menu_button(ui, icon("☰"), |ui| crate::panel::panel_menu(ui, cx, view))
            .on_hover_text(t!("entities.panel_menu"));
        search_box(ui, &mut p.smart.filter, t!("entities.filter_props"));
    });
    table(ui, cx, p, ops);
}

/// What the list shows for a value: the name of a choice, Yes or No, else the text.
fn shown_value(row: &PropRow) -> String {
    let raw = match &row.agg {
        Agg::Mixed => return t!("common.multiple_values").to_owned(),
        Agg::Value(v) => v.as_str(),
        Agg::Absent => row.prop.as_ref().and_then(|p| p.default.as_deref()).unwrap_or(""),
    };
    match &row.prop {
        Some(p) if p.kind == PropertyType::Boolean => {
            if parse_bool(raw) { t!("entities.popup.yes") } else { t!("entities.popup.no") }.to_owned()
        }
        Some(p) if !p.choices.is_empty() => {
            choice_index(&p.choices, raw).map_or(raw, |i| choice_label(&p.choices[i])).to_owned()
        }
        _ => raw.lines().next().unwrap_or("").to_owned(),
    }
}

struct Line<'a> {
    key: &'a str,
    name: &'a str,
    value: String,
    modified: bool,
    row: Option<&'a PropRow>,
}

fn lines<'a>(view: &'a EntityView, raw: bool, show_keys: bool, filter: &str) -> Vec<Line<'a>> {
    let query = filter.trim().to_ascii_lowercase();
    let mut out: Vec<Line<'a>> = if raw {
        let value = |a: &Agg| if a.is_mixed() { t!("common.multiple_values") } else { a.text() }.to_owned();
        view.raw
            .iter()
            .map(|r| Line { key: &r.key, name: &r.key, value: value(&r.agg), modified: false, row: None })
            .collect()
    } else {
        view.props
            .iter()
            .map(|r| {
                let name = r.prop.as_ref().filter(|_| !show_keys).map_or(r.key.as_str(), |p| p.label());
                let has_default = r.prop.as_ref().and_then(|p| p.default.as_deref()).is_some_and(|d| !d.is_empty());
                Line { key: &r.key, name, value: shown_value(r), modified: r.modified && has_default, row: Some(r) }
            })
            .collect()
    };
    if !query.is_empty() {
        out.retain(|l| l.key.to_ascii_lowercase().contains(&query) || l.name.to_ascii_lowercase().contains(&query));
    }
    out
}

fn table(ui: &mut Ui, cx: &mut Cx, p: &mut Parts<'_>, ops: &mut Vec<Op>) {
    // The views show the handle of the chosen key only while a list with it is drawn.
    cx.runtime.entities.show_key(cx.frame);
    let raw = *p.tab == EntityTab::Raw;
    let view = p.view;
    let list = lines(view, raw, p.smart.show_keys, &p.smart.filter);
    let area = ui.available_rect_before_wrap();
    let v = ui.visuals().clone();
    let line = v.widgets.noninteractive.bg_stroke;
    ui.painter().rect_filled(area, 0.0, v.extreme_bg_color);
    let head = area.with_max_y(area.top() + ROW);
    ui.painter().rect_filled(head, 0.0, v.widgets.inactive.weak_bg_fill);
    let value_x = area.left() + (area.width() * 0.5).round();
    let text = |ui: &Ui, r: Rect, x: f32, right: f32, s: &str, color: egui::Color32| {
        let clip = Rect::from_x_y_ranges(x..=right, r.y_range()).intersect(ui.clip_rect());
        let galley = ui.painter().layout_no_wrap(s.to_owned(), FontId::proportional(12.5), color);
        let at = pos2(x, r.center().y - galley.size().y / 2.0);
        ui.painter().with_clip_rect(clip).galley(at, galley, color);
    };
    let name_head = if raw { t!("entities.key") } else { t!("entities.popup.name") };
    text(ui, head, area.left() + 6.0, value_x - 4.0, name_head, v.text_color());
    text(ui, head, value_x, area.right(), t!("common.value"), v.text_color());

    let at = list.iter().position(|l| cx.runtime.entities.key_selected(l.key));
    let moved = arrow_step(ui)
        .filter(|_| !list.is_empty())
        .map(|d| at.map_or(0, |i| i.saturating_add_signed(d).min(list.len() - 1)));
    if let Some(i) = moved {
        cx.runtime.entities.select_key(list[i].key);
    }
    let body = UiBuilder::new().max_rect(area.with_min_y(head.bottom()).shrink2(vec2(1.0, 1.0)));
    ui.scope_builder(body.layout(Layout::top_down(Align::Min)), |ui| {
        ScrollArea::vertical().id_salt("hp_ui_entities.popup_list").auto_shrink([false, false]).show(ui, |ui| {
            let spacing = ui.spacing().item_spacing;
            ui.spacing_mut().item_spacing.y = 0.0;
            let width = content_width(ui);
            for (i, l) in list.iter().enumerate() {
                let (rect, resp) = ui.allocate_exact_size(vec2(width, ROW), CLICK);
                if moved == Some(i) {
                    ui.scroll_to_rect(rect, None);
                }
                if resp.clicked() || resp.secondary_clicked() {
                    cx.runtime.entities.select_key(l.key);
                }
                if ui.is_rect_visible(rect) {
                    let on = cx.runtime.entities.key_selected(l.key);
                    if on {
                        ui.painter().rect_filled(rect, 0.0, v.selection.bg_fill);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(rect, 0.0, v.widgets.hovered.weak_bg_fill.gamma_multiply(0.5));
                    }
                    ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, line.color.gamma_multiply(0.5)));
                    let color = match (on, l.modified) {
                        (true, _) => v.selection.stroke.color,
                        (false, true) => theme::warning(),
                        _ => v.text_color(),
                    };
                    text(ui, rect, area.left() + 6.0, value_x - 4.0, l.name, color);
                    text(ui, rect, value_x, rect.right(), &l.value, color);
                }
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, l.name));
                if let Some(row) = l.row {
                    resp.context_menu(|ui| p.smart.row_menu(ui, cx, view, row, ops));
                }
            }
            ui.spacing_mut().item_spacing = spacing;
            if list.is_empty() {
                let none = p.smart.filter.trim().is_empty();
                ui.weak(if none { t!("entities.no_properties") } else { t!("entities.no_match") });
            }
            if !raw
                && let [id] = view.target.ids()
                && let Some(action) = crate::instance_ui::instance_section(ui, cx.doc, *id, ops)
            {
                cx.request(action);
            }
        });
    });
    ui.painter().rect_stroke(area, 0.0, line, StrokeKind::Inside);
    ui.advance_cursor_after_rect(area);
}

/// Up and Down walk through the list while the window has the keyboard and no field is typed in.
fn arrow_step(ui: &Ui) -> Option<isize> {
    let ctx = ui.ctx();
    if hp_app::dialog_keys::keyboard_dialog(ctx) != Some(ui.layer_id())
        || ctx.memory(|m| m.focused()).is_some()
        || egui::Popup::is_any_open(ctx)
    {
        return None;
    }
    ctx.input_mut(|i| {
        if i.consume_key(egui::Modifiers::NONE, Key::ArrowDown) {
            Some(1)
        } else if i.consume_key(egui::Modifiers::NONE, Key::ArrowUp) {
            Some(-1)
        } else {
            None
        }
    })
}

fn editor(ui: &mut Ui, cx: &mut Cx, p: &mut Parts<'_>, ops: &mut Vec<Op>) {
    let view = p.view;
    let world = view.target.is_world();
    let raw = *p.tab == EntityTab::Raw;
    ui.horizontal(|ui| {
        let smart = ui.add(egui::Button::new(t!("entities.popup.smart")).selected(!raw));
        if smart.on_hover_text(t!("entities.popup.smart_tip")).clicked() {
            *p.tab = if raw { EntityTab::Properties } else { EntityTab::Raw };
        }
        let known = view.single_class().is_some();
        if ui.add_enabled(known, egui::Button::new(t!("entities.popup.help"))).clicked() {
            cx.request(Action::EntityHelp);
        }
        angles(ui, view, ops);
    });
    ui.add_space(2.0);
    let key = cx.runtime.entities.selected_key().map(str::to_owned);
    let row = key.as_deref().and_then(|k| view.props.iter().find(|r| r.key.eq_ignore_ascii_case(k)));
    if raw {
        p.smart.raw_editor(ui, view, key.as_deref(), ops);
    } else if let Some(row) = row {
        ui.push_id(row.key.to_ascii_lowercase(), |ui| {
            let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
            ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                ui.set_width(size.x);
                p.smart.value_widget(ui, cx, view, p.names, row, ops);
            });
            crate::light_origin_ui::notes(ui, cx, view, row);
        });
    } else {
        ui.add(egui::Label::new(RichText::new(t!("entities.popup.pick_row")).weak()).wrap());
    }
    let present = key.as_deref().filter(|k| view.raw.iter().any(|r| r.key.eq_ignore_ascii_case(k)));
    ui.horizontal(|ui| {
        let remove = ui.add_enabled(present.is_some(), egui::Button::new(t!("entities.popup.remove")));
        if remove.on_hover_text(t!("entities.remove_key")).clicked()
            && let Some(k) = present
        {
            let light = view.props.iter().find(|r| r.key.eq_ignore_ascii_case(k));
            if light.is_some_and(|r| crate::light_origin_ui::can_remove(cx, view, r)) {
                ops.push(Op::RemoveLightOrigin { ids: view.target.ids().to_vec() });
            } else {
                ops.push(Op::RemoveKey { target: view.target.clone(), key: k.to_owned() });
            }
        }
        let prop = row.and_then(|r| r.prop.as_ref());
        let back = ui.add_enabled(prop.is_some(), egui::Button::new(t!("entities.popup.default")));
        if back.on_hover_text(t!("entities.reset_default")).clicked()
            && let (Some(r), Some(prop)) = (row, prop)
        {
            let default = prop.default_value();
            ops.push(Op::ResetKey { target: view.target.clone(), key: r.key.clone(), default });
        }
    });

    ui.label(t!("entities.popup.help"));
    let comments = if world { 0.0 } else { COMMENTS };
    let all = ui.available_rect_before_wrap();
    let help = all.with_max_y((all.bottom() - comments).max(all.top() + all.height() * 0.45));
    let (fill, line) = (ui.visuals().extreme_bg_color, ui.visuals().widgets.noninteractive.bg_stroke);
    ui.painter().rect(help, 0.0, fill, line, StrokeKind::Inside);
    ui.scope_builder(UiBuilder::new().max_rect(help.shrink(6.0)).layout(Layout::top_down(Align::Min)), |ui| {
        ui.shrink_clip_rect(help.shrink(1.0));
        let area = ScrollArea::vertical().id_salt(("hp_ui_entities.popup_help", &key)).min_scrolled_height(20.0);
        area.auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(content_width(ui));
            match row {
                Some(row) => prop_help(ui, row, view.single_class()),
                None => {
                    ui.add(egui::Label::new(view.description.trim()).wrap());
                }
            }
        });
    });
    if !world {
        let below = all.with_min_y(help.bottom() + 5.0);
        let mut ui = ui.new_child(UiBuilder::new().max_rect(below).layout(Layout::top_down(Align::Min)));
        ui.label(t!("entities.comments"));
        ScrollArea::vertical()
            .id_salt("hp_ui_entities.popup_comments")
            .min_scrolled_height(20.0)
            .auto_shrink([false, false])
            .show(&mut ui, |ui| crate::panel::comments_field(ui, p.smart, view));
    }
}

/// The compass of Hammer: the yaw of the selection.
fn angles(ui: &mut Ui, view: &EntityView, ops: &mut Vec<Op>) {
    let Some(row) = view.props.iter().find(|r| r.key.eq_ignore_ascii_case("angles")) else { return };
    let current = match &row.agg {
        Agg::Value(v) => parse_angles(v),
        Agg::Absent => Some(glam::DVec3::ZERO),
        Agg::Mixed => None,
    };
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let (dial, turned) = yaw_dial(ui, current.map(|a| a.y), true);
        dial.on_hover_text(t!("entities.popup.angles_tip"));
        let mut yaw = current.map_or(0.0, |a| a.y);
        let mut field = egui::DragValue::new(&mut yaw).speed(1.0).max_decimals(2);
        if current.is_none() {
            field = field.custom_formatter(|_, _| "?".to_owned());
        }
        let field = ui.add_sized(vec2(44.0, ui.spacing().interact_size.y), field);
        let typed = field.on_hover_text(t!("entities.popup.angles_tip")).changed();
        let set = turned.or(typed.then_some(yaw));
        if let Some(y) = set.filter(|y| current.is_none_or(|a| (a.y - y).abs() > 1e-9)) {
            let mut a = current.unwrap_or(glam::DVec3::ZERO);
            a.y = y;
            let (target, key) = (view.target.clone(), row.key.clone());
            ops.push(Op::SetKey { target, key, value: format_angles(a), merge: true });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fgd::test_fgd;
    use hp_editor::ObjRef;

    struct Run {
        ctx: egui::Context,
        panel: EntityPanel,
        state: AppState,
        fgd: ResolvedFgd,
        time: f64,
    }

    impl Run {
        fn new() -> Run {
            crate::register_translations();
            let mut state = hp_app::testing::test_state();
            state.settings.layout.properties_popup = Some(true);
            state.ui.show_properties = true;
            let ctx = egui::Context::default();
            hp_app::theme::apply(&ctx, hp_app::settings::ThemeChoice::Dark, 1.0);
            Run { ctx, panel: EntityPanel::new(), state, fgd: test_fgd(), time: 0.0 }
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> Vec<egui::epaint::ClippedShape> {
            self.time += 0.5;
            self.state.frame.index += 1;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let Run { ctx, panel, state, fgd, .. } = self;
            let mut out = ctx.run_ui(input, |ui| {
                let ctx = ui.ctx().clone();
                panel.popup_with_fgd(&ctx, state, Some(fgd));
                hp_app::dialog_keys::finish_frame(&ctx);
            });
            out.textures_delta.clear();
            out.shapes
        }

        fn click(&mut self, at: egui::Pos2) {
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(vec![egui::Event::PointerMoved(at)]);
            self.frame(vec![press(true)]);
            self.frame(vec![press(false)]);
        }

        fn click_text(&mut self, text: &str) {
            let shapes = self.frame(Vec::new());
            let at = find(&shapes, text).unwrap_or_else(|| panic!("{text} is drawn"));
            self.click(at);
        }

        fn key(&mut self, key: Key, modifiers: egui::Modifiers) {
            self.frame(vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]);
        }

        fn selected(&self) -> Option<&str> {
            self.state.runtime.entities.selected_key()
        }
    }

    fn find(shapes: &[egui::epaint::ClippedShape], text: &str) -> Option<egui::Pos2> {
        fn walk(s: &egui::Shape, text: &str) -> Option<egui::Pos2> {
            match s {
                egui::Shape::Text(t) if t.galley.text() == text => Some(t.pos + t.galley.size() / 2.0),
                egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, text)),
                _ => None,
            }
        }
        shapes.iter().find_map(|s| walk(&s.shape, text))
    }

    #[test]
    fn picks_a_key_edits_it_with_undo_and_follows_the_selection() {
        let _lang = hp_app::testing::lang_lock();
        let mut r = Run::new();
        r.state.doc.set_selection(&[ObjRef::Entity(5)]);
        r.frame(Vec::new());
        assert!(find(&r.frame(Vec::new()), "Object Properties: light").is_some());
        r.click_text("255 240 200 300");
        assert_eq!(r.selected(), Some("_light"), "the list stores the key where the rest of the editor reads it");
        let field = r.panel.field_id("_light");
        r.ctx.memory_mut(|m| m.request_focus(field));
        r.frame(Vec::new());
        let all = egui::Modifiers { command: true, ctrl: true, ..Default::default() };
        r.key(Key::A, all);
        r.frame(vec![egui::Event::Text("1 2 3 4".into())]);
        let steps = r.state.doc.history_len().0;
        r.key(Key::Enter, egui::Modifiers::NONE);
        r.frame(Vec::new());
        let light = |r: &Run| r.state.doc.scene().entity(5).unwrap().entity.get("_light").map(str::to_owned);
        assert_eq!(light(&r).as_deref(), Some("1 2 3 4"));
        assert_eq!(r.state.doc.history_len().0, steps + 1, "one undo step");
        r.state.doc.undo();
        assert_eq!(light(&r).as_deref(), Some("255 240 200 300"));

        r.state.doc.set_selection(&[]);
        r.frame(Vec::new());
        assert!(find(&r.frame(Vec::new()), "Map Properties").is_some(), "nothing selected: the map");
        assert!(r.state.ui.show_properties, "it stays open");
    }

    #[test]
    fn the_light_origin_line_shows_its_circle_while_the_window_is_open() {
        let _lang = hp_app::testing::lang_lock();
        let mut r = Run::new();
        r.fgd = hp_fgd::Fgd::parse(
            r#"@PointClass studioprop() = prop_static [ model(studio) : "World Model" lightingorigin(target_destination) : "Lighting Origin" ]"#,
            None,
        )
        .resolve();
        let kv = [("model".to_owned(), "models/a.mdl".to_owned())];
        let id = r.state.doc.create_point_entity("prop_static", glam::DVec3::ZERO, &kv).expect("prop");
        r.state.doc.set_selection(&[ObjRef::Entity(id)]);
        r.frame(Vec::new());
        r.click_text("Lighting Origin");
        let shown = |r: &Run| r.state.runtime.entities.key_on_screen("lightingorigin", r.state.frame.index);
        assert!(shown(&r), "one click on the line");
        for _ in 0..5 {
            r.frame(Vec::new());
        }
        assert!(shown(&r), "as long as the window is open");
        r.click_text("World Model");
        assert!(!shown(&r), "another line");
        r.click_text("Lighting Origin");
        r.state.ui.show_properties = false;
        for _ in 0..4 {
            r.frame(Vec::new());
        }
        assert!(!shown(&r), "gone with the window");
    }

    #[test]
    fn escape_and_the_shortcut_close_it_and_keep_what_was_typed() {
        let _lang = hp_app::testing::lang_lock();
        let mut r = Run::new();
        r.state.doc.set_selection(&[ObjRef::Entity(5)]);
        for _ in 0..3 {
            r.frame(Vec::new());
        }
        r.key(Key::Escape, egui::Modifiers::NONE);
        assert!(!r.state.ui.show_properties, "Escape");
        r.state.ui.show_properties = true;
        r.state.runtime.entities.select_key("_light");
        r.frame(Vec::new());
        let field = r.panel.field_id("_light");
        r.ctx.memory_mut(|m| m.request_focus(field));
        r.frame(Vec::new());
        r.frame(vec![egui::Event::Text("9".into())]);
        r.key(Key::Enter, egui::Modifiers::ALT);
        assert!(!r.state.ui.show_properties, "Alt+Enter, also while typing");
        let light = r.state.doc.scene().entity(5).unwrap().entity.get("_light").map(str::to_owned);
        assert!(light.is_some_and(|l| l.contains('9')), "the typed text is applied");
        r.state.ui.show_properties = true;
        r.state.settings.layout.properties_popup = Some(false);
        r.frame(Vec::new());
        assert!(!r.state.ui.show_properties, "switched off in the settings");
    }

    #[test]
    fn every_tab_draws_for_every_selection_and_the_window_keeps_its_size() {
        let _lang = hp_app::testing::lang_lock();
        let mut r = Run::new();
        r.state.settings.layout.properties_rect = Some([100, 90, 650, 404]);
        let selections: [&[ObjRef]; 4] =
            [&[], &[ObjRef::Entity(5)], &[ObjRef::Entity(4), ObjRef::Entity(5)], &[ObjRef::Solid(2)]];
        let mut sizes = Vec::new();
        for lang in hp_app::i18n::Lang::ALL {
            hp_app::i18n::set_lang(lang);
            for sel in selections {
                r.state.doc.set_selection(sel);
                for tab in [
                    EntityTab::Properties,
                    EntityTab::Raw,
                    EntityTab::Outputs,
                    EntityTab::Inputs,
                    EntityTab::Flags,
                    EntityTab::Visgroups,
                ] {
                    r.panel.set_tab(tab);
                    for _ in 0..3 {
                        r.frame(Vec::new());
                    }
                    sizes.push(r.panel.popup.last.expect("shown"));
                }
            }
        }
        hp_app::i18n::set_lang(hp_app::i18n::Lang::En);
        assert!(sizes.iter().all(|s| *s == sizes[0]), "{sizes:?}");
        assert_eq!(sizes[0], Rect::from_min_size(pos2(100.0, 90.0), vec2(650.0, 404.0)));
        assert_eq!(r.state.doc.history_len().0, 0, "drawing never edits");
    }

    #[test]
    fn the_place_is_saved_after_a_drag_and_comes_back() {
        let _lang = hp_app::testing::lang_lock();
        let mut r = Run::new();
        for _ in 0..3 {
            r.frame(Vec::new());
        }
        let first = r.panel.popup.last.expect("shown");
        let grab = first.min + vec2(200.0, 14.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        r.frame(vec![egui::Event::PointerMoved(grab)]);
        r.frame(vec![button(grab, true)]);
        let to = grab + vec2(-120.0, -60.0);
        r.frame(vec![egui::Event::PointerMoved(grab + vec2(-50.0, -20.0))]);
        r.frame(vec![egui::Event::PointerMoved(to)]);
        r.frame(vec![button(to, false)]);
        r.frame(Vec::new());
        let moved = r.panel.popup.last.expect("shown");
        assert_eq!(moved.min, first.min + vec2(-120.0, -60.0));
        let saved = r.state.settings.layout.properties_rect.expect("saved");
        let mut again = Run::new();
        again.state.settings.layout.properties_rect = Some(saved);
        for _ in 0..3 {
            again.frame(Vec::new());
        }
        let back = again.panel.popup.last.expect("shown");
        assert!((back.min - moved.min).length() < 1.5 && (back.size() - moved.size()).length() < 2.0, "{back:?} {moved:?}");
    }
}
