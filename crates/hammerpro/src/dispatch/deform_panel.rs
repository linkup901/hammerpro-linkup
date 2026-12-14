//! CSEET Deform mode panel (Tools > Props > Deform mode): the deform of the selected prop.
//! Dragging a slider previews live (the vertex shader deforms the sliced model; the document is not
//! touched); releasing it stores the deform in one undo step and restarts the background bake.

use egui::RichText;
use glam::DVec3;
use hp_app::AppState;
use hp_app::runtime::DeformBakeRequest;
use hp_deform::{Axis, DeformParams};
use hp_editor::Id;

use super::deform::{clear_deform, is_baked, model_bounds, original, prop, request_bake, set_deform, status_of, stored};
use crate::app::HammerProApp;

#[derive(Default)]
pub(crate) struct DeformPanel {
    editing: Option<(Id, DeformParams)>,
    bounds: Option<(Id, String, Result<(DVec3, DVec3), String>)>,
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
                        let (lo, hi) = (bounds.0[a.index()] - q.center[a.index()], bounds.1[a.index()] - q.center[a.index()]);
                        p = DeformParams { axis: a, bend_axis: q.bend_axis, lo, hi, ..p };
                    }
                    track(&r);
                }
            });
            ui.end_row();
            ui.label("Bend toward");
            ui.horizontal(|ui| {
                for b in Axis::ALL.into_iter().filter(|b| *b != p.axis) {
                    for neg in [false, true] {
                        let on = p.bend_axis == b && p.bend_negative == neg;
                        let r = ui.selectable_label(on, format!("{}{}", if neg { "-" } else { "+" }, axis_label(b)));
                        if r.clicked() {
                            p.bend_axis = b;
                            p.bend_negative = neg;
                            picked_side = true;
                        }
                    }
                }
            });
            ui.end_row();
            ui.label("Bend");
            track(&ui.add(egui::Slider::new(&mut p.bend, -360.0..=360.0).suffix(" deg")));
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
        if let Some(info) = state.assets.deform_preview_info(id) {
            ui.label(format!(
                "Cuts: {} planes ({} loops reused), {} segments, {:.1} deg each ({})",
                info.planes, info.reused_loops, info.segments, info.effective_tolerance, info.reason
            ));
            ui.label(format!(
                "Triangles: {} -> {} (estimate {}, budget {})",
                info.triangles_before, info.triangles_after, info.estimate, info.budget
            ));
            if info.over_budget {
                ui.colored_label(
                    hp_app::theme::warning(),
                    "Over the triangle budget: the tolerance was raised. Fewer degrees of bend or a bigger budget give smoother results.",
                );
            }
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
