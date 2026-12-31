//! One icon button of the tool palette or the toolbar: the icon, its short name and its hover box.

use egui::{Color32, Pos2, Rect, RichText, Ui, Vec2, pos2, vec2};
use hp_app::theme::Tint;
use hp_app::{Action, AppState, t};

use crate::icon_names::{self, Origin};

/// The box an icon is drawn in.
const ICON: f32 = 20.0;
const MIN_WIDTH: f32 = 40.0;
const RADIUS: f32 = 4.0;

/// Seconds the mouse rests before the hover box opens.
const HELP_DELAY: f64 = 0.6;
/// Moving on to the next icon within this time opens its box at once.
const HELP_WARM: f64 = 0.3;
const HELP_WIDTH: f32 = 274.0;

pub struct Spec<'a> {
    /// Id of `icon_names`.
    pub id: &'a str,
    /// The accessible name.
    pub label: &'a str,
    pub size: Vec2,
    pub on: bool,
    pub enabled: bool,
    pub tint: Tint,
}

/// The font of the short names, or `None` while they are switched off.
pub fn font(ctx: &egui::Context, state: &AppState) -> Option<egui::FontId> {
    state.settings.layout.shown_name_size().map(|size| hp_app::fonts::name_font(ctx, size))
}

pub fn name_width(ui: &Ui, id: &str, font: &egui::FontId) -> f32 {
    let Some(text) = icon_names::text(id) else { return 0.0 };
    ui.painter().layout_no_wrap(t!(text.name).to_owned(), font.clone(), Color32::WHITE).size().x
}

fn name_height(font: &egui::FontId) -> f32 {
    (font.size * 1.25).ceil()
}

/// The size of a button with its name: as wide as the name needs, `icon` high above it.
pub fn named_size(ui: &Ui, id: &str, font: &egui::FontId, icon: f32) -> Vec2 {
    vec2((name_width(ui, id, font) + 6.0).ceil().max(MIN_WIDTH), icon.max(ICON) + name_height(font) + 5.0)
}

/// The fill of a chosen button and the ink on it.
fn chosen(dark: bool) -> (Color32, Color32) {
    if hp_app::theme::is_monochrome() {
        (hp_app::theme::accent(), hp_app::theme::on_accent())
    } else if dark {
        (Color32::from_rgb(0x3A, 0x6E, 0xB4), Color32::WHITE)
    } else {
        (Color32::from_rgb(0xA9, 0xC9, 0xEE), Color32::from_rgb(0x11, 0x11, 0x11))
    }
}

pub fn show(
    ui: &mut Ui,
    state: &AppState,
    spec: &Spec<'_>,
    paint: impl FnOnce(&egui::Painter, Pos2, Color32),
) -> egui::Response {
    ui.scope(|ui| {
        if !spec.enabled {
            ui.disable();
        }
        let font = font(ui.ctx(), state);
        let (rect, r) = ui.allocate_exact_size(spec.size, egui::Sense::click());
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, spec.enabled, spec.on, spec.label));
        if !ui.is_rect_visible(rect) {
            return r;
        }
        let dark = hp_app::theme::is_dark();
        let (fill, ink) = chosen(dark);
        let hover = ui.ctx().animate_bool_with_time(r.id.with("hover"), spec.enabled && r.hovered() && !spec.on, 0.12);
        let painter = ui.painter();
        if spec.on {
            painter.rect_filled(rect, RADIUS, fill);
        } else if hover > 0.0 {
            let w = &ui.visuals().widgets;
            let base = if r.is_pointer_button_down_on() { w.active.weak_bg_fill } else { w.hovered.weak_bg_fill };
            painter.rect_filled(rect, RADIUS, base.gamma_multiply(hover));
        }
        if r.has_focus() {
            let stroke = ui.visuals().selection.stroke;
            painter.rect_stroke(rect.shrink(1.0), RADIUS, stroke, egui::StrokeKind::Inside);
        }
        let faint = ui.visuals().weak_text_color().gamma_multiply(0.7);
        let icon_color = match (spec.enabled, spec.on && spec.tint == Tint::Neutral) {
            (false, _) => faint,
            (true, true) => ink,
            (true, false) => hp_app::theme::tint(spec.tint),
        };
        let text = font.as_ref().zip(icon_names::text(spec.id));
        let name_space = if let Some((font, _)) = &text { name_height(font) } else { 0.0 };
        paint(painter, pos2(rect.center().x, rect.center().y - name_space * 0.5), icon_color);
        if let Some((font, text)) = text {
            let color = match (spec.enabled, spec.on || hp_app::theme::is_monochrome()) {
                (false, _) => ui.visuals().weak_text_color(),
                (true, true) if spec.on => ink,
                (true, true) => ui.visuals().text_color(),
                (true, false) => text.origin.color(dark),
            };
            let galley = painter.layout_no_wrap(t!(text.name).to_owned(), font.clone(), color);
            use egui::emath::GuiRounding as _;
            let at = pos2(rect.center().x - galley.size().x * 0.5, rect.bottom() - 2.0 - galley.size().y);
            painter.galley(at.round_to_pixels(ui.pixels_per_point()), galley, color);
        }
        r
    })
    .inner
}

/// How to draw the picture of a button.
pub enum Face {
    Original(crate::hammer_icons::HammerIcon),
    Texture(hp_app::widgets::TextureThumb),
    Lines(&'static [&'static [(f32, f32)]]),
    Icon(crate::icons::Icon),
    Glyph(&'static str),
}

/// The picture of an action: from the user's Hammer, else the one of CSEET.
pub fn face(ctx: &egui::Context, state: &mut AppState, id: &str, action: Option<Action>) -> Face {
    if let Some(icon) = crate::hammer_icons::icon(ctx, state, id) {
        return Face::Original(icon);
    }
    if action == Some(Action::ApplyCurrentTexture)
        && let Some(thumb) = hp_app::widgets::current_texture_thumb(ctx, state)
    {
        return Face::Texture(thumb);
    }
    if let Some(lines) = crate::icon_lines::lines(id) {
        return Face::Lines(lines);
    }
    let drawn = match id {
        hp_app::layout::PALETTE_ISOLATE => Some(crate::icons::Icon::Eye),
        _ => action.and_then(crate::icons::action_icon),
    };
    match drawn {
        Some(icon) => Face::Icon(icon),
        None => Face::Glyph(match id {
            "props_2d" => "2D",
            "primitive_stats" => "Σ",
            _ => action.map_or("?", crate::toolbar::button_glyph),
        }),
    }
}

impl Face {
    /// `scale` is 1 for the 20 point box of the drawn icons; the pictures of Hammer keep their own size.
    pub fn paint(self, painter: &egui::Painter, center: Pos2, color: Color32, enabled: bool, scale: f32) {
        match self {
            Face::Original(icon) => icon.paint(painter, center, enabled),
            Face::Texture(thumb) => thumb.paint(painter, Rect::from_center_size(center, Vec2::splat(ICON)), enabled),
            Face::Lines(lines) => crate::icons::paint_lines(painter, center, color, lines, 0.95 * scale),
            Face::Icon(icon) => crate::icons::paint(painter, center, color, icon, 0.95 * scale),
            Face::Glyph(glyph) => {
                painter.text(
                    center,
                    egui::Align2::CENTER_CENTER,
                    glyph,
                    egui::FontId::proportional(16.0 * scale),
                    color,
                );
            }
        }
    }
}

/// On which side of the button the hover box opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Right,
    Below,
}

#[derive(Clone, Copy, Debug)]
struct Hover {
    button: egui::Id,
    since: f64,
    frame: u64,
    /// When a box was last on the screen.
    shown: f64,
    /// Clicked: the box stays away until the mouse leaves.
    done: bool,
}

fn help_id() -> egui::Id {
    egui::Id::unique("hp_icon_help")
}

/// Whether the hover box of this button is due now. Call it once per frame while the mouse is over the button.
fn due(ctx: &egui::Context, button: egui::Id, busy: bool) -> bool {
    let (now, frame) = (ctx.input(|i| i.time), ctx.cumulative_frame_nr());
    let old: Option<Hover> = ctx.data(|d| d.get_temp(help_id()));
    let shown = old.map_or(f64::NEG_INFINITY, |h| h.shown);
    let mut h = old.filter(|h| h.button == button && frame.saturating_sub(h.frame) <= 1).unwrap_or(Hover {
        button,
        since: now,
        frame,
        shown,
        done: false,
    });
    h.frame = frame;
    h.done |= busy;
    let wait = HELP_DELAY - (now - h.since);
    let open = !h.done && (wait <= 0.0 || now - h.shown <= HELP_WARM);
    if open {
        h.shown = now;
        // Once open it stays: standing still must not close it after the warm time.
        h.since = h.since.min(now - HELP_DELAY);
    } else if !h.done {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait.max(0.01)));
    }
    ctx.data_mut(|d| d.insert_temp(help_id(), h));
    open
}

/// The hover box of a button: name, shortcut, what it does, how to use it, where it comes from. `note` says why
/// a grey button does nothing. Returns false when this button keeps its plain tooltip.
pub fn help(
    r: &egui::Response,
    state: &AppState,
    id: &str,
    action: Option<Action>,
    label: &str,
    note: Option<&str>,
    side: Side,
) -> bool {
    let Some(text) = icon_names::text(id).filter(|_| state.settings.layout.hover_help) else { return false };
    let ctx = &r.ctx;
    if !r.contains_pointer() {
        return true;
    }
    let busy = ctx.input(|i| i.pointer.any_down()) || egui::Popup::is_any_open(ctx);
    if !due(ctx, r.id, busy) {
        return true;
    }
    let at = match side {
        Side::Right => pos2(r.rect.right() + 10.0, r.rect.top() - 4.0),
        Side::Below => pos2(r.rect.left(), r.rect.bottom() + 8.0),
    };
    let shortcut = action.and_then(|a| state.keys.shortcut(a)).map(|s| hp_app::actions::shortcut_label(&s));
    egui::Area::new(help_id())
        .kind(egui::UiKind::Tooltip)
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fade_in(false)
        .constrain(true)
        .fixed_pos(at)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(Color32::from_rgb(0x2A, 0x2E, 0x34))
                .stroke(egui::Stroke::new(1.0, Color32::from_rgb(0x5A, 0x63, 0x6C)))
                .corner_radius(7.0)
                .inner_margin(egui::Margin::symmetric(13, 11))
                .shadow(ui.visuals().popup_shadow)
                .show(ui, |ui| help_text(ui, state, text, label, shortcut.as_deref(), note));
        });
    true
}

fn help_text(
    ui: &mut Ui,
    state: &AppState,
    text: &icon_names::IconText,
    label: &str,
    shortcut: Option<&str>,
    note: Option<&str>,
) {
    ui.set_width(HELP_WIDTH);
    ui.spacing_mut().item_spacing.y = 5.0;
    let line = |text: String, size: f32, color: Color32| {
        egui::Label::new(RichText::new(text).size(size).color(color)).wrap().selectable(false)
    };
    ui.horizontal(|ui| {
        let title = RichText::new(label.trim_end_matches('.')).size(15.0).strong().color(Color32::WHITE);
        let key_room = if shortcut.is_some() { 100.0 } else { 0.0 };
        ui.allocate_ui(vec2(HELP_WIDTH - key_room, 20.0), |ui| {
            ui.add(egui::Label::new(title).wrap().selectable(false));
        });
        if let Some(key) = shortcut {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                egui::Frame::new()
                    .fill(Color32::from_rgb(0x14, 0x17, 0x1A))
                    .stroke(egui::Stroke::new(1.0, Color32::from_rgb(0x4A, 0x52, 0x5B)))
                    .corner_radius(4.0)
                    .inner_margin(egui::Margin::symmetric(7, 1))
                    .show(ui, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        ui.add(line(key.to_owned(), 12.0, Color32::from_rgb(0xCF, 0xD6, 0xDC)));
                    });
            });
        }
    });
    ui.add(line(t!(text.what).to_owned(), 13.5, Color32::from_rgb(0xDF, 0xE5, 0xE9)));
    let grey = Color32::from_rgb(0xAE, 0xB9, 0xC1);
    if let Some(how) = text.how {
        ui.add(line(icon_names::fill_shortcuts(t!(how), state), 13.0, grey));
    }
    if let Some(note) = note {
        ui.add(line(note.to_owned(), 13.0, grey));
    }
    if let Some(key) = text.origin.line_key() {
        ui.add(line(t!(key).to_owned(), 12.0, Origin::color(text.origin, true)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &egui::Context, time: f64, pointer: Pos2, state: &AppState) -> Vec<String> {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0))),
            time: Some(time),
            events: vec![egui::Event::PointerMoved(pointer)],
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            for (id, action) in [("tool_clip", Action::ToolClip), ("tool_sprinkle", Action::ToolSprinkle)] {
                let spec =
                    Spec { id, label: id, size: vec2(50.0, 40.0), on: false, enabled: true, tint: Tint::Neutral };
                let r = show(ui, state, &spec, |_, _, _| {});
                assert_eq!(help(&r, state, id, Some(action), id, None, Side::Right), state.settings.layout.hover_help);
            }
        });
        out.textures_delta.clear();
        out.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.job.text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_box_waits_then_follows_at_once() {
        let _lang = hp_app::testing::lang_lock();
        crate::register_translations();
        let mut state = hp_app::testing::test_state();
        let ctx = egui::Context::default();
        let origin = 8.0;
        let (clip, sprinkle, away) = (pos2(origin + 20.0, 28.0), pos2(origin + 20.0, 68.0), pos2(400.0, 300.0));
        let what = |id: &str| t!(icon_names::text(id).expect("listed").what).to_owned();
        let has = |texts: &[String], id: &str| texts.contains(&what(id));
        for t in [0.0, 0.1, 0.5] {
            assert!(!has(&frame(&ctx, t, clip, &state), "tool_clip"), "too early at {t}");
        }
        frame(&ctx, 0.75, clip, &state);
        let open = frame(&ctx, 0.8, clip, &state);
        assert!(has(&open, "tool_clip"), "{open:?}");
        assert!(open.contains(&"Shift+X".to_owned()), "the bound shortcut: {open:?}");
        assert!(!open.contains(&t!("shell.icon.from_hammerpp").to_owned()));
        assert!(has(&frame(&ctx, 5.0, clip, &state), "tool_clip"), "it stays while the mouse rests");
        frame(&ctx, 5.05, sprinkle, &state);
        let next = frame(&ctx, 5.1, sprinkle, &state);
        assert!(has(&next, "tool_sprinkle") && !has(&next, "tool_clip"), "at once on the next icon: {next:?}");
        assert!(next.contains(&t!("shell.icon.from_hammerpp").to_owned()));
        assert!(!has(&frame(&ctx, 5.2, away, &state), "tool_sprinkle"));
        frame(&ctx, 7.0, away, &state);
        assert!(!has(&frame(&ctx, 7.1, clip, &state), "tool_clip"), "it waits again after a pause");
        state.settings.layout.hover_help = false;
        frame(&ctx, 8.0, clip, &state);
        assert!(!has(&frame(&ctx, 9.0, clip, &state), "tool_clip"), "switched off");
    }
}
