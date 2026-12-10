//! Interactive edge loop (loop cut) tool: hover an edge to preview its ring and the cut
//! planes, slide the loop along the edge with the mouse, change the count with the wheel,
//! click to insert (one undo step through `Document::insert_edge_loops_at`).

use std::cell::RefCell;

use egui::{Align2, CursorIcon, Key, Pos2, Ui, Vec2};
use glam::DVec3;
use hp_app::actions::key_label;
use hp_app::state::AppState;
use hp_app::tool::ToolOption;
use hp_app::{Severity, Tool, ToolFlow, ToolId, ViewInfo, ViewInput, t, tf};
use hp_editor::{EdgeRef, Id, MAX_EDGE_LOOP_CUTS};
use hp_render::Overlay;

use crate::bevel::{EDGE_TOLERANCE, edge_at};
use crate::common::{
    COLOR_FRONT, COLOR_PENDING, Mouse, Ov, Snap, consume_plain_key, fresh, on_off, option_flag, paint_label,
    plane_solid_polygon, rgba,
};

#[derive(Clone, Copy, Debug)]
struct Hover {
    view: ViewInfo,
    pos: Pos2,
    edge: EdgeRef,
    t: f64,
    frame: u64,
}

#[derive(Debug, Default)]
struct Preview {
    key: Option<[u64; 7]>,
    ring: Vec<[DVec3; 2]>,
    polys: Vec<Vec<DVec3>>,
    brushes: usize,
    error: Option<String>,
}

pub struct LoopCutTool {
    /// Loops inserted by one click (mouse wheel).
    pub cuts: u32,
    /// Keep the loops evenly spaced (centred) instead of following the mouse.
    pub even: bool,
    hover: Option<Hover>,
    wheel: f32,
    preview: RefCell<Preview>,
}

impl Default for LoopCutTool {
    fn default() -> Self {
        Self::new()
    }
}

/// Screen distance from `pos` to the segment `a`-`b`, and the 0..1 position along it.
fn screen_t(view: &ViewInfo, a: DVec3, b: DVec3, pos: Pos2) -> Option<(f32, f64)> {
    let (sa, sb) = (view.world_to_screen(a)?, view.world_to_screen(b)?);
    let d = sb - sa;
    let len2 = d.length_sq();
    if len2 < 4.0 {
        return None;
    }
    let t = ((pos - sa).dot(d) / len2).clamp(0.0, 1.0);
    Some(((sa + d * t).distance(pos), f64::from(t)))
}

/// The edge under the cursor in a 2D view: edges seen as lines (not end-on), selected
/// brushes first, then the closest.
fn edge_at_2d(state: &AppState, view: &ViewInfo, pos: Pos2) -> Option<EdgeRef> {
    let selected = state.doc.selected_solid_ids();
    let toward = view.kind.toward_viewer();
    let mut best: Option<((u8, i32, f64), EdgeRef)> = None;
    for (id, n) in state.doc.scene().solids() {
        if !n.geom.valid || !state.doc.is_solid_visible(*id) {
            continue;
        }
        let sel = selected.contains(id);
        for [a, b] in n.geom.edges() {
            let Some((px, _)) = screen_t(view, a, b, pos) else { continue };
            if px > EDGE_TOLERANCE {
                continue;
            }
            let depth = ((a + b) * 0.5).dot(toward);
            let score = (u8::from(sel), -(px.round() as i32), depth);
            let better = best.as_ref().is_none_or(|(s, _)| {
                score.0 > s.0 || (score.0 == s.0 && (score.1 > s.1 || (score.1 == s.1 && score.2 > s.2)))
            });
            if better {
                best = Some((score, EdgeRef::new(*id, a, b)));
            }
        }
    }
    best.map(|b| b.1)
}
impl LoopCutTool {
    pub fn new() -> Self {
        Self { cuts: 1, even: false, hover: None, wheel: 0.0, preview: RefCell::new(Preview::default()) }
    }

    pub fn hovered(&self) -> Option<(EdgeRef, f64)> {
        self.hover.map(|h| (h.edge, self.position(h.t)))
    }

    fn position(&self, t: f64) -> f64 {
        if self.even { 0.5 } else { t }
    }

    pub fn step_cuts(&mut self, delta: i32) {
        let n = i64::from(self.cuts) + i64::from(delta);
        self.cuts = n.clamp(1, i64::from(MAX_EDGE_LOOP_CUTS)) as u32;
    }

    /// Hover `pos` in `view`: picks the edge and the loop position (snapped on the grid
    /// along the edge unless Alt is held; Shift centres the loops).
    pub(crate) fn track(&mut self, state: &AppState, view: &ViewInfo, pos: Pos2, mods: egui::Modifiers) {
        let edge = if view.is_2d() { edge_at_2d(state, view, pos) } else { edge_at(state, view, pos, false) };
        let Some(edge) = edge else {
            self.hover = None;
            return;
        };
        let raw = screen_t(view, edge.a, edge.b, pos).map_or(0.5, |s| s.1);
        let len = edge.a.distance(edge.b);
        let snap = Snap::new(state, view, mods);
        let t = if mods.shift {
            0.5
        } else if snap.is_on() && snap.step() > 0.0 && len > snap.step() * 1.5 {
            let step = snap.step() / len;
            ((raw / step).round() * step).clamp(step, 1.0 - step)
        } else {
            (raw * 100.0).round() / 100.0
        };
        let t = t.clamp(0.01, 0.99);
        self.hover = Some(Hover { view: *view, pos, edge, t, frame: state.frame.index });
    }

    pub fn apply(&mut self, state: &mut AppState) -> Option<Vec<Id>> {
        let h = self.hover?;
        let position = self.position(h.t);
        match state.doc.insert_edge_loops_at(&[h.edge], self.cuts, position) {
            Ok(ids) => {
                state.log(Severity::Info, tf!("loopcut.done", self.cuts, ids.len()));
                self.hover = None;
                Some(ids)
            }
            Err(e) => {
                state.notify(Severity::Warning, tf!("loopcut.failed", e.to_string()));
                None
            }
        }
    }

    fn refresh_preview(&self, state: &AppState) {
        let Ok(mut pv) = self.preview.try_borrow_mut() else { return };
        let Some(h) = self.hover.filter(|h| fresh(state, h.frame)) else {
            if pv.key.is_some() {
                *pv = Preview::default();
            }
            return;
        };
        let position = self.position(h.t);
        let e = h.edge;
        let key = [
            state.doc.revision(),
            u64::from(e.solid),
            e.a.x.to_bits() ^ e.a.y.to_bits().rotate_left(21) ^ e.a.z.to_bits().rotate_left(42),
            e.b.x.to_bits() ^ e.b.y.to_bits().rotate_left(21) ^ e.b.z.to_bits().rotate_left(42),
            u64::from(self.cuts),
            position.to_bits(),
            state.doc.selected_solid_ids().len() as u64,
        ];
        if pv.key == Some(key) {
            return;
        }
        *pv = Preview { key: Some(key), ..Preview::default() };
        match state.doc.edge_loop_rings(&[e]) {
            Ok(rings) => pv.ring = rings.iter().flat_map(|(_, r)| r.iter().map(|(a, b)| [*a, *b])).collect(),
            Err(err) => pv.error = Some(err.to_string()),
        }
        match state.doc.edge_loop_planes(&[e], self.cuts, position) {
            Ok(list) => {
                for (id, planes) in &list {
                    let Some(n) = state.doc.scene().solid(*id) else { continue };
                    let mut cut = false;
                    for p in planes {
                        let poly = plane_solid_polygon(p, &n.geom);
                        if poly.len() >= 3 {
                            cut = true;
                            pv.polys.push(poly);
                        }
                    }
                    pv.brushes += usize::from(cut);
                }
            }
            Err(err) => pv.error = Some(err.to_string()),
        }
    }

    /// Brushes the hovered loop would cut and the cut outlines drawn (tests, labels).
    pub fn preview_counts(&self, state: &AppState) -> (usize, usize) {
        self.refresh_preview(state);
        self.preview.try_borrow().map(|p| (p.brushes, p.polys.len())).unwrap_or((0, 0))
    }

    fn label(&self) -> Option<String> {
        let h = self.hover?;
        let pct = (self.position(h.t) * 100.0).round();
        Some(tf!("loopcut.label", self.cuts, pct))
    }

    pub(crate) fn handle_mouse(&mut self, state: &mut AppState, view: &ViewInfo, m: &Mouse) -> ToolFlow {
        let Some(pos) = m.pos else { return ToolFlow::Ignored };
        if !m.any_button() || m.clicked {
            self.track(state, view, pos, m.modifiers);
        }
        if m.clicked {
            if self.hover.is_some() {
                self.apply(state);
            }
            return ToolFlow::Handled;
        }
        ToolFlow::Ignored
    }
}
impl Tool for LoopCutTool {
    fn id(&self) -> ToolId {
        ToolId::LoopCut
    }

    fn deactivate(&mut self, _state: &mut AppState) {
        self.hover = None;
    }

    fn view_input(&mut self, state: &mut AppState, input: &ViewInput<'_>) -> ToolFlow {
        if input.navigating {
            return ToolFlow::Ignored;
        }
        let m = Mouse::from_input(input);
        self.handle_mouse(state, input.view, &m)
    }

    fn wheel(&mut self, state: &mut AppState, _view: &ViewInfo, notches: f32, mods: egui::Modifiers) -> ToolFlow {
        let over_edge = self.hover.is_some_and(|h| fresh(state, h.frame));
        if !over_edge || !notches.is_finite() || mods.ctrl || mods.command {
            return ToolFlow::Ignored;
        }
        self.wheel += notches;
        while self.wheel >= 1.0 {
            self.wheel -= 1.0;
            self.step_cuts(1);
        }
        while self.wheel <= -1.0 {
            self.wheel += 1.0;
            self.step_cuts(-1);
        }
        ToolFlow::Handled
    }

    fn key_input(&mut self, state: &mut AppState, ctx: &egui::Context) -> bool {
        if ctx.memory(|m| m.focused()).is_some() {
            return false;
        }
        let over_edge = self.hover.is_some_and(|h| fresh(state, h.frame));
        if over_edge && consume_plain_key(ctx, Key::Enter) {
            self.apply(state);
            return true;
        }
        false
    }

    fn overlay(&self, state: &AppState, view: &ViewInfo, out: &mut Overlay) {
        self.refresh_preview(state);
        let Some(h) = self.hover.filter(|h| fresh(state, h.frame)) else { return };
        let Ok(pv) = self.preview.try_borrow() else { return };
        let mut ov = Ov::new(out, view);
        let pending = rgba(COLOR_PENDING, 1.0);
        for e in &pv.ring {
            ov.xray_line(e[0], e[1], pending);
        }
        ov.point(h.edge.a.lerp(h.edge.b, self.position(h.t)), pending, 8.0);
        let line = rgba(COLOR_FRONT, 1.0);
        for poly in &pv.polys {
            ov.polygon_outline(poly, line, true);
            if !view.is_2d() {
                ov.polygon_fill(poly, rgba(COLOR_FRONT, 0.18));
            }
        }
    }

    fn paint(&self, state: &AppState, view: &ViewInfo, painter: &egui::Painter) {
        let Some(h) = self.hover.filter(|h| fresh(state, h.frame) && h.view.index == view.index) else { return };
        let painter = painter.with_clip_rect(view.rect.intersect(painter.clip_rect()));
        let Some(text) = self.label() else { return };
        let error = self.preview.try_borrow().ok().and_then(|p| p.error.clone());
        let (text, color) = match error {
            Some(e) => (e, hp_app::theme::VIEW_ERROR),
            None => (text, COLOR_PENDING),
        };
        paint_label(&painter, h.pos + Vec2::new(14.0, -14.0), Align2::LEFT_BOTTOM, &text, color);
    }

    fn options_ui(&mut self, ui: &mut Ui, state: &mut AppState) {
        ui.horizontal_wrapped(|ui| {
            ui.label(t!("loopcut.cuts")).on_hover_text(t!("loopcut.cuts_tip"));
            let mut cuts = self.cuts;
            if ui.add(egui::DragValue::new(&mut cuts).speed(0.1).range(1..=MAX_EDGE_LOOP_CUTS)).changed() {
                self.cuts = cuts.clamp(1, MAX_EDGE_LOOP_CUTS);
            }
            ui.checkbox(&mut self.even, t!("loopcut.even")).on_hover_text(t!("loopcut.even_tip"));
            ui.separator();
            if self.hover.is_some_and(|h| fresh(state, h.frame)) {
                let (brushes, _) = self.preview_counts(state);
                ui.label(tf!("loopcut.brushes", brushes));
            } else {
                ui.label(t!("loopcut.hover_edge"));
            }
        });
    }

    fn cursor(&self, state: &AppState, _view: &ViewInfo, _pos: Pos2) -> Option<CursorIcon> {
        if self.hover.is_some_and(|h| fresh(state, h.frame)) {
            return Some(CursorIcon::PointingHand);
        }
        Some(CursorIcon::Crosshair)
    }

    fn status_hint(&self, _state: &AppState) -> Option<String> {
        Some(tf!("loopcut.hint", key_label(Key::Enter)))
    }

    fn cancel(&mut self, _state: &mut AppState) -> bool {
        self.hover.take().is_some()
    }

    fn set_option(&mut self, _state: &mut AppState, key: &str, value: &str) -> bool {
        match key {
            "cuts" => value
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|v| (1..=MAX_EDGE_LOOP_CUTS).contains(v))
                .map(|v| self.cuts = v)
                .is_some(),
            "even" => option_flag(value).map(|v| self.even = v).is_some(),
            _ => false,
        }
    }

    fn option_values(&self) -> Vec<ToolOption> {
        vec![
            ToolOption::new("cuts", self.cuts.to_string(), "loops inserted by one click (1 to 32, mouse wheel)"),
            ToolOption::new("even", on_off(self.even), "on: loops evenly spaced along the ring; off: centred on the mouse"),
        ]
    }
}