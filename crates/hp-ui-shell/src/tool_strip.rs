use egui::{Color32, RichText, Ui};
use hp_app::theme::Tint;
use hp_app::{Action, AppState, ToolId, t};

use crate::common::{action_enabled, tooltip_with_shortcut};
use crate::icon_button::Side;

const BUTTON: egui::Vec2 = egui::vec2(34.0, 32.0);
const MIN_BUTTON_HEIGHT: f32 = 26.0;
const GAP: f32 = 2.0;
const SEPARATOR: f32 = 11.0;
const ICON_SIZE: f32 = 18.0;
const MARGIN_X: i8 = 5;
const MARGIN_Y: i8 = 6;
const RADIUS: f32 = 5.0;

pub const STRIP_WIDTH: f32 = strip_width(1);

pub const fn strip_width(columns: u8) -> f32 {
    let n = if columns >= 2 { 2.0 } else { 1.0 };
    n * BUTTON.x + (n - 1.0) * GAP + 2.0 * MARGIN_X as f32 + 1.0
}

pub fn palette_columns(workflow: &hp_app::settings::WorkflowSettings) -> u8 {
    if workflow.tool_palette_two_columns() { 2 } else { 1 }
}

pub const PANEL_ID: &str = "hp_tools";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PaletteGroup {
    Navigate,
    Create,
    Edit,
    Special,
    View,
}

impl PaletteGroup {
    pub const ALL: [PaletteGroup; 5] =
        [PaletteGroup::Navigate, PaletteGroup::Create, PaletteGroup::Edit, PaletteGroup::Special, PaletteGroup::View];
}

pub fn tool_group(tool: ToolId) -> PaletteGroup {
    match tool {
        ToolId::Select | ToolId::Camera => PaletteGroup::Navigate,
        ToolId::Entity
        | ToolId::Block
        | ToolId::Polygon
        | ToolId::Curve
        | ToolId::Road
        | ToolId::Pipe
        | ToolId::Catwalk
        | ToolId::Spline
        | ToolId::Sprinkle
        | ToolId::Foliage => PaletteGroup::Create,
        ToolId::Texture
        | ToolId::Decal
        | ToolId::Overlay
        | ToolId::Clip
        | ToolId::Slice
        | ToolId::Extrude
        | ToolId::Bevel
        | ToolId::LoopCut
        | ToolId::Knife
        | ToolId::Vertex
        | ToolId::Displacement => PaletteGroup::Edit,
        ToolId::Path | ToolId::Cordon | ToolId::Measure | ToolId::Physics | ToolId::Deform => PaletteGroup::Special,
    }
}

pub fn tool_tint(tool: ToolId) -> Tint {
    match tool {
        ToolId::Select | ToolId::Camera => Tint::Neutral,
        ToolId::Block
        | ToolId::Polygon
        | ToolId::Curve
        | ToolId::Road
        | ToolId::Pipe
        | ToolId::Catwalk
        | ToolId::Spline => Tint::Brush,
        ToolId::Entity => Tint::Entity,
        ToolId::Sprinkle | ToolId::Foliage => Tint::Nature,
        ToolId::Texture | ToolId::Decal | ToolId::Overlay => Tint::Material,
        ToolId::Clip | ToolId::Slice | ToolId::Knife => Tint::Cut,
        ToolId::Extrude | ToolId::Bevel | ToolId::LoopCut | ToolId::Vertex => Tint::Shape,
        ToolId::Displacement => Tint::Terrain,
        ToolId::Path | ToolId::Cordon | ToolId::Measure | ToolId::Physics | ToolId::Deform => Tint::Helper,
    }
}

pub fn action_tint(action: Action) -> Tint {
    match action {
        Action::ApplyCurrentTexture => Tint::Material,
        Action::BrushesToProp | Action::PropToBrushes => Tint::Entity,
        Action::SendToBlender => Tint::Helper,
        _ => Tint::Neutral,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteItem {
    Tool(ToolId),
    Action(Action),
    Isolate,
    Separator,
}

pub fn palette_items() -> Vec<PaletteItem> {
    let mut out = Vec::new();
    for group in PaletteGroup::ALL {
        if !out.is_empty() {
            out.push(PaletteItem::Separator);
        }
        for tool in ToolId::ALL.into_iter().filter(|t| tool_group(*t) == group) {
            out.push(PaletteItem::Tool(tool));
            if tool == ToolId::Texture {
                out.push(PaletteItem::Action(Action::ApplyCurrentTexture));
            }
        }
        match group {
            PaletteGroup::Special => {
                out.push(PaletteItem::Action(Action::BrushesToProp));
                out.push(PaletteItem::Action(Action::PropToBrushes));
                out.push(PaletteItem::Action(Action::SendToBlender));
            }
            PaletteGroup::View => out.push(PaletteItem::Isolate),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
fn shown_items() -> Vec<PaletteItem> {
    shown_items_for(&hp_app::layout::LayoutSettings::default())
}

/// The palette buttons the layout shows (the folded CSEET extras left out).
pub fn shown_items_for(layout: &hp_app::layout::LayoutSettings) -> Vec<PaletteItem> {
    let mut out: Vec<PaletteItem> = Vec::new();
    for item in palette_items() {
        match item {
            PaletteItem::Tool(tool) if !tool.is_ready() || !layout.tool_shown(tool) => {}
            PaletteItem::Action(action) if !action.is_ready() || !layout.action_shown(action) => {}
            PaletteItem::Isolate if !layout.widget_shown(hp_app::layout::PALETTE_ISOLATE) => {}
            PaletteItem::Separator if out.last().is_none_or(|l| *l == PaletteItem::Separator) => {}
            other => out.push(other),
        }
    }
    if out.last() == Some(&PaletteItem::Separator) {
        out.pop();
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StripRow {
    Line,
    Buttons(Vec<PaletteItem>),
}

pub fn strip_rows(items: &[PaletteItem], columns: u8) -> Vec<StripRow> {
    let columns = usize::from(columns.max(1));
    let mut out = Vec::new();
    let mut group: Vec<PaletteItem> = Vec::new();
    let flush = |group: &mut Vec<PaletteItem>, out: &mut Vec<StripRow>| {
        out.extend(group.chunks(columns).map(|c| StripRow::Buttons(c.to_vec())));
        group.clear();
    };
    for item in items {
        if *item == PaletteItem::Separator {
            flush(&mut group, &mut out);
            out.push(StripRow::Line);
        } else {
            group.push(*item);
        }
    }
    flush(&mut group, &mut out);
    out
}

/// The palette while names are shown: the tools of Hammer first, then what the other editors added.
pub fn sections(layout: &hp_app::layout::LayoutSettings) -> Vec<(&'static str, Vec<PaletteItem>)> {
    use PaletteItem::{Action as A, Tool as T};
    use ToolId as I;
    let all: [(&'static str, &[PaletteItem]); 4] = [
        (
            "shell.strip.section_hammer",
            &[
                T(I::Select),
                T(I::Camera),
                T(I::Entity),
                T(I::Block),
                T(I::Texture),
                A(Action::ApplyCurrentTexture),
                T(I::Decal),
                T(I::Overlay),
                T(I::Clip),
                T(I::Vertex),
                T(I::Displacement),
            ],
        ),
        (
            "shell.strip.section_more",
            &[T(I::Polygon), T(I::Sprinkle), T(I::Physics), T(I::Path), T(I::Cordon), PaletteItem::Isolate],
        ),
        (
            "shell.strip.section_shape",
            &[T(I::Extrude), T(I::Bevel), T(I::LoopCut), T(I::Knife), T(I::Slice), T(I::Deform)],
        ),
        (
            "shell.strip.section_build",
            &[
                T(I::Road),
                T(I::Pipe),
                T(I::Catwalk),
                T(I::Curve),
                T(I::Spline),
                T(I::Foliage),
                T(I::Measure),
                A(Action::BrushesToProp),
                A(Action::PropToBrushes),
                A(Action::SendToBlender),
            ],
        ),
    ];
    let shown = shown_items_for(layout);
    all.into_iter()
        .map(|(title, items)| (title, items.iter().copied().filter(|i| shown.contains(i)).collect::<Vec<_>>()))
        .filter(|(_, items)| !items.is_empty())
        .collect()
}

fn item_id(item: PaletteItem) -> &'static str {
    match item {
        PaletteItem::Tool(tool) => tool.action().id(),
        PaletteItem::Action(action) => action.id(),
        PaletteItem::Isolate => hp_app::layout::PALETTE_ISOLATE,
        PaletteItem::Separator => "",
    }
}

const NAMED_GAP: f32 = 1.0;
const TITLE_HEIGHT: f32 = 16.0;
const SECTION_GAP: f32 = 7.0;
/// Height of the "More tools" button under the named palette.
const NAMED_MORE: f32 = 20.0;

/// The palette with names: every button has the same size, two columns when one is too tall for the window.
struct Named {
    sections: Vec<(&'static str, Vec<PaletteItem>)>,
    size: egui::Vec2,
    more: bool,
}

impl Named {
    fn new(ui: &Ui, state: &AppState) -> Option<Self> {
        let font = crate::icon_button::font(ui.ctx(), state)?;
        let sections = sections(&state.settings.layout);
        let original = crate::hammer_icons::icon(ui.ctx(), state, ToolId::Select.action().id());
        let icon = original.map_or(0.0, |i| i.height(ui.pixels_per_point()));
        let size = sections
            .iter()
            .flat_map(|s| &s.1)
            .map(|i| crate::icon_button::named_size(ui, item_id(*i), &font, icon))
            .fold(egui::vec2(43.0, 0.0), egui::Vec2::max);
        Some(Self { sections, size, more: state.settings.layout.hammerpp_only })
    }

    fn height(&self, columns: usize, button: f32) -> f32 {
        let rows: usize = self.sections.iter().map(|s| s.1.len().div_ceil(columns)).sum();
        let between = self.sections.len() as f32;
        let titles = if columns > 1 { between * TITLE_HEIGHT } else { (between - 1.0).max(0.0) * SECTION_GAP };
        rows as f32 * (button + NAMED_GAP) + titles + if self.more { NAMED_MORE + SECTION_GAP } else { 0.0 }
    }

    fn columns(&self, state: &AppState, available: f32) -> u8 {
        let wanted = palette_columns(&state.settings.workflow);
        if wanted == 1 && self.height(1, self.size.y) <= available { 1 } else { 2 }
    }

    fn width(&self, columns: u8) -> f32 {
        let n = f32::from(columns);
        n * self.size.x + (n - 1.0) * NAMED_GAP + 2.0 * NAMED_MARGIN + 1.0
    }
}

const NAMED_MARGIN: f32 = 4.0;

pub fn button_height(available: f32, buttons: usize, separators: usize) -> f32 {
    if buttons == 0 {
        return BUTTON.y;
    }
    let fixed = separators as f32 * SEPARATOR + buttons.saturating_sub(1 + separators) as f32 * GAP;
    ((available - fixed - 1.0) / buttons as f32).floor().clamp(MIN_BUTTON_HEIGHT, BUTTON.y)
}

pub fn tool_strip(ui: &mut Ui, state: &mut AppState) -> Option<egui::Rect> {
    if !state.settings.workflow.show_tool_palette {
        return None;
    }
    let named = Named::new(ui, state);
    let (width, one, two) = match &named {
        Some(n) => {
            let columns = n.columns(state, ui.available_height() - 2.0 * NAMED_MARGIN);
            (n.width(columns), n.width(1), n.width(2))
        }
        None => (strip_width(palette_columns(&state.settings.workflow)), strip_width(1), strip_width(2)),
    };
    let margin = match named {
        Some(_) => egui::Margin::same(NAMED_MARGIN as i8),
        None => egui::Margin::symmetric(MARGIN_X, MARGIN_Y),
    };
    let frame = egui::Frame::new().fill(strip_fill(ui.visuals())).inner_margin(margin);
    let r = egui::Panel::left(PANEL_ID)
        .resizable(false)
        .exact_size(width)
        .frame(frame)
        .show(ui, |ui| tool_palette(ui, state));
    let rect = r.response.rect;
    let edge = egui::Rect::from_x_y_ranges((rect.right() - EDGE_GRAB)..=rect.right(), rect.y_range());
    let edge = ui.interact(edge, egui::Id::unique(RESIZE_ID), egui::Sense::drag());
    if edge.hovered() || edge.dragged() {
        ui.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if edge.dragged()
        && let Some(pos) = edge.interact_pointer_pos()
    {
        set_palette_columns(state, if pos.x - rect.left() > (one + two) / 2.0 { 2 } else { 1 });
    }
    Some(rect)
}

pub const RESIZE_ID: &str = "hp_tools_resize";
const EDGE_GRAB: f32 = 4.0;

pub fn strip_fill(visuals: &egui::Visuals) -> Color32 {
    visuals.faint_bg_color
}

pub fn set_palette_columns(state: &mut AppState, columns: u8) {
    let columns = columns.clamp(1, 2);
    let w = &mut state.settings.workflow;
    if w.tool_palette_columns != columns {
        w.tool_palette_columns = columns;
        state.settings_dirty = true;
    }
}

fn palette_menu(ui: &mut Ui, state: &mut AppState) {
    let columns = palette_columns(&state.settings.workflow);
    for (n, key) in [(1, "shell.strip.one_column"), (2, "shell.strip.two_columns")] {
        if ui.radio(columns == n, t!(key)).clicked() {
            set_palette_columns(state, n);
            ui.close();
        }
    }
    ui.separator();
    crate::layout::group_checkboxes(ui, state, Some(hp_app::layout::GroupPlace::ToolPalette));
    ui.separator();
    if ui.button(t!("shell.strip.hide")).clicked() {
        state.settings.workflow.show_tool_palette = false;
        state.settings_dirty = true;
        ui.close();
    }
    crate::common::close_on_escape(ui);
}

pub fn tool_palette(ui: &mut Ui, state: &mut AppState) {
    if let Some(named) = Named::new(ui, state) {
        return named_palette(ui, state, named);
    }
    let columns = palette_columns(&state.settings.workflow);
    let rows = strip_rows(&shown_items_for(&state.settings.layout), columns);
    let extras = state.settings.layout.hammerpp_only;
    let separators = rows.iter().filter(|r| **r == StripRow::Line).count();
    let button_rows = rows.len() - separators;
    let height = button_height(ui.available_height(), button_rows, separators);
    let gaps = GAP * f32::from(columns - 1);
    let width = ((ui.available_width() - gaps) / f32::from(columns)).clamp(1.0, BUTTON.x);
    let size = egui::vec2(width, height);
    let line_width = width * f32::from(columns) + gaps;
    let background = ui
        .scope_builder(egui::UiBuilder::new().sense(egui::Sense::click()), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("hp_tool_strip")
                .auto_shrink([false, false])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let mut previous_button = false;
                    for row in rows {
                        let StripRow::Buttons(items) = row else {
                            group_line(ui, line_width);
                            previous_button = false;
                            continue;
                        };
                        if previous_button {
                            ui.add_space(GAP);
                        }
                        previous_button = true;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(GAP, 0.0);
                            for item in items {
                                let r = palette_button(ui, state, item, size);
                                r.context_menu(|ui| palette_menu(ui, state));
                            }
                        });
                    }
                    if extras {
                        group_line(ui, line_width);
                        crate::layout::palette_extras_button(ui, state, egui::vec2(line_width, height));
                    }
                });
        })
        .response;
    background.context_menu(|ui| palette_menu(ui, state));
}

fn named_palette(ui: &mut Ui, state: &mut AppState, named: Named) {
    let two = ui.available_width() >= 2.0 * named.size.x + NAMED_GAP;
    let columns = if two { 2 } else { 1 };
    let line = columns as f32 * (named.size.x + NAMED_GAP) - NAMED_GAP;
    // A very low window: the buttons move closer together before the palette scrolls.
    let spare = ui.available_height() - named.height(columns, named.size.y);
    let rows: usize = named.sections.iter().map(|s| s.1.len().div_ceil(columns)).sum();
    let closer = (-spare / rows.max(1) as f32).ceil().clamp(0.0, 5.0);
    let size = named.size - egui::vec2(0.0, closer);
    let background = ui
        .scope_builder(egui::UiBuilder::new().sense(egui::Sense::click()), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("hp_tool_strip")
                .auto_shrink([false, false])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::Vec2::splat(NAMED_GAP);
                    for (n, (title, items)) in named.sections.iter().enumerate() {
                        if two {
                            let (rect, _) = ui
                                .allocate_exact_size(egui::vec2(line, TITLE_HEIGHT - NAMED_GAP), egui::Sense::hover());
                            let color = ui.visuals().weak_text_color();
                            let font = egui::FontId::proportional(11.0);
                            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, t!(title), font, color);
                        } else if n > 0 {
                            ui.add_space(SECTION_GAP - NAMED_GAP);
                        }
                        for row in items.chunks(columns) {
                            ui.horizontal(|ui| {
                                for item in row {
                                    let r = palette_button(ui, state, *item, size);
                                    r.context_menu(|ui| palette_menu(ui, state));
                                }
                            });
                        }
                    }
                    if named.more {
                        ui.add_space(SECTION_GAP - NAMED_GAP);
                        crate::layout::palette_extras_button(ui, state, egui::vec2(line, NAMED_MORE));
                    }
                });
        })
        .response;
    background.context_menu(|ui| palette_menu(ui, state));
}

fn palette_button(ui: &mut Ui, state: &mut AppState, item: PaletteItem, size: egui::Vec2) -> egui::Response {
    match item {
        PaletteItem::Tool(tool) => tool_button(ui, state, tool, size),
        PaletteItem::Action(action) => action_button(ui, state, action, size),
        PaletteItem::Isolate | PaletteItem::Separator => isolate_button(ui, state, size),
    }
}

fn group_line(ui: &mut Ui, width: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, SEPARATOR), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
        let painter = ui.painter();
        painter.hline(rect.x_range().shrink(4.0), painter.round_to_pixel_center(rect.center().y), stroke);
    }
}

fn strip_button(
    ui: &mut Ui,
    size: egui::Vec2,
    on: bool,
    enabled: bool,
    name: &str,
    tint: Tint,
    paint: impl FnOnce(&egui::Painter, egui::Pos2, Color32, f32),
) -> egui::Response {
    ui.scope(|ui| {
        if !enabled {
            ui.disable();
        }
        let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click());
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, name));
        if ui.is_rect_visible(rect) {
            let visuals = ui.visuals();
            let painter = ui.painter();
            let hovered = enabled && r.hovered();
            let hover_t = ui.ctx().animate_bool_with_time(r.id.with("hover"), hovered && !on, 0.12);
            let on_t = ui.ctx().animate_bool_with_time(r.id.with("on"), on, 0.16);
            let pressed = enabled && r.is_pointer_button_down_on();
            let base = if pressed { visuals.widgets.active.weak_bg_fill } else { visuals.widgets.hovered.weak_bg_fill };
            if hover_t > 0.0 {
                painter.rect_filled(rect, RADIUS, base.gamma_multiply(hover_t));
            }
            if on_t > 0.0 {
                painter.rect_filled(rect, RADIUS, hp_app::theme::tint_bg(tint).gamma_multiply(on_t));
                let bar = egui::Rect::from_min_size(
                    egui::pos2(rect.left(), rect.center().y - rect.height() * 0.3 * on_t),
                    egui::vec2(3.0, rect.height() * 0.6 * on_t),
                );
                painter.rect_filled(bar, 1.5, hp_app::theme::tint(tint));
            }
            if r.has_focus() {
                painter.rect_stroke(
                    rect.expand(1.0),
                    RADIUS + 1.0,
                    visuals.selection.stroke,
                    egui::StrokeKind::Outside,
                );
            }
            let color = if !enabled {
                visuals.weak_text_color().gamma_multiply(0.55)
            } else if on || hovered {
                hp_app::theme::tint(tint)
            } else {
                hp_app::theme::tint_idle(tint)
            };
            let scale = (size.y / BUTTON.y).clamp(0.8, 1.0);
            paint(painter, rect.center(), color, scale);
        }
        r
    })
    .inner
}

/// Draws one button, in the look the settings ask for.
fn any_button(
    ui: &mut Ui,
    state: &mut AppState,
    spec: &crate::icon_button::Spec<'_>,
    action: Option<Action>,
    old_icon: crate::icons::Icon,
) -> egui::Response {
    let ctx = ui.ctx().clone();
    let face = crate::icon_button::face(&ctx, state, spec.id, action);
    let enabled = spec.enabled;
    if state.settings.layout.icon_names {
        // Next to the big pictures of Hammer the drawn icons grow with the button.
        let scale = if spec.size.y > 45.0 { 1.35 } else { 1.0 };
        let paint = |painter: &egui::Painter, c, color| face.paint(painter, c, color, enabled, scale);
        return crate::icon_button::show(ui, state, spec, paint);
    }
    strip_button(ui, spec.size, spec.on, enabled, spec.label, spec.tint, |painter, c, color, scale| match face {
        crate::icon_button::Face::Original(i) => i.paint_in(painter, c, spec.size - egui::vec2(4.0, 2.0), enabled),
        crate::icon_button::Face::Texture(thumb) => {
            let side = ICON_SIZE * scale + 2.0;
            thumb.paint(painter, egui::Rect::from_center_size(c, egui::vec2(side, side)), enabled);
        }
        _ => crate::icons::paint(painter, c, color, old_icon, scale),
    })
}

fn tool_button(ui: &mut Ui, state: &mut AppState, tool: ToolId, size: egui::Vec2) -> egui::Response {
    let on = state.tool == tool || state.requested_tool == Some(tool);
    let action = tool.action();
    let name = t!(tool.label_key());
    let spec =
        crate::icon_button::Spec { id: action.id(), label: name, size, on, enabled: true, tint: tool_tint(tool) };
    let mut r = any_button(ui, state, &spec, Some(action), crate::icons::Icon::Tool(tool));
    if !crate::icon_button::help(&r, state, action.id(), Some(action), name, None, Side::Right) {
        r = r.on_hover_ui(|ui| {
            let tip = tooltip_with_shortcut(name, state.keys.shortcut(action));
            ui.label(RichText::new(tip).strong());
            ui.label(RichText::new(action.label()).small().color(ui.visuals().weak_text_color()));
        });
    }
    if r.clicked() {
        state.set_tool(tool);
    }
    r
}

fn action_button(ui: &mut Ui, state: &mut AppState, action: Action, size: egui::Vec2) -> egui::Response {
    let enabled = action_enabled(state, action);
    let tint = action_tint(action);
    let spec = crate::icon_button::Spec { id: action.id(), label: action.label(), size, on: false, enabled, tint };
    let old_icon = crate::icons::action_icon(action).unwrap_or(crate::icons::Icon::ApplyTexture);
    let mut r = any_button(ui, state, &spec, Some(action), old_icon);
    let why = disabled_hint(action).filter(|_| !enabled);
    if !crate::icon_button::help(&r, state, action.id(), Some(action), action.label(), why, Side::Right) {
        let tip = crate::common::action_tooltip(state, action);
        let show = |ui: &mut Ui| {
            ui.label(RichText::new(&tip).strong());
            if let Some(why) = why {
                ui.label(RichText::new(why).small().color(ui.visuals().weak_text_color()));
            }
        };
        r = r.on_hover_ui(show).on_disabled_hover_ui(show);
    }
    if r.clicked() {
        state.request(action);
    }
    r
}

fn disabled_hint(action: Action) -> Option<&'static str> {
    match action {
        Action::BrushesToProp => Some(t!("shell.toolbar.propper_needs")),
        Action::PropToBrushes => Some(t!("shell.toolbar.unpropper_needs")),
        Action::SendToBlender => Some(t!("shell.toolbar.blender_needs")),
        Action::ApplyCurrentTexture => Some(t!("shell.toolbar.apply_texture_needs")),
        _ => None,
    }
}

fn isolate_button(ui: &mut Ui, state: &mut AppState, size: egui::Vec2) -> egui::Response {
    let id = ui.scope_id().with("hp_shell_isolate");
    let revision = state.doc.revision();
    let cached: Option<(u64, bool)> = ui.data(|d| d.get_temp(id));
    let isolated = match cached {
        Some((r, hidden)) if r == revision => hidden,
        _ => {
            let hidden = state.doc.any_hidden();
            ui.data_mut(|d| d.insert_temp(id, (revision, hidden)));
            hidden
        }
    };
    let action = if isolated { Action::UnhideAll } else { Action::HideUnselected };
    let enabled = isolated || !state.doc.selection().objects.is_empty();
    let tip = if isolated { t!("shell.toolbar.isolate_off") } else { t!("shell.toolbar.isolate_on") };
    let id = hp_app::layout::PALETTE_ISOLATE;
    let spec = crate::icon_button::Spec { id, label: tip, size, on: isolated, enabled, tint: Tint::Neutral };
    let mut r = any_button(ui, state, &spec, None, crate::icons::Icon::Eye);
    let why = (!enabled).then(|| t!("shell.toolbar.isolate_none"));
    let name = if isolated { tip } else { t!("shell.icon.palette_isolate") };
    if !crate::icon_button::help(&r, state, id, Some(action), name, why, Side::Right) {
        r = r.on_hover_ui(|ui| {
            ui.label(RichText::new(tooltip_with_shortcut(tip, state.keys.shortcut(action))).strong());
        });
        r = r.on_disabled_hover_text(t!("shell.toolbar.isolate_none"));
    }
    if r.clicked() {
        state.request(action);
    }
    r
}

pub(crate) const TR: hp_app::i18n::TrTable = &[
    ("shell.strip.one_column", "One column", "Une colonne"),
    ("shell.strip.two_columns", "Two columns", "Deux colonnes"),
    ("shell.strip.section_hammer", "Hammer", "Hammer"),
    ("shell.strip.section_more", "More", "Plus"),
    ("shell.strip.section_shape", "Shape", "Forme"),
    ("shell.strip.section_build", "Build", "Bâtir"),
    ("shell.strip.hide", "Hide the tool palette", "Masquer la palette d'outils"),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// The look without names.
    fn plain_state() -> AppState {
        let mut state = hp_app::testing::test_state();
        state.settings.layout.icon_names = false;
        state
    }

    #[test]
    fn the_named_sections_hold_every_button_once() {
        let layout = hp_app::layout::LayoutSettings::default();
        let mut named: Vec<String> =
            sections(&layout).iter().flat_map(|s| &s.1).map(|i| item_id(*i).to_owned()).collect();
        let mut all: Vec<String> = shown_items_for(&layout)
            .into_iter()
            .filter(|i| *i != PaletteItem::Separator)
            .map(|i| item_id(i).to_owned())
            .collect();
        named.sort();
        all.sort();
        assert_eq!(named, all);
    }

    #[test]
    fn the_levels_show_the_tools_of_their_editor() {
        use hp_app::layout::LayoutLevel as L;
        let ids = |level: L| -> Vec<Vec<&str>> {
            let mut layout = hp_app::layout::LayoutSettings::default();
            layout.set_level(level);
            sections(&layout).iter().map(|s| s.1.iter().map(|i| item_id(*i)).collect()).collect()
        };
        let beginner = ids(L::Beginner);
        assert_eq!(beginner.len(), 1);
        assert_eq!(beginner[0].len(), 11);
        assert_eq!(beginner[0][9..], ["tool_vertex", "tool_displacement"]);
        let pp = ids(L::HammerPlusPlus);
        assert_eq!(pp.len(), 2);
        assert_eq!(pp[1], ["tool_polygon", "tool_sprinkle", "tool_physics", "tool_path", "tool_cordon"]);
        assert_eq!(ids(L::Advanced).len(), 4);
    }

    #[test]
    fn the_named_palette_fits_a_full_hd_window() {
        use hp_app::layout::LayoutLevel as L;
        let _lang = hp_app::testing::lang_lock();
        crate::register_translations();
        for lang in hp_app::i18n::Lang::ALL {
            hp_app::i18n::set_lang(lang);
            for (level, columns) in [(L::Beginner, 1), (L::HammerPlusPlus, 1), (L::Advanced, 2)] {
                for size in hp_app::layout::NAME_SIZES {
                    let mut state = hp_app::testing::test_state();
                    state.settings.layout.set_level(level);
                    state.settings.layout.name_size = size;
                    // 1080 pixels less the title bar, the toolbar and the status bar.
                    let ctx = egui::Context::default();
                    let mut strip = egui::Rect::NOTHING;
                    let mut buttons = Vec::new();
                    ctx.enable_accesskit();
                    for _ in 0..2 {
                        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 900.0));
                        let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                        let mut out = ctx.run_ui(input, |ui| strip = tool_strip(ui, &mut state).expect("shown"));
                        out.textures_delta.clear();
                        let tree = out.platform_output.accesskit_update.expect("tree");
                        buttons = tree
                            .nodes
                            .iter()
                            .filter(|(_, n)| n.role() == egui::Role::Button)
                            .filter_map(|(_, n)| n.bounds())
                            .collect();
                    }
                    let what = format!("{lang:?} {level:?} size {size}: {strip:?}");
                    let expected: usize = sections(&state.settings.layout).iter().map(|s| s.1.len()).sum();
                    assert!(buttons.len() >= expected, "{what}: {} of {expected}", buttons.len());
                    let mut lefts: Vec<i32> = buttons.iter().map(|b| b.x0 as i32).collect();
                    lefts.sort_unstable();
                    lefts.dedup();
                    assert_eq!(lefts.len(), columns, "{what}: {lefts:?}");
                    for b in &buttons {
                        assert!(b.y1 <= 900.0 && b.x1 <= f64::from(strip.right()), "{what}: {b:?} is cut off");
                    }
                }
            }
        }
        hp_app::i18n::set_lang(hp_app::i18n::Lang::En);
    }

    #[test]
    fn strip_groups_keep_hammer_order() {
        use PaletteItem::{Action as A, Isolate, Separator as S, Tool as T};
        assert_eq!(
            palette_items(),
            vec![
                T(ToolId::Select),
                T(ToolId::Camera),
                S,
                T(ToolId::Entity),
                T(ToolId::Block),
                T(ToolId::Polygon),
                T(ToolId::Curve),
                T(ToolId::Sprinkle),
                T(ToolId::Road),
                T(ToolId::Pipe),
                T(ToolId::Catwalk),
                T(ToolId::Spline),
                T(ToolId::Foliage),
                S,
                T(ToolId::Texture),
                A(Action::ApplyCurrentTexture),
                T(ToolId::Decal),
                T(ToolId::Overlay),
                T(ToolId::Clip),
                T(ToolId::Slice),
                T(ToolId::Extrude),
                T(ToolId::Bevel),
                T(ToolId::LoopCut),
                T(ToolId::Knife),
                T(ToolId::Vertex),
                T(ToolId::Displacement),
                S,
                T(ToolId::Path),
                T(ToolId::Cordon),
                T(ToolId::Measure),
                T(ToolId::Physics),
                T(ToolId::Deform),
                A(Action::BrushesToProp),
                A(Action::PropToBrushes),
                A(Action::SendToBlender),
                S,
                Isolate,
            ]
        );
        for tool in ToolId::ALL {
            assert_eq!(palette_items().iter().filter(|i| **i == T(tool)).count(), 1, "{tool:?}");
        }
        let hammer = [
            T(ToolId::Select),
            T(ToolId::Camera),
            T(ToolId::Entity),
            T(ToolId::Block),
            T(ToolId::Texture),
            A(Action::ApplyCurrentTexture),
            T(ToolId::Decal),
            T(ToolId::Overlay),
            T(ToolId::Clip),
            T(ToolId::Vertex),
        ];
        let items = palette_items();
        let pos: Vec<usize> = hammer.iter().map(|h| items.iter().position(|i| i == h).unwrap()).collect();
        assert!(pos.windows(2).all(|w| w[0] < w[1]), "{pos:?}");
        let shown = shown_items();
        assert_ne!(shown.first(), Some(&S));
        assert_ne!(shown.last(), Some(&S));
        assert!(shown.windows(2).all(|w| !(w[0] == S && w[1] == S)));
    }

    #[test]
    fn buttons_flatten_then_stop() {
        assert_eq!(button_height(2000.0, 18, 4), BUTTON.y, "room enough: full height");
        let h = button_height(560.0, 18, 4);
        assert!(h < BUTTON.y && h > MIN_BUTTON_HEIGHT, "{h}");
        assert_eq!(button_height(100.0, 18, 4), MIN_BUTTON_HEIGHT, "no room: the strip scrolls");
        assert_eq!(button_height(100.0, 0, 0), BUTTON.y);
    }

    struct Layout {
        top: egui::Rect,
        status: egui::Rect,
        strip: Option<egui::Rect>,
        console: egui::Rect,
        tabs: egui::Rect,
        views: egui::Rect,
        shapes: Vec<egui::epaint::ClippedShape>,
    }

    fn layout(state: &mut AppState, size: egui::Vec2, ctx: &egui::Context) -> Layout {
        let mut frame = || {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let mut rects = None;
            let mut full = ctx.run_ui(input, |ui| {
                let top = egui::Panel::top("top").show(ui, |ui| crate::toolbar::toolbar(ui, state)).response.rect;
                let status = egui::Panel::bottom("status").exact_size(22.0).show(ui, |_| {}).response.rect;
                let strip = tool_strip(ui, state);
                let console = egui::Panel::bottom("console").exact_size(150.0).show(ui, |_| {}).response.rect;
                let tabs = egui::Panel::top("tabs").exact_size(24.0).show(ui, |_| {}).response.rect;
                let views = egui::CentralPanel::no_frame().show(ui, |_| {}).response.rect;
                rects = Some((top, status, strip, console, tabs, views));
            });
            full.textures_delta.clear();
            let (top, status, strip, console, tabs, views) = rects.expect("the frame ran");
            Layout { top, status, strip, console, tabs, views, shapes: full.shapes }
        };
        frame();
        frame()
    }

    #[test]
    fn strip_is_its_own_panel_left_of_the_views() {
        let _lang = hp_app::testing::lang_lock();
        crate::register_translations();
        let mut state = plain_state();
        let ctx = egui::Context::default();
        let l = layout(&mut state, egui::vec2(1600.0, 960.0), &ctx);
        let strip = l.strip.expect("the strip is shown");
        assert_eq!(strip.left(), 0.0, "flush with the window edge");
        assert!((strip.top() - l.top.bottom()).abs() < 1.0, "{strip:?} under {:?}", l.top);
        assert!((strip.bottom() - l.status.top()).abs() < 1.0, "{strip:?} above {:?}", l.status);
        assert!((strip.width() - STRIP_WIDTH).abs() < 0.5, "{strip:?}");
        for (what, r) in [("console", l.console), ("map tabs", l.tabs), ("views", l.views)] {
            assert!(r.left() >= strip.right() - 0.5, "{what} {r:?} right of the strip {strip:?}");
        }
        assert!(!l.shapes.is_empty());
        let buttons = strip_buttons(&mut state, egui::vec2(1600.0, 960.0));
        for tool in ToolId::ALL {
            let name = t!(tool.label_key());
            assert!(buttons.iter().any(|b| b.0 == name && strip.contains(b.3.center())), "{tool:?} in the strip");
        }
        state.settings.workflow.show_tool_palette = false;
        let l = layout(&mut state, egui::vec2(1600.0, 960.0), &ctx);
        assert!(l.strip.is_none());
        assert_eq!(l.views.left(), 0.0);
        assert_eq!(l.console.left(), 0.0);
    }

    fn strip_buttons(state: &mut AppState, size: egui::Vec2) -> Vec<(String, bool, bool, egui::Rect)> {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut tree = None;
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                egui::Panel::top("top").exact_size(95.0).show(ui, |_| {});
                egui::Panel::bottom("status").exact_size(22.0).show(ui, |_| {});
                tool_strip(ui, state);
                egui::CentralPanel::no_frame().show(ui, |_| {});
            });
            out.textures_delta.clear();
            tree = out.platform_output.accesskit_update;
        }
        let tree = tree.expect("an accessibility tree");
        let strip_x = 0.0..f64::from(strip_width(palette_columns(&state.settings.workflow)));
        let mut out: Vec<(String, bool, bool, egui::Rect)> = tree
            .nodes
            .iter()
            .map(|(_, n)| n)
            .filter(|n| n.role() == egui::Role::Button)
            .filter_map(|n| {
                let b = n.bounds()?;
                strip_x.contains(&b.x0).then(|| {
                    let rect = egui::Rect::from_min_max(
                        egui::pos2(b.x0 as f32, b.y0 as f32),
                        egui::pos2(b.x1 as f32, b.y1 as f32),
                    );
                    let on = n.toggled() == Some(egui::accesskit::Toggled::True);
                    (n.label().unwrap_or_default().to_owned(), on, n.is_disabled(), rect)
                })
            })
            .collect();
        out.sort_by(|a, b| a.3.top().total_cmp(&b.3.top()));
        out
    }

    #[test]
    fn small_window_keeps_every_button() {
        let _lang = hp_app::testing::lang_lock();
        crate::register_translations();
        let mut state = plain_state();
        let ctx = egui::Context::default();
        let l = layout(&mut state, egui::vec2(960.0, 600.0), &ctx);
        assert!(l.strip.expect("the strip is shown").height() < 560.0);
        let buttons = strip_buttons(&mut state, egui::vec2(960.0, 600.0));
        for tool in ToolId::ALL {
            let name = t!(tool.label_key());
            let b = buttons.iter().find(|b| b.0 == name).unwrap_or_else(|| panic!("{name} in {buttons:?}"));
            assert!(b.3.height() >= MIN_BUTTON_HEIGHT - 0.5 && b.3.height() < BUTTON.y, "{b:?}");
        }
        assert_eq!(buttons.len(), shown_items().iter().filter(|i| **i != PaletteItem::Separator).count());
    }

    #[test]
    fn buttons_have_accessible_names() {
        let _lang = hp_app::testing::lang_lock();
        crate::register_translations();
        let mut state = plain_state();
        state.tool = ToolId::Block;
        let buttons = strip_buttons(&mut state, egui::vec2(1600.0, 1500.0));
        let button = |label: &str| buttons.iter().find(|b| b.0 == label).unwrap_or_else(|| panic!("{label}")).clone();
        assert!(button(t!("tool.block")).1, "the active tool is toggled");
        assert!(!button(t!("tool.select")).1);
        assert!(button(Action::BrushesToProp.label()).2, "Propper is disabled with nothing selected");
        let select = button(t!("tool.select")).3;
        assert_eq!(select.size(), BUTTON);
        assert!(buttons.windows(2).all(|w| w[0].3.left() == w[1].3.left() && w[0].3.top() < w[1].3.top()));
    }

    #[test]
    fn propper_buttons_are_in_the_strip() {
        let _lang = hp_app::testing::lang_lock();
        crate::register_translations();
        let mut state = plain_state();
        let ctx = egui::Context::default();
        let frame = |state: &mut AppState| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 900.0))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                tool_strip(ui, state);
            });
            out.textures_delta.clear();
            out.shapes
        };
        assert!(!frame(&mut state).is_empty());
        let buttons = strip_buttons(&mut state, egui::vec2(1600.0, 900.0));
        for action in [Action::BrushesToProp, Action::PropToBrushes] {
            assert!(buttons.iter().any(|b| b.0 == action.label()), "{action:?} is in the strip");
        }
        assert!(!action_enabled(&state, Action::BrushesToProp), "nothing selected");
        assert!(!action_enabled(&state, Action::PropToBrushes), "no prop selected");
        state.doc.select_all();
        assert!(action_enabled(&state, Action::BrushesToProp), "brushes selected");
        frame(&mut state);
        let menus = crate::menu::menu_actions();
        assert!(menus.contains(&Action::BrushesToProp) && menus.contains(&Action::PropToBrushes));
        assert!(state.requested_actions.is_empty());
    }

    #[test]
    fn rows_pair_the_buttons_of_each_group() {
        use PaletteItem::{Separator as S, Tool as T};
        let items = [T(ToolId::Select), T(ToolId::Camera), S, T(ToolId::Entity), T(ToolId::Block), T(ToolId::Polygon)];
        assert_eq!(
            strip_rows(&items, 2),
            vec![
                StripRow::Buttons(vec![T(ToolId::Select), T(ToolId::Camera)]),
                StripRow::Line,
                StripRow::Buttons(vec![T(ToolId::Entity), T(ToolId::Block)]),
                StripRow::Buttons(vec![T(ToolId::Polygon)]),
            ]
        );
        assert_eq!(strip_rows(&items, 1).len(), 6);
        assert_eq!(strip_rows(&items, 0), strip_rows(&items, 1));
        assert_eq!(STRIP_WIDTH, strip_width(1));
        assert_eq!(strip_width(2), STRIP_WIDTH + BUTTON.x + GAP);
        assert_eq!(strip_width(9), strip_width(2));
    }

    #[test]
    fn two_columns_make_a_wider_shorter_strip() {
        let _lang = hp_app::testing::lang_lock();
        crate::register_translations();
        let mut state = plain_state();
        set_palette_columns(&mut state, 2);
        assert!(state.settings_dirty && state.settings.workflow.tool_palette_two_columns());
        let ctx = egui::Context::default();
        let l = layout(&mut state, egui::vec2(1600.0, 900.0), &ctx);
        let strip = l.strip.expect("the strip is shown");
        assert!((strip.width() - strip_width(2)).abs() < 0.5, "{strip:?}");
        assert!(l.views.left() >= strip.right() - 0.5);
        let buttons = strip_buttons(&mut state, egui::vec2(1600.0, 900.0));
        assert_eq!(buttons.len(), shown_items().iter().filter(|i| **i != PaletteItem::Separator).count());
        let mut lefts: Vec<f32> = buttons.iter().map(|b| b.3.left()).collect();
        lefts.sort_by(f32::total_cmp);
        lefts.dedup();
        assert_eq!(lefts.len(), 2, "two columns: {lefts:?}");
        for b in &buttons {
            assert_eq!(b.3.size(), BUTTON, "{b:?} at full size: two columns leave room");
            assert!(strip.contains(b.3.center()), "{b:?}");
        }
        for tool in ToolId::ALL {
            assert!(buttons.iter().any(|b| b.0 == t!(tool.label_key())), "{tool:?}");
        }
        set_palette_columns(&mut state, 7);
        assert_eq!(state.settings.workflow.tool_palette_columns, 2);
        set_palette_columns(&mut state, 1);
        assert_eq!(strip_buttons(&mut state, egui::vec2(1600.0, 900.0)).len(), buttons.len());
    }

    #[test]
    fn dragging_the_strip_edge_switches_the_columns() {
        let _lang = hp_app::testing::lang_lock();
        crate::register_translations();
        let mut state = plain_state();
        set_palette_columns(&mut state, 1);
        let ctx = egui::Context::default();
        let drag = |state: &mut AppState, from: f32, to: f32| {
            let (a, b) = (egui::pos2(from, 400.0), egui::pos2(to, 400.0));
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let steps = [
                vec![egui::Event::PointerMoved(a)],
                vec![button(a, true)],
                vec![egui::Event::PointerMoved(a.lerp(b, 0.5))],
                vec![egui::Event::PointerMoved(b)],
                vec![button(b, false)],
                vec![],
            ];
            for events in steps {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 900.0))),
                    events,
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    tool_strip(ui, state);
                    egui::CentralPanel::no_frame().show(ui, |_| {});
                });
                out.textures_delta.clear();
            }
        };
        drag(&mut state, strip_width(1) - 1.5, strip_width(2) + 10.0);
        assert_eq!(palette_columns(&state.settings.workflow), 2);
        drag(&mut state, strip_width(2) - 1.5, strip_width(1) - 10.0);
        assert_eq!(palette_columns(&state.settings.workflow), 1);
    }

    #[test]
    fn right_click_offers_the_columns() {
        let _lang = hp_app::testing::lang_lock();
        crate::register_translations();
        let mut state = plain_state();
        let ctx = egui::Context::default();
        let mut shapes = Vec::new();
        let pos = egui::pos2(STRIP_WIDTH * 0.5, 30.0);
        for frame in 0..5 {
            let events = match frame {
                2 => [true, false]
                    .map(|pressed| egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Secondary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    })
                    .into(),
                0 => vec![],
                _ => vec![egui::Event::PointerMoved(pos)],
            };
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 900.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                tool_strip(ui, &mut state);
            });
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        for text in [t!("shell.strip.one_column"), t!("shell.strip.two_columns"), t!("shell.strip.hide")] {
            assert!(
                shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(x) if x.galley.job.text == text)),
                "{text} in the menu"
            );
        }
        assert_eq!(state.tool, ToolId::Select, "a right click does not change the tool");
    }
}
