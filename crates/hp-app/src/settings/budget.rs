//! CSEET: the Budget panel and the in-game performance budget (View > Budget, View > Performance budget).

use hp_editor::limits::view_cost::{Metric, Thresholds};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BudgetSettings {
    /// The Budget panel is in the dock (or floating; the dock keeps where it is).
    pub show_panel: bool,
    /// Limit ids pinned to the top of the panel (for example "edicts", "displacements").
    pub pins: Vec<String>,
    /// Only list limits at or above this percent of their maximum (0: every limit). Pinned limits always show.
    pub min_percent: f32,
    /// Sort by percent used (else the engine's order).
    pub sort_by_percent: bool,
    /// The performance budget overlay in the 3D views.
    pub perf_overlay: bool,
    /// Colour the 2D top view by the heatmap.
    pub heat_view: bool,
    /// Heatmap grid cell (units); grown when the map would need too many samples.
    pub heat_cell: f32,
    /// Most heatmap samples.
    pub heat_samples: u32,
    pub world_tris_warn: f64,
    pub world_tris_max: f64,
    pub static_props_warn: f64,
    pub static_props_max: f64,
    pub prop_tris_warn: f64,
    pub prop_tris_max: f64,
    pub dynamic_props_warn: f64,
    pub dynamic_props_max: f64,
    pub draw_calls_warn: f64,
    pub draw_calls_max: f64,
    pub texture_mb_warn: f64,
    pub texture_mb_max: f64,
    pub lights_warn: f64,
    pub lights_max: f64,
    pub particles_warn: f64,
    pub particles_max: f64,
}

impl Default for BudgetSettings {
    fn default() -> Self {
        let mut s = Self {
            show_panel: false,
            pins: Vec::new(),
            min_percent: 0.0,
            sort_by_percent: true,
            perf_overlay: false,
            heat_view: true,
            heat_cell: 512.0,
            heat_samples: 1500,
            world_tris_warn: 0.0,
            world_tris_max: 0.0,
            static_props_warn: 0.0,
            static_props_max: 0.0,
            prop_tris_warn: 0.0,
            prop_tris_max: 0.0,
            dynamic_props_warn: 0.0,
            dynamic_props_max: 0.0,
            draw_calls_warn: 0.0,
            draw_calls_max: 0.0,
            texture_mb_warn: 0.0,
            texture_mb_max: 0.0,
            lights_warn: 0.0,
            lights_max: 0.0,
            particles_warn: 0.0,
            particles_max: 0.0,
        };
        s.set_thresholds(&Thresholds::default());
        s
    }
}

impl BudgetSettings {
    fn slots(&mut self) -> [(&mut f64, &mut f64); 8] {
        [
            (&mut self.world_tris_warn, &mut self.world_tris_max),
            (&mut self.static_props_warn, &mut self.static_props_max),
            (&mut self.prop_tris_warn, &mut self.prop_tris_max),
            (&mut self.dynamic_props_warn, &mut self.dynamic_props_max),
            (&mut self.draw_calls_warn, &mut self.draw_calls_max),
            (&mut self.texture_mb_warn, &mut self.texture_mb_max),
            (&mut self.lights_warn, &mut self.lights_max),
            (&mut self.particles_warn, &mut self.particles_max),
        ]
    }

    pub fn thresholds(&self) -> Thresholds {
        let mut c = self.clone();
        let mut out = Thresholds::default();
        for (i, (w, m)) in c.slots().into_iter().enumerate() {
            let w = if w.is_finite() { w.max(0.0) } else { 0.0 };
            let m = if m.is_finite() { m.max(0.0) } else { 0.0 };
            out.0[i] = [w, m];
        }
        out
    }

    pub fn set_thresholds(&mut self, t: &Thresholds) {
        for (i, (w, m)) in self.slots().into_iter().enumerate() {
            *w = t.0[i][0];
            *m = t.0[i][1];
        }
    }

    /// Change one metric's thresholds (None leaves that value).
    pub fn set_metric(&mut self, metric: Metric, warn: Option<f64>, max: Option<f64>) {
        let i = metric.index();
        let mut slots = self.slots();
        let (w, m) = &mut slots[i];
        if let Some(v) = warn.filter(|v| v.is_finite()) {
            **w = v.max(0.0);
        }
        if let Some(v) = max.filter(|v| v.is_finite()) {
            **m = v.max(0.0);
        }
    }

    pub fn is_pinned(&self, id: &str) -> bool {
        self.pins.iter().any(|p| p.eq_ignore_ascii_case(id))
    }

    pub fn set_pinned(&mut self, id: &str, on: bool) {
        self.pins.retain(|p| !p.eq_ignore_ascii_case(id));
        if on {
            self.pins.push(id.to_owned());
        }
    }

    pub fn min_fraction(&self) -> f64 {
        if self.min_percent.is_finite() { f64::from(self.min_percent.clamp(0.0, 200.0)) / 100.0 } else { 0.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thresholds_round_trip_and_partial_files_load() {
        let mut s = BudgetSettings::default();
        assert_eq!(s.thresholds(), Thresholds::default());
        s.set_metric(Metric::DrawCalls, Some(1000.0), None);
        assert_eq!(s.thresholds().get(Metric::DrawCalls), [1000.0, 3000.0]);
        s.set_metric(Metric::Lights, None, Some(f64::NAN));
        assert_eq!(s.thresholds().get(Metric::Lights), [8.0, 16.0]);
        let p: BudgetSettings = toml::from_str("show_panel = true\npins = [\"edicts\"]").expect("parse");
        assert!(p.show_panel && p.is_pinned("EDICTS"));
        assert_eq!(p.thresholds(), Thresholds::default());
        let mut q = p.clone();
        q.set_pinned("edicts", false);
        q.set_pinned("planes", true);
        assert_eq!(q.pins, vec!["planes".to_owned()]);
        let back: BudgetSettings = toml::from_str(&toml::to_string(&q).expect("w")).expect("r");
        assert_eq!(back, q);
    }
}
