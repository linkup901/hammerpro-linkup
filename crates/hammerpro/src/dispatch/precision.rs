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
    Action::ToggleContactAssist,
    Action::ToggleContactCamera,
    Action::ToggleContactXray,
    Action::ToggleContactProjection,
    Action::ToggleSurfaceFollowing,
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
    /// The existing Place against wall.
    Wall,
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
    job: Option<InspectJobHandle>,
}

type InspectResult = (u64, Vec<hp_app::runtime::InspectFinding>, u64);

struct InspectJobHandle {
    rx: std::sync::mpsc::Receiver<Option<InspectResult>>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for InspectJobHandle {
    fn drop(&mut self) {
        self.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    }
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
            other => {
                let c = &mut app.state.settings.placement.contact;
                let flag = match other {
                    Action::ToggleContactAssist => &mut c.enabled,
                    Action::ToggleContactCamera => &mut c.camera,
                    Action::ToggleContactXray => &mut c.xray,
                    Action::ToggleContactProjection => &mut c.projection,
                    Action::ToggleSurfaceFollowing => &mut c.follow,
                    _ => return false,
                };
                *flag = !*flag;
                app.state.settings_dirty = true;
            }
        }
        true
    }

    fn init(&self, app: &mut HammerProApp) {
        app.viewports.add_layer(Box::new(GhostLayer));
    }

    fn map_loaded(&self, app: &mut HammerProApp) {
        app.state.runtime.precision.ghost = None;
        app.state.runtime.precision.inspect = hp_app::runtime::InspectRuntime::default();
        app.pkg.precision = State { step: app.pkg.precision.step, ..State::default() };
    }

    fn tick(&self, app: &mut HammerProApp, ctx: &egui::Context) {
        poll_inspect(app);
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

fn start_inspect(app: &mut HammerProApp, ctx: &egui::Context) {
    let start = Instant::now();
    let job = mcp::prepare_inspect(&app.state, mcp::InspectOptions::default());
    let fs = app.state.assets.fs().cloned();
    let (tx, rx) = std::sync::mpsc::channel();
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (stop, waker) = (std::sync::Arc::clone(&cancel), ctx.clone());
    let serial = job.serial;
    let work = move || {
        let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| mcp::run_inspect(job, fs.as_ref(), &stop)));
        let _ = tx.send(found.ok().flatten().map(|f| (serial, f, start.elapsed().as_millis() as u64)));
        waker.request_repaint();
    };
    if std::thread::Builder::new().name("hp-contact-inspector".into()).spawn(work).is_ok() {
        app.pkg.precision.job = Some(InspectJobHandle { rx, cancel });
        app.state.runtime.precision.inspect.running = true;
    }
}

fn poll_inspect(app: &mut HammerProApp) {
    let Some(j) = &app.pkg.precision.job else { return };
    let done = match j.rx.try_recv() {
        Ok(r) => r,
        Err(std::sync::mpsc::TryRecvError::Empty) => return,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
    };
    app.pkg.precision.job = None;
    app.state.runtime.precision.inspect.running = false;
    if let Some((serial, found, ms)) = done {
        mcp::store_inspect(&mut app.state, serial, found, ms);
    }
}

/// Selects the objects of a finding and looks at the place from the side, so a gap shows in
/// profile.
pub(crate) fn go_to(state: &mut AppState, index: usize) {
    let Some(f) = state.runtime.precision.inspect.findings.get(index).cloned() else { return };
    let live: Vec<ObjRef> = f.objects.iter().take(1).copied().filter(|r| state.doc.scene().contains(*r)).collect();
    if !live.is_empty() {
        state.doc.set_selection(&live);
    }
    let n = f.normal.normalize_or(DVec3::Z);
    let helper = if n.z.abs() < 0.9 { DVec3::Z } else { DVec3::new(0.6, 0.8, 0.0) };
    let side = n.cross(helper).normalize_or(DVec3::X);
    let away = match state.doc.scene().object_bounds(live.first().copied().unwrap_or(ObjRef::Solid(0)), &|_| None) {
        Some(b) => (b.size().length() * 0.5).clamp(48.0, 160.0),
        None => 80.0,
    };
    let cam = &mut state.cameras.cam3d;
    cam.pos = f.at + side * away + n * (away * 0.25) + DVec3::Z * (away * 0.15);
    cam.look_at(f.at);
    state.cameras.center_2d(f.at);
    state.runtime.precision.inspect.selected = Some(index);
}

/// The options of the panel for a command.
fn options(state: &AppState) -> PreciseOptions {
    let p = &state.runtime.precision;
    let c = &state.settings.placement.contact;
    let points = if c.shape_mode() == ShapeMode::CustomPoints {
        mcp::custom_points(state, &state.doc.selected_objects())
    } else {
        Vec::new()
    };
    PreciseOptions {
        max: p.max,
        max_tilt: p.max_tilt,
        together: p.together,
        mode: c.shape_mode(),
        levels: c.levels(),
        points,
        ..PreciseOptions::default()
    }
}

fn extend_options(state: &AppState) -> ExtendOptions {
    let p = &state.runtime.precision;
    ExtendOptions {
        pick: if p.both_ends { EndPick::Both } else { EndPick::Nearest },
        style: if p.square_end { EndStyle::Square } else { EndStyle::Match },
        max: p.max,
        trim: p.trim,
        include_props: false,
        mode: match state.settings.placement.contact.shape_mode() {
            ShapeMode::CustomPoints => ShapeMode::Auto,
            m => m,
        },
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

/// The colours of Contact Assist: blue approaching, yellow small gap, green contact, red overlap.
fn status_color(s: ContactStatus) -> egui::Color32 {
    hp_ui_viewports::layers::contact_live::color32(hp_app::runtime::ContactState::of(s))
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
    if what == Press::Wall {
        super::placement_ops::handle(app, Action::PlaceAgainstWall);
        return;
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
        Press::Flush | Press::Wall => {}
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
    let rests: Vec<_> = r.iter().filter(|u| u.changed()).filter_map(|u| u.rest.as_ref()).collect();
    let tips = rests.iter().filter(|x| !x.stable).count();
    let part = rests.iter().filter(|x| x.stable && !x.whole_base).count();
    let mut text = text;
    if tips > 0 {
        text.push_str(&tf!("precise.would_tip", tips));
    }
    if part > 0 {
        text.push_str(&tf!("precise.part_base", part));
    }
    app.state.notify(if tips > 0 { Severity::Warning } else { Severity::Success }, text);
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
    let c = &app.state.settings.placement.contact;
    (c.mode.as_str(), c.tolerance.to_bits()).hash(&mut h);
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
        Press::Flush | Press::Wall => return None,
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
    let mut act = Inspect::None;
    let mut points = Points::Keep;
    let levels = app.state.settings.placement.contact.levels();
    let accepted = mcp::accepted_findings(&app.state);
    let serial = app.state.doc.content_serial();
    let brushes = has_sel && !app.state.doc.scene().expand_solids(&app.selected()).is_empty();
    hp_app::chrome::Window::new(t!("precise.title"))
        .id(egui::Id::unique("cseet_precision"))
        .open(&mut open)
        .default_pos([60.0, 120.0])
        .default_size([340.0, 700.0])
        .min_size([300.0, 240.0])
        .resizable(true)
        .collapsible(true)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                readout(ui, info.as_ref(), has_sel, &levels);
                ui.separator();
                assist(ui, &mut app.state, &mut points);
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
                    button(ui, has_sel, t!("precise.wall"), t!("precise.wall_tip"), Press::Wall);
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
                ui.separator();
                egui::CollapsingHeader::new(t!("precise.inspector")).id_salt("cseet_inspector").default_open(false).show(
                    ui,
                    |ui| act = inspector(ui, &mut p.inspect, &accepted, serial),
                );
            });
        });
    app.pkg.precision.info = info;
    app.pkg.precision.step = step;
    if !open {
        app.state.runtime.precision.open = false;
        app.state.runtime.precision.ghost = None;
        return;
    }
    if points != Points::Keep {
        change_points(app, points == Points::Feet);
    }
    match act {
        Inspect::None => {}
        Inspect::Scan => start_inspect(app, ctx),
        Inspect::Stop => app.pkg.precision.job = None,
        Inspect::GoTo(i) => go_to(&mut app.state, i),
        Inspect::Accept(k, on) => mcp::accept_finding(&mut app.state, &k, on),
        Inspect::Fix(i) => fix(app, i),
    }
    if app.pkg.precision.job.is_none() {
        app.state.runtime.precision.inspect.running = false;
    }
    if let Some(what) = pressed {
        press(app, what);
        app.pkg.precision.hover = None;
        return;
    }
    hover(app, ctx, hovered);
}

#[derive(Clone, Copy, PartialEq)]
enum Points {
    Keep,
    Feet,
    Clear,
}

/// The one selected prop with a model.
fn point_prop(state: &AppState) -> Option<(u32, String)> {
    let objs = state.doc.selected_objects();
    let [ObjRef::Entity(id)] = objs.as_slice() else { return None };
    mcp::point_model(state, *id).map(|m| (*id, m.0))
}

fn change_points(app: &mut HammerProApp, feet: bool) {
    let Some((id, model)) = point_prop(&app.state) else { return };
    let mut pts = Vec::new();
    if feet && let Some((_, m)) = mcp::point_model(&app.state, id) {
        let o = PreciseOptions::default();
        let back = m.inverse();
        if let Some(s) = mcp::scene_for(&app.state, &[ObjRef::Entity(id)], &o, None) {
            let list = mcp::feet_for(&app.state, &[ObjRef::Entity(id)], &s, DVec3::NEG_Z, &o);
            pts = list.iter().filter_map(|f| f.tips.first()).map(|p| back.transform_point3(*p).to_array()).collect();
        }
    }
    mcp::set_points(&mut app.state, &model, pts);
    app.pkg.precision.info = None;
}

/// The live mode's switches, the shapes measured and the user's own contact points.
fn assist(ui: &mut egui::Ui, state: &mut AppState, points: &mut Points) {
    let before = state.settings.placement.contact.clone();
    let c = &mut state.settings.placement.contact;
    ui.strong(t!("precise.section_assist"));
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut c.enabled, t!("precise.assist_on"));
        ui.checkbox(&mut c.follow, t!("precise.lock")).on_hover_text(t!("precise.lock_tip"));
        ui.checkbox(&mut c.camera, t!("precise.camera"));
        ui.checkbox(&mut c.xray, t!("precise.xray"));
        ui.checkbox(&mut c.projection, t!("precise.landing"));
        ui.checkbox(&mut c.xray_at_rest, t!("precise.xray_rest")).on_hover_text(t!("precise.xray_rest_tip"));
        ui.checkbox(&mut c.magnet_align, t!("precise.magnet_turn")).on_hover_text(t!("precise.magnet_turn_tip"));
        ui.checkbox(&mut c.follow_align, t!("precise.follow_turn")).on_hover_text(t!("precise.follow_turn_tip"));
    });
    ui.horizontal(|ui| {
        ui.label(t!("precise.shapes"));
        let mut mode = c.shape_mode();
        egui::ComboBox::from_id_salt("cseet_precision_shapes").selected_text(mode_text(mode)).show_ui(ui, |ui| {
            for m in ShapeMode::ALL {
                ui.selectable_value(&mut mode, m, mode_text(m));
            }
        });
        if mode != c.shape_mode() {
            c.set_shape_mode(mode);
        }
        ui.label(t!("precise.tolerance"));
        ui.add(egui::DragValue::new(&mut c.tolerance).range(0.001..=1.0).speed(0.001).max_decimals(3).suffix(" HU"));
    });
    let custom = c.shape_mode() == ShapeMode::CustomPoints;
    if *c != before {
        state.settings_dirty = true;
    }
    if !custom {
        return;
    }
    let Some((id, _)) = point_prop(state) else { return };
    let n = mcp::custom_points(state, &[ObjRef::Entity(id)]).len();
    ui.horizontal(|ui| {
        if n == 0 {
            ui.label(RichText::new(t!("precise.points_none")).small().weak());
        } else {
            ui.label(RichText::new(tf!("precise.points_count", n)).small());
        }
        if ui.small_button(t!("precise.points_from_feet")).on_hover_text(t!("precise.points_from_feet_tip")).clicked() {
            *points = Points::Feet;
        }
        if n > 0 && ui.small_button(t!("precise.points_clear")).clicked() {
            *points = Points::Clear;
        }
    });
}

fn mode_text(m: ShapeMode) -> &'static str {
    match m {
        ShapeMode::Auto => t!("precise.mode_auto"),
        ShapeMode::BoundingBox => t!("precise.mode_bounding_box"),
        ShapeMode::Collision => t!("precise.mode_collision"),
        ShapeMode::RenderMesh => t!("precise.mode_render_mesh"),
        ShapeMode::BrushFaces => t!("precise.mode_brush_faces"),
        ShapeMode::Displacement => t!("precise.mode_displacement"),
        ShapeMode::CustomPoints => t!("precise.mode_custom_points"),
    }
}

enum Inspect {
    None,
    Scan,
    Stop,
    GoTo(usize),
    Accept(String, bool),
    Fix(usize),
}

fn fix(app: &mut HammerProApp, i: usize) {
    let Some(f) = app.state.runtime.precision.inspect.findings.get(i).cloned() else { return };
    let name = kind_text(f.kind);
    match mcp::fix_finding(&mut app.state, &f, "Correct contact", false) {
        Ok(()) => {
            app.state.runtime.precision.inspect.findings.remove(i);
            app.state.runtime.precision.inspect.selected = None;
            app.state.notify(Severity::Success, tf!("precise.fixed", name, &f.name));
        }
        Err(e) => app.state.notify(Severity::Warning, tf!("precise.failed", name, e)),
    }
}

fn kind_text(k: hp_app::runtime::InspectKind) -> &'static str {
    use hp_app::runtime::InspectKind as K;
    match k {
        K::Floating => t!("precise.kind_floating"),
        K::Buried => t!("precise.kind_buried"),
        K::Unsupported => t!("precise.kind_unsupported"),
        K::WallGap => t!("precise.kind_wall_gap"),
        K::BeamGap => t!("precise.kind_beam_gap"),
        K::BrushGap => t!("precise.kind_brush_gap"),
        K::ModelGap => t!("precise.kind_model_gap"),
        K::Misaligned => t!("precise.kind_misaligned"),
        K::Coplanar => t!("precise.kind_coplanar"),
    }
}

fn inspector(
    ui: &mut egui::Ui,
    i: &mut hp_app::runtime::InspectRuntime,
    accepted: &std::collections::BTreeSet<String>,
    serial: u64,
) -> Inspect {
    let mut act = Inspect::None;
    ui.horizontal(|ui| {
        if i.running {
            hp_app::widgets::spinner(ui);
            if ui.button(t!("precise.inspect_stop")).clicked() {
                act = Inspect::Stop;
            }
        } else if ui.button(t!("precise.inspect_scan")).on_hover_text(t!("precise.inspect_tip")).clicked() {
            act = Inspect::Scan;
        }
        ui.checkbox(&mut i.show_accepted, t!("precise.inspect_show_accepted"));
    });
    if i.serial.is_none() {
        return act;
    }
    if i.serial != Some(serial) {
        ui.label(RichText::new(t!("precise.inspect_changed")).small().color(hp_app::theme::warning()));
    }
    let totals = mcp::inspect_totals(&i.findings);
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(&mut i.kind, None, tf!("precise.inspect_all", i.findings.iter().filter(|f| f.group.is_none()).count()));
        for k in hp_app::runtime::InspectKind::ALL {
            if let Some(n) = totals.get(&k) {
                ui.selectable_value(&mut i.kind, Some(k), format!("{} {n}", kind_text(k)));
            }
        }
    });
    let rows: Vec<(usize, bool)> = i
        .findings
        .iter()
        .enumerate()
        .filter(|(_, f)| i.kind.is_none_or(|k| k == f.kind))
        .filter(|(_, f)| f.group.as_ref().is_none_or(|g| i.open.contains(g)))
        .map(|(n, f)| (n, accepted.contains(&f.key())))
        .filter(|(_, ok)| i.show_accepted || !ok)
        .collect();
    // What is left out of the list is never left out silently.
    for (g, (n, first)) in mcp::inspect_groups(&i.findings) {
        use hp_app::runtime::InspectGroup as G;
        let text = match &g {
            G::Small => tf!("precise.group_small", n),
            G::Same { kind, what, .. } => {
                let f = &i.findings[first];
                let what = if what.is_empty() { kind_text(*kind).to_owned() } else { format!("{what}, {}", kind_text(*kind)) };
                tf!("precise.group_same", n, what, format!("{} HU", signed(f.value)))
            }
        };
        let mut on = i.open.contains(&g);
        if ui.checkbox(&mut on, RichText::new(text).small()).on_hover_text(t!("precise.group_tip")).changed() {
            if on {
                i.open.insert(g);
            } else {
                i.open.remove(&g);
            }
        }
    }
    let height = 40.0;
    egui::ScrollArea::vertical().id_salt("cseet_inspector_rows").max_height(260.0).auto_shrink([false, true]).show_rows(
        ui,
        height,
        rows.len(),
        |ui, range| {
            for (n, ok) in &rows[range] {
                let f = &i.findings[*n];
                let value = if f.kind == hp_app::runtime::InspectKind::Coplanar {
                    tf!("precise.inspect_area", plain(f.value.round()))
                } else {
                    format!("{} HU", signed(f.value))
                };
                ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| {
                    let text = RichText::new(format!("{}  {value}", kind_text(f.kind))).strong();
                    ui.horizontal(|ui| {
                        if ui.selectable_label(i.selected == Some(*n), text).clicked() {
                            act = Inspect::GoTo(*n);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let (label, tip) = if *ok {
                                (t!("precise.inspect_unaccept"), "")
                            } else {
                                (t!("precise.inspect_accept"), t!("precise.inspect_accept_tip"))
                            };
                            if ui.small_button(label).on_hover_text(tip).clicked() {
                                act = Inspect::Accept(f.key(), !ok);
                            }
                            if ui.add_enabled(f.fixable, egui::Button::new(t!("precise.inspect_fix")).small()).clicked() {
                                act = Inspect::Fix(*n);
                            }
                        });
                    });
                    ui.add(egui::Label::new(RichText::new(format!("{} | {}", f.name, f.other)).small().weak()).truncate());
                });
            }
        },
    );
    act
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

fn readout(ui: &mut egui::Ui, info: Option<&Info>, has_sel: bool, levels: &hp_shape::contact::ContactLevels) {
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
