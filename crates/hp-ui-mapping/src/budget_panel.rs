//! CSEET: the Budget panel (View > Budget). Every engine limit of the active limit profile with a live bar,
//! value / maximum, percent (green, yellow from 80%, red over 100%, like the status bar gauge), the last
//! compile's exact count, the change since the map was opened and a sparkline. Rows can be sorted by percent,
//! filtered ("only above X%") and pinned; clicking a row lists its biggest users, clicking one selects it.
//! Below: the in-game performance budget of the 3D camera and the heatmap's worst spots.

use egui::{Color32, RichText, Sense, Stroke, Ui, vec2};
use hp_app::budget::{self, BudgetRow};
use hp_app::{AppState, Severity, t, tf, theme};
use hp_editor::ObjRef;
use hp_editor::limits::LIMIT_WARNING;
use hp_editor::limits::view_cost::{Level, Metric, ViewCost};

fn severity_of(f: f64) -> Severity {
    if f > 1.0 {
        Severity::Error
    } else if f >= LIMIT_WARNING {
        Severity::Warning
    } else {
        Severity::Success
    }
}

pub fn level_color(level: Level) -> Color32 {
    match level {
        Level::Ok => theme::bar_fill(Severity::Success),
        Level::Warn => theme::bar_fill(Severity::Warning),
        Level::Over => theme::bar_fill(Severity::Error),
    }
}

fn amount(limit: hp_editor::limits::Limit, n: u64) -> String {
    if limit.is_bytes() { format!("{:.1} MB", n as f64 / 1_048_576.0) } else { n.to_string() }
}

pub fn metric_name(m: Metric) -> &'static str {
    match m {
        Metric::WorldTris => t!("budget.m.world_tris"),
        Metric::StaticProps => t!("budget.m.static_props"),
        Metric::PropTris => t!("budget.m.prop_tris"),
        Metric::DynamicProps => t!("budget.m.dynamic_props"),
        Metric::DrawCalls => t!("budget.m.draw_calls"),
        Metric::TextureMb => t!("budget.m.texture_mb"),
        Metric::Lights => t!("budget.m.lights"),
        Metric::Particles => t!("budget.m.particles"),
    }
}

pub fn metric_value(m: Metric, c: &ViewCost) -> String {
    let v = c.value(m);
    if m == Metric::TextureMb { format!("{v:.0} MB") } else { format!("{v:.0}") }
}

fn sparkline(ui: &mut Ui, history: &[u64], max: u64, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(48.0, 14.0), Sense::hover());
    if history.len() < 2 || max == 0 {
        return;
    }
    let lo = *history.iter().min().unwrap_or(&0);
    let hi = (*history.iter().max().unwrap_or(&1)).max(lo + 1);
    let n = history.len() - 1;
    let pts: Vec<egui::Pos2> = history
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let x = rect.left() + rect.width() * i as f32 / n as f32;
            let y = rect.bottom() - rect.height() * (*v - lo) as f32 / (hi - lo) as f32;
            egui::pos2(x, y)
        })
        .collect();
    ui.painter().add(egui::Shape::line(pts, Stroke::new(1.2, color)));
}

fn row_ui(ui: &mut Ui, state: &mut AppState, r: &BudgetRow) {
    let sev = severity_of(r.fraction);
    let fill = theme::bar_fill(sev);
    let open = state.runtime.budget.expanded.contains(&r.limit);
    let mut toggle = false;
    ui.horizontal(|ui| {
        let pin = if r.pinned { "\u{1f4cc}" } else { "\u{25cb}" };
        if ui.add(egui::Button::new(pin).frame(false)).on_hover_text(t!("budget.pin_tip")).clicked() {
            state.settings.budget.set_pinned(r.limit.id(), !r.pinned);
            state.settings_dirty = true;
        }
        let name = crate::dialogs::limit_name(r.limit.id());
        let arrow = if open { "\u{25be}" } else { "\u{25b8}" };
        let label = ui.add(egui::Label::new(format!("{arrow} {name}")).sense(Sense::click()).truncate());
        if label.clicked() {
            toggle = true;
        }
        let bar = hp_app::widgets::progress_bar(r.fraction.clamp(0.0, 1.0) as f32)
            .text(RichText::new(format!("{:.0}%", r.fraction * 100.0)).small())
            .fill(fill)
            .desired_width(70.0);
        if ui.add(bar).interact(Sense::click()).clicked() {
            toggle = true;
        }
        let used = r.used.or(r.exact).unwrap_or(0);
        ui.label(RichText::new(format!("{} / {}", amount(r.limit, used), amount(r.limit, r.max))).small());
        if let Some(x) = r.exact {
            ui.label(RichText::new(tf!("budget.exact", amount(r.limit, x))).small().weak())
                .on_hover_text(t!("budget.exact_tip"));
        }
        if r.delta != 0 {
            let s = if r.delta > 0 { format!("+{}", r.delta) } else { r.delta.to_string() };
            ui.label(RichText::new(s).small().color(if r.delta > 0 { theme::warning() } else { theme::success() }))
                .on_hover_text(t!("budget.delta_tip"));
        }
        sparkline(ui, &r.history, r.max, fill);
    });
    if toggle {
        let e = &mut state.runtime.budget.expanded;
        if !e.remove(&r.limit) {
            e.insert(r.limit);
        }
    }
    if open {
        ui.indent(("budget_top", r.limit.id()), |ui| {
            if r.top.is_empty() {
                ui.label(RichText::new(t!("budget.no_top")).small().weak());
            }
            for (obj, n) in &r.top {
                let text = match obj {
                    ObjRef::Solid(id) => tf!("budget.solid", id, amount(r.limit, *n)),
                    ObjRef::Entity(id) => tf!("budget.entity", id, amount(r.limit, *n)),
                };
                if ui.link(RichText::new(text).small()).clicked() {
                    budget::select(state, &[*obj]);
                    crate::util::request_center(state);
                }
            }
        });
    }
}

fn perf_ui(ui: &mut Ui, state: &mut AppState) {
    ui.heading(t!("budget.perf"));
    let mut overlay = state.settings.budget.perf_overlay;
    if ui.checkbox(&mut overlay, t!("budget.overlay")).on_hover_text(t!("budget.overlay_tip")).changed() {
        state.settings.budget.perf_overlay = overlay;
        state.settings_dirty = true;
    }
    let th = state.settings.budget.thresholds();
    let b = &state.runtime.budget;
    match (&b.scene, &b.view) {
        (None, _) => {
            ui.label(RichText::new(t!("budget.building")).weak());
        }
        (Some(scene), Some((_, c))) => {
            let src = if c.source == hp_editor::limits::view_cost::VisSource::Pvs { t!("budget.src_pvs") } else { t!("budget.src_frustum") };
            ui.label(RichText::new(tf!("budget.view_from", src)).small().weak());
            egui::Grid::new("hp_budget_perf").num_columns(3).striped(true).show(ui, |ui| {
                for m in Metric::ALL {
                    let v = c.value(m);
                    let [w, x] = th.get(m);
                    ui.label(metric_name(m));
                    ui.label(RichText::new(metric_value(m, c)).color(level_color(th.level(m, v))).strong());
                    ui.label(RichText::new(format!("{w:.0} / {x:.0}")).small().weak());
                    ui.end_row();
                }
            });
            if c.unknown_models > 0 || scene.unknown_models() > 0 {
                ui.label(RichText::new(tf!("budget.unknown_models", scene.unknown_models())).small().color(theme::warning()));
            }
        }
        (Some(_), None) => {
            ui.label(RichText::new(t!("budget.move_camera")).weak());
        }
    }
    ui.separator();
    ui.horizontal(|ui| {
        let running = state.runtime.budget.heat_running();
        if ui.add_enabled(!running, egui::Button::new(t!("budget.heat_run"))).on_hover_text(t!("budget.heat_tip")).clicked() {
            state.runtime.budget.heat_request = true;
        }
        if running {
            ui.spinner();
        }
        let mut show = state.settings.budget.heat_view;
        if ui.checkbox(&mut show, t!("budget.heat_show")).changed() {
            state.settings.budget.heat_view = show;
            state.settings_dirty = true;
        }
    });
    let Some(h) = state.runtime.budget.heatmap.clone() else { return };
    ui.label(RichText::new(tf!("budget.heat_info", h.cells.len(), format!("{:.0}", h.cell))).small().weak());
    for c in h.worst(8) {
        let text = tf!(
            "budget.heat_spot",
            format!("{:.0}", c.score * 100.0),
            metric_name(c.worst),
            format!("{:.0} {:.0} {:.0}", c.eye.x, c.eye.y, c.eye.z)
        );
        let color = if c.score >= 1.0 { theme::error() } else if c.score >= 0.5 { theme::warning() } else { theme::success() };
        if ui.link(RichText::new(text).small().color(color)).on_hover_text(t!("budget.heat_jump")).clicked() {
            budget::jump_to(state, c.eye, c.yaw);
        }
    }
}

/// The panel's body (in the dock or floating).
pub fn panel_ui(ui: &mut Ui, state: &mut AppState) {
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let h = &state.runtime.health;
        let mut open_limits = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(tf!("budget.profile", h.profile.id())).small().weak());
            if h.checking {
                ui.spinner();
            }
            // The same limits as a list, with the compiled counts: Map information > Limits.
            open_limits =
                ui.small_button(t!("links.open_limits")).on_hover_text(t!("links.open_limits_tip")).clicked();
        });
        if open_limits {
            hp_app::links::open_limits(state);
        }
        ui.horizontal(|ui| {
            let mut sort = state.settings.budget.sort_by_percent;
            if ui.checkbox(&mut sort, t!("budget.sort")).changed() {
                state.settings.budget.sort_by_percent = sort;
                state.settings_dirty = true;
            }
            ui.label(t!("budget.only_above"));
            let mut min = state.settings.budget.min_percent;
            if ui.add(egui::DragValue::new(&mut min).range(0.0..=150.0).suffix("%").speed(1.0)).changed() {
                state.settings.budget.min_percent = min;
                state.settings_dirty = true;
            }
        });
        if state.runtime.health.checks.is_none() {
            ui.label(RichText::new(t!("budget.waiting")).weak());
        }
        for r in budget::rows(state, false) {
            row_ui(ui, state, &r);
        }
        ui.separator();
        perf_ui(ui, state);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_draws_rows_perf_and_heat() {
        let _lang = crate::lang_lock();
        crate::register_translations();
        let mut state = hp_app::testing::test_state();
        hp_app::testing::run_ui(&mut state, panel_ui);
        let start = std::time::Instant::now();
        state.settings.budget.show_panel = true;
        while state.runtime.budget.view.is_none() {
            hp_app::runtime::HealthRuntime::tick(&mut state);
            budget::tick(&mut state);
            assert!(start.elapsed() < std::time::Duration::from_secs(60));
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        state.runtime.budget.expanded.insert(hp_editor::limits::Limit::BrushSides);
        hp_app::testing::run_ui(&mut state, panel_ui);
        assert_eq!(metric_value(Metric::TextureMb, &ViewCost { texture_bytes: 3 << 20, ..ViewCost::default() }), "3 MB");
        assert_eq!(severity_of(0.81), Severity::Warning);
        assert_eq!(severity_of(1.01), Severity::Error);
    }
}
