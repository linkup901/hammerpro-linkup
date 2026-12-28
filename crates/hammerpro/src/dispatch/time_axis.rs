//! CSEET: the time axis that the Cinematic workspace and the Scene timeline share: seconds to points and back, zoom and
//! pan with the wheel, the ruler and the playhead.

use egui::{Align2, Color32, FontId, Pos2, Rect, Stroke, pos2, vec2};
use hp_app::data_colors as dc;
use hp_cine::timeline::TimelineView;

/// Where the seconds of a [`TimelineView`] are on the screen: right of a column of labels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Axis {
    pub rect: Rect,
    pub labels: f32,
    pub start: f64,
    pub end: f64,
}

impl Axis {
    pub fn new(rect: Rect, labels: f32, view: &TimelineView) -> Axis {
        Axis { rect, labels, start: view.start, end: view.end }
    }

    pub fn left(&self) -> f32 {
        self.rect.left() + self.labels
    }

    fn width(&self) -> f64 {
        f64::from(self.rect.width() - self.labels).max(1.0)
    }

    pub fn x(&self, t: f64) -> f32 {
        self.left() + ((t - self.start) / (self.end - self.start).max(1e-6) * self.width()) as f32
    }

    pub fn t(&self, x: f32) -> f64 {
        self.start + f64::from(x - self.left()) / self.width() * (self.end - self.start)
    }

    /// Ctrl and the wheel zoom around the pointer. The wheel pans; with `vertical` it is left to the lanes, and only
    /// Shift or a sideways wheel pan.
    pub fn zoom_and_pan(&self, ctx: &egui::Context, pointer: Option<Pos2>, view: &mut TimelineView, vertical: bool) {
        let (scroll, zoom, mods) = ctx.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers));
        let span = view.end - view.start;
        if (zoom - 1.0).abs() > 1e-3 || (mods.ctrl && scroll.y.abs() > 0.0) {
            let f = if (zoom - 1.0).abs() > 1e-3 {
                1.0 / f64::from(zoom)
            } else {
                (1.0 - f64::from(scroll.y) * 0.002).clamp(0.5, 2.0)
            };
            let at = pointer.map_or(view.start + span * 0.5, |p| self.t(p.x));
            view.start = at - (at - view.start) * f;
            view.end = at + (view.end - at) * f;
            return;
        }
        let along = if vertical && !mods.shift { scroll.x } else { scroll.x + scroll.y };
        if along.abs() > 0.0 {
            let d = -f64::from(along) / f64::from(self.rect.width()) * span;
            view.start += d;
            view.end += d;
        }
    }

    pub fn ruler(&self, painter: &egui::Painter, ruler: Rect) {
        painter.rect_filled(ruler, 0.0, Color32::from_gray(32));
        let span = self.end - self.start;
        let steps = [0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0];
        // A label needs about 45 points.
        let most = (self.width() / 45.0).clamp(2.0, 14.0);
        let step = steps.into_iter().find(|s| span / s < most).unwrap_or(60.0);
        let digits = if step < 0.5 { 2 } else { 1 };
        let mut at = (self.start / step).ceil() * step;
        while at <= self.end {
            let x = self.x(at);
            let line = [pos2(x, ruler.bottom() - 6.0), pos2(x, ruler.bottom())];
            painter.line_segment(line, Stroke::new(1.0, Color32::GRAY));
            let text = format!("{:.digits$}", if at == 0.0 { 0.0 } else { at });
            painter.text(pos2(x + 2.0, ruler.top() + 1.0), Align2::LEFT_TOP, text, FontId::monospace(10.0), Color32::GRAY);
            at += step;
        }
    }

    pub fn playhead(&self, painter: &egui::Painter, at: f64, top: f32, bottom: f32) {
        let x = self.x(at);
        if x >= self.left() - 1.0 && x <= self.rect.right() {
            painter.line_segment([pos2(x, top), pos2(x, bottom)], Stroke::new(2.0, dc::CINE_CAMERA));
        }
    }
}

pub(crate) fn diamond(p: &egui::Painter, c: Pos2, size: f32, color: Color32, selected: bool) {
    let pts = vec![c + vec2(0.0, -size), c + vec2(size, 0.0), c + vec2(0.0, size), c + vec2(-size, 0.0)];
    let line = if selected { Stroke::new(2.0, Color32::WHITE) } else { Stroke::new(1.0, Color32::BLACK) };
    p.add(egui::Shape::convex_polygon(pts, color, line));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seconds_and_points_agree() {
        let view = TimelineView { start: -0.5, end: 20.0, ..Default::default() };
        let axis = Axis::new(Rect::from_min_size(pos2(10.0, 0.0), vec2(1000.0, 100.0)), 150.0, &view);
        assert_eq!(axis.x(-0.5), 160.0);
        for t in [0.0, 3.3, 20.0] {
            assert!((axis.t(axis.x(t)) - t).abs() < 1e-3);
        }
    }
}
