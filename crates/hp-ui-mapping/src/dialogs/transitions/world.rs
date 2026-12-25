use egui::{RichText, Ui};
use hp_app::world_mode::{self, Scan, World};
use hp_app::{AppState, t, tf, theme};
use hp_editor::{ObjRef, SelectOp};
use std::sync::mpsc::{Receiver, TryRecvError};

#[derive(Default)]
pub(super) struct Panel {
    paths: String,
    recipients: Vec<u64>,
    seam: String,
    pending: Option<Receiver<Result<World, String>>>,
    graph: Option<World>,
    error: Option<String>,
    draft: Option<(u32, String, String)>,
    only_issues: bool,
    focus: Option<String>,
}

impl Panel {
    pub(super) fn invalidate(&mut self) {
        let paths = std::mem::take(&mut self.paths);
        *self = Self { paths, ..Default::default() };
    }

    fn sources(&self) -> Vec<std::path::PathBuf> {
        self.paths.lines().map(str::trim).filter(|s| !s.is_empty()).map(std::path::PathBuf::from).collect()
    }

    pub(super) fn ui(&mut self, ui: &mut Ui, state: &mut AppState) -> bool {
        hp_app::widgets::section(ui, t!("world.title"));
        ui.collapsing("Copy selection across open maps", |ui| {
            let workflow = &state.runtime.workflow;
            ui.label("Use one shared landmark and confirm each pair in map order. Destination tabs remain unsaved.");
            ui.horizontal(|ui| {
                ui.label(t!("world.landmark"));
                ui.text_edit_singleline(&mut self.seam);
            });
            for tab in workflow.tabs.iter().filter(|t| t.id != workflow.active_tab) {
                let mut selected = self.recipients.contains(&tab.id);
                if ui.checkbox(&mut selected, &tab.title).changed() {
                    self.recipients.retain(|id| *id != tab.id);
                    if selected {
                        self.recipients.push(tab.id);
                    }
                }
            }
            ui.horizontal_wrapped(|ui| {
                for (title, apply, undo) in
                    [("Preview", false, false), ("Copy to checked tabs", true, false), ("Undo last copy", false, true)]
                {
                    if ui.button(title).clicked() {
                        let request = crate::WorldStamp {
                            source: workflow.active_tab,
                            revision: state.doc.revision(),
                            targets: self.recipients.clone(),
                            landmark: self.seam.trim().to_owned(),
                            apply,
                            undo,
                        };
                        ui.ctx().data_mut(|d| d.insert_temp(crate::WorldStamp::key(), request));
                    }
                }
            });
            if let Some(message) = ui.ctx().data(|d| d.get_temp::<String>(crate::WorldStamp::key())) {
                ui.label(message);
            }
        });
        ui.collapsing(t!("world.paths"), |ui| {
            ui.label(t!("world.files"));
            if ui
                .add_enabled(self.pending.is_none(), egui::TextEdit::multiline(&mut self.paths).desired_rows(4))
                .changed()
            {
                self.invalidate();
            }
        });
        if ui.add_enabled(self.pending.is_none(), egui::Button::new(t!("world.scan"))).clicked() {
            let (tx, rx) = std::sync::mpsc::channel();
            let start = Scan::new(state).and_then(|mut scan| {
                scan.sources = self.sources();
                std::thread::Builder::new()
                    .name("hp-world-scan".into())
                    .spawn(move || {
                        hp_sched::lower_current_thread(hp_sched::Level::BelowNormal);
                        let _ = tx.send(scan.run(None, &[]));
                    })
                    .map_err(|e| e.to_string())
            });
            self.error = start.err();
            self.pending = self.error.is_none().then_some(rx);
            self.graph = None;
            self.focus = None;
            self.draft = None;
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(Ok(graph)) => self.graph = Some(graph),
                Ok(Err(e)) => self.error = Some(e),
                Err(TryRecvError::Disconnected) => self.error = Some(t!("world.failed").into()),
                Err(TryRecvError::Empty) => {
                    hp_app::widgets::spinner(ui);
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                    return false;
                }
            }
            self.pending = None;
        }
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).color(theme::error()));
        }
        let Some(graph) = &self.graph else { return false };
        ui.label(tf!("world.summary", graph.nodes.len(), graph.edges.len(), &graph.start));
        ui.label(RichText::new(t!("world.help")).weak());
        let route = ui.collapsing(t!("world.layout"), |ui| layout(ui, graph, self.focus.as_deref()));
        if let Some(Some(name)) = route.body_returned {
            self.focus = Some(name);
            self.only_issues = false;
        }
        if let Some(name) = &self.focus {
            if ui.button(format!("{} ×", name)).clicked() {
                self.focus = None;
            }
        }
        ui.checkbox(&mut self.only_issues, t!("world.issues"));
        for node in &graph.nodes {
            if self.focus.as_ref().is_some_and(|k| k != &node.name) {
                continue;
            }
            let edges = || graph.edges.iter().filter(|e| e.from == node.name);
            if self.only_issues && node.hops.is_some() && edges().all(|e| e.issues.is_empty()) {
                continue;
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if node.name == graph.active {
                    ui.strong(&node.name);
                } else {
                    ui.monospace(&node.name);
                }
                if let Some(error) = &node.error {
                    ui.colored_label(theme::error(), error);
                } else if let Some(p) = node.world_offset {
                    ui.weak(format!("[{:.1}, {:.1}, {:.1}]", p.x, p.y, p.z));
                } else {
                    ui.colored_label(theme::warning(), t!("world.disconnected"));
                }
            });
            for edge in edges() {
                if self.only_issues && edge.issues.is_empty() && node.hops.is_some() {
                    continue;
                }
                ui.horizontal_wrapped(|ui| {
                    let text = format!("#{} → {}  ·  {}", edge.trigger, edge.to, edge.landmark);
                    if node.name == graph.active {
                        if ui.link(text).clicked() {
                            state.doc.select(&[ObjRef::Entity(edge.trigger)], SelectOp::Replace);
                            self.draft = Some((edge.trigger, edge.to.clone(), edge.landmark.clone()));
                            self.error = None;
                        }
                    } else {
                        ui.label(text);
                    }
                    if !edge.issues.is_empty() {
                        ui.colored_label(theme::warning(), edge.issues.join(", "));
                    }
                });
            }
        }
        let sources = self.sources();
        let Some((id, map, landmark)) = &mut self.draft else { return false };
        ui.separator();
        ui.strong(tf!("world.edit", *id));
        ui.label(t!("world.guard"));
        ui.horizontal_wrapped(|ui| {
            ui.label(t!("world.map"));
            ui.text_edit_singleline(map);
            ui.label(t!("world.landmark"));
            ui.text_edit_singleline(landmark);
        });
        if ui.add_enabled(!state.doc.in_transaction(), egui::Button::new(t!("world.apply"))).clicked() {
            let result = world_mode::retarget(state, *id, map, landmark, sources)
                .and_then(|patch| state.doc.set_entity_values(world_mode::RETARGET, &patch).map_err(|e| e.to_string()));
            match result {
                Ok(_) => {
                    state.runtime.health.recheck = true;
                    return true;
                }
                Err(e) => self.error = Some(e),
            }
        }
        false
    }
}

/// Top-down view of aligned map origins. Coincident XY positions share a tooltip.
fn layout(ui: &mut Ui, graph: &World, focus: Option<&str>) -> Option<String> {
    use egui::{Stroke, vec2};
    let mut lo = glam::DVec2::splat(f64::INFINITY);
    let mut hi = glam::DVec2::splat(f64::NEG_INFINITY);
    for p in graph.nodes.iter().filter_map(|n| n.world_offset) {
        lo = lo.min(p.truncate());
        hi = hi.max(p.truncate());
    }
    if !lo.is_finite() {
        ui.weak(t!("world.disconnected"));
        return None;
    }
    let size = vec2(ui.available_width().clamp(120.0, 720.0), 216.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
    let extent = (hi - lo).max(glam::DVec2::ONE);
    let scale = ((size.x - 26.0) as f64 / extent.x).min((size.y - 26.0) as f64 / extent.y);
    let points: std::collections::BTreeMap<_, _> = graph
        .nodes
        .iter()
        .filter_map(|n| {
            let v = (n.world_offset?.truncate() - (lo + hi) * 0.5) * scale;
            Some((n.name.as_str(), rect.center() + vec2(v.x as f32, -v.y as f32)))
        })
        .collect();
    for edge in &graph.edges {
        if let (Some(a), Some(b)) = (points.get(edge.from.as_str()), points.get(edge.to.as_str())) {
            let color = if edge.issues.is_empty() { theme::info() } else { theme::warning() };
            painter.line_segment([*a, *b], Stroke::new(1.5, color));
        }
    }
    let mut hovered = Vec::new();
    for (&name, &pos) in &points {
        let active = name == graph.active;
        let hit = response.hover_pos().is_some_and(|p| p.distance(pos) < 8.0);
        if hit {
            hovered.push(name);
        }
        let color = if hit || Some(name) == focus {
            theme::success()
        } else if active {
            theme::accent()
        } else {
            ui.visuals().text_color()
        };
        painter.circle_filled(pos, if active { 5.5 } else { 3.5 }, color);
    }
    if !hovered.is_empty() {
        if response.clicked() {
            let idx = hovered.iter().position(|k| Some(*k) == focus).map_or(0, |i| (i + 1) % hovered.len());
            return Some(hovered[idx].to_owned());
        }
        response.on_hover_text(hovered.join("\n"));
    }
    None
}
