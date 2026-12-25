//! CSEET Precision Placement in a drag: magnetic snapping, sliding, surface following and landing.
//! The measuring is `hp_shape::contact`; this file only decides where the held object goes.

use glam::{DMat4, DQuat, DVec3};
use hp_app::AppState;
use hp_app::runtime::contact_live::{LiveDrag, LiveScene};
use hp_shape::contact::{ReceiverContact, ReceiverId, ReceiverKind};

use super::{Drag, DragOp, SelectTool};
use crate::gizmo::GizmoPart;
use crate::modal::{Lock, ModalKind};

const PASSES: usize = 6;
/// A place that takes longer than this to work out is not worked out for every mouse move.
const DEAR: std::time::Duration = std::time::Duration::from_millis(8);
/// Overlaps are always complete; of the gaps only the nearest matter.
const NEAREST: usize = 4;
/// Following looks this far for the surface under the object.
const FOLLOW_REACH: f64 = 1024.0;
/// The highest step it climbs at once, and the longest way it goes between two looks at the surface.
const STEP: f64 = 64.0;
const MAX_STEPS: f64 = 8.0;
/// How far outside a surface an object is put before it comes back to it.
const LIFTS: [f64; 5] = [2.0, 16.0, 64.0, 256.0, 1024.0];

#[derive(Clone, Copy, Debug, PartialEq)]
struct Held {
    id: ReceiverId,
    normal: DVec3,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ContactDrag {
    /// Where the assistant puts the object instead of the plain drag.
    result: Option<Placed>,
    held: Option<Held>,
    /// The last place shown.
    last: Option<Placed>,
    /// Overlaps from before the drag: never corrected, so nothing jumps.
    before: Option<Vec<ReceiverId>>,
    revision: Option<u64>,
    /// When the last place was worked out and how long that took: a dear one skips some mouse moves.
    worked: Option<(std::time::Instant, std::time::Duration)>,
    /// Mouse moves were skipped since the place shown.
    behind: bool,
    /// Surface following: how the object sat when it began.
    seat: Option<Seat>,
}

/// A turn about the pivot, then a move.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placed {
    offset: DVec3,
    turn: DQuat,
}

impl Placed {
    fn at(offset: DVec3) -> Self {
        Self { offset, turn: DQuat::IDENTITY }
    }

    fn turned(&self) -> bool {
        self.turn.xyz().length_squared() > 1e-18
    }

    fn matrix(&self, pivot: DVec3) -> DMat4 {
        if !self.turned() {
            return DMat4::from_translation(self.offset);
        }
        DMat4::from_translation(self.offset + pivot) * DMat4::from_quat(self.turn) * DMat4::from_translation(-pivot)
    }

    fn moved(&self, by: DVec3) -> Self {
        Self { offset: self.offset + by, ..*self }
    }
}

/// The directions a drag may move in: a correction never leaves them.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Freedom {
    Free,
    Plane(DVec3),
    Line(DVec3),
}

impl Freedom {
    fn project(self, v: DVec3) -> DVec3 {
        match self {
            Freedom::Free => v,
            Freedom::Plane(n) => v - n * v.dot(n),
            Freedom::Line(u) => u * v.dot(u),
        }
    }

    /// The move inside the freedom that changes the distance along `n` by `d`.
    fn step(self, n: DVec3, d: f64) -> Option<DVec3> {
        let u = self.project(n);
        let k = u.dot(n);
        (k > 0.02).then(|| u * (d / k))
    }
}

#[derive(Clone, Copy)]
struct Probe<'a> {
    scene: &'a LiveScene,
    pivot: DVec3,
    freedom: Freedom,
    before: &'a [ReceiverId],
    tolerance: f64,
}

impl Probe<'_> {
    /// The props around, when they are to be passed: a rock dragged over terrain never climbs a tree.
    fn props(&self, pass: bool) -> Vec<ReceiverId> {
        if !pass {
            return Vec::new();
        }
        let model = |k: ReceiverKind| matches!(k, ReceiverKind::Model | ReceiverKind::Instance);
        self.scene.scene.receivers().iter().filter(|r| model(r.kind)).map(|r| r.id).collect()
    }

    fn pose(&self, p: &Placed) -> DMat4 {
        self.scene.pose(&p.matrix(self.pivot))
    }

    fn contacts(&self, p: &Placed) -> Vec<ReceiverContact> {
        let mut list = self.scene.scene.probe_near(&self.pose(p), NEAREST + self.before.len()).contacts;
        list.retain(|c| !self.before.contains(&c.id));
        list
    }

    /// Whether it is inside anything that counts.
    fn inside(&self, p: &Placed) -> bool {
        self.scene.scene.overlaps(&self.pose(p), self.before).is_some()
    }

    /// Whether all it is inside of is terrain.
    fn only_in_terrain(&self, p: &Placed) -> bool {
        let terrain = self.scene.scene.receivers().iter().filter(|r| r.kind == ReceiverKind::Displacement);
        let ignore: Vec<ReceiverId> = self.before.iter().copied().chain(terrain.map(|r| r.id)).collect();
        self.scene.scene.overlaps(&self.pose(p), &ignore).is_none()
    }

    fn cast(&self, p: &Placed, dir: DVec3, max: f64) -> Option<(f64, Held)> {
        let hit = self.scene.scene.cast_except(&self.pose(p), dir, max, self.before)?;
        Some((hit.t, Held { id: hit.id, normal: hit.normal }))
    }

    /// Clears every new overlap, then closes the smallest gap up to `limit`.
    fn settle(&self, start: Placed, limit: f64) -> (Placed, Option<Held>) {
        let exact = self.tolerance * 0.1;
        let mut p = start;
        let mut touched = None;
        for _ in 0..PASSES {
            let list = self.contacts(&p);
            let step_of = |c: &ReceiverContact| self.freedom.step(c.normal, -c.distance).map(|s| (*c, s));
            let overlap = list.iter().filter(|c| c.distance < -exact).find_map(step_of);
            let gap = || list.iter().filter(|c| c.distance >= -exact && c.distance <= limit).find_map(step_of);
            let Some((c, step)) = overlap.or_else(gap) else { break };
            touched = Some(Held { id: c.id, normal: c.normal });
            if c.distance.abs() <= exact {
                break;
            }
            let next = p.moved(step);
            if (next.offset - start.offset).length() > limit * 2.0 + 1.0 {
                return (start, None);
            }
            p = next;
        }
        // A hold is reported only when it really touches and nothing new is left inside.
        let end = self.contacts(&p);
        let touching = end.iter().any(|c| c.distance.abs() <= self.tolerance);
        let clean = end.iter().all(|c| c.distance >= -self.tolerance);
        if touching && clean { (p, touched) } else { (start, None) }
    }

    /// Out of what it is inside of (a cast does not see surfaces it starts in).
    fn clear(&self, start: Placed) -> Placed {
        let mut p = start;
        for _ in 0..PASSES {
            let list = self.contacts(&p);
            let deep = list.iter().find(|c| c.distance < -self.tolerance * 0.1);
            let Some(step) = deep.and_then(|c| self.freedom.step(c.normal, -c.distance)) else { break };
            p = p.moved(step);
        }
        p
    }

    /// Goes from one place toward another, sliding along what it meets.
    fn slide(&self, from: Placed, to: DVec3, held: &mut Option<Held>) -> Placed {
        let mut p = from;
        let mut left = to - from.offset;
        for _ in 0..4 {
            let len = left.length();
            if len < 1e-9 {
                break;
            }
            let dir = left / len;
            let Some((t, h)) = self.cast(&p, dir, len) else { return p.moved(left) };
            p = p.moved(dir * t);
            left = dir * (len - t);
            *held = Some(h);
            let Some(back) = self.freedom.step(h.normal, -left.dot(h.normal)) else { break };
            left += back;
        }
        p
    }
}

/// The smallest turn that makes one of the object's own directions face the surface.
fn facing_turn(sides: &[DVec3], normal: DVec3) -> DQuat {
    let best = sides.iter().copied().max_by(|a, b| a.dot(-normal).total_cmp(&b.dot(-normal)));
    best.map_or(DQuat::IDENTITY, |a| DQuat::from_rotation_arc(a, -normal))
}

fn follow_axis(normal: DVec3) -> DVec3 {
    if normal.z.abs() > 0.5 { DVec3::Z * normal.z.signum() } else { normal.with_z(0.0).normalize_or(normal) }
}

/// One step of the held key: meets a surface, stays on it, slides along it, lets go when pulled away.
fn magnetic(
    probe: &Probe<'_>,
    was: Option<Placed>,
    raw: DVec3,
    limit: f64,
    align: Option<&[DVec3]>,
    held: &mut Option<Held>,
) -> Option<Placed> {
    let from = was.unwrap_or(Placed::at(raw));
    if let Some(h) = *held {
        let away = (raw - from.offset).dot(h.normal);
        if away > limit {
            *held = None;
            return None;
        }
        let target = raw + probe.freedom.step(h.normal, -away).unwrap_or_default();
        let p = probe.slide(from, target, held);
        let (p, now) = probe.settle(p, limit);
        if now.is_some() {
            *held = now;
        }
        return Some(p);
    }
    let mut met = None;
    let p = probe.slide(probe.clear(from), raw, &mut met);
    let (mut p, now) = probe.settle(p, limit);
    *held = now.or(met);
    if let (Some(axes), Some(h)) = (align, *held) {
        let turned = Placed { turn: facing_turn(axes, h.normal), ..p };
        if let Some((q, h)) = onto(probe, turned, h.normal, limit.max(64.0)) {
            p = q;
            *held = Some(h);
        }
    }
    held.map(|_| p)
}

/// Puts an object on the surface against `axis`, from far enough outside it.
fn onto(probe: &Probe<'_>, p: Placed, axis: DVec3, reach: f64) -> Option<(Placed, Held)> {
    LIFTS.into_iter().find_map(|lift| {
        let up = p.moved(axis * lift);
        if probe.inside(&up) {
            return None;
        }
        let (t, h) = probe.cast(&up, -axis, lift + reach)?;
        Some((up.moved(-axis * t), h))
    })
}

/// How a followed object sits on its surface: the direction it is set down against, and how deep it was
/// embedded when the drag began (0 when it only touched). A rock sunk into the terrain stays as sunk.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seat {
    axis: DVec3,
    sink: f64,
    /// The way the surface looked where it began: it turns by the change, so nothing jumps at the start.
    normal: DVec3,
    /// It sits on the ground or a wall of the map (not on a prop): props in the way are passed.
    world: bool,
}

fn seat_of(probe: &Probe<'_>, p: &Placed) -> Option<Seat> {
    let list = probe.contacts(p);
    let ground = |c: &&ReceiverContact| matches!(c.kind, ReceiverKind::Brush | ReceiverKind::Displacement);
    let mut touching = list.iter().filter(|c| c.distance <= probe.tolerance.max(0.02));
    // The ground rather than a plant it also touches.
    let c = touching.clone().find(ground).or_else(|| touching.next())?;
    let axis = if c.kind == ReceiverKind::Displacement { DVec3::Z } else { follow_axis(c.normal) };
    let world = matches!(c.kind, ReceiverKind::Brush | ReceiverKind::Displacement);
    let props = probe.props(world);
    let (on, at) = onto(&Probe { before: &props, ..*probe }, *p, axis, FOLLOW_REACH)?;
    let sink = (on.offset - p.offset).dot(axis);
    (sink > -0.05).then_some(Seat { axis, sink: if sink.abs() <= 0.02 { 0.0 } else { sink }, normal: at.normal, world })
}

/// Sets it down on the first surface below, from just above: up a step or a slope, never onto the roof above it.
/// Only terrain may be higher than a step: it is climbed whatever its height.
fn along(probe: &Probe<'_>, p: Placed, axis: DVec3) -> Option<(Placed, Held)> {
    for lift in LIFTS {
        let up = p.moved(axis * lift);
        if probe.inside(&up) {
            if lift >= STEP && !probe.only_in_terrain(&up) {
                return None;
            }
            continue;
        }
        let (t, h) = probe.cast(&up, -axis, lift + FOLLOW_REACH)?;
        return Some((up.moved(-axis * t), h));
    }
    None
}

fn follow(
    probe: &Probe<'_>,
    was: Placed,
    raw: DVec3,
    align: bool,
    seat: &mut Option<Seat>,
    held: &mut Option<Held>,
) -> Option<Placed> {
    // Following begins once the object touches something.
    let on = match *seat {
        Some(s) => s,
        None => seat_of(probe, &was).or_else(|| seat_of(probe, &Placed::at(raw)))?,
    };
    *seat = Some(on);
    let axis = on.axis;
    let world;
    let props = probe.props(on.world && probe.scene.world.is_none());
    let mut probe = Probe { before: &props, ..*probe };
    if let Some(w) = probe.scene.world.as_ref().filter(|_| on.world) {
        world = LiveScene { scene: w.clone(), ..probe.scene.clone() };
        probe.scene = &world;
    }
    let way = raw - was.offset;
    let way = way - axis * way.dot(axis);
    let steps = (way.length() / STEP).ceil().clamp(1.0, MAX_STEPS);
    // From where it would touch, not from its embedded place.
    let mut p = Placed { turn: if align { was.turn } else { DQuat::IDENTITY }, ..was }.moved(axis * on.sink);
    for _ in 0..steps as usize {
        p = p.moved(way / steps);
        // Something across the way is passed at the same height.
        let Some((mut q, mut now)) = along(&probe, p, axis) else { continue };
        if align && now.normal.dot(axis) > 0.3 {
            // Turn with the surface, the turn around its normal stays; then touch again.
            let turned = Placed { turn: DQuat::from_rotation_arc(on.normal, now.normal), ..q };
            if let Some((r, h)) = along(&probe, turned, axis) {
                (q, now) = (r, h);
            }
        }
        p = q;
        *held = Some(now);
    }
    Some(p.moved(-axis * on.sink))
}

impl Drag {
    fn freedom(&self) -> Option<(DVec3, Freedom)> {
        match &self.op {
            DragOp::Move { delta, .. } => Some((*delta, Freedom::Plane(self.kind.toward_viewer()))),
            DragOp::GizmoMove { part, delta, .. } => {
                let freedom = match *part {
                    GizmoPart::Axis(k) => Freedom::Line(self.axes[k % 3]),
                    GizmoPart::Plane(n) => Freedom::Plane(self.axes[n % 3]),
                    _ => Freedom::Free,
                };
                Some((*delta, freedom))
            }
            DragOp::Modal(m) if m.kind == ModalKind::Move => {
                let freedom = match m.lock {
                    Lock::Free => Freedom::Free,
                    Lock::Axis(k) => Freedom::Line(m.axes[k % 3]),
                    Lock::Plane(n) => Freedom::Plane(m.axes[n % 3]),
                };
                Some((m.delta, freedom))
            }
            _ => None,
        }
    }

    pub(super) fn contact_matrix(&self) -> Option<DMat4> {
        self.contact.result.map(|p| p.matrix(self.pivot))
    }

    /// The move shown in the drag label.
    pub(super) fn contact_offset(&self) -> Option<DVec3> {
        self.contact.result.map(|p| p.offset)
    }

    fn adjust(&mut self, state: &AppState, magnet: bool, last: bool) {
        // At most half of the time goes into steering; the last mouse move always counts.
        let rest = self.contact.worked.is_some_and(|(at, took)| took > DEAR && at.elapsed() < took);
        if !last && rest && self.contact.result.is_some() {
            self.contact.behind = true;
            return;
        }
        self.contact.behind = false;
        self.contact.result = None;
        if self.elements {
            return;
        }
        let Some((raw, freedom)) = self.freedom() else { return };
        let s = &state.settings.placement.contact;
        let was = self.contact.last.replace(Placed::at(raw));
        if !magnet && !s.follow {
            self.contact.held = None;
            self.contact.seat = None;
            return;
        }
        let Some(scene) = state.runtime.contact_live.scene_of(&self.objs) else { return };
        let started = std::time::Instant::now();
        let tolerance = scene.scene.levels().tolerance;
        let mut before = self.contact.before.take().unwrap_or_else(|| {
            let start = scene.scene.probe_near(&scene.pose(&DMat4::IDENTITY), 1);
            // A hair of overlap is put right by the held key, anything deeper was meant.
            let meant = scene.scene.levels().almost.max(tolerance);
            start.contacts.iter().filter(|c| c.distance < -meant).map(|c| c.id).collect::<Vec<_>>()
        });
        if let Some(p) = was.filter(|_| !before.is_empty()) {
            // Once the object has left something it was embedded in, that surface holds it like any other.
            let there = scene.scene.probe_near(&scene.pose(&p.matrix(self.pivot)), 1);
            before.retain(|id| there.of(*id).is_some_and(|c| c.distance < -tolerance));
        }
        let probe = Probe { scene: &scene, pivot: self.pivot, freedom, before: &before, tolerance };
        let mut held = self.contact.held;
        let mut seat = self.contact.seat;
        let placed = if magnet {
            magnetic(&probe, was, raw, s.magnet_distance(), s.magnet_align.then_some(&*scene.sides), &mut held)
        } else {
            // Nothing is left out here: an embedded object follows the very surface it is embedded in.
            let probe = Probe { before: &[], ..probe };
            follow(&probe, was.unwrap_or(Placed::at(DVec3::ZERO)), raw, s.follow_align, &mut seat, &mut held)
        };
        let took = started.elapsed();
        self.contact.worked = Some((std::time::Instant::now(), took));
        state.runtime.contact_live.lock().cost.steer(took.as_micros() as u64);
        self.contact.before = Some(before);
        self.contact.held = held;
        self.contact.seat = seat;
        if let Some(p) = placed.filter(|p| p.offset.is_finite() && p.turn.is_finite()) {
            self.contact.last = Some(p);
            self.contact.result = Some(p);
        }
    }
}

impl SelectTool {
    /// Runs after every change of a drag.
    pub(super) fn contact_adjust(&mut self, state: &AppState) {
        let magnet = state.runtime.contact_live.magnet;
        if let Some(d) = self.drag.as_mut() {
            d.adjust(state, magnet, false);
        }
    }

    /// The drag ends: catches up with the last mouse move.
    pub(super) fn contact_finish(&mut self, state: &AppState) {
        let magnet = state.runtime.contact_live.magnet;
        if let Some(d) = self.drag.as_mut().filter(|d| d.contact.behind) {
            d.adjust(state, magnet, true);
        }
    }

    /// Before the live transform changes the map: what the measuring needs to know of the drag.
    pub(super) fn contact_begin(&mut self, state: &AppState) {
        if let Some(d) = self.drag.as_mut() {
            d.contact.revision.get_or_insert_with(|| state.doc.revision());
        }
    }

    pub(super) fn contact_publish(&self, state: &mut AppState) {
        let applied = self.is_live();
        let drag = self.drag.as_ref().filter(|d| d.transforms() && !d.elements && !self.repeats(state, d));
        let next = drag.map(|d| {
            let objs = match &state.runtime.contact_live.drag {
                Some(o) if *o.objs == *d.objs => o.objs.clone(),
                _ => d.objs.clone().into(),
            };
            LiveDrag {
                objs,
                matrix: d.matrix(),
                applied: applied && !d.is_clone(),
                revision: d.contact.revision.unwrap_or(state.doc.revision()),
                held: d.contact.result.and(d.contact.held).map(|h| h.id),
            }
        });
        if next.is_none() {
            state.runtime.contact_live.magnet = false;
        }
        state.runtime.contact_live.drag = next;
    }

    /// The two keys of the assistant. Neither is used by another drag modifier.
    pub(super) fn contact_keys(&mut self, state: &mut AppState, ctx: &egui::Context) -> bool {
        let s = &state.settings.placement.contact;
        let (magnet_key, project_key, projection) = (s.magnet_key(), s.project_key(), s.projection);
        let mut handled = false;
        if let Some(d) = &self.drag {
            let down = d.freedom().is_some()
                && !d.elements
                && ctx.input(|i| i.key_down(magnet_key) && !i.modifiers.command && !i.modifiers.alt);
            // The surroundings may have been measured since the last mouse move.
            let behind = d.contact.behind;
            let waiting = down
                && d.contact.result.is_none()
                && d.contact.held.is_none()
                && state.runtime.contact_live.scene_of(&d.objs).is_some();
            if down != state.runtime.contact_live.magnet || waiting || behind {
                state.runtime.contact_live.magnet = down;
                self.redo_drag(state, None);
                handled = true;
                if behind {
                    ctx.request_repaint();
                }
            }
        }
        if projection && self.wants_landing(state) && !ctx.text_edit_focused() {
            let pressed = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, project_key));
            handled |= pressed && self.land(state);
        }
        handled
    }

    fn wants_landing(&self, state: &AppState) -> bool {
        match &self.drag {
            Some(d) => d.freedom().is_some() && !d.elements,
            None => !state.doc.selection().objects.is_empty() && state.ui.hovered_view.is_some(),
        }
    }

    /// Moves the held or selected objects to their projected place, in one undo step.
    fn land(&mut self, state: &mut AppState) -> bool {
        let landing = {
            let shared = state.runtime.contact_live.lock();
            shared.report.as_ref().and_then(|r| r.landing.as_ref()).map(|l| l.offset)
        };
        let Some(offset) = landing else { return false };
        if let Some(d) = self.drag.as_mut() {
            let now = d.contact.last.unwrap_or(Placed::at(DVec3::ZERO));
            d.contact.result = Some(now.moved(offset));
            d.contact.behind = false;
            self.finish_drag(state);
            return true;
        }
        let objs = state.doc.selected_objects();
        let r = state.doc.translate(&objs, offset);
        Self::report(state, r);
        true
    }

    pub(super) fn apply_contact(&self, state: &mut AppState, d: &Drag) -> Option<Result<(), hp_editor::EditError>> {
        let p = d.contact.result?;
        if !p.turned() {
            return Some(state.doc.translate(&d.objs, p.offset));
        }
        let (axis, angle) = p.turn.to_axis_angle();
        Some(state.doc.transaction("Move", |doc| {
            doc.rotate_axis(&d.objs, d.pivot, axis, angle.to_degrees())?;
            doc.translate(&d.objs, p.offset)
        }))
    }
}
