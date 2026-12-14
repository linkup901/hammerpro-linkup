//! CSEET Deform mode handles (the Deform tool): on the one selected prop, every view shows the
//! deform axis as the bent neutral line and three handles: the range start and end (drag along the
//! axis) and the bend (drag across: 0.5 degree per pixel, Shift snaps to 15 degrees). Dragging
//! previews live without touching the document; releasing stores the deform in one undo step and
//! starts the background bake. The math is hp_deform's, the same as the preview shader and the bake.

use egui::{Align2, Color32, CursorIcon, FontId, Pos2, Stroke, Ui, Vec2};
use glam::{DMat3, DVec3};
use hp_app::i18n::TrTable;
use hp_app::runtime::DeformBakeRequest;
use hp_app::state::AppState;
use hp_app::tool::ToolOption;
use hp_app::{Action, Tool, ToolFlow, ToolId, ViewInfo, ViewInput, t, tf};
use hp_deform::DeformParams;
use hp_deform::math::Prepared;
use hp_editor::Id;

use crate::common::Mouse;

pub const DEFORM_TR: TrTable = &[
    (
        "create.deform.hint",
        "Select one prop. Drag the round handles to move the bend range, the square one to bend. Shift: 15 degree steps. The Deform mode panel has every setting.",
        "S\u{e9}lectionnez un prop. Glissez les poign\u{e9}es rondes pour d\u{e9}placer la zone de pliage, la carr\u{e9}e pour plier. Maj : pas de 15 degr\u{e9}s. Le panneau Mode d\u{e9}formation a tous les r\u{e9}glages.",
    ),
    ("create.deform.none", "Select one prop to deform it.", "S\u{e9}lectionnez un prop pour le d\u{e9}former."),
    ("create.deform.state", "Bend {0} degrees, range {1} to {2}", "Pliage {0} degr\u{e9}s, zone {1} \u{e0} {2}"),
    ("create.deform.panel", "Open the Deform mode panel", "Ouvrir le panneau Mode d\u{e9}formation"),
];

const GRAB_PX: f32 = 10.0;
const DEG_PER_PX: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    Lo,
    Hi,
    Bend,
}

#[derive(Clone, Copy, Debug)]
struct Drag {
    id: Id,
    handle: Handle,
    from: Pos2,
    start: DeformParams,
    current: DeformParams,
}

#[derive(Default)]
pub struct DeformTool {
    drag: Option<Drag>,
}

/// Model-to-world transform of a prop.
#[derive(Clone, Copy, Debug)]
pub struct PropFrame {
    origin: DVec3,
    rot: DMat3,
    scale: f64,
}

impl PropFrame {
    pub fn of(e: &hp_vmf::Entity) -> Self {
        let t = hp_editor::unprop::PropTransform::of(e);
        Self { origin: t.origin, rot: t.rotation, scale: t.scale }
    }
    pub fn world(&self, p: DVec3) -> DVec3 {
        self.origin + self.rot * (p * self.scale)
    }
    pub fn local(&self, w: DVec3) -> DVec3 {
        self.rot.transpose() * (w - self.origin) / self.scale.max(1e-9)
    }
    pub fn dir(&self, d: DVec3) -> DVec3 {
        self.rot * d
    }
}

/// The deform the handles act on: the stored one, else the neutral one for the prop's bounds.
pub fn current_params(state: &AppState, e: &hp_vmf::Entity) -> Option<DeformParams> {
    if let Some(p) = hp_app::deform::stored(e) {
        return Some(p);
    }
    let b = state.assets.entity_bounds(e)?;
    let f = PropFrame::of(e);
    let mut lo = DVec3::INFINITY;
    let mut hi = DVec3::NEG_INFINITY;
    for i in 0..8 {
        let c = DVec3::new(
            if i & 1 != 0 { b.max.x } else { b.min.x },
            if i & 2 != 0 { b.max.y } else { b.min.y },
            if i & 4 != 0 { b.max.z } else { b.min.z },
        );
        let l = f.local(c);
        lo = lo.min(l);
        hi = hi.max(l);
    }
    Some(DeformParams::for_bounds(lo, hi))
}

/// Handle positions (world): range start, range end, bend handle; and the bent neutral line.
pub fn handles(p: &DeformParams, f: &PropFrame) -> ([DVec3; 3], Vec<DVec3>) {
    let prep = Prepared::new(p);
    let a = p.axis.unit();
    let len = (p.hi - p.lo).max(1e-6);
    let at = |x: f64| f.world(prep.point(p.center + a * x));
    let line: Vec<DVec3> = (0..=40).map(|i| at(p.lo - 0.15 * len + 1.45 * len * f64::from(i) / 40.0)).collect();
    ([at(p.lo), at(p.hi), at(p.hi + 0.3 * len)], line)
}

fn screen(view: &ViewInfo, w: DVec3) -> Option<Pos2> {
    view.world_to_screen(w)
}

impl DeformTool {
    pub fn new() -> Self {
        Self::default()
    }

    fn target(state: &AppState) -> Option<(Id, hp_vmf::Entity)> {
        let id = hp_app::actions::selected_prop(state)?;
        let e = state.doc.scene().entity(id)?.entity.clone();
        Some((id, e))
    }

    /// Applies a drag of `delta` screen pixels to `start` (pure; tested).
    pub fn dragged(view: &ViewInfo, f: &PropFrame, start: &DeformParams, handle: Handle, delta: Vec2, snap: bool) -> DeformParams {
        let mut p = *start;
        let ([lo, hi, bend], _) = handles(start, f);
        let base = match handle {
            Handle::Lo => lo,
            Handle::Hi => hi,
            Handle::Bend => bend,
        };
        match handle {
            Handle::Lo | Handle::Hi => {
                let dir = f.dir(p.axis.unit()) * f.scale;
                if let (Some(s0), Some(s1)) = (screen(view, base), screen(view, base + dir)) {
                    let s = s1 - s0;
                    if s.length_sq() > 1e-6 {
                        let du = f64::from(delta.dot(s) / s.length_sq());
                        if handle == Handle::Lo {
                            p.lo = (start.lo + du).min(start.hi - 0.01);
                        } else {
                            p.hi = (start.hi + du).max(start.lo + 0.01);
                        }
                    }
                }
            }
            Handle::Bend => {
                let side = p.bend_axis.unit() * if p.bend_negative { -1.0 } else { 1.0 };
                let mut deg = start.bend;
                if let (Some(s0), Some(s1)) = (screen(view, base), screen(view, base + f.dir(side) * 16.0)) {
                    let s = s1 - s0;
                    if s.length_sq() > 1e-6 {
                        deg = start.bend + f64::from(delta.dot(s.normalized())) * DEG_PER_PX;
                    }
                } else {
                    deg = start.bend + f64::from(delta.x) * DEG_PER_PX;
                }
                if snap {
                    deg = (deg / 15.0).round() * 15.0;
                }
                p.bend = deg.clamp(-360.0, 360.0);
            }
        }
        p.clamped()
    }
}

impl Tool for DeformTool {
    fn id(&self) -> ToolId {
        ToolId::Deform
    }

    fn view_input(&mut self, state: &mut AppState, input: &ViewInput<'_>) -> ToolFlow {
        if input.navigating {
            return ToolFlow::Ignored;
        }
        let m = Mouse::from_input(input);
        let Some(pos) = m.pos else { return ToolFlow::Ignored };
        let view = input.view;
        if m.drag_started {
            let Some((id, e)) = Self::target(state) else { return ToolFlow::Ignored };
            let Some(p) = current_params(state, &e) else { return ToolFlow::Ignored };
            let f = PropFrame::of(&e);
            let (pts, _) = handles(&p, &f);
            let origin = m.origin().unwrap_or(pos);
            let hit = [Handle::Lo, Handle::Hi, Handle::Bend]
                .into_iter()
                .zip(pts)
                .filter_map(|(h, w)| screen(view, w).map(|s| (h, s.distance(origin))))
                .filter(|(_, d)| *d <= GRAB_PX)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let Some((handle, _)) = hit else { return ToolFlow::Ignored };
            self.drag = Some(Drag { id, handle, from: origin, start: p, current: p });
            state.runtime.lab.deform.dragging = Some(id);
            return ToolFlow::Handled;
        }
        let Some(mut d) = self.drag else { return ToolFlow::Ignored };
        if m.dragging || m.drag_stopped {
            let Some(e) = state.doc.scene().entity(d.id).map(|n| n.entity.clone()) else {
                self.drag = None;
                return ToolFlow::Handled;
            };
            let f = PropFrame::of(&e);
            d.current = Self::dragged(view, &f, &d.start, d.handle, pos - d.from, m.modifiers.shift);
            if m.drag_stopped {
                self.drag = None;
                state.runtime.lab.deform.dragging = None;
                let r = DeformBakeRequest { prop: d.id, destination: None, swap: true };
                if d.current == d.start {
                    state.assets.set_deform_preview(d.id, None);
                } else if let Err(err) = hp_app::deform::set_deform(state, d.id, d.current, Some(r)) {
                    state.notify(hp_app::Severity::Warning, err);
                }
            } else {
                self.drag = Some(d);
                state.assets.set_deform_preview(d.id, Some(d.current));
            }
            return ToolFlow::Handled;
        }
        ToolFlow::Ignored
    }

    fn cancel(&mut self, state: &mut AppState) -> bool {
        match self.drag.take() {
            Some(d) => {
                state.assets.set_deform_preview(d.id, None);
                state.runtime.lab.deform.dragging = None;
                true
            }
            None => false,
        }
    }

    fn paint(&self, state: &AppState, view: &ViewInfo, painter: &egui::Painter) {
        let Some((id, e)) = Self::target(state) else { return };
        let p = match self.drag {
            Some(d) if d.id == id => d.current,
            _ => match current_params(state, &e) {
                Some(p) => p,
                None => return,
            },
        };
        let f = PropFrame::of(&e);
        let (pts, line) = handles(&p, &f);
        let painter = painter.with_clip_rect(view.rect.intersect(painter.clip_rect()));
        let accent = hp_app::theme::accent();
        let pl: Vec<Pos2> = line.iter().filter_map(|w| screen(view, *w)).collect();
        if pl.len() >= 2 {
            painter.add(egui::Shape::line(pl, Stroke::new(2.0, accent)));
        }
        for (i, w) in pts.iter().enumerate() {
            let Some(s) = screen(view, *w) else { continue };
            let active = self.drag.is_some_and(|d| d.id == id && d.handle as usize == i);
            let fill = if active { Color32::WHITE } else { accent };
            if i == 2 {
                painter.rect_filled(egui::Rect::from_center_size(s, Vec2::splat(11.0)), 1.0, fill);
                let text = format!("{:.0}\u{b0}", p.bend);
                let galley = painter.layout_no_wrap(text, FontId::proportional(12.0), Color32::WHITE);
                let rect = Align2::LEFT_BOTTOM.anchor_size(s + Vec2::new(9.0, -6.0), galley.size()).expand(3.0);
                painter.rect_filled(rect, 3.0, Color32::from_black_alpha(190));
                painter.galley(rect.min + Vec2::splat(3.0), galley, Color32::WHITE);
            } else {
                painter.circle_filled(s, 5.5, fill);
                painter.circle_stroke(s, 5.5, Stroke::new(1.0, Color32::BLACK));
            }
        }
    }

    fn options_ui(&mut self, ui: &mut Ui, state: &mut AppState) {
        ui.label(egui::RichText::new(t!("create.deform.hint")).weak());
        ui.add_space(4.0);
        match Self::target(state).and_then(|(_, e)| current_params(state, &e)) {
            Some(p) => {
                ui.label(tf!("create.deform.state", format!("{:.1}", p.bend), format!("{:.1}", p.lo), format!("{:.1}", p.hi)));
            }
            None => {
                ui.label(egui::RichText::new(t!("create.deform.none")).weak());
            }
        }
        if ui.button(t!("create.deform.panel")).clicked() && !state.runtime.lab.deform.panel_open {
            state.request(Action::DeformMode);
        }
    }

    fn wants_side_panel(&self) -> bool {
        true
    }

    fn cursor(&self, state: &AppState, view: &ViewInfo, pos: Pos2) -> Option<CursorIcon> {
        if self.drag.is_some() {
            return Some(CursorIcon::Grabbing);
        }
        let (_, e) = Self::target(state)?;
        let p = current_params(state, &e)?;
        let (pts, _) = handles(&p, &PropFrame::of(&e));
        pts.iter().filter_map(|w| screen(view, *w)).any(|s| s.distance(pos) <= GRAB_PX).then_some(CursorIcon::Grab)
    }

    fn status_hint(&self, _state: &AppState) -> Option<String> {
        Some(t!("create.deform.hint").to_owned())
    }

    fn option_values(&self) -> Vec<ToolOption> {
        match self.drag {
            Some(d) => vec![
                ToolOption::new("dragging", format!("{:?}", d.handle).to_ascii_lowercase(), "read only"),
                ToolOption::new("bend", format!("{:.2}", d.current.bend), "read only, degrees"),
            ],
            None => vec![ToolOption::new("dragging", "none", "read only: lo, hi, bend or none; use set_deform to change a deform")],
        }
    }

    fn set_option(&mut self, _state: &mut AppState, key: &str, _value: &str) -> bool {
        matches!(key, "dragging" | "bend")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests_support::info_2d;

    #[test]
    fn handles_follow_the_bend_and_drags_change_range_and_angle() {
        let f = PropFrame { origin: DVec3::ZERO, rot: DMat3::IDENTITY, scale: 1.0 };
        let p = DeformParams { axis: hp_deform::Axis::Y, bend_axis: hp_deform::Axis::X, lo: -50.0, hi: 50.0, ..Default::default() };
        let ([lo, hi, bend], line) = handles(&p, &f);
        assert_eq!(lo, DVec3::new(0.0, -50.0, 0.0));
        assert_eq!(hi, DVec3::new(0.0, 50.0, 0.0));
        assert!((bend - DVec3::new(0.0, 80.0, 0.0)).length() < 1e-9);
        assert_eq!(line.len(), 41);
        let bent = DeformParams { bend: 90.0, ..p };
        let ([_, hi2, b2], _) = handles(&bent, &f);
        assert!(hi2.x > 60.0 && b2.x > hi2.x, "the end turns toward +x: {hi2} {b2}");
        let view = info_2d(hp_app::ViewKind::Top, 1.0);
        // Top view, 1 px per unit: dragging the end handle 20 px up (+y) lengthens the range by 20.
        let up = view.screen_of_2d(glam::DVec2::new(0.0, 20.0)) - view.screen_of_2d(glam::DVec2::ZERO);
        let q = DeformTool::dragged(&view, &f, &p, Handle::Hi, up, false);
        assert!((q.hi - 70.0).abs() < 1e-6, "{}", q.hi);
        // Dragging the bend handle 60 px toward +x bends 30 degrees; Shift snaps to 30.
        let right = view.screen_of_2d(glam::DVec2::new(60.0, 0.0)) - view.screen_of_2d(glam::DVec2::ZERO);
        let r = DeformTool::dragged(&view, &f, &p, Handle::Bend, right, false);
        assert!((r.bend - 30.0).abs() < 1e-6, "{}", r.bend);
        let r = DeformTool::dragged(&view, &f, &p, Handle::Bend, right * 0.9, true);
        assert!((r.bend - 30.0).abs() < 1e-6, "{}", r.bend);
    }
}
