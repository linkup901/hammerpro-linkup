//! Knife tool: click points of a polyline on a brush face (snapped to the face's corners,
//! its edges or the grid); each segment becomes a cutting plane perpendicular to the face
//! through the segment. Enter or a double click cuts (one undo step through
//! `Document::knife_cut`); the brush, and optionally every selected brush, is split into
//! convex pieces.

use egui::{Align2, CursorIcon, Key, PointerButton, Pos2, Ui, Vec2};
use glam::DVec3;
use hp_app::actions::key_label;
use hp_app::state::AppState;
use hp_app::tool::ToolOption;
use hp_app::{Severity, Tool, ToolFlow, ToolId, ViewInfo, ViewInput, t, tf};
use hp_editor::{FaceRef, Id, MAX_KNIFE_POINTS, knife_planes, knife_segment_crosses};
use hp_geom::Plane;
use hp_render::Overlay;

use crate::common::{
    COLOR_FRONT, COLOR_GHOST, COLOR_PENDING, Mouse, Ov, Snap, consume_plain_key, fresh, on_off, option_flag,
    paint_label, pick_surface, plane_solid_polygon, rgba,
};

/// Screen distance under which a point snaps to a corner of the face.
const CORNER_SNAP_PX: f32 = 10.0;
/// Screen distance under which a point snaps onto an edge of the face.
const EDGE_SNAP_PX: f32 = 7.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnifeSnap {
    Corner,
    Edge,
    Grid,
    Free,
}

#[derive(Clone, Copy, Debug)]
struct Cursor {
    view: usize,
    pos: Pos2,
    point: DVec3,
    snap: KnifeSnap,
    face: FaceRef,
    plane: Plane,
    frame: u64,
}

#[derive(Default)]
pub struct KnifeTool {
    /// Cut every selected brush too, not only the brush of the face.
    pub all_selected: bool,
    face: Option<(FaceRef, Plane)>,
    points: Vec<DVec3>,
    cursor: Option<Cursor>,
}

fn ray_plane(view: &ViewInfo, pos: Pos2, plane: &Plane) -> Option<DVec3> {
    let (o, d) = view.ray(pos);
    let den = plane.normal.dot(d);
    if !o.is_finite() || !d.is_finite() || den.abs() < 1e-6 {
        return None;
    }
    let t = (plane.dist - plane.normal.dot(o)) / den;
    let p = o + d * t;
    (p.is_finite() && (view.is_2d() || t > 0.0)).then_some(p)
}

fn outline_has_point(outline: &[DVec3], p: DVec3) -> bool {
    (0..outline.len()).any(|i| {
        let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
        let ab = b - a;
        let len2 = ab.length_squared();
        len2 > 1e-9 && {
            let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
            (a + ab * t).distance(p) < 0.01
        }
    })
}
impl KnifeTool {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn points(&self) -> &[DVec3] {
        &self.points
    }

    pub fn face(&self) -> Option<FaceRef> {
        self.face.map(|f| f.0)
    }

    pub fn cursor_point(&self) -> Option<(DVec3, KnifeSnap)> {
        self.cursor.map(|c| (c.point, c.snap))
    }

    /// The point the cursor would add: on the current face (or the face under the cursor
    /// before the first point), snapped to a corner, an edge or the grid (Alt: free).
    fn locate(&self, state: &AppState, view: &ViewInfo, pos: Pos2, mods: egui::Modifiers) -> Option<Cursor> {
        let (face, plane, raw) = match self.face {
            Some((face, plane)) => (face, plane, ray_plane(view, pos, &plane)?),
            None => {
                let hit = pick_surface(state, view, pos)?;
                (FaceRef::new(hit.solid, hit.side_index), hit.face_plane, hit.point)
            }
        };
        let geom = &state.doc.scene().solid(face.solid)?.geom;
        let outline = geom.face_for_side(face.side)?.vertices.clone();
        let near = |p: DVec3| view.world_to_screen(p).map_or(f32::INFINITY, |s| s.distance(pos));
        let mut out = (raw - plane.normal * plane.distance(raw), KnifeSnap::Free);
        if !mods.alt {
            let corner = outline.iter().copied().map(|v| (near(v), v)).min_by(|a, b| a.0.total_cmp(&b.0));
            let edge = (0..outline.len())
                .map(|i| {
                    let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
                    let ab = b - a;
                    let len2 = ab.length_squared();
                    let t = if len2 > 1e-9 { ((out.0 - a).dot(ab) / len2).clamp(0.0, 1.0) } else { 0.0 };
                    let p = a + ab * t;
                    (near(p), p)
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let snap = Snap::new(state, view, mods);
            out = match (corner, edge) {
                (Some((d, v)), _) if d <= CORNER_SNAP_PX => (v, KnifeSnap::Corner),
                (_, Some((d, p))) if d <= EDGE_SNAP_PX => {
                    // On the edge, and on the grid along it when that grid point stays on it.
                    let g = snap.on_plane(p, plane.normal);
                    if snap.is_on() && near(g) <= EDGE_SNAP_PX && outline_has_point(&outline, g) {
                        (g, KnifeSnap::Edge)
                    } else {
                        (p, KnifeSnap::Edge)
                    }
                }
                _ if snap.is_on() => (snap.on_plane(out.0, plane.normal), KnifeSnap::Grid),
                _ => out,
            };
        }
        let point = out.0 - plane.normal * plane.distance(out.0);
        Some(Cursor { view: view.index, pos, point, snap: out.1, face, plane, frame: state.frame.index })
    }

    pub(crate) fn track(&mut self, state: &AppState, view: &ViewInfo, pos: Pos2, mods: egui::Modifiers) {
        self.cursor = self.locate(state, view, pos, mods);
    }

    /// Add the cursor point (the first point also picks the face).
    pub fn add_point(&mut self, state: &mut AppState) -> bool {
        let Some(c) = self.cursor else { return false };
        if self.points.len() >= MAX_KNIFE_POINTS {
            state.notify(Severity::Info, tf!("knife.too_many", MAX_KNIFE_POINTS));
            return false;
        }
        if self.face.is_none() {
            self.face = Some((c.face, c.plane));
        }
        if self.points.last().is_some_and(|l| l.distance(c.point) < 0.01) {
            return false;
        }
        self.points.push(c.point);
        true
    }

    pub fn remove_last(&mut self) -> bool {
        let had = self.points.pop().is_some();
        if self.points.is_empty() {
            self.face = None;
        }
        had
    }

    pub fn clear(&mut self) -> bool {
        let had = !self.points.is_empty();
        self.points.clear();
        self.face = None;
        had
    }

    pub fn apply(&mut self, state: &mut AppState) -> Option<Vec<Id>> {
        let (face, _) = self.face?;
        if self.points.len() < 2 {
            state.notify(Severity::Info, t!("knife.need_two"));
            return None;
        }
        match state.doc.knife_cut(&face, &self.points, self.all_selected) {
            Ok(ids) => {
                state.log(Severity::Info, tf!("knife.done", ids.len()));
                self.clear();
                Some(ids)
            }
            Err(e) => {
                state.notify(Severity::Warning, tf!("knife.failed", e.to_string()));
                None
            }
        }
    }

    fn drop_stale(&mut self, state: &AppState) {
        if let Some((face, _)) = self.face
            && state.doc.scene().solid(face.solid).and_then(|n| n.geom.face_for_side(face.side)).is_none()
        {
            self.clear();
        }
    }

    /// Where the knife would cut: the outline of each segment plane inside each brush it
    /// passes over (the face's brush, plus the selected brushes with "all selected").
    pub fn preview_cuts(&self, state: &AppState) -> Vec<Vec<DVec3>> {
        let Some((face, plane)) = self.face else { return Vec::new() };
        let mut pts = self.points.clone();
        if let Some(c) = self.cursor.filter(|c| fresh(state, c.frame)) {
            pts.push(c.point);
        }
        let mut ids = vec![face.solid];
        if self.all_selected {
            ids.extend(state.doc.selected_solid_ids().into_iter().filter(|i| *i != face.solid));
        }
        let mut out = Vec::new();
        for (cut, a, b) in knife_planes(&plane, &pts) {
            for id in &ids {
                let Some(n) = state.doc.scene().solid(*id) else { continue };
                if n.geom.valid && knife_segment_crosses(&n.geom, plane.normal, a, b) {
                    let poly = plane_solid_polygon(&cut, &n.geom);
                    if poly.len() >= 3 {
                        out.push(poly);
                    }
                }
            }
        }
        out
    }

    pub(crate) fn handle_mouse(&mut self, state: &mut AppState, view: &ViewInfo, m: &Mouse, secondary: bool) -> ToolFlow {
        self.drop_stale(state);
        let Some(pos) = m.pos else { return ToolFlow::Ignored };
        if secondary && !self.points.is_empty() {
            self.remove_last();
            return ToolFlow::Handled;
        }
        self.track(state, view, pos, m.modifiers);
        if m.double_clicked {
            if self.points.len() >= 2 {
                self.apply(state);
            }
            return ToolFlow::Handled;
        }
        if m.clicked {
            self.add_point(state);
            return ToolFlow::Handled;
        }
        ToolFlow::Ignored
    }
}
impl Tool for KnifeTool {
    fn id(&self) -> ToolId {
        ToolId::Knife
    }

    fn deactivate(&mut self, _state: &mut AppState) {
        self.clear();
        self.cursor = None;
    }

    fn view_input(&mut self, state: &mut AppState, input: &ViewInput<'_>) -> ToolFlow {
        if input.navigating {
            return ToolFlow::Ignored;
        }
        let m = Mouse::from_input(input);
        let r = input.response;
        let secondary = r.secondary_clicked()
            || (r.contains_pointer() && r.ctx.input(|i| i.pointer.button_pressed(PointerButton::Secondary)));
        self.handle_mouse(state, input.view, &m, secondary)
    }

    fn key_input(&mut self, state: &mut AppState, ctx: &egui::Context) -> bool {
        self.drop_stale(state);
        if ctx.memory(|m| m.focused()).is_some() || self.points.is_empty() {
            return false;
        }
        if consume_plain_key(ctx, Key::Enter) {
            self.apply(state);
            return true;
        }
        if consume_plain_key(ctx, Key::Backspace) {
            return self.remove_last();
        }
        if consume_plain_key(ctx, Key::Escape) {
            return self.clear();
        }
        false
    }

    fn overlay(&self, state: &AppState, view: &ViewInfo, out: &mut Overlay) {
        let cuts = self.preview_cuts(state);
        let mut ov = Ov::new(out, view);
        let line = rgba(COLOR_PENDING, 1.0);
        if let Some((face, _)) = self.face
            && !view.is_2d()
            && let Some(f) = state.doc.scene().solid(face.solid).and_then(|n| n.geom.face_for_side(face.side))
        {
            ov.polygon_fill(&f.vertices, rgba(COLOR_GHOST, 0.10));
        }
        for w in self.points.windows(2) {
            ov.xray_line(w[0], w[1], line);
        }
        for p in &self.points {
            ov.point(*p, line, 7.0);
        }
        if let Some(c) = self.cursor.filter(|c| fresh(state, c.frame)) {
            if let Some(last) = self.points.last() {
                ov.xray_line(*last, c.point, rgba(COLOR_PENDING, 0.6));
            }
            let color = match c.snap {
                KnifeSnap::Corner | KnifeSnap::Edge => rgba(COLOR_FRONT, 1.0),
                _ => rgba(COLOR_GHOST, 1.0),
            };
            ov.point(c.point, color, 9.0);
        }
        let cut = rgba(COLOR_FRONT, 1.0);
        for poly in &cuts {
            ov.polygon_outline(poly, cut, true);
            if !view.is_2d() {
                ov.polygon_fill(poly, rgba(COLOR_FRONT, 0.15));
            }
        }
    }

    fn paint(&self, state: &AppState, view: &ViewInfo, painter: &egui::Painter) {
        let Some(c) = self.cursor.filter(|c| fresh(state, c.frame) && c.view == view.index) else { return };
        let painter = painter.with_clip_rect(view.rect.intersect(painter.clip_rect()));
        let snap = match c.snap {
            KnifeSnap::Corner => t!("knife.snap_corner"),
            KnifeSnap::Edge => t!("knife.snap_edge"),
            KnifeSnap::Grid => t!("knife.snap_grid"),
            KnifeSnap::Free => t!("knife.snap_free"),
        };
        let text = tf!("knife.label", self.points.len(), snap);
        paint_label(&painter, c.pos + Vec2::new(14.0, -14.0), Align2::LEFT_BOTTOM, &text, COLOR_PENDING);
    }

    fn options_ui(&mut self, ui: &mut Ui, state: &mut AppState) {
        self.drop_stale(state);
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.all_selected, t!("knife.all_selected")).on_hover_text(t!("knife.all_selected_tip"));
            ui.separator();
            ui.label(tf!("knife.points", self.points.len()));
            if ui
                .add_enabled(self.points.len() >= 2, egui::Button::new(t!("knife.cut")))
                .on_hover_text(tf!("knife.cut_tip", key_label(Key::Enter)))
                .clicked()
            {
                self.apply(state);
            }
            if ui.add_enabled(!self.points.is_empty(), egui::Button::new(t!("knife.clear"))).clicked() {
                self.clear();
            }
        });
    }

    fn takes_right_drag(&self, _kind: hp_app::ViewKind, _modifiers: egui::Modifiers) -> bool {
        !self.points.is_empty()
    }

    fn cursor(&self, _state: &AppState, _view: &ViewInfo, _pos: Pos2) -> Option<CursorIcon> {
        Some(CursorIcon::Crosshair)
    }

    fn status_hint(&self, _state: &AppState) -> Option<String> {
        Some(if self.points.is_empty() {
            t!("knife.hint_idle").to_owned()
        } else {
            tf!("knife.hint_drawing", key_label(Key::Enter), key_label(Key::Backspace), key_label(Key::Escape))
        })
    }

    fn cancel(&mut self, _state: &mut AppState) -> bool {
        self.clear()
    }

    fn set_option(&mut self, _state: &mut AppState, key: &str, value: &str) -> bool {
        match key {
            "all_selected" => option_flag(value).map(|v| self.all_selected = v).is_some(),
            _ => false,
        }
    }

    fn option_values(&self) -> Vec<ToolOption> {
        vec![ToolOption::new(
            "all_selected",
            on_off(self.all_selected),
            "on: the knife also cuts every selected brush under the line; off: only the brush of the face",
        )]
    }
}