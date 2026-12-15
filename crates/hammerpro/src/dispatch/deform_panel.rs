//! CSEET Deform mode panel (Tools > Props > Deform mode): the deform of the selected prop.
//! Dragging a slider previews live (the vertex shader deforms the sliced model; the document is not
//! touched); releasing it stores the deform in one undo step and restarts the background bake.
//! The budget readout (also in get_deform) shows the projected triangles against the budget, the cut
//! count, the degrees per segment asked and used, and the collision pieces the bake will make.

use egui::RichText;
use glam::DVec3;
use hp_app::runtime::DeformBakeRequest;
use hp_app::{AppState, t, tf};
use hp_deform::{Axis, DeformParams, PreviewInfo};
use hp_editor::Id;
use hp_ui_mapping::propper::deform_bake::{self, DeformSource};

use super::deform::{
    MAX_PIECES, clear_deform, is_baked, model_bounds, original, prop, request_bake, set_deform, status_of, stored,
};
use crate::app::HammerProApp;

/// Budget fill from which the readout turns to the warning colour.
pub(crate) const NEAR_FRACTION: f64 = 0.8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BudgetLevel {
    Ok,
    Near,
    Over,
}

impl BudgetLevel {
    pub(crate) fn name(self) -> &'static str {
        match self {
            BudgetLevel::Ok => "ok",
            BudgetLevel::Near => "near",
            BudgetLevel::Over => "over",
        }
    }

    fn color(self) -> egui::Color32 {
        match self {
            BudgetLevel::Ok => hp_app::theme::success(),
            BudgetLevel::Near => hp_app::theme::warning(),
            BudgetLevel::Over => hp_app::theme::error(),
        }
    }
}

/// What the Deform panel's budget readout shows (and get_deform's "budget").
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BudgetReadout {
    pub projected: usize,
    pub before: usize,
    pub budget: usize,
    pub fraction: f64,
    pub planes: usize,
    pub cross_planes: usize,
    pub segments: usize,
    /// Degrees per segment used, and asked.
    pub effective: f64,
    pub tolerance: f64,
    pub raised: bool,
    /// Collision pieces after the per-segment cut (None: not known yet).
    pub pieces: Option<usize>,
    pub level: BudgetLevel,
    /// Plain English warnings (MCP); the panel shows translated ones.
    pub warnings: Vec<String>,
}

/// The readout of a preview (None without one). `pieces`: collision pieces after the cut.
pub(crate) fn budget_readout(info: Option<&PreviewInfo>, pieces: Option<usize>) -> Option<BudgetReadout> {
    let info = info?;
    let projected = info.estimate.max(info.triangles_after);
    let budget = info.budget.max(1);
    let fraction = projected as f64 / budget as f64;
    let raised = info.over_budget && info.effective_tolerance > info.tolerance + 1e-9;
    let mut warnings = Vec::new();
    let studio = hp_deform::limits::MAX_STUDIO_TRIANGLES;
    let mut level = if fraction >= NEAR_FRACTION { BudgetLevel::Near } else { BudgetLevel::Ok };
    if info.over_budget || projected > budget {
        level = BudgetLevel::Over;
        warnings.push(format!(
            "over the triangle budget ({budget}): the tolerance was raised from {:.1} to {:.1} degrees per segment",
            info.tolerance, info.effective_tolerance
        ));
    } else if level == BudgetLevel::Near {
        warnings.push(format!("{:.0} % of the triangle budget ({budget})", fraction * 100.0));
    }
    if projected > studio {
        level = BudgetLevel::Over;
        warnings.push(format!("{projected} triangles: studiomdl takes at most {studio}"));
    }
    if let Some(n) = pieces
        && n > MAX_PIECES
    {
        if level == BudgetLevel::Ok {
            level = BudgetLevel::Near;
        }
        warnings.push(format!(
            "{n} collision pieces: more than {MAX_PIECES} ($maxconvexpieces), neighbouring segments will share hulls"
        ));
    }
    Some(BudgetReadout {
        projected,
        before: info.triangles_before,
        budget,
        fraction,
        planes: info.planes + info.cross_planes,
        cross_planes: info.cross_planes,
        segments: info.segments,
        effective: info.effective_tolerance,
        tolerance: info.tolerance,
        raised,
        pieces,
        level,
        warnings,
    })
}

#[derive(Default)]
pub(crate) struct DeformPanel {
    editing: Option<(Id, DeformParams)>,
    bounds: Option<(Id, String, Result<(DVec3, DVec3), String>)>,
    /// Original model of the selected prop (collision pieces), loaded once per prop and model.
    source: Option<(Id, String, Option<DeformSource>)>,
    /// Collision pieces for a deform (its keyvalue text).
    pieces: Option<(Id, String, usize)>,
}

fn axis_label(a: Axis) -> &'static str {
    match a {
        Axis::X => "X",
        Axis::Y => "Y",
        Axis::Z => "Z",
    }
}

impl DeformPanel {
    pub(crate) fn show(&mut self, app: &mut HammerProApp, ctx: &egui::Context) {
        if !app.state.runtime.lab.deform.panel_open {
            if let Some((id, _)) = self.editing.take() {
                app.state.assets.set_deform_preview(id, None);
            }
            return;
        }
        let mut open = true;
        egui::Window::new("Deform mode")
            .id(egui::Id::unique("cseet_deform_panel"))
            .open(&mut open)
            .default_width(320.0)
            .resizable(false)
            .show(ctx, |ui| self.body(ui, &mut app.state));
        app.state.runtime.lab.deform.panel_open = open;
    }

    fn body(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        let Some(id) = hp_app::actions::selected_prop(state) else {
            ui.label("Select one prop (prop_static, prop_dynamic...) to deform it.");
            return;
        };
        let Ok(e) = prop(state, id) else { return };
        let orig = original(&e);
        if self.bounds.as_ref().is_none_or(|(i, m, _)| *i != id || *m != orig) {
            self.bounds = Some((id, orig.clone(), model_bounds(state, &e)));
        }
        let bounds = match self.bounds.as_ref().map(|b| &b.2) {
            Some(Ok(b)) => *b,
            Some(Err(err)) => {
                ui.colored_label(hp_app::theme::error(), err.as_str());
                return;
            }
            None => return,
        };
        let stored_p = stored(&e);
        let base = stored_p.unwrap_or_else(|| DeformParams::for_bounds(bounds.0, bounds.1));
        let mut p = match self.editing {
            Some((eid, ep)) if eid == id => ep,
            _ => base,
        };
        ui.label(RichText::new(&orig).monospace());
        let baked = is_baked(&e);
        ui.label(match (stored_p.is_some(), baked) {
            (false, _) => "No deform yet.".to_owned(),
            (true, true) => format!("Baked: {}", e.get("model").unwrap_or_default()),
            (true, false) => "Preview on the original model (not baked yet).".to_owned(),
        });
        ui.separator();
        let mut dragging = false;
        let mut commit = false;
        let mut picked_side = false;
        let mut track = |r: &egui::Response| {
            dragging |= r.dragged();
            commit |= r.drag_stopped() || (r.changed() && !r.dragged());
        };
        egui::Grid::new("cseet_deform_grid").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label("Axis");
            ui.horizontal(|ui| {
                for a in Axis::ALL {
                    let r = ui.selectable_value(&mut p.axis, a, axis_label(a));
                    if r.changed() {
                        let mut q = DeformParams::for_bounds(bounds.0, bounds.1);
                        q.axis = a;
                        q.bend_axis = Axis::ALL.into_iter().find(|b| *b != a).unwrap_or(Axis::X);
                        let (lo, hi) = (bounds.0[a.index()] - p.center[a.index()], bounds.1[a.index()] - p.center[a.index()]);
                        p = DeformParams { axis: a, bend_axis: q.bend_axis, lo, hi, ..p };
                        p.twist_pivot = p.middle_pivot(bounds.0, bounds.1);
                        p.center_on_bend_axis(bounds.0, bounds.1);
                    }
                    track(&r);
                }
            });
            ui.end_row();
            ui.label("Bend toward");
            ui.horizontal(|ui| {
                let deform_axis = p.axis;
                for b in Axis::ALL.into_iter().filter(|b| *b != deform_axis) {
                    for neg in [false, true] {
                        let on = p.bend_axis == b && p.bend_negative == neg;
                        let r = ui.selectable_label(on, format!("{}{}", if neg { "-" } else { "+" }, axis_label(b)));
                        if r.clicked() {
                            p.bend_axis = b;
                            p.bend_negative = neg;
                            p.center_on_bend_axis(bounds.0, bounds.1);
                            picked_side = true;
                        }
                    }
                }
            });
            ui.end_row();
            ui.label("Bend");
            track(&ui.add(egui::Slider::new(&mut p.bend, -360.0..=360.0).suffix(" deg")));
            ui.end_row();
            ui.label(t!("create.deform.twist"));
            track(
                &ui.add(egui::Slider::new(&mut p.twist, -720.0..=720.0).suffix(" deg"))
                    .on_hover_text(t!("create.deform.twist_tip")),
            );
            ui.end_row();
            ui.label("");
            let r = ui
                .add_enabled(p.has_twist(), egui::Checkbox::new(&mut p.cross_cuts, t!("create.deform.cross_cuts")))
                .on_hover_text(t!("create.deform.cross_cuts_tip"));
            track(&r);
            ui.end_row();
            let a = p.axis.index();
            let len = (bounds.1[a] - bounds.0[a]).max(1e-6);
            let mut from = (p.center[a] + p.lo - bounds.0[a]) / len;
            let mut to = (p.center[a] + p.hi - bounds.0[a]) / len;
            ui.label("Range from");
            let r1 = ui.add(egui::Slider::new(&mut from, 0.0..=1.0).fixed_decimals(3));
            ui.end_row();
            ui.label("Range to");
            let r2 = ui.add(egui::Slider::new(&mut to, 0.0..=1.0).fixed_decimals(3));
            ui.end_row();
            if r1.changed() || r2.changed() {
                p.set_range_fraction(bounds.0, bounds.1, from, to);
            }
            track(&r1);
            track(&r2);
            ui.label("Taper");
            track(&ui.add(egui::Slider::new(&mut p.taper, -0.99..=3.0)));
            ui.end_row();
            ui.label("Scale X Y Z");
            ui.horizontal(|ui| {
                for i in 0..3 {
                    track(&ui.add(egui::DragValue::new(&mut p.scale[i]).range(0.01..=100.0).speed(0.01)));
                }
            });
            ui.end_row();
            ui.label("Tolerance");
            track(&ui.add(egui::Slider::new(&mut p.tolerance, 0.5..=45.0).suffix(" deg/cut")));
            ui.end_row();
            ui.label("Chord error");
            track(&ui.add(egui::DragValue::new(&mut p.sagitta).range(0.0..=64.0).speed(0.01).suffix(" u")));
            ui.end_row();
        });
        commit |= picked_side;
        if p.has_twist() {
            p.ensure_twist_pivot(bounds.0, bounds.1);
        }
        let p = p.clamped();
        if dragging {
            self.editing = Some((id, p));
            state.runtime.lab.deform.dragging = Some(id);
            state.assets.set_deform_preview(id, Some(p));
        } else if commit && Some(p) != stored_p {
            self.editing = None;
            state.runtime.lab.deform.dragging = None;
            let r = DeformBakeRequest { prop: id, destination: None, swap: true };
            if let Err(err) = set_deform(state, id, p, Some(r)) {
                state.notify(hp_app::Severity::Warning, err);
            }
        } else if commit {
            self.editing = None;
            state.runtime.lab.deform.dragging = None;
            state.assets.set_deform_preview(id, None);
        }
        ui.separator();
        let info = state.assets.deform_preview_info(id);
        let pieces = self.collision_pieces(state, &e, id, info.as_ref().and_then(|i| i.params), dragging);
        if let Some(b) = budget_readout(info.as_ref(), pieces) {
            let info = info.as_ref();
            budget_ui(ui, &b, info.map_or(0, |i| i.reused_loops), info.map_or("", |i| i.reason.as_str()));
        }
        if let Some(s) = status_of(state, id).cloned() {
            if s.running {
                ui.add(hp_app::widgets::progress_bar(s.fraction).text(format!("{} ({:.0} s)", s.stage, s.seconds)));
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            } else {
                ui.label(format!(
                    "Last bake: {} - {} tris -> {}, collision {} ({} -> {} pieces), {:.1} s",
                    s.stage, s.triangles_before, s.triangles_after, s.collision, s.pieces_before, s.pieces_after, s.seconds
                ));
                for w in &s.warnings {
                    ui.colored_label(hp_app::theme::warning(), w);
                }
                if let Some(err) = &s.error {
                    ui.colored_label(hp_app::theme::error(), err);
                }
            }
        }
        ui.horizontal(|ui| {
            if ui.add_enabled(stored_p.is_some() && !baked, egui::Button::new("Bake now")).clicked() {
                request_bake(state, DeformBakeRequest { prop: id, destination: None, swap: true });
            }
            if ui.add_enabled(stored_p.is_some(), egui::Button::new("Clear deform")).clicked()
                && let Err(err) = clear_deform(state, id)
            {
                state.notify(hp_app::Severity::Warning, err);
            }
        });
    }
}

impl DeformPanel {
    /// Collision pieces the bake of `params` will make (cut per segment, before any merge). Read from
    /// the original model once per prop; recomputed when the deform changes, not while dragging.
    fn collision_pieces(
        &mut self,
        state: &AppState,
        e: &hp_vmf::Entity,
        id: Id,
        params: Option<DeformParams>,
        dragging: bool,
    ) -> Option<usize> {
        let orig = original(e);
        if self.source.as_ref().is_none_or(|(i, m, _)| *i != id || *m != orig) {
            let src = state.assets.fs().and_then(|fs| deform_bake::load_source(fs, &orig, e).ok());
            self.source = Some((id, orig, src));
            self.pieces = None;
        }
        let params = params?;
        let key = params.to_kv();
        let last = self.pieces.as_ref().filter(|(i, _, _)| *i == id);
        if let Some((_, k, n)) = last
            && (*k == key || dragging)
        {
            return Some(*n);
        }
        let src = self.source.as_ref()?.2.as_ref()?;
        let pos: Vec<DVec3> = src.mesh.verts.iter().map(|v| v.pos).collect();
        let plan = hp_deform::plan_cuts(&params, &pos, &src.mesh.tris, 0);
        let n = deform_bake::projected_pieces(src, params.axis.unit(), &plan, MAX_PIECES).1;
        self.pieces = Some((id, key, n));
        Some(n)
    }
}

/// The budget readout: a bar of projected triangles against the budget in the level's colour, the
/// cuts, the degrees per segment (and the asked tolerance when it was raised), collision pieces.
fn budget_ui(ui: &mut egui::Ui, b: &BudgetReadout, reused: usize, reason: &str) {
    let color = b.level.color();
    ui.label(RichText::new(t!("create.deform.budget")).strong());
    ui.add(
        egui::ProgressBar::new(b.fraction.clamp(0.0, 1.0) as f32)
            .fill(color)
            .text(tf!("create.deform.triangles", b.before.to_string(), b.projected.to_string(), b.budget.to_string())),
    );
    egui::Grid::new("cseet_deform_budget").num_columns(2).spacing([8.0, 2.0]).show(ui, |ui| {
        ui.label(t!("create.deform.cuts"));
        let cuts = if b.cross_planes > 0 {
            tf!("create.deform.cuts_cross", b.planes.to_string(), b.cross_planes.to_string(), b.segments.to_string())
        } else {
            tf!("create.deform.cuts_value", b.planes.to_string(), b.segments.to_string(), reused.to_string())
        };
        ui.label(cuts).on_hover_text(reason);
        ui.end_row();
        ui.label(t!("create.deform.per_segment"));
        if b.raised {
            ui.colored_label(
                color,
                tf!("create.deform.per_segment_raised", format!("{:.1}", b.effective), format!("{:.1}", b.tolerance)),
            );
        } else {
            ui.label(format!("{:.1}\u{b0}", b.effective));
        }
        ui.end_row();
        ui.label(t!("create.deform.collision"));
        match b.pieces {
            Some(n) if n > MAX_PIECES => {
                ui.colored_label(hp_app::theme::warning(), tf!("create.deform.pieces_over", n.to_string(), MAX_PIECES.to_string()));
            }
            Some(n) => {
                ui.label(tf!("create.deform.pieces", n.to_string(), MAX_PIECES.to_string()));
            }
            None => {
                ui.label(RichText::new("-").weak());
            }
        }
        ui.end_row();
    });
    match b.level {
        BudgetLevel::Over => {
            ui.colored_label(color, t!("create.deform.over_budget"));
        }
        BudgetLevel::Near if b.fraction >= NEAR_FRACTION => {
            ui.colored_label(color, tf!("create.deform.near_budget", format!("{:.0}", b.fraction * 100.0)));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(estimate: usize, over: bool) -> PreviewInfo {
        PreviewInfo {
            triangles_before: 500,
            triangles_after: estimate,
            estimate,
            budget: 10_000,
            over_budget: over,
            planes: 25,
            cross_planes: 11,
            segments: 24,
            effective_tolerance: if over { 12.0 } else { 7.5 },
            tolerance: 7.5,
            ..Default::default()
        }
    }

    #[test]
    fn budget_readout_levels_and_warnings() {
        assert!(budget_readout(None, None).is_none());
        let ok = budget_readout(Some(&info(3000, false)), Some(4)).unwrap();
        assert_eq!((ok.level, ok.planes, ok.raised), (BudgetLevel::Ok, 36, false));
        assert!(ok.warnings.is_empty());
        let near = budget_readout(Some(&info(8500, false)), Some(4)).unwrap();
        assert_eq!(near.level, BudgetLevel::Near);
        let over = budget_readout(Some(&info(9900, true)), None).unwrap();
        assert_eq!(over.level, BudgetLevel::Over);
        assert!(over.raised && over.warnings[0].contains("raised from 7.5 to 12.0"));
        let hulls = budget_readout(Some(&info(3000, false)), Some(MAX_PIECES + 5)).unwrap();
        assert_eq!(hulls.level, BudgetLevel::Near);
        assert!(hulls.warnings[0].contains("collision pieces"));
    }
}