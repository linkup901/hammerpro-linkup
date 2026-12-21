//! CSEET: the in-game performance budget in the views. In the 3D views (View > Diagnostics > Performance
//! budget overlay): what the engine would draw from the camera, each metric green, yellow or red against the
//! thresholds of the settings. In the 2D top view: the heatmap of the map (Map > Performance heatmap), one
//! square per sample coloured by its worst metric, the worst spots numbered.

use egui::{Align2, Color32, FontId, Pos2, Rect, Stroke, vec2};
use hp_app::view::{ViewInfo, ViewKind};
use hp_app::{AppState, t};
use hp_editor::limits::view_cost::{Level, Metric};

use super::OverlayLayer;
use crate::paint;

pub(crate) fn layers() -> Vec<Box<dyn OverlayLayer>> {
    vec![Box::new(PerfBudgetLayer)]
}

pub struct PerfBudgetLayer;

fn level_color(l: Level) -> Color32 {
    match l {
        Level::Ok => Color32::from_rgb(90, 210, 110),
        Level::Warn => Color32::from_rgb(240, 200, 60),
        Level::Over => Color32::from_rgb(240, 80, 70),
    }
}

/// Heat colour for a share of the red threshold: green at 0, yellow at 0.5, red from 1.
pub fn heat_color(score: f64) -> Color32 {
    let s = score.clamp(0.0, 1.0) as f32;
    let (r, g) = if s < 0.5 { (s * 2.0, 1.0) } else { (1.0, 1.0 - (s - 0.5) * 2.0) };
    Color32::from_rgba_unmultiplied((r * 235.0) as u8, (g * 200.0) as u8, 50, 90)
}

fn metric_key(m: Metric) -> &'static str {
    match m {
        Metric::WorldTris => "budget.m.world_tris",
        Metric::StaticProps => "budget.m.static_props",
        Metric::PropTris => "budget.m.prop_tris",
        Metric::DynamicProps => "budget.m.dynamic_props",
        Metric::DrawCalls => "budget.m.draw_calls",
        Metric::TextureMb => "budget.m.texture_mb",
        Metric::Lights => "budget.m.lights",
        Metric::Particles => "budget.m.particles",
    }
}

impl PerfBudgetLayer {
    fn paint_3d(state: &AppState, view: &ViewInfo, painter: &egui::Painter) {
        let Some((_, cost)) = &state.runtime.budget.view else { return };
        let th = state.settings.budget.thresholds();
        let font = FontId::monospace(11.0);
        let lines: Vec<(String, Color32)> = Metric::ALL
            .into_iter()
            .map(|m| {
                let v = cost.value(m);
                let text = if m == Metric::TextureMb { format!("{v:.0} MB") } else { format!("{v:.0}") };
                (format!("{:<14} {text:>8}", t!(metric_key(m))), level_color(th.level(m, v)))
            })
            .collect();
        let top = view.rect.top() + crate::HEADER_HEIGHT + 10.0;
        let line_h = 13.0;
        let width = 190.0;
        let rect = Rect::from_min_size(Pos2::new(view.rect.left() + 6.0, top), vec2(width, line_h * (lines.len() + 1) as f32 + 6.0));
        painter.rect_filled(rect, 4, paint::PILL_BG);
        let title = if cost.source == hp_editor::limits::view_cost::VisSource::Pvs {
            t!("budget.overlay_title_pvs")
        } else {
            t!("budget.overlay_title")
        };
        painter.text(rect.min + vec2(5.0, 3.0), Align2::LEFT_TOP, title, font.clone(), paint::TEXT_WEAK);
        for (i, (text, color)) in lines.into_iter().enumerate() {
            painter.text(rect.min + vec2(5.0, 3.0 + line_h * (i + 1) as f32), Align2::LEFT_TOP, text, font.clone(), color);
        }
    }

    fn paint_heat(state: &AppState, view: &ViewInfo, painter: &egui::Painter) {
        let Some(h) = &state.runtime.budget.heatmap else { return };
        let half = h.cell * 0.5;
        for c in &h.cells {
            let a = view.screen_of_2d(view.kind.to_2d(c.eye - glam::DVec3::new(half, half, 0.0)));
            let b = view.screen_of_2d(view.kind.to_2d(c.eye + glam::DVec3::new(half, half, 0.0)));
            let r = Rect::from_two_pos(a, b);
            if !r.intersects(view.rect) {
                continue;
            }
            painter.rect_filled(r.shrink(0.5), 0, heat_color(c.score));
        }
        for (i, c) in h.worst(5).into_iter().enumerate() {
            let p = view.screen_of_2d(view.kind.to_2d(c.eye));
            if view.rect.contains(p) {
                painter.circle_stroke(p, 9.0, Stroke::new(2.0, Color32::WHITE));
                painter.text(p, Align2::CENTER_CENTER, (i + 1).to_string(), FontId::proportional(11.0), Color32::WHITE);
            }
        }
    }
}

impl OverlayLayer for PerfBudgetLayer {
    fn name(&self) -> &'static str {
        "perf_budget"
    }

    fn paint(&self, state: &AppState, view: &ViewInfo, painter: &egui::Painter) {
        if view.is_2d() {
            if view.kind == ViewKind::Top && state.settings.budget.heat_view {
                Self::paint_heat(state, view, painter);
            }
        } else if state.settings.budget.perf_overlay {
            Self::paint_3d(state, view, painter);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heat_colours_go_green_to_red() {
        let g = heat_color(0.0);
        let r = heat_color(2.0);
        assert!(g.g() > g.r());
        assert!(r.r() > r.g());
    }
}