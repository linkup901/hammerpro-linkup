//! CSEET Precision Placement: the panel, its menu commands and the preview in the views.

use std::time::{Duration, Instant};

use egui::RichText;
use glam::{DMat4, DVec3};
use hp_app::i18n::TrTable;
use hp_app::runtime::PrecisionGhost;
use hp_app::view::ViewInfo;
use hp_app::{Action, AppState, Severity, t, tf};
use hp_editor::ObjRef;
use hp_render::Overlay;
use hp_shape::contact::{ContactStatus, ShapeMode, SupportPoint};
use hp_shape::extend::EndStyle;
use hp_ui_viewports::layers::OverlayLayer;
use hp_ui_viewports::overlay::thick_line_on_top;

use super::Package;
use super::mcp::{self, ContactMeasure, EndPick, ExtendOptions, PreciseCommand, PreciseOptions, PreciseReport};
use crate::app::HammerProApp;

pub(crate) struct Precision;

const HANDLED: &[Action] = &[
    Action::ShowPrecision,
    Action::PreciseMakeContact,
    Action::PreciseRemoveIntersection,
    Action::PreciseSeat,
    Action::ExtendToMeet,
];

const DEBOUNCE: Duration = Duration::from_millis(120);
const HOVER: Duration = Duration::from_millis(180);
/// More selected objects are not previewed on hover.
const MAX_PREVIEW: usize = 24;
const STEPS: [f64; 4] = [0.01, 0.1, 0.5, 1.0];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Press {
    Run(PreciseCommand),
    Extend,
    Flush,
}

#[derive(Default)]
struct Info {
    contacts: Vec<ContactMeasure>,
    supports: Vec<SupportPoint>,
    collision: Vec<ContactMeasure>,
    no_shape: bool,
}

#[derive(Default)]
pub(crate) struct State {
    seen: Option<(u64, u64)>,
    changed: Option<Instant>,
    info: Option<Info>,
    hover: Option<(Press, Instant)>,
    shown: Option<Press>,
    step: usize,
}

impl Package for Precision {
    fn handled(&self) -> &'static [Action] {
        HANDLED
    }

    fn handle(&self, app: &mut HammerProApp, _ctx: &egui::Context, action: Action) -> bool {
        match action {
            Action::ShowPrecision => {
                let p = &mut app.state.runtime.precision;
                p.open = !p.open;
                p.ghost = None;
                app.pkg.precision.seen = None;
            }
            Action::PreciseMakeContact => press(app, Press::Run(PreciseCommand::MakeContact)),
            Action::PreciseRemoveIntersection => press(app, Press::Run(PreciseCommand::RemoveIntersection)),
            Action::PreciseSeat => press(app, Press::Run(PreciseCommand::Seat)),
            Action::ExtendToMeet => press(app, Press::Extend),
            _ => return false,
        }
        true
    }

    fn init(&self, app: &mut HammerProApp) {
        app.viewports.add_layer(Box::new(GhostLayer));
    }

    fn map_loaded(&self, app: &mut HammerProApp) {
        app.state.runtime.precision.ghost = None;
        app.pkg.precision = State { step: app.pkg.precision.step, ..State::default() };
    }

    fn tick(&self, app: &mut HammerProApp, ctx: &egui::Context) {
        if app.state.runtime.precision.open {
            refresh(app, ctx);
        }
    }

    fn dialogs(&self, app: &mut HammerProApp, ctx: &egui::Context) {
        if app.state.runtime.precision.open {
            window(app, ctx);
        }
    }

    fn translations(&self) -> TrTable {
        super::precision_tr::TR
    }
}

/// The options of the panel for a command.
fn options(state: &AppState) -> PreciseOptions {
    let p = &state.runtime.precision;
    PreciseOptions { max: p.max, max_tilt: p.max_tilt, together: p.together, ..PreciseOptions::default() }
}

fn extend_options(state: &AppState) -> ExtendOptions {
    let p = &state.runtime.precision;
    ExtendOptions {
        pick: if p.both_ends { EndPick::Both } else { EndPick::Nearest },
        style: if p.square_end { EndStyle::Square } else { EndStyle::Match },
        max: p.max,
        trim: p.trim,
        mode: ShapeMode::Auto,
    }
}

/// A distance as the panel shows it: always signed, to 1/1000 unit.
pub(crate) fn signed(d: f64) -> String {
    let r = (d * 1000.0).round() / 1000.0;
    if r == 0.0 { "0.000".to_owned() } else { format!("{r:+.3}").replace('-', "\u{2212}") }
}

fn plain(d: f64) -> String {
    let r = (d * 1000.0).round() / 1000.0;
    if r == 0.0 { "0".to_owned() } else { format!("{r}") }
}

fn status_text(s: ContactStatus) -> &'static str {
    match s {
        ContactStatus::Separated => t!("precise.status_separated"),
        ContactStatus::Approaching => t!("precise.status_approaching"),
        ContactStatus::AlmostTouching => t!("precise.status_almost_touching"),
        ContactStatus::Contact => t!("precise.status_contact"),
        ContactStatus::Penetrating => t!("precise.status_penetrating"),
        ContactStatus::Intersecting => t!("precise.status_intersecting"),
    }
}

/// Isa's colours: blue approaching, yellow small gap, green contact, red overlap.
pub(crate) fn status_color(s: ContactStatus) -> egui::Color32 {
    match s {
        ContactStatus::Separated => egui::Color32::from_rgb(150, 160, 175),
        ContactStatus::Approaching => egui::Color32::from_rgb(90, 160, 255),
        ContactStatus::AlmostTouching => egui::Color32::from_rgb(255, 214, 64),
        ContactStatus::Contact => egui::Color32::from_rgb(80, 220, 110),
        ContactStatus::Penetrating | ContactStatus::Intersecting => egui::Color32::from_rgb(255, 90, 80),
    }
}

fn foot_name(p: &SupportPoint) -> &'static str {
    match p.name() {
        "front_left" => t!("precise.foot_front_left"),
        "front_right" => t!("precise.foot_front_right"),
        "rear_left" => t!("precise.foot_rear_left"),
        "rear_right" => t!("precise.foot_rear_right"),
        "front" => t!("precise.foot_front"),
        "rear" => t!("precise.foot_rear"),
        "left" => t!("precise.foot_left"),
        "right" => t!("precise.foot_right"),
        _ => t!("precise.foot_point"),
    }
}

fn command_name(c: PreciseCommand) -> &'static str {
    match c {
        PreciseCommand::MakeContact => t!("precise.make_contact"),
        PreciseCommand::RemoveIntersection => t!("precise.remove"),
        PreciseCommand::Align => t!("precise.align"),
        PreciseCommand::Offset(_) => t!("precise.offset"),
        PreciseCommand::Embed(_) => t!("precise.embed"),
        PreciseCommand::Centre => t!("precise.centre"),
        PreciseCommand::Settle => t!("precise.settle"),
        PreciseCommand::Balance => t!("precise.balance"),
        PreciseCommand::Conform => t!("precise.conform"),
        PreciseCommand::Seat => t!("precise.seat"),
        PreciseCommand::Step(_) | PreciseCommand::StepOut(_) => t!("precise.section_step"),
    }
}

fn press(app: &mut HammerProApp, what: Press) {
    app.state.runtime.precision.ghost = None;
    app.pkg.precision.shown = None;
    if what == Press::Flush {
        return flush(app);
    }
    if !app.require_selection() {
        return;
    }
    let sel = app.selected();
    match what {
        Press::Run(cmd) => {
            let name = command_name(cmd);
            let o = options(&app.state);
            match mcp::run_precise(&mut app.state, &sel, cmd, &o, cmd.label(), false) {
                Ok(r) => told(app, name, &r),
                Err(e) => app.state.notify(Severity::Warning, tf!("precise.failed", name, e)),
            }
        }
        Press::Extend => extend(app, &sel),
        Press::Flush => {}
    }
    app.state.runtime.health.recheck = true;
}

fn told(app: &mut HammerProApp, name: &str, r: &[PreciseReport]) {
    let moved = r.iter().filter(|u| u.changed()).count();
    if moved == 0 {
        let why = r.iter().find_map(|u| u.stayed.clone()).unwrap_or_default();
        app.state.notify(Severity::Info, tf!("precise.stayed", name, why));
        return;
    }
    let now = r.iter().filter(|u| u.changed()).filter_map(|u| u.after.first()).map(|m| m.distance);
    let worst = now.max_by(|a, b| a.abs().total_cmp(&b.abs()));
    let text = match worst {
        Some(d) => tf!("precise.done", name, moved, signed(d)),
        None => tf!("precise.done_plain", name, moved),
    };
    app.state.notify(Severity::Success, text);
}

fn extend(app: &mut HammerProApp, sel: &[ObjRef]) {
    let name = t!("precise.extend");
    let plan = match mcp::plan_extend(&app.state, sel, &extend_options(&app.state)) {
        Ok(p) => p,
        Err(e) => return app.state.notify(Severity::Warning, tf!("precise.failed", name, e)),
    };
    if plan.changes.is_empty() {
        let why = plan.stayed.first().map(|s| s.1.clone()).unwrap_or_default();
        return app.state.notify(Severity::Info, tf!("precise.stayed", name, why));
    }
    if let Err(e) = app.state.doc.replace_solid_sides("Extend to meet", plan.changes) {
        return app.state.notify(Severity::Warning, tf!("precise.failed", name, e));
    }
    let gap = plan.ends.iter().map(|e| e.gap_after).fold(0.0, f64::max);
    let depth = plan.ends.iter().map(|e| e.depth_after).fold(0.0, f64::max);
    let mut text = tf!("precise.extended", plan.ends.len(), plain(gap));
    if depth > 0.001 {
        text.push_str(&tf!("precise.extended_depth", plain(depth)));
    }
    if let Some((_, why)) = plan.stayed.first() {
        text.push_str(&tf!("precise.extended_stayed", plan.stayed.len(), why));
    }
    app.state.notify(if gap > 0.01 { Severity::Warning } else { Severity::Success }, text);
}

fn flush(app: &mut HammerProApp) {
    let faces: Vec<hp_editor::FaceRef> = app.state.doc.selection().faces.iter().copied().collect();
    let [a, b] = faces.as_slice() else {
        return app.state.notify(Severity::Info, t!("precise.flush_need"));
    };
    let turn = app.state.runtime.precision.rotate;
    match mcp::flush_faces(&mut app.state, *a, *b, None, turn, 0.0, "Flush faces", false) {
        Ok((_, left)) => app.state.notify(Severity::Success, tf!("precise.flushed", plain(left))),
        Err(e) => app.state.notify(Severity::Warning, tf!("precise.failed", t!("precise.flush"), e)),
    }
}

fn key(app: &HammerProApp) -> (u64, u64) {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    app.state.doc.selection().objects.iter().take(256).for_each(|o| o.hash(&mut h));
    app.state.doc.selection().objects.len().hash(&mut h);
    app.state.assets.fs().map_or(0, |f| f.generation()).hash(&mut h);
    (app.state.doc.revision(), h.finish())
}

fn refresh(app: &mut HammerProApp, ctx: &egui::Context) {
    let k = key(app);
    let s = &mut app.pkg.precision;
    if s.seen != Some(k) {
        s.seen = Some(k);
        s.changed = Some(Instant::now());
        s.info = None;
        s.shown = None;
        app.state.runtime.precision.ghost = None;
    }
    if app.pkg.precision.info.is_some() || app.state.doc.selection().objects.is_empty() {
        return;
    }
    if app.pkg.precision.changed.is_some_and(|c| c.elapsed() < DEBOUNCE) || app.state.doc.in_transaction() {
        ctx.request_repaint_after(DEBOUNCE);
        return;
    }
    let sel = app.selected();
    let o = options(&app.state);
    let mut info = Info::default();
    match mcp::scene_for(&app.state, &sel, &o, None) {
        Some(s) => {
            let i = DMat4::IDENTITY;
            info.contacts = mcp::contact_measures(&s, &i);
            if sel.len() == 1 || o.together {
                let feet = mcp::feet_for(&app.state, &sel, &s, DVec3::NEG_Z, &o);
                info.supports = s.supports(&i, &feet, DVec3::NEG_Z, 64.0);
            }
            if sel.len() <= MAX_PREVIEW {
                info.collision = mcp::collision_overlaps(&app.state, &sel, &o, &info.contacts);
            }
        }
        None => info.no_shape = true,
    }
    app.pkg.precision.info = Some(info);
}

/// Lines of the objects as they are in the map now: brush edges, or the box of a model along
/// its own axes.
fn ghost_lines(state: &AppState, refs: &[ObjRef], out: &mut Vec<[DVec3; 2]>) {
    let scene = state.doc.scene();
    for r in refs {
        for id in scene.expand_solids(&[*r]).into_iter().take(64) {
            if let Some(n) = scene.solid(id) {
                out.extend(n.geom.edges());
            }
        }
        let ObjRef::Entity(id) = *r else { continue };
        if scene.is_brush_entity(id) {
            continue;
        }
        let Some(e) = scene.entity(id) else { continue };
        let turn = glam::DMat3::from_quat(hp_geom::angles_to_quat(e.entity.angles().unwrap_or(DVec3::ZERO)));
        let Some(shape) = mcp::moving_shape(state, &[*r], &mcp::ContactOptions::default()) else { continue };
        let Some(b) = hp_shape::oriented_box(shape.mesh(), turn) else { continue };
        let c = |i: usize| {
            let s = |k: usize| if i & (1 << k) != 0 { 0.5 } else { -0.5 };
            b.center + b.axes[0] * b.size.x * s(0) + b.axes[1] * b.size.y * s(1) + b.axes[2] * b.size.z * s(2)
        };
        for i in 0..8usize {
            for k in 0..3 {
                if i & (1 << k) == 0 {
                    out.push([c(i), c(i | (1 << k))]);
                }
            }
        }
    }
}

/// Works the command out on the map and takes it back: what the views show is exactly what
/// the command gives.
fn preview(app: &mut HammerProApp, what: Press) -> Option<PrecisionGhost> {
    let sel = app.selected();
    if sel.is_empty() || sel.len() > MAX_PREVIEW || app.state.doc.in_transaction() {
        return None;
    }
    let mut g = PrecisionGhost { clear: true, ..PrecisionGhost::default() };
    match what {
        Press::Run(cmd) => {
            let o = options(&app.state);
            let (lines, r) = mcp::preview_precise(&mut app.state, &sel, cmd, &o, ghost_lines).ok()?;
            if r.iter().all(|u| !u.changed()) {
                return None;
            }
            let embed = matches!(cmd, PreciseCommand::Embed(_));
            g.clear = embed || !r.iter().any(|u| u.after.first().is_some_and(|m| m.distance < -0.011));
            g.lines = lines;
        }
        Press::Extend => {
            let plan = mcp::plan_extend(&app.state, &sel, &extend_options(&app.state)).ok()?;
            for (_, sides) in &plan.changes {
                g.lines.extend(hp_geom::build_solid(sides).edges());
            }
            g.clear = plan.ends.iter().all(|e| e.gap_after <= 0.01);
        }
        Press::Flush => return None,
    }
    (!g.lines.is_empty()).then_some(g)
}

fn window(app: &mut HammerProApp, ctx: &egui::Context) {
    let mut open = true;
    let mut pressed: Option<Press> = None;
    let mut hovered: Option<Press> = None;
    let info = app.pkg.precision.info.take();
    let mut step = app.pkg.precision.step.min(STEPS.len() - 1);
    let has_sel = !app.state.doc.selection().objects.is_empty();
    let brushes = has_sel && !app.state.doc.scene().expand_solids(&app.selected()).is_empty();
    hp_app::chrome::Window::new(t!("precise.title"))
        .id(egui::Id::unique("cseet_precision"))
        .open(&mut open)
        .default_size([330.0, 560.0])
        .min_size([300.0, 240.0])
        .resizable(true)
        .collapsible(true)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                readout(ui, info.as_ref(), has_sel);
                ui.separator();
                let p = &mut app.state.runtime.precision;
                let mut button = |ui: &mut egui::Ui, on: bool, text: &str, tip: &str, what: Press| {
                    let r = ui.add_enabled(on, egui::Button::new(text)).on_hover_text(tip);
                    if r.hovered() {
                        hovered = Some(what);
                    }
                    if r.clicked() {
                        pressed = Some(what);
                    }
                };
                let run = Press::Run;
                use PreciseCommand as C;
                ui.strong(t!("precise.section_contact"));
                ui.horizontal_wrapped(|ui| {
                    button(ui, has_sel, t!("precise.make_contact"), t!("precise.make_contact_tip"), run(C::MakeContact));
                    button(ui, has_sel, t!("precise.remove"), t!("precise.remove_tip"), run(C::RemoveIntersection));
                    button(ui, has_sel, t!("precise.align"), t!("precise.align_tip"), run(C::Align));
                    button(ui, has_sel, t!("precise.centre"), t!("precise.centre_tip"), run(C::Centre));
                });
                ui.horizontal(|ui| {
                    button(ui, has_sel, t!("precise.offset"), t!("precise.offset_tip"), run(C::Offset(p.offset)));
                    ui.add(egui::DragValue::new(&mut p.offset).range(0.0..=1024.0).speed(0.05).max_decimals(3).suffix(" HU"));
                    button(ui, has_sel, t!("precise.embed"), t!("precise.embed_tip"), run(C::Embed(p.embed)));
                    ui.add(egui::DragValue::new(&mut p.embed).range(0.0..=1024.0).speed(0.05).max_decimals(3).suffix(" HU"));
                });
                ui.horizontal(|ui| {
                    button(ui, true, t!("precise.flush"), t!("precise.flush_tip"), Press::Flush);
                    ui.checkbox(&mut p.rotate, t!("precise.flush_rotate"));
                });
                ui.add_space(4.0);
                ui.strong(t!("precise.section_ground"));
                ui.horizontal_wrapped(|ui| {
                    button(ui, has_sel, t!("precise.seat"), t!("precise.seat_tip"), run(C::Seat));
                    button(ui, has_sel, t!("precise.settle"), t!("precise.settle_tip"), run(C::Settle));
                    button(ui, has_sel, t!("precise.balance"), t!("precise.balance_tip"), run(C::Balance));
                    button(ui, has_sel, t!("precise.conform"), t!("precise.conform_tip"), run(C::Conform));
                });
                ui.horizontal(|ui| {
                    ui.label(t!("precise.tilt"));
                    ui.add(egui::DragValue::new(&mut p.max_tilt).range(0.0..=90.0).speed(0.5).suffix("°"));
                    ui.checkbox(&mut p.together, t!("precise.together"));
                });
                ui.add_space(4.0);
                ui.strong(t!("precise.section_beam"));
                ui.horizontal_wrapped(|ui| {
                    button(ui, brushes, t!("precise.extend"), t!("precise.extend_tip"), Press::Extend);
                    ui.checkbox(&mut p.both_ends, t!("precise.both_ends"));
                    ui.checkbox(&mut p.square_end, t!("precise.square_end"));
                    ui.checkbox(&mut p.trim, t!("precise.trim"));
                });
                ui.horizontal(|ui| {
                    ui.label(t!("precise.max"));
                    ui.add(egui::DragValue::new(&mut p.max).range(1.0..=65536.0).speed(4.0).suffix(" HU"));
                });
                ui.add_space(4.0);
                ui.strong(t!("precise.section_step"));
                ui.horizontal(|ui| {
                    for (i, s) in STEPS.iter().enumerate() {
                        ui.selectable_value(&mut step, i, format!("{s}"));
                    }
                    ui.label("HU");
                });
                let d = STEPS[step];
                ui.horizontal_wrapped(|ui| {
                    button(ui, has_sel, t!("precise.step_out"), "", run(C::StepOut(d)));
                    button(ui, has_sel, t!("precise.step_in"), "", run(C::StepOut(-d)));
                    for (n, a) in [("X", DVec3::X), ("Y", DVec3::Y), ("Z", DVec3::Z)] {
                        button(ui, has_sel, &format!("\u{2212}{n}"), "", run(C::Step(-a * d)));
                        button(ui, has_sel, &format!("+{n}"), "", run(C::Step(a * d)));
                    }
                });
                if brushes && d < 1.0 {
                    ui.label(RichText::new(t!("precise.step_brush")).small().color(hp_app::theme::warning()));
                }
                ui.add_space(4.0);
                ui.label(RichText::new(t!("precise.hover")).small().weak());
            });
        });
    app.pkg.precision.info = info;
    app.pkg.precision.step = step;
    if !open {
        app.state.runtime.precision.open = false;
        app.state.runtime.precision.ghost = None;
        return;
    }
    if let Some(what) = pressed {
        press(app, what);
        app.pkg.precision.hover = None;
        return;
    }
    hover(app, ctx, hovered);
}

fn hover(app: &mut HammerProApp, ctx: &egui::Context, now: Option<Press>) {
    let s = &mut app.pkg.precision;
    let Some(what) = now else {
        s.hover = None;
        if s.shown.take().is_some() {
            app.state.runtime.precision.ghost = None;
            ctx.request_repaint();
        }
        return;
    };
    if s.shown == Some(what) {
        return;
    }
    match s.hover {
        Some((h, since)) if h == what => {
            if since.elapsed() < HOVER {
                ctx.request_repaint_after(HOVER);
                return;
            }
        }
        _ => {
            s.hover = Some((what, Instant::now()));
            ctx.request_repaint_after(HOVER);
            return;
        }
    }
    s.shown = Some(what);
    let seen = s.seen;
    let info = s.info.take();
    let g = preview(app, what);
    app.state.runtime.precision.ghost = g;
    // The preview changes the map and takes it back: the measurement is still right.
    app.pkg.precision.info = info;
    app.pkg.precision.seen = seen.map(|_| key(app));
    ctx.request_repaint();
}

fn dot(ui: &mut egui::Ui, s: ContactStatus) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    ui.painter().circle_filled(r.center(), 4.5, status_color(s));
}

fn readout(ui: &mut egui::Ui, info: Option<&Info>, has_sel: bool) {
    if !has_sel {
        ui.label(RichText::new(t!("precise.nothing")).weak());
        return;
    }
    let Some(i) = info else {
        hp_app::widgets::spinner(ui);
        return;
    };
    if i.no_shape {
        ui.label(RichText::new(t!("precise.no_shape")).weak());
        return;
    }
    match i.contacts.first() {
        None => {
            ui.label(RichText::new(tf!("precise.no_surface", 64)).weak());
        }
        Some(m) => {
            ui.horizontal(|ui| {
                dot(ui, m.status);
                ui.label(RichText::new(format!("{} HU", signed(m.distance))).size(20.0).strong().color(status_color(m.status)));
                ui.label(status_text(m.status));
            });
            ui.label(RichText::new(&m.name).small());
            for m in i.contacts.iter().skip(1).take(3) {
                ui.horizontal(|ui| {
                    dot(ui, m.status);
                    ui.label(RichText::new(format!("{} HU  {}", signed(m.distance), m.name)).small());
                });
            }
        }
    }
    for c in i.collision.iter().take(2) {
        ui.label(
            RichText::new(tf!("precise.collision_warning", plain(-c.distance), &c.name)).small().color(hp_app::theme::warning()),
        );
    }
    if !i.supports.is_empty() {
        ui.add_space(4.0);
        ui.strong(t!("precise.supports"));
        let levels = hp_shape::contact::ContactLevels::default();
        egui::Grid::new("cseet_precision_feet").num_columns(2).spacing([16.0, 2.0]).show(ui, |ui| {
            for p in i.supports.iter().take(12) {
                ui.label(foot_name(p));
                ui.horizontal(|ui| match p.distance {
                    Some(d) => {
                        let s = levels.status(d);
                        dot(ui, s);
                        ui.label(RichText::new(format!("{} HU", signed(d))).monospace());
                    }
                    None => {
                        ui.label(RichText::new(t!("precise.foot_none")).weak());
                    }
                });
                ui.end_row();
            }
        });
    }
}

/// Draws where the command under the mouse would put the objects: green, or red when the
/// result still overlaps something.
struct GhostLayer;

impl OverlayLayer for GhostLayer {
    fn name(&self) -> &'static str {
        "precision_ghost"
    }

    fn add(&self, state: &AppState, view: &ViewInfo, out: &mut Overlay) {
        let Some(g) = &state.runtime.precision.ghost else { return };
        let color = if g.clear { [0.35, 1.0, 0.45, 1.0] } else { [1.0, 0.35, 0.3, 1.0] };
        for [a, b] in g.lines.iter().take(4000) {
            thick_line_on_top(out, view, *a, *b, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distances_are_signed_and_true() {
        assert_eq!(signed(1.25), "+1.250");
        assert_eq!(signed(-0.25), "\u{2212}0.250");
        assert_eq!(signed(0.0002), "0.000");
        assert_eq!(signed(0.004), "+0.004");
    }
}
