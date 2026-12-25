//! CSEET Precision Placement in a drag: magnetic snapping, sliding, surface following and landing.
//! The measuring is `hp_shape::contact`; this file only decides where the held object goes.

use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use glam::{DMat4, DQuat, DVec3};
use hp_app::AppState;
use hp_app::runtime::contact_live::{LiveDrag, LiveScene};
use hp_shape::contact::{ReceiverContact, ReceiverId, ReceiverKind};

use super::{Drag, DragOp, SelectTool};
use crate::gizmo::GizmoPart;
use crate::modal::{Lock, ModalKind};

const PASSES: usize = 6;
/// A place that takes longer than this to work out is worked out on another thread.
const DEAR: Duration = Duration::from_millis(6);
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
    /// How long the last place took to work out. A dear one is worked out on another thread.
    took: Option<Duration>,
    away: Option<Arc<Away>>,
    /// The hand and the mode the shown place was worked out for.
    done_for: Option<(DVec3, bool)>,
    /// The hand moved on since the place shown.
    behind: bool,
    /// Surface following: how the object sat when it began.
    seat: Option<Seat>,
    /// Surface following: ground that comes up into an object at rest, passed until it is left.
    pass: Option<Vec<ReceiverId>>,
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
    let is_ground = |c: &ReceiverContact| matches!(c.kind, ReceiverKind::Brush | ReceiverKind::Displacement);
    let axis_of = |c: &ReceiverContact| {
        if c.kind == ReceiverKind::Displacement { DVec3::Z } else { follow_axis(c.normal) }
    };
    let touch = probe.tolerance.max(0.02);
    // A floor it rests on carries it, also when terrain comes up through that floor: it stays at 0 there.
    let resting: Vec<&ReceiverContact> = list.iter().filter(|c| c.distance.abs() <= touch).collect();
    if let Some(c) = resting.iter().find(|c| is_ground(c)).or_else(|| resting.first()) {
        return Some(Seat { axis: axis_of(c), sink: 0.0, normal: c.normal, world: is_ground(c) });
    }
    // Else the ground it is embedded in, rather than a plant it also goes through.
    let mut deep = list.iter().filter(|c| c.distance < -touch);
    let c = deep.clone().find(|c| is_ground(c)).or_else(|| deep.next())?;
    let (axis, world) = (axis_of(c), is_ground(c));
    let props = probe.props(world);
    let (on, at) = onto(&Probe { before: &props, ..*probe }, *p, axis, FOLLOW_REACH)?;
    let sink = (on.offset - p.offset).dot(axis);
    (sink > 0.0).then_some(Seat { axis, sink, normal: at.normal, world })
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
    pass: &mut Option<Vec<ReceiverId>>,
) -> Option<Placed> {
    // Following begins once the object touches something.
    let on = match *seat {
        Some(s) => s,
        None => seat_of(probe, &was).or_else(|| seat_of(probe, &Placed::at(raw)))?,
    };
    *seat = Some(on);
    let axis = on.axis;
    // Ground that already comes up into an object at rest is passed until the object has left it.
    let inside: Vec<ReceiverId> = match pass.as_ref() {
        _ if on.sink > 0.0 => Vec::new(),
        Some(p) if p.is_empty() => Vec::new(),
        _ => {
            let there = Probe { before: &[], ..*probe }.contacts(&was);
            there.iter().filter(|c| c.distance < -probe.tolerance.max(0.02)).map(|c| c.id).collect()
        }
    };
    let still = match pass.take() {
        Some(old) => old.into_iter().filter(|id| inside.contains(id)).collect(),
        None => inside,
    };
    let world;
    let mut ignore = probe.props(on.world && probe.scene.world.is_none());
    ignore.extend(still.iter().copied());
    let passes = !still.is_empty();
    *pass = Some(still);
    let all = probe.props(on.world && probe.scene.world.is_none());
    let mut probe = Probe { before: &ignore, ..*probe };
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
        let mut found = along(&probe, p, axis);
        let lost = |f: &Option<(Placed, Held)>| f.is_none_or(|(q, _)| (p.offset - q.offset).dot(axis) > STEP * 0.5);
        if passes && lost(&found) {
            // The floor that carried it has ended: from here the ground that was passed carries it.
            if let Some(f) = along(&Probe { before: &all, ..probe }, p, axis) {
                probe.before = &all;
                *pass = Some(Vec::new());
                found = Some(f);
            }
        }
        let Some((mut q, mut now)) = found else { continue };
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
        if self.elements {
            return;
        }
        let Some((raw, freedom)) = self.freedom() else { return };
        let s = &state.settings.placement.contact;
        if !magnet && !s.follow {
            let old = std::mem::take(&mut self.contact);
            self.contact = ContactDrag { last: Some(Placed::at(raw)), before: old.before, revision: old.revision, ..Default::default() };
            return;
        }
        let Some(scene) = state.runtime.contact_live.scene_of(&self.objs) else {
            self.contact.last = Some(Placed::at(raw));
            self.contact.result = None;
            return;
        };
        self.take_steered(state);
        if self.contact.done_for == Some((raw, magnet)) {
            return;
        }
        let steer = Steer {
            scene,
            pivot: self.pivot,
            freedom,
            raw,
            was: self.contact.last,
            limit: s.magnet_distance(),
            align: if magnet { s.magnet_align } else { s.follow_align },
            magnet,
            before: self.contact.before.clone(),
            pass: self.contact.pass.clone(),
            held: self.contact.held,
            seat: self.contact.seat,
        };
        if last {
            // The place where the hand lets go is always worked out, whatever is still under way.
            self.contact.away = None;
            self.steered(state, steer.run(), (raw, magnet));
            return;
        }
        let known = state.runtime.contact_live.lock().cost.last_us;
        // Judged by the last step, and by the measuring of the whole surroundings: a dense object stays aside.
        let dear = self.contact.took.is_some_and(|t| t > DEAR) || known > 2 * DEAR.as_micros() as u64;
        if self.contact.away.is_some() {
            self.contact.behind = true;
            return;
        }
        if dear {
            // Dear to work out: on another thread. The views stay quick, the object comes after the hand.
            let (tx, rx) = std::sync::mpsc::channel();
            let job = std::thread::Builder::new().name("contact-steer".to_owned()).spawn(move || {
                let _ = tx.send(steer.run());
            });
            if job.is_ok() {
                self.contact.away = Some(Arc::new(Away { asked: (raw, magnet), answer: Mutex::new(rx) }));
                self.contact.behind = true;
            }
            return;
        }
        self.steered(state, steer.run(), (raw, magnet));
    }

    /// Takes in a place worked out on the other thread.
    fn take_steered(&mut self, state: &AppState) {
        let Some(away) = self.contact.away.clone() else { return };
        let answer = away.answer.lock().unwrap_or_else(std::sync::PoisonError::into_inner).try_recv();
        match answer {
            Ok(done) => {
                self.contact.away = None;
                self.steered(state, done, away.asked);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.contact.away = None,
        }
    }

    fn steered(&mut self, state: &AppState, done: Steered, asked: (DVec3, bool)) {
        state.runtime.contact_live.lock().cost.steer(done.took.as_micros() as u64);
        let c = &mut self.contact;
        c.took = Some(done.took);
        c.before = Some(done.before);
        c.pass = done.pass;
        c.held = done.held;
        c.seat = done.seat;
        c.behind = false;
        c.result = done.placed.filter(|p| p.offset.is_finite() && p.turn.is_finite());
        c.last = Some(c.result.unwrap_or(Placed::at(asked.0)));
        c.done_for = Some(asked);
    }
}

/// Everything one step of the magnet or of surface following needs, so it can run on another thread.
struct Steer {
    scene: LiveScene,
    pivot: DVec3,
    freedom: Freedom,
    raw: DVec3,
    was: Option<Placed>,
    limit: f64,
    align: bool,
    magnet: bool,
    before: Option<Vec<ReceiverId>>,
    pass: Option<Vec<ReceiverId>>,
    held: Option<Held>,
    seat: Option<Seat>,
}

struct Steered {
    placed: Option<Placed>,
    held: Option<Held>,
    seat: Option<Seat>,
    before: Vec<ReceiverId>,
    pass: Option<Vec<ReceiverId>>,
    took: Duration,
}

#[derive(Debug)]
struct Away {
    asked: (DVec3, bool),
    answer: Mutex<Receiver<Steered>>,
}

impl std::fmt::Debug for Steered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Steered").field("placed", &self.placed).finish_non_exhaustive()
    }
}

impl Steer {
    fn run(self) -> Steered {
        let started = Instant::now();
        let scene = &self.scene;
        let tolerance = scene.scene.levels().tolerance;
        let mut before = self.before.unwrap_or_else(|| {
            let start = scene.scene.probe_near(&scene.pose(&DMat4::IDENTITY), 1);
            // A hair of overlap is put right by the held key, anything deeper was meant.
            let meant = scene.scene.levels().almost.max(tolerance);
            start.contacts.iter().filter(|c| c.distance < -meant).map(|c| c.id).collect()
        });
        if let Some(p) = self.was.filter(|_| self.magnet && !before.is_empty()) {
            // Once the object has left something it was embedded in, that surface holds it like any other.
            let there = scene.scene.probe_near(&scene.pose(&p.matrix(self.pivot)), 1);
            before.retain(|id| there.of(*id).is_some_and(|c| c.distance < -tolerance));
        }
        let (mut held, mut seat, mut pass) = (self.held, self.seat, self.pass);
        let probe = Probe { scene, pivot: self.pivot, freedom: self.freedom, before: &before, tolerance };
        let placed = if self.magnet {
            magnetic(&probe, self.was, self.raw, self.limit, self.align.then_some(&*scene.sides), &mut held)
        } else {
            // Nothing is left out here: an embedded object follows the very surface it is embedded in.
            let probe = Probe { before: &[], ..probe };
            let was = self.was.unwrap_or(Placed::at(DVec3::ZERO));
            follow(&probe, was, self.raw, self.align, &mut seat, &mut held, &mut pass)
        };
        Steered { placed, held, seat, before, pass, took: started.elapsed() }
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
        if let Some(d) = self.drag.as_mut().filter(|d| d.contact.behind || d.contact.away.is_some()) {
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
            d.contact.away = None;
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
