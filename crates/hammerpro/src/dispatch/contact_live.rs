//! CSEET Precision Placement: Contact Assist. Measures the moving (or selected) objects against their
//! surroundings with the contact engine and gives the result to the drawing and to the selection tool.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use glam::{DMat4, DVec3};
use hp_app::AppState;
use hp_app::runtime::Span;
use hp_app::runtime::contact_live::{ContactState, Landing, LivePart, LiveReport, LiveScene, Tri};
use hp_app::settings::ContactLiveSettings;
use hp_app::view::ViewInfo;
use hp_editor::ObjRef;
use hp_geom::Aabb;
use hp_render::Overlay;
use hp_shape::TriMesh;
use hp_shape::contact::{ContactScene, ReceiverContact, ReceiverId, ReceiverKind};
use hp_ui_viewports::layers::{OverlayLayer, contact_live as draw};

use super::mcp::{ContactOptions, contact_scene, own_axes};
use crate::app::HammerProApp;

pub(crate) fn init(app: &mut HammerProApp) {
    app.viewports.add_layer(Box::new(ContactLiveLayer::default()));
}

/// The render object of a point entity (the same numbering as the asset scene).
const ENTITY_BIT: u32 = 1 << 31;

/// Contact X-ray: the receivers the object is buried in are drawn see-through.
pub(crate) fn tick(app: &mut HammerProApp) {
    let state = &mut app.state;
    let s = &state.settings.placement.contact;
    let mut ids: Vec<u32> = Vec::new();
    if s.enabled && s.xray && (s.xray_at_rest || state.runtime.contact_live.drag.is_some()) {
        let shared = state.runtime.contact_live.lock();
        // A hair of overlap (a lamp 0.02 inside its desk) does not make the whole desk see-through.
        let deep = s.levels().deep.min(if state.runtime.contact_live.drag.is_some() { 0.25 } else { f64::MAX });
        let buried = shared.report.iter().flat_map(|r| &r.parts).filter(|p| p.state.overlaps() && p.distance < -deep);
        for id in buried.filter_map(|p| p.receiver) {
            match id {
                ReceiverId::Solid(i) => ids.push(i),
                ReceiverId::Entity(i) if state.doc.scene().is_brush_entity(i) => {
                    ids.extend(state.doc.scene().entity_solid_ids(i));
                }
                ReceiverId::Entity(i) => ids.push(i | ENTITY_BIT),
            }
        }
        ids.sort_unstable();
        ids.dedup();
    }
    if let Some(gfx) = state.gfx.as_mut() {
        gfx.renderer.set_xray_objects(&ids);
    }
}

/// The live measuring since the last call, and what it shows now (the script command `stats`).
pub(crate) fn cost_line(state: &AppState) -> String {
    let mut l = state.runtime.contact_live.lock();
    let c = l.cost;
    l.cost = Default::default();
    l.cost.last_us = c.last_us;
    let mean = c.total_us as f64 / 1000.0 / c.probes.max(1) as f64;
    let per = |i: usize| c.parts_us[i] as f64 / 1000.0 / c.probes.max(1) as f64;
    let shown = l.report.as_ref().and_then(|r| {
        r.distance.map(|d| {
            let mut area = Aabb::EMPTY;
            r.parts.iter().take(1).flat_map(|p| p.patch.iter().flatten()).for_each(|p| area.extend(*p));
            let area = if area.is_empty() { String::new() } else { format!(", area {} to {}", area.min, area.max) };
            let all: Vec<String> = r.all.iter().map(|(id, d)| format!("{id:?} {d:.3}")).collect();
            let area = format!("{area}, all [{}]", all.join(", "));
            format!("{} {d:.4} on {:?}, parts {}{area}", r.state.id(), r.receiver, r.parts.len())
        })
    });
    format!(
        "contact measures={} mean_ms={mean:.3} worst_ms={:.3} (distance {:.3} area {:.3} buried {:.3} landing {:.3}) aside={} frame_worst_ms={:.3} magnet mean_ms={:.3} worst_ms={:.3} scenes={} worst_scene_ms={:.1} receivers={} shown={}",
        c.probes,
        c.worst_us as f64 / 1000.0,
        per(0),
        per(1),
        per(2),
        per(3),
        c.aside,
        c.frame_worst_us as f64 / 1000.0,
        c.steer_us as f64 / 1000.0 / c.steers.max(1) as f64,
        c.steer_worst_us as f64 / 1000.0,
        c.builds,
        c.build_worst_us as f64 / 1000.0,
        l.scene.as_ref().map_or(0, |s| s.scene.receivers().len()),
        shown.as_deref().unwrap_or("nothing"),
    )
}

/// More objects than this are moved without live contact (the measuring would cost frames).
const MAX_OBJECTS: usize = 400;
/// Quiet time before a selection at rest is measured again.
const REST: Duration = Duration::from_millis(180);
/// A measuring that takes longer than this does not run in the frame (microseconds).
const SLOW_US: u64 = 1500;
const TRAVEL: f64 = 256.0;
const LANDING_REACH: f64 = 1024.0;
/// Surfaces drawn at the same time.
const PARTS: usize = 3;
const MAX_FACES: usize = 1500;

#[derive(Clone, Debug, PartialEq)]
struct Seen {
    objs: Arc<[ObjRef]>,
    revision: u64,
    matrix: DMat4,
    held: Option<ReceiverId>,
    settings: ContactLiveSettings,
}

#[derive(Default)]
struct Driver {
    seen: Option<Seen>,
    /// What the shared scene was built from.
    built: Option<(u64, String, bool)>,
    /// A selection at rest waits here until it stays quiet.
    waiting: Option<(Vec<ObjRef>, u64, Instant)>,
    /// Overlaps of the objects where they were when the drag began.
    before: Option<Arc<Vec<Before>>>,
    /// The last measuring was cheap enough for a frame (never assumed: the first one runs aside).
    quick: bool,
    busy: Option<(Receiver<Done>, Seen)>,
}

/// An overlap from before the drag.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Before {
    id: ReceiverId,
    distance: f64,
    ground: bool,
}

/// Inside something it was already inside of when the drag began, and no deeper than then.
fn as_deep_as_before(before: &[Before], c: &ReceiverContact, deep: f64) -> bool {
    before.iter().any(|b| b.id == c.id && c.distance >= b.distance - deep)
}

fn is_ground(k: ReceiverKind) -> bool {
    matches!(k, ReceiverKind::Brush | ReceiverKind::Displacement)
}

/// Everything one measuring needs, so it can run on another thread.
struct Job {
    scene: LiveScene,
    now: Now,
    settings: ContactLiveSettings,
    before: Option<Arc<Vec<Before>>>,
    slow: bool,
}

struct Done {
    report: LiveReport,
    before: Arc<Vec<Before>>,
    us: u64,
    parts_us: [u64; 4],
    aside: bool,
}

impl Job {
    fn run(&self) -> Done {
        let started = Instant::now();
        let mut parts_us = [0; 4];
        let before = self.before.clone().unwrap_or_else(|| Arc::new(self.overlaps_at_start()));
        let report = self.measure(&before, &mut parts_us);
        Done { report, before, us: started.elapsed().as_micros() as u64, parts_us, aside: self.slow }
    }

    /// What the objects were already inside of where the drag began.
    fn overlaps_at_start(&self) -> Vec<Before> {
        let scene = &*self.scene.scene;
        let start = scene.probe_near(&self.scene.pose(&DMat4::IDENTITY), 1);
        let deep = start.contacts.iter().filter(|c| c.distance < -scene.levels().tolerance);
        deep.map(|c| Before { id: c.id, distance: c.distance, ground: is_ground(c.kind) }).collect()
    }
}

#[derive(Default)]
pub(crate) struct ContactLiveLayer {
    driver: RefCell<Driver>,
}

/// What is measured now: the objects, their drag matrix, the map revision it starts from.
struct Now {
    objs: Arc<[ObjRef]>,
    matrix: DMat4,
    revision: u64,
    applied: bool,
    held: Option<ReceiverId>,
    dragging: bool,
}

fn now(state: &AppState) -> Option<Now> {
    let s = &state.settings.placement.contact;
    let rt = &state.runtime.contact_live;
    if let Some(d) = &rt.drag {
        let wanted = s.enabled || s.follow || s.projection || rt.magnet;
        return (wanted && !d.objs.is_empty() && d.objs.len() <= MAX_OBJECTS).then(|| Now {
            objs: d.objs.clone(),
            matrix: d.matrix,
            revision: d.revision,
            applied: d.applied,
            held: d.held,
            dragging: true,
        });
    }
    let count = state.doc.selection().objects.len();
    if !(s.enabled || s.projection) || count == 0 || count > MAX_OBJECTS || state.tool != hp_app::ToolId::Select {
        return None;
    }
    Some(Now {
        objs: state.doc.selected_objects().into(),
        matrix: DMat4::IDENTITY,
        revision: state.doc.revision(),
        applied: false,
        held: None,
        dragging: false,
    })
}

fn moved_box(b: Aabb, m: &DMat4) -> Aabb {
    let mut out = Aabb::EMPTY;
    for c in b.corners() {
        out.extend(m.transform_point3(c));
    }
    out
}

impl Driver {
    /// Brings the shared report up to date. True while a selection at rest still waits to be measured.
    fn update(&mut self, state: &AppState) -> bool {
        let shared = &state.runtime.contact_live;
        let Some(now) = now(state) else {
            if self.seen.take().is_some() || self.waiting.take().is_some() {
                self.built = None;
                let mut l = shared.lock();
                l.report = None;
                l.scene = None;
            }
            return false;
        };
        self.poll(state);
        let settings = &state.settings.placement.contact;
        let seen = Seen {
            objs: now.objs.clone(),
            revision: now.revision,
            matrix: now.matrix,
            held: now.held,
            settings: settings.clone(),
        };
        if self.seen.as_ref() == Some(&seen) {
            return false;
        }
        let span = Span::new("contact_live");
        if self.busy.is_some() && self.seen.as_ref().is_some_and(|s| s.objs == seen.objs && s.revision == seen.revision) {
            return false;
        }
        let current = shared.scene_of(&now.objs).filter(|s| {
            self.built.as_ref().is_some_and(|(r, m, f)| *r == now.revision && *m == settings.mode && *f == settings.follow)
                && s.scene.levels() == &settings.levels()
                && s.scene.reach() >= settings.reach()
                && s.scene.covers(&s.pose(&now.matrix))
        });
        let scene = match current {
            Some(s) => s,
            None => {
                if !now.dragging && !self.rested(&now) {
                    shared.lock().report = None;
                    return true;
                }
                let Some(s) = self.build(state, &now) else {
                    self.seen = Some(seen);
                    let mut l = shared.lock();
                    l.report = None;
                    l.scene = None;
                    return false;
                };
                s
            }
        };
        let job = Job { scene, now, settings: settings.clone(), before: self.before.clone(), slow: !self.quick };
        if self.quick {
            let done = job.run();
            self.finish(state, done, seen);
        } else if self.busy.is_none() {
            // Dear to measure (inside a dense model): on another thread, the frame never waits for it.
            let (tx, rx) = channel();
            let spawned = std::thread::Builder::new().name("contact".to_owned()).spawn(move || {
                let _ = tx.send(job.run());
            });
            match spawned {
                Ok(_) => self.busy = Some((rx, seen)),
                Err(e) => log::warn!("contact: {e}"),
            }
        }
        drop(span);
        false
    }

    /// Takes in what the other thread measured.
    fn poll(&mut self, state: &AppState) {
        let Some((rx, _)) = &self.busy else { return };
        match rx.try_recv() {
            Ok(done) => {
                if let Some((_, seen)) = self.busy.take() {
                    self.finish(state, done, seen);
                }
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => self.busy = None,
        }
    }

    fn finish(&mut self, state: &AppState, done: Done, seen: Seen) {
        // Back to measuring in the frame only once it is clearly cheap again.
        self.quick = done.us <= if self.quick { SLOW_US } else { SLOW_US / 2 };
        let mut l = state.runtime.contact_live.lock();
        if done.aside {
            l.cost.aside += 1;
        } else {
            l.cost.frame_worst_us = l.cost.frame_worst_us.max(done.us);
        }
        l.cost.probe(done.us);
        for (sum, us) in l.cost.parts_us.iter_mut().zip(done.parts_us) {
            *sum += us;
        }
        // Of the scene in use only: a new one may have been built meanwhile.
        if self.built.as_ref().is_some_and(|b| b.0 == seen.revision) {
            self.before = Some(done.before);
        }
        // A result for objects that are no longer the moving ones is dropped.
        if l.scene.as_ref().is_some_and(|s| s.objs == seen.objs) {
            l.report = Some(done.report);
        }
        drop(l);
        self.seen = Some(seen);
    }

    fn rested(&mut self, now: &Now) -> bool {
        match &self.waiting {
            Some((o, r, at)) if **o == *now.objs && *r == now.revision => at.elapsed() >= REST,
            _ => {
                self.waiting = Some((now.objs.to_vec(), now.revision, Instant::now()));
                false
            }
        }
    }

    fn build(&mut self, state: &AppState, now: &Now) -> Option<LiveScene> {
        let started = Instant::now();
        let s = &state.settings.placement.contact;
        // While the live transform is on, the map already holds the moved objects.
        let base = if now.applied { now.matrix } else { DMat4::IDENTITY };
        let bounds = now.objs.iter().fold(Aabb::EMPTY, |b, o| {
            state.doc.scene().object_bounds(*o, &|e| state.entity_bounds(e)).map_or(b, |x| b.union(&x))
        });
        let mut also = (!now.applied && now.matrix != DMat4::IDENTITY && !bounds.is_empty())
            .then(|| moved_box(bounds, &now.matrix).expand(s.reach() + TRAVEL));
        if (s.projection || s.follow) && !bounds.is_empty() {
            let mut b = also.unwrap_or(bounds);
            b.min.z -= LANDING_REACH;
            also = Some(b);
        }
        let opts = ContactOptions {
            reach: s.reach(),
            travel: TRAVEL,
            also,
            mode: s.shape_mode(),
            levels: s.levels(),
            ..ContactOptions::default()
        };
        let scene = contact_scene(state, &now.objs, &opts);
        let us = started.elapsed().as_micros() as u64;
        let mut l = state.runtime.contact_live.lock();
        l.cost.build(us);
        let scene = scene?;
        let sides = own_axes(state, &now.objs, &scene).0.into();
        let ground = |k: ReceiverKind| matches!(k, ReceiverKind::Brush | ReceiverKind::Displacement);
        let world = s.follow.then(|| {
            let list = scene.receivers().iter().filter(|r| ground(r.kind)).cloned().collect();
            let region = scene.moving().bounds().expand(s.reach() + TRAVEL);
            Arc::new(ContactScene::new(scene.moving().clone(), list, region, s.reach(), s.levels()))
        });
        let live = LiveScene { scene: Arc::new(scene), world, objs: now.objs.clone(), sides, base };
        l.scene = Some(live.clone());
        drop(l);
        self.built = Some((now.revision, s.mode.clone(), s.follow));
        self.before = None;
        Some(live)
    }
}

impl Job {
    fn measure(&self, before: &[Before], us: &mut [u64; 4]) -> LiveReport {
        let (live, now, s) = (&self.scene, &self.now, &self.settings);
        let scene = &*live.scene;
        let pose = live.pose(&now.matrix);
        let probe = timed(&mut us[0], || scene.probe_near(&pose, PARTS + 2));
        let all = probe.contacts.iter().map(|c| (c.id, c.distance)).collect();
        let deep = scene.levels().deep;
        let state_of = |c: &ReceiverContact| {
            let as_before = now.dragging && as_deep_as_before(before, c, deep);
            // Surface following keeps an object as deep as it was, whatever piece of ground it is on now.
            // Not for an object that only rested on it: 2 units into a floor it stood on is an overlap.
            let deepest = before.iter().filter(|b| b.ground).map(|b| b.distance).fold(0.0, f64::min);
            let follows = s.follow && now.held.is_some() && is_ground(c.kind) && !before.is_empty();
            let follows = follows && deepest < 0.0 && c.distance >= deepest - deep;
            let as_before = as_before || follows;
            match ContactState::of(scene.levels().status(c.distance)) {
                s if s.overlaps() && as_before => ContactState::Embedded,
                s => s,
            }
        };
        let xray = s.xray && (now.dragging || s.xray_at_rest);
        let mut out = LiveReport { mode: s.mode.clone(), all, ..LiveReport::default() };
        if let Some(c) = self.primary(scene, before, &probe.contacts, now, s.magnet_distance()) {
            out.distance = Some(c.distance);
            out.state = state_of(c);
            if now.held.is_some() && out.state == ContactState::Contact {
                out.state = ContactState::Locked;
            }
            out.on_moving = c.on_moving;
            out.on_receiver = c.on_receiver;
            out.normal = c.normal;
            out.receiver = Some(c.id);
            if s.enabled {
                let near = |x: &&ReceiverContact| x.receiver != c.receiver && x.distance <= scene.levels().approach;
                let others = probe.contacts.iter().filter(near).take(PARTS - 1);
                for (i, x) in std::iter::once(c).chain(others).enumerate() {
                    let state = if i == 0 { out.state } else { state_of(x) };
                    out.parts.push(part(scene, &pose, x, state, xray, us));
                }
            }
        }
        if s.projection {
            out.landing = timed(&mut us[3], || landing(scene, &pose, s.magnet_distance(), &out));
        }
        if !s.enabled {
            out.distance = out.distance.filter(|_| now.held.is_some());
        }
        out
    }

    /// The contact the number is about: the surface that holds the object, else the one it moves toward when
    /// that is close, else the nearest. Something it was embedded in before the drag comes last.
    fn primary<'a>(&self, scene: &ContactScene, before: &[Before], list: &'a [ReceiverContact], now: &Now, near: f64) -> Option<&'a ReceiverContact> {
        let tolerance = scene.levels().tolerance;
        if let Some(id) = now.held
            && let Some(c) = list.iter().filter(|c| c.id == id).min_by(|a, b| a.distance.abs().total_cmp(&b.distance.abs()))
        {
            return Some(c);
        }
        let way = now.matrix.w_axis.truncate();
        if !now.dragging || way.length_squared() < 1e-9 {
            return list.first();
        }
        let way = way.normalize();
        let deep = scene.levels().deep;
        let old = |c: &&ReceiverContact| c.distance < -tolerance && as_deep_as_before(before, c, deep);
        let mut fresh = list.iter().filter(|c| !old(c));
        let ahead = |c: &&ReceiverContact| c.distance <= near && c.normal.dot(way).abs() > 0.2;
        fresh.clone().find(ahead).or_else(|| fresh.next()).or(list.first())
    }
}

/// Triangles of a mesh near a point that look the way of `toward`.
fn faces_near(m: &TriMesh, p: DVec3, toward: DVec3, radius: f64, tag: Option<u32>) -> Vec<Tri> {
    let mut out = Vec::new();
    for i in 0..m.tris.len() {
        if m.normals[i].dot(toward) < 0.5 || tag.is_some_and(|t| m.tags[i] != t) {
            continue;
        }
        let t = m.tri(i);
        let lo = t[0].min(t[1]).min(t[2]);
        let hi = t[0].max(t[1]).max(t[2]);
        if (p.clamp(lo, hi) - p).length_squared() <= radius * radius {
            out.push(t);
            if out.len() >= MAX_FACES {
                break;
            }
        }
    }
    out
}

/// Keeps the part of the triangles inside a square around a point, so a whole wall never lights up.
fn cut_to_square(tris: &[Tri], center: DVec3, normal: DVec3, half: f64) -> Vec<Tri> {
    let (u, v) = normal.any_orthonormal_pair();
    let mut out = Vec::new();
    for t in tris {
        let mut poly = t.to_vec();
        for side in [u, -u, v, -v] {
            let d = |p: DVec3| half - (p - center).dot(side);
            let mut next = Vec::with_capacity(poly.len() + 1);
            for i in 0..poly.len() {
                let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                let (da, db) = (d(a), d(b));
                if da >= 0.0 {
                    next.push(a);
                }
                if (da < 0.0) != (db < 0.0) {
                    next.push(a.lerp(b, da / (da - db)));
                }
            }
            poly = next;
            if poly.len() < 3 {
                break;
            }
        }
        for i in 1..poly.len().saturating_sub(1) {
            out.push([poly[0], poly[i], poly[i + 1]]);
        }
    }
    out
}

fn timed<T>(us: &mut u64, f: impl FnOnce() -> T) -> T {
    let started = Instant::now();
    let out = f();
    *us += started.elapsed().as_micros() as u64;
    out
}

fn part(
    scene: &ContactScene,
    pose: &DMat4,
    c: &ReceiverContact,
    state: ContactState,
    xray: bool,
    us: &mut [u64; 4],
) -> LivePart {
    let mut out = LivePart { state, receiver: Some(c.id), distance: c.distance, ..LivePart::default() };
    if state == ContactState::Separated {
        return out;
    }
    let mover = scene.moving();
    let radius = (mover.bounds().size().max_element() * 0.6).clamp(4.0, 64.0);
    if let Some(r) = scene.receiver(c.receiver) {
        let brush = c.kind == ReceiverKind::Brush;
        // Around the middle of the object, laid onto the surface.
        let mid = pose.transform_point3(mover.bounds().center());
        let mid = mid - c.normal * (mid - c.on_receiver).dot(c.normal);
        let mid = if mid.distance(c.on_receiver) > radius * 2.0 { c.on_receiver } else { mid };
        let near = faces_near(r.mesh(), mid, c.normal, radius, brush.then_some(c.face));
        out.receiver_faces = cut_to_square(&near, mid, c.normal, radius);
    }
    let back = pose.inverse();
    let toward = back.transform_vector3(-c.normal).normalize_or_zero();
    out.moving_faces = faces_near(mover.mesh(), back.transform_point3(c.on_moving), toward, radius, None)
        .into_iter()
        .map(|t| t.map(|p| pose.transform_point3(p)))
        .collect();
    if matches!(state, ContactState::Contact | ContactState::Locked) {
        for poly in timed(&mut us[1], || scene.contact_area(pose, c.receiver)).polygons {
            for i in 1..poly.len().saturating_sub(1) {
                out.patch.push([poly[0], poly[i], poly[i + 1]]);
            }
        }
    }
    if xray && state.overlaps() {
        let b = timed(&mut us[2], || scene.buried(pose, c.receiver));
        out.buried = b.triangles;
        out.crossing = b.outline;
    }
    out
}

/// Where the object would come to rest: toward the surface it is near, else straight down.
fn landing(scene: &ContactScene, pose: &DMat4, near: f64, r: &LiveReport) -> Option<Landing> {
    if matches!(r.state, ContactState::Contact | ContactState::Locked) && r.distance.is_some() {
        return None;
    }
    // Toward a wall it is close to; on everything else it falls.
    let toward = r.distance.filter(|d| *d > 0.0 && *d <= near && r.normal.z.abs() < 0.2).map(|_| r.normal);
    let hit = toward
        .and_then(|n| scene.cast(pose, -n, scene.reach()).map(|h| (h, -n)))
        .or_else(|| scene.cast(pose, DVec3::NEG_Z, LANDING_REACH).map(|h| (h, DVec3::NEG_Z)))?;
    let (hit, dir) = hit;
    let offset = dir * hit.t;
    let there = DMat4::from_translation(offset) * *pose;
    let tolerance = scene.levels().tolerance;
    let obstructed = scene.probe_near(&there, 1).contacts.iter().any(|c| c.distance < -tolerance.max(0.02));
    let mover = scene.moving();
    let b = mover.bounds();
    let c: Vec<DVec3> = b.corners().iter().map(|p| there.transform_point3(*p)).collect();
    let mut outline = Vec::new();
    for i in 0..c.len() {
        for k in [1, 2, 4] {
            if i & k == 0 && (i | k) < c.len() {
                outline.push([c[i], c[i | k]]);
            }
        }
    }
    let local = there.inverse().transform_vector3(dir).normalize_or_zero();
    let ends = mover.mesh().verts.iter().map(|v| v.dot(local)).fold(f64::NEG_INFINITY, f64::max);
    let mut footprint = Vec::new();
    for i in 0..mover.mesh().tris.len() {
        let t = mover.mesh().tri(i);
        if mover.mesh().normals[i].dot(local) > 0.7 && t.iter().all(|p| p.dot(local) > ends - 1.0) {
            footprint.push(t.map(|p| there.transform_point3(p)));
            if footprint.len() >= MAX_FACES {
                break;
            }
        }
    }
    let mut links = vec![[hit.point - offset, hit.point]];
    for p in &c {
        if (*p - offset - hit.point).dot(dir) > -hit.t - b.size().max_element() * 0.02 {
            links.push([*p - offset, *p]);
        }
    }
    Some(Landing { offset, distance: hit.t, normal: hit.normal, obstructed, outline, footprint, links })
}

impl OverlayLayer for ContactLiveLayer {
    fn name(&self) -> &'static str {
        "contact_live"
    }

    fn add(&self, state: &AppState, view: &ViewInfo, out: &mut Overlay) {
        self.driver.borrow_mut().update(state);
        if let Some(r) = state.runtime.contact_live.lock().report.as_ref() {
            draw::draw_report(r, state.settings.placement.contact.xray, view, out);
        }
    }

    fn paint(&self, state: &AppState, _view: &ViewInfo, painter: &egui::Painter) {
        if self.driver.borrow().waiting.is_some() && self.driver.borrow_mut().update(state) {
            painter.ctx().request_repaint_after(REST);
        }
        if self.driver.borrow().busy.is_some() {
            painter.ctx().request_repaint();
        }
    }

    fn paint_top(&self, state: &AppState, view: &ViewInfo, painter: &egui::Painter) {
        draw::paint_report(state, view, painter);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hair_of_overlap_before_the_drag_does_not_excuse_a_deep_one() {
        let id = ReceiverId::Entity(7);
        let before = [Before { id, distance: -0.02, ground: false }];
        let at = |distance| ReceiverContact {
            receiver: 0,
            id,
            kind: ReceiverKind::Model,
            face: 0,
            distance,
            on_moving: DVec3::ZERO,
            on_receiver: DVec3::ZERO,
            normal: DVec3::Z,
            contained: false,
        };
        assert!(as_deep_as_before(&before, &at(-0.02), 1.0));
        assert!(!as_deep_as_before(&before, &at(-6.0), 1.0));
        assert!(!as_deep_as_before(&[], &at(-0.02), 1.0));
    }

    #[test]
    fn a_wall_lights_up_only_around_the_contact() {
        let p = |x: f64, y: f64| DVec3::new(x, y, 0.0);
        let wall = [[p(-900.0, -900.0), p(900.0, -900.0), p(900.0, 900.0)], [p(-900.0, -900.0), p(900.0, 900.0), p(-900.0, 900.0)]];
        let cut = cut_to_square(&wall, p(100.0, 50.0), DVec3::Z, 8.0);
        let area: f64 = cut.iter().map(|t| (t[1] - t[0]).cross(t[2] - t[0]).length() * 0.5).sum();
        assert!((area - 256.0).abs() < 1e-6, "{area}");
        assert!(cut_to_square(&wall, p(2000.0, 0.0), DVec3::Z, 8.0).is_empty());
    }
}
