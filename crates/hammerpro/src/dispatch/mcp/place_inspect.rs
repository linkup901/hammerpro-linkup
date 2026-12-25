//! CSEET Precision Placement: the map-wide contact inspector. Collects the map on the main
//! thread, looks for gaps, floating, buried and badly supported props, beams that stop short,
//! brushes that nearly touch or are not quite aligned, and overlapping coplanar faces on a
//! worker, and says where they are and how to correct them.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use glam::{DMat4, DVec2, DVec3};
use hp_app::AppState;
use hp_app::runtime::{InspectFinding, InspectGroup, InspectKind};
use hp_editor::{ObjRef, Owner};
use hp_geom::Aabb;
use hp_shape::contact::{
    ContactLevels, ContactScene, MovingShape, Piece, Receiver, ReceiverId, ReceiverKind,
};
use hp_shape::extend::{self as ext, Target};

use super::place_contact::{sky_boxes, sky_material};
use super::place_scan;
use super::place_world as pw;

/// What the inspector looks for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct InspectOptions {
    pub(crate) kinds: Vec<InspectKind>,
    /// Gaps up to this one between brushes or models are reported.
    pub(crate) max_gap: f64,
    /// Beams that stop up to this far before a surface are reported.
    pub(crate) beam_gap: f64,
    /// Also coplanar faces between world and detail brushes (the compiler cuts those itself).
    pub(crate) all_coplanar: bool,
    /// Also props sunk into terrain, like trees and rocks.
    pub(crate) natural: bool,
}

impl Default for InspectOptions {
    fn default() -> Self {
        Self { kinds: InspectKind::ALL.to_vec(), max_gap: 0.25, beam_gap: 2.0, all_coplanar: false, natural: false }
    }
}

const TOLERANCE: f64 = 0.01;
/// A wall or a ceiling this close can hold a picture, a curtain or a hood.
const HOLD: f64 = 3.0;
/// A flat upright thing in the air this close to a wall belongs on it.
const OFF_WALL: f64 = 24.0;
/// Smaller lips come from the rounding of brush planes and cannot be seen.
const MIN_LIP: f64 = 0.05;
/// Faces that overlap less than this are not worth a line.
const MIN_AREA: f64 = 4.0;
const MAX_FINDINGS: usize = 5000;

struct Face {
    side: usize,
    n: DVec3,
    d: f64,
    poly: Vec<DVec3>,
    /// Drawn in the game (no tool texture).
    shown: bool,
}

struct Brush {
    id: u32,
    /// Brushes of one group are cut against each other by the compiler: 0 for the world and
    /// func_detail, the entity id for others.
    group: u32,
    name: String,
    faces: Vec<Face>,
    bounds: Aabb,
    ends: Vec<ext::BeamEnd>,
}

struct Prop {
    id: u32,
    /// A tree, plant or rock, by the name of its model or of the folder it is in.
    wild: bool,
    /// Falls by itself in the game.
    loose: bool,
    /// Turned to an odd angle against the ground.
    leans: bool,
    name: String,
    pieces: Vec<Piece>,
    forward: DVec3,
}

/// Everything the worker needs, without the editor.
pub(crate) struct InspectJob {
    pub(crate) serial: u64,
    opts: InspectOptions,
    brushes: Vec<Brush>,
    props: Vec<Prop>,
    scene: ContactScene,
    ground: Option<place_scan::MapScan>,
    /// The last grounding check of this map: only what changed since is scanned again.
    known: Option<Arc<place_scan::ScanMemory>>,
    terrain: std::collections::HashSet<ObjRef>,
}

fn tool(material: &str) -> bool {
    material.trim().replace('\\', "/").to_ascii_lowercase().starts_with("tools/")
}

pub(crate) fn prepare(state: &AppState, opts: InspectOptions) -> InspectJob {
    let doc = &state.doc;
    let scene = doc.scene();
    let rooms = sky_boxes(state);
    let in_sky = |p: DVec3| rooms.iter().any(|r| r.contains_point(p));
    let mut brushes = Vec::new();
    let mut receivers = Vec::new();
    let mut terrain = std::collections::HashSet::new();
    for (id, n) in scene.solids() {
        if !doc.is_solid_visible(*id) || in_sky(n.bounds.center()) || !n.geom.valid {
            continue;
        }
        let class = match n.owner {
            Owner::World => "worldspawn".to_owned(),
            Owner::Entity(e) => scene.entity(e).map(|x| x.entity.classname.clone()).unwrap_or_default(),
        };
        // Water, light shafts and other sheets without a body.
        if pw::non_solid_class(&class) || class.eq_ignore_ascii_case("func_illusionary") || n.solid.sides.iter().any(|s| sky_material(&s.material)) {
            continue;
        }
        let Some(o) = pw::solid_obj(state, *id, false) else { continue };
        let disp = o.kind == "displacement";
        let name = place_scan::label(&o);
        for m in o.meshes {
            let kind = if disp { ReceiverKind::Displacement } else { ReceiverKind::Brush };
            receivers.push(Receiver::new(ReceiverId::Solid(*id), kind, name.clone(), Piece::Mesh(Arc::new(m))));
        }
        if disp {
            terrain.insert(ObjRef::Solid(*id));
            continue;
        }
        let faces: Vec<Face> = n
            .geom
            .faces
            .iter()
            .map(|f| Face {
                side: f.side_index,
                n: f.plane.normal,
                d: f.plane.dist,
                poly: f.vertices.clone(),
                shown: n.solid.sides.get(f.side_index).is_some_and(|s| !tool(&s.material)),
            })
            .collect();
        if !faces.iter().any(|f| f.shown) {
            continue;
        }
        // Doors, lifts and other moving things need their clearance.
        if super::place_extend::moving(&class) {
            continue;
        }
        let detail = class.to_ascii_lowercase().starts_with("func_detail");
        brushes.push(Brush {
            id: *id,
            group: match n.owner {
                Owner::Entity(e) if !detail => e,
                _ => 0,
            },
            name,
            faces,
            bounds: n.bounds,
            ends: ext::beam_ends(&n.geom),
        });
    }
    let mut props = Vec::new();
    for (id, n) in scene.entities() {
        if scene.is_brush_entity(*id) || !doc.is_entity_visible(*id) || !place_scan::prop_entity(state, *id) {
            continue;
        }
        let Some(o) = pw::entity_obj(state, *id, false) else { continue };
        if o.origin.is_some_and(in_sky) {
            continue;
        }
        let pieces = super::place_contact::exact_models(state, &o);
        if pieces.is_empty() {
            continue;
        }
        let name = place_scan::label(&o);
        for p in &pieces {
            receivers.push(Receiver::new(ReceiverId::Entity(*id), ReceiverKind::Model, name.clone(), p.clone()));
        }
        // Parented props and ragdolls are placed by something else.
        if n.entity.get("parentname").is_none_or(str::is_empty) {
            let model = n.entity.get("model").unwrap_or_default();
            let class = n.entity.classname.to_ascii_lowercase();
            props.push(Prop {
                id: *id,
                wild: super::place_extend::natural(&name) || super::place_extend::natural(model) || name.contains("ragdoll"),
                loose: class.starts_with("prop_vehicle") || class.starts_with("prop_physics") && n.entity.get("spawnflags").and_then(|f| f.parse::<u32>().ok()).unwrap_or(0) & 8 == 0,
                name,
                pieces,
                forward: o.rotation().x_axis,
                leans: {
                    let r = o.rotation();
                    [r.x_axis, r.y_axis, r.z_axis].iter().map(|a| a.z.abs()).fold(0.0, f64::max) < 0.996
                },
            });
        }
    }
    let all = Aabb::new(DVec3::splat(-1.0e6), DVec3::splat(1.0e6));
    let empty = MovingShape::from_points(&[]);
    let ground = opts
        .kinds
        .iter()
        .any(|k| matches!(k, InspectKind::Floating | InspectKind::Buried))
        .then(|| place_scan::prepare_map_scan(state));
    InspectJob {
        serial: doc.content_serial(),
        scene: ContactScene::new(empty, receivers, all, opts.max_gap.max(HOLD * 1.5), ContactLevels::default()),
        opts,
        brushes,
        props,
        ground,
        known: place_scan::remembered_scan(&place_scan::MemoryKey::of(state)),
        terrain,
    }
}

/// Runs the checks. `None` when cancelled.
pub(crate) fn run(job: InspectJob, fs: Option<&hp_fs::GameFs>, cancel: &AtomicBool) -> Option<Vec<InspectFinding>> {
    let InspectJob { opts, brushes, props, scene, ground, known, terrain, .. } = job;
    let start = std::time::Instant::now();
    let wants = |k: InspectKind| opts.kinds.contains(&k);
    let mut out: Vec<InspectFinding> = Vec::new();
    let ids: HashMap<u32, &Prop> = props.iter().map(|p| (p.id, p)).collect();
    if let Some(g) = ground {
        let (problems, _) = place_scan::run_map_scan_since(g, fs, cancel, known.as_deref())?;
        let mut first = Vec::new();
        for p in problems {
            let kind = match p.code {
                "floating_object" => InspectKind::Floating,
                "sunk_object" => InspectKind::Buried,
                _ => continue,
            };
            let Some(ObjRef::Entity(id)) = p.objects.first().copied() else { continue };
            let Some(prop) = ids.get(&id).filter(|_| wants(kind)) else { continue };
            let wild = |o: &ObjRef| ids.get(&o.id()).is_some_and(|q| matches!(o, ObjRef::Entity(_)) && q.wild);
            if !opts.natural && p.objects.iter().any(wild) {
                continue;
            }
            first.extend(ground_finding(prop, &p, kind, &terrain, opts.natural));
        }
        if !opts.natural {
            first.retain_mut(|f| {
                let Some(p) = f.objects.first().and_then(|o| ids.get(&o.id())) else { return true };
                match f.kind {
                    InspectKind::Floating => match hold(&scene, p, f.value) {
                        Hold::Held => false,
                        Hold::OffWall(gap, at, n, id, other) => {
                            f.kind = InspectKind::WallGap;
                            f.objects = vec![ObjRef::Entity(p.id), obj_of(id)];
                            (f.value, f.at, f.normal, f.other, f.fixable) = (gap, at, n, other, true);
                            true
                        }
                        Hold::Free => true,
                    },
                    InspectKind::Buried => !meant_in(&scene, p, f),
                    _ => true,
                }
            });
        }
        out.extend(first);
    }
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let ground_ms = start.elapsed().as_millis();
    let grounded: std::collections::HashSet<u32> =
        out.iter().filter_map(|f| f.objects.first()).map(|o| o.id()).collect();
    use rayon::prelude::*;
    let work = || {
        let mut found: Vec<InspectFinding> = Vec::new();
        let mut last = std::time::Instant::now();
        let mut phase = |name: &str, n: usize| {
            log::info!("contact inspector: {name} {} ms, {n} findings", last.elapsed().as_millis());
            last = std::time::Instant::now();
        };
        if wants(InspectKind::Unsupported) || wants(InspectKind::ModelGap) {
            found.par_extend(props.par_iter().filter(|p| !grounded.contains(&p.id)).flat_map_iter(|p| {
                if cancel.load(Ordering::Relaxed) { Vec::new() } else { prop_findings(&scene, p, &opts) }
            }));
        }
        phase("props", found.len());
        if wants(InspectKind::BeamGap) {
            found.par_extend(brushes.par_iter().flat_map_iter(|b| {
                if cancel.load(Ordering::Relaxed) { Vec::new() } else { beam_findings(&scene, b, &opts) }
            }));
        }
        phase("beams", found.len());
        let pairs = near_pairs(&brushes, opts.max_gap);
        found.par_extend(pairs.par_iter().flat_map_iter(|(a, b)| {
            if cancel.load(Ordering::Relaxed) {
                Vec::new()
            } else {
                pair_findings(&scene, &brushes[*a], &brushes[*b], &opts)
            }
        }));
        phase("brush pairs", found.len());
        found
    };
    let found = match hp_sched::builder("hp-inspect", hp_sched::background_threads(), hp_sched::Level::Idle).build() {
        Ok(pool) => pool.install(work),
        Err(_) => work(),
    };
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    out.extend(found);
    // A beam that stops short is one finding, not also a brush gap on the same pair.
    let beams: std::collections::HashSet<String> = out
        .iter()
        .filter(|f| f.kind == InspectKind::BeamGap)
        .map(|f| f.key().replacen("beam_gap", "brush_gap", 1))
        .collect();
    out.retain(|f| f.kind != InspectKind::BrushGap || !beams.contains(&f.key()));
    let mut seen = std::collections::HashSet::new();
    out.sort_by(|a, b| a.kind.cmp(&b.kind).then(b.value.abs().total_cmp(&a.value.abs())));
    out.retain(|f| wants(f.kind) && seen.insert(f.key()));
    out.truncate(MAX_FINDINGS);
    if !opts.natural {
        group(&mut out);
    }
    log::info!(
        "contact inspector: {} props, {} brushes, {} findings; grounding {ground_ms} ms, contacts {} ms",
        props.len(),
        brushes.len(),
        out.len(),
        start.elapsed().as_millis() - ground_ms
    );
    Some(out)
}

/// A floating or sunk prop of the grounding check (its numbers are in the problem already).
fn ground_finding(
    p: &Prop,
    problem: &hp_editor::Problem,
    kind: InspectKind,
    terrain: &std::collections::HashSet<ObjRef>,
    natural: bool,
) -> Option<InspectFinding> {
    let b = p.pieces.iter().map(Piece::loose_bounds).fold(Aabb::EMPTY, |a, x| a.union(&x));
    let d: f64 = problem.arg(1).parse().ok()?;
    let buried = kind == InspectKind::Buried;
    // Trees, rocks and posts are sunk into terrain on purpose; only a prop that is mostly
    // gone, or one in a floor or a table, is worth a line.
    let in_terrain = problem.objects.get(1).is_some_and(|o| terrain.contains(o));
    if buried && in_terrain && !natural && d < b.size().z * 0.6 {
        return None;
    }
    if p.loose && !natural {
        return None;
    }
    // Posts and signs stand in the ground.
    let post = ["post", "sign", "delineator", "bollard", "fence", "pole", "pier", "pylon", "_tap", "faucet", "sink", "connect"];
    if buried && !natural && post.iter().any(|w| p.name.to_ascii_lowercase().contains(w)) {
        return None;
    }
    // A pine cone in a tree, a lantern on a rope: far up for its size is not a slip.
    if !buried && !natural && d > 24.0 && d > b.size().z * 4.0 {
        return None;
    }
    if buried && !natural && d < 1.0 {
        return None;
    }
    // Deep inside another model: crowns of trees that grow through each other, not a floor.
    if buried && !natural && !problem.fixable && !in_terrain {
        return None;
    }
    let hangs = ["ceiling", "chandelier", "pendant"].iter().any(|w| p.name.to_ascii_lowercase().contains(w));
    if !buried && hangs {
        return None;
    }
    Some(InspectFinding {
        kind,
        objects: problem.objects.clone(),
        side: None,
        at: DVec3::new(b.center().x, b.center().y, b.min.z + if buried { d } else { 0.0 }),
        normal: DVec3::Z,
        value: if buried { -d } else { d },
        name: p.name.clone(),
        other: problem.arg(2).to_owned(),
        fixable: problem.fixable,
        group: None,
    })
}

/// Findings that belong in one line: the same model as high or as deep (or the same joint
/// between beams) three times or more, which is mostly how the map is meant, and those up to
/// one unit, which are hard to see.
fn group(list: &mut [InspectFinding]) {
    let key = |f: &InspectFinding| {
        let what = f.name.rsplit_once('(').map_or("", |x| x.1).trim_end_matches(')').to_owned();
        InspectGroup::Same { kind: f.kind, what, hundredths: (f.value * 50.0).round() as i64 * 2 }
    };
    let counts = |f: &InspectFinding| {
        matches!(f.kind, InspectKind::Floating | InspectKind::Buried | InspectKind::WallGap | InspectKind::BeamGap)
    };
    let mut count: HashMap<InspectGroup, usize> = HashMap::new();
    for f in list.iter().filter(|f| counts(f)) {
        *count.entry(key(f)).or_insert(0) += 1;
    }
    for f in list {
        let k = key(f);
        f.group = if counts(f) && count[&k] >= 3 {
            Some(k)
        } else if f.value.abs() <= 1.0 && !matches!(f.kind, InspectKind::Coplanar | InspectKind::Unsupported) {
            Some(InspectGroup::Small)
        } else {
            None
        };
    }
}

enum Hold {
    /// By a wall beside it, a ceiling above it, or something it stands on after all.
    Held,
    /// A flat thing in the air in front of a wall: how far, where, the wall's normal and the wall.
    OffWall(f64, DVec3, DVec3, ReceiverId, String),
    Free,
}

/// What keeps a prop up that has nothing under it for `drop` units.
fn hold(scene: &ContactScene, p: &Prop, drop: f64) -> Hold {
    let shape = MovingShape::new(&p.pieces);
    let size = shape.bounds().size().max_element();
    let s = scene.with_moving(shape, vec![ReceiverId::Entity(p.id)]);
    let big = |i: usize| {
        s.receiver(i).is_some_and(|r| r.kind != ReceiverKind::Model || r.bounds().size().max_element() > size * 1.5)
    };
    let held = s.probe(&DMat4::IDENTITY).contacts.iter().any(|c| {
        (big(c.receiver) && c.distance <= HOLD.min(drop) && c.normal.z < 0.3) || c.distance.abs() <= TOLERANCE * 2.0
    });
    if held {
        return Hold::Held;
    }
    let cloth = ["curtain", "drape", "blind", "banner", "flag"];
    if cloth.iter().any(|w| p.name.to_ascii_lowercase().contains(w)) {
        return Hold::Held;
    }
    match off_wall(&s, p.forward, size) {
        Some((gap, at, n, i)) if gap < drop => {
            let r = &s.receivers()[i];
            Hold::OffWall(gap, at, n, r.id, r.label.clone())
        }
        _ => Hold::Free,
    }
}

/// The wall right behind a flat upright thing: how far, where, its normal, its receiver.
fn off_wall(s: &ContactScene, forward: DVec3, size: f64) -> Option<(f64, DVec3, DVec3, usize)> {
    let f = DVec3::new(forward.x, forward.y, 0.0).try_normalize()?;
    let verts = s.moving().mesh().used_vertices();
    let width = |d: DVec3| {
        let (a, b) = verts.iter().map(|v| v.dot(d)).fold((f64::MAX, f64::MIN), |a, x| (a.0.min(x), a.1.max(x)));
        b - a
    };
    let side = f.cross(DVec3::Z);
    let thin = if width(f) < width(side) { f } else { side };
    if width(thin) > width(thin.cross(DVec3::Z)).min(width(DVec3::Z)) * 0.4 {
        return None;
    }
    [thin, -thin]
        .into_iter()
        .filter_map(|d| s.cast(&DMat4::IDENTITY, d, OFF_WALL))
        .filter(|h| h.normal.z.abs() < 0.3)
        .filter(|h| {
            s.receiver(h.receiver)
                .is_some_and(|r| r.kind != ReceiverKind::Model || r.bounds().size().max_element() > size * 1.5)
        })
        .min_by(|a, b| a.t.total_cmp(&b.t))
        .map(|h| (h.t, h.point, h.normal, h.receiver))
}

/// Sunk on purpose: a pile in a pile of the same model, a leaning thing, or one that stands on
/// the ground among something else it goes into.
fn meant_in(scene: &ContactScene, p: &Prop, f: &InspectFinding) -> bool {
    let model = |n: &str| n.rsplit_once('(').map(|x| x.1.to_owned());
    if model(&f.name).is_some_and(|m| model(&f.other) == Some(m)) || p.leans {
        return true;
    }
    if !f.other.starts_with("prop_") {
        return false;
    }
    let s = scene.with_moving(MovingShape::new(&p.pieces), vec![ReceiverId::Entity(p.id)]);
    s.probe(&DMat4::IDENTITY).contacts.iter().any(|c| {
        c.kind != ReceiverKind::Model && c.normal.z > 0.7 && c.distance.abs() <= HOLD * 1.5
    })
}

fn obj_of(id: ReceiverId) -> ObjRef {
    match id {
        ReceiverId::Solid(i) => ObjRef::Solid(i),
        ReceiverId::Entity(i) => ObjRef::Entity(i),
    }
}

fn prop_findings(scene: &ContactScene, p: &Prop, o: &InspectOptions) -> Vec<InspectFinding> {
    let mut out = Vec::new();
    let shape = MovingShape::new(&p.pieces);
    let b = shape.bounds();
    let size = b.size();
    let s = scene.with_moving(shape, vec![ReceiverId::Entity(p.id)]);
    let i = DMat4::IDENTITY;
    let make = |kind, id: ReceiverId, at, normal, value, other: &str| InspectFinding {
        kind,
        objects: vec![ObjRef::Entity(p.id), obj_of(id)],
        side: None,
        at,
        normal,
        value,
        name: p.name.clone(),
        other: other.to_owned(),
        fixable: true,
        group: None,
    };
    let made = |n: &str| !super::place_extend::natural(n);
    if o.kinds.contains(&InspectKind::ModelGap) && size.max_element() >= 64.0 && !p.wild {
        // Every pair once.
        let want = |r: &Receiver| {
            r.kind == ReceiverKind::Model
                && r.id.id() > p.id
                && r.bounds().size().max_element() >= 64.0
                && made(&r.label)
        };
        for (k, d, at, n) in s.gaps(&i, o.max_gap, want) {
            if let Some(r) = s.receiver(k).filter(|_| d > TOLERANCE * 2.0) {
                out.push(make(InspectKind::ModelGap, r.id, at, n, d, &r.label));
            }
        }
    }
    if o.kinds.contains(&InspectKind::Unsupported)
        && size.max_element() <= 256.0
        && !p.wild
    {
        let feet = s.feet(DVec3::NEG_Z, p.forward);
        if feet.len() < 3 {
            return out;
        }
        let g = s.supports(&i, &feet, DVec3::NEG_Z, 64.0);
        // Embedded on purpose: the ground around it carries it.
        if g.iter().any(|x| x.distance.is_some_and(|d| d < -1.0)) {
            return out;
        }
        let holds: Vec<DVec2> = g
            .iter()
            .filter(|x| x.distance.is_some_and(|d| d < 0.25))
            .map(|x| x.point.truncate())
            .collect();
        let free = g.iter().filter(|x| x.distance.is_none_or(|d| d > 1.0)).max_by(|a, b| {
            a.distance.unwrap_or(64.0).total_cmp(&b.distance.unwrap_or(64.0))
        });
        // Standing on something, with a foot in the air, and the weight not over the feet
        // that carry; props held from the side or above are left alone.
        if let Some(free) = free
            && !holds.is_empty()
            && !over(&holds, s.moving().weight_point().truncate(), size.truncate().max_element() * 0.05)
            && !s.rest(&i, &feet, DVec3::NEG_Z).stable
            && !s.probe(&i).contacts.iter().any(|c| c.distance < 0.25 && c.normal.z < 0.5)
        {
            let id = g.iter().find_map(|x| x.receiver).unwrap_or(ReceiverId::Entity(p.id));
            let other = s.receivers().iter().find(|r| r.id == id).map(|r| r.label.clone()).unwrap_or_default();
            out.push(make(
                InspectKind::Unsupported,
                id,
                free.point,
                DVec3::Z,
                free.distance.unwrap_or(64.0),
                &other,
            ));
        }
    }
    out
}

/// True when `p` lies over the outline of the points (or within `slack` of it).
fn over(points: &[DVec2], p: DVec2, slack: f64) -> bool {
    let h = hp_shape::hull_2d(points);
    if h.len() < 3 {
        let (a, b) = (h[0], h[h.len() - 1]);
        return hp_geom::point_segment_distance_2d(p, a, b) <= slack;
    }
    (0..h.len()).all(|i| {
        let e = h[(i + 1) % h.len()] - h[i];
        e.perp_dot(p - h[i]) >= -slack * e.length()
    })
}

fn beam_findings(scene: &ContactScene, b: &Brush, o: &InspectOptions) -> Vec<InspectFinding> {
    let mut out = Vec::new();
    let Some(long) = b.ends.first() else { return out };
    let other = b.ends.iter().filter(|e| e.axis.dot(long.axis).abs() < 0.9).map(|e| e.length).fold(0.0, f64::max);
    if other <= 0.0 || other > 48.0 || long.length < other * 3.0 {
        return out;
    }
    let me = [ReceiverId::Solid(b.id)];
    for end in b.ends.iter().filter(|e| e.axis.dot(long.axis).abs() > 0.9999) {
        if scene.inside_brush(end.center + end.axis * 0.05, &me) || scene.inside_brush(end.center - end.axis * 0.05, &me) {
            continue;
        }
        let way = Aabb::from_points(end.corners.iter().flat_map(|c| [*c, *c + end.axis * o.beam_gap])).expand(0.5);
        let targets: Vec<Target> = scene
            .receivers_in(&way)
            .into_iter()
            .filter_map(|i| scene.receiver(i))
            .filter(|r| r.id != me[0] && !super::place_extend::moving(&r.label) && (r.kind != ReceiverKind::Model || !super::place_extend::natural(&r.label)))
            .map(|r| Target { id: r.id, kind: r.kind, mesh: r.mesh(), bvh: r.bvh() })
            .collect();
        let patches = ext::first_layer(end, ext::surface_ahead(end, &targets, 0.02, o.beam_gap));
        let outline = hp_geom::polygon_area_vector(&end.corners).dot(end.axis).abs();
        if patches.iter().map(|p| p.area).sum::<f64>() < outline * 0.5 {
            continue;
        }
        let height = |p: DVec3| (p - end.center).dot(end.normal) / end.axis.dot(end.normal);
        let gaps = patches.iter().flat_map(|p| p.points.iter()).map(|p| height(*p));
        let (lo, hi) = gaps.fold((f64::MAX, f64::MIN), |a, g| (a.0.min(g), a.1.max(g)));
        // Touching somewhere is a joint; far for its thickness is a free end.
        if lo <= TOLERANCE * 2.0 || lo > (other * 0.5).max(2.0) {
            continue;
        }
        let near = patches.iter().max_by(|a, b| a.area.total_cmp(&b.area)).map(|p| (p.id, p.normal));
        let Some((id, normal)) = near else { continue };
        let label = scene.receivers().iter().find(|r| r.id == id).map(|r| r.label.clone()).unwrap_or_default();
        out.push(InspectFinding {
            kind: InspectKind::BeamGap,
            objects: vec![ObjRef::Solid(b.id), obj_of(id)],
            side: Some(end.side),
            at: end.center,
            normal,
            value: hi,
            name: b.name.clone(),
            other: label,
            fixable: true,
            group: None,
        });
    }
    out
}

fn near_pairs(brushes: &[Brush], gap: f64) -> Vec<(usize, usize)> {
    let mut order: Vec<usize> = (0..brushes.len()).collect();
    order.sort_by(|a, b| brushes[*a].bounds.min.x.total_cmp(&brushes[*b].bounds.min.x));
    let mut out = Vec::new();
    for (k, &a) in order.iter().enumerate() {
        let r = brushes[a].bounds.expand(gap);
        for &b in &order[k + 1..] {
            if brushes[b].bounds.min.x > r.max.x {
                break;
            }
            if r.intersects(&brushes[b].bounds) {
                out.push((a, b));
            }
        }
    }
    out
}

/// The overlap of two face outlines, on the plane of the first.
fn common(a: &Face, b: &Face, grow: f64) -> (Vec<DVec3>, f64) {
    let mut poly = a.poly.clone();
    for i in 0..b.poly.len() {
        let (p, q) = (b.poly[i], b.poly[(i + 1) % b.poly.len()]);
        let Some(mut w) = hp_geom::Plane::from_normal_point((q - p).cross(b.n), p) else { continue };
        if w.distance(b.poly[(i + 2) % b.poly.len()]) > 0.0 {
            w = w.flip();
        }
        poly = hp_geom::clip_polygon(&poly, &w.offset(grow), 1e-6).1;
        if poly.len() < 3 {
            return (Vec::new(), 0.0);
        }
    }
    let area = hp_geom::polygon_area_vector(&poly).length();
    (poly, area)
}

fn pair_findings(scene: &ContactScene, a: &Brush, b: &Brush, o: &InspectOptions) -> Vec<InspectFinding> {
    let mut out: Vec<InspectFinding> = Vec::new();
    let me = [ReceiverId::Solid(a.id), ReceiverId::Solid(b.id)];
    let mid = |p: &[DVec3]| p.iter().copied().sum::<DVec3>() / p.len().max(1) as f64;
    let mut add = |kind, first: &Brush, second: &Brush, side, at, normal, value, fixable| {
        out.push(InspectFinding {
            kind,
            objects: vec![ObjRef::Solid(first.id), ObjRef::Solid(second.id)],
            side: Some(side),
            at,
            normal,
            value,
            name: first.name.clone(),
            other: second.name.clone(),
            fixable,
            group: None,
        });
    };
    let mut gap: Option<(f64, DVec3, &Face, &Face)> = None;
    let mut touching = false;
    for f in &a.faces {
        for g in &b.faces {
            let dot = f.n.dot(g.n);
            if dot < -(1.0 - 1e-6) {
                let d = -g.d - f.d;
                if d.abs() > o.max_gap {
                    continue;
                }
                let (poly, area) = common(f, g, 0.0);
                if area < MIN_AREA {
                    continue;
                }
                if d <= TOLERANCE {
                    touching = true;
                } else if gap.as_ref().is_none_or(|x| area > x.0) {
                    let at = mid(&poly);
                    // Filled by a third brush: not a gap.
                    if !scene.inside_brush(at + f.n * (d * 0.5), &me) {
                        gap = Some((area, at, f, g));
                    }
                }
            } else if dot > 1.0 - 1e-6 && f.shown && g.shown {
                // Nearly parallel is a bend (a curved road), not a lip.
                let parallel = f.n.distance(g.n) < 1e-5;
                let d = g.d - f.d;
                if d.abs() <= TOLERANCE {
                    if o.all_coplanar || a.group != b.group {
                        let (poly, area) = common(f, g, 0.0);
                        if area >= MIN_AREA && !scene.inside_brush(mid(&poly) + f.n * 0.05, &me) {
                            add(InspectKind::Coplanar, a, b, f.side, mid(&poly), f.n, area, false);
                        }
                    }
                } else if parallel && d.abs() >= MIN_LIP && d.abs() <= o.max_gap {
                    // Side by side with a small lip between them.
                    let (_, inner) = common(f, g, 0.0);
                    let (poly, wide) = common(f, g, 0.5);
                    if inner < MIN_AREA && wide > 4.0 {
                        let at = mid(&poly);
                        if !scene.inside_brush(at + f.n * (d.abs() + 0.05), &me) {
                            let (x, y, side) = if d > 0.0 { (a, b, f.side) } else { (b, a, g.side) };
                            add(InspectKind::Misaligned, x, y, side, at, f.n, d.abs(), true);
                        }
                    }
                }
            }
        }
    }
    if let Some((_, at, f, g)) = gap
        && !touching
    {
        let d = -g.d - f.d;
        let end = |b: &Brush, s: usize| b.ends.iter().any(|e| e.side == s);
        // The smaller brush grows, when its face can.
        let small = a.bounds.volume() <= b.bounds.volume();
        let (x, y, s, n) = if (small && end(a, f.side)) || !end(b, g.side) { (a, b, f.side, g.n) } else { (b, a, g.side, f.n) };
        add(InspectKind::BrushGap, x, y, s, at, n, d, end(x, s));
    }
    out
}

/// Corrects one finding the way its kind asks for, in one undo step.
pub(crate) fn fix(state: &mut AppState, f: &InspectFinding, label: &str, dry: bool) -> Result<(), String> {
    use super::place_precise::{Command, Options, run as precise};
    let first = *f.objects.first().ok_or("no object")?;
    if !f.fixable {
        return Err("this finding has no automatic correction".to_owned());
    }
    match f.kind {
        InspectKind::Floating
        | InspectKind::Buried
        | InspectKind::Unsupported
        | InspectKind::ModelGap
        | InspectKind::WallGap => {
            // What hangs on a wall or a ceiling never goes down to the floor.
            if f.kind == InspectKind::Floating
                && let Some(s) = super::place_precise::scene_for(state, &[first], &Options::default(), None)
                && let Some(why) = super::place_precise::hangs_on_wall(&s, f.value + 1.0)
            {
                return Err(why);
            }
            let (cmd, dir) = match f.kind {
                InspectKind::WallGap => (Command::MakeContact, Some(-f.normal)),
                InspectKind::Unsupported => (Command::Balance, None),
                InspectKind::ModelGap => (Command::MakeContact, Some(-f.normal)),
                _ => (Command::Settle, None),
            };
            let r = precise(state, &[first], cmd, &Options { dir, ..Options::default() }, label, dry)?;
            match r.iter().find_map(|u| u.stayed.clone()) {
                Some(e) => Err(e),
                None => Ok(()),
            }
        }
        InspectKind::BeamGap | InspectKind::BrushGap => {
            let (ObjRef::Solid(solid), Some(side)) = (first, f.side) else { return Err("no face".to_owned()) };
            let o = super::place_extend::ExtendOptions {
                pick: super::place_extend::EndPick::Face(hp_editor::FaceRef { solid, side }),
                max: f.value + 2.0,
                // Asked for on this very pair.
                include_props: true,
                ..Default::default()
            };
            let plan = super::place_extend::plan(state, &[first], &o)?;
            if let Some((_, e)) = plan.stayed.first() {
                return Err(e.clone());
            }
            if dry {
                return Ok(());
            }
            state.doc.replace_solid_sides(label, plan.changes).map_err(|e| e.to_string())
        }
        InspectKind::Misaligned => {
            // The lower face comes up to the higher one: only that side of the brush changes.
            let (ObjRef::Solid(solid), Some(side)) = (first, f.side) else { return Err("no face".to_owned()) };
            let n = state.doc.scene().solid(solid).ok_or("the brush is gone")?;
            let end = ext::beam_ends(&n.geom)
                .into_iter()
                .find(|e| e.side == side)
                .ok_or("this face cannot be moved without changing the others")?;
            let plane = hp_geom::Plane { normal: end.normal, dist: end.normal.dot(end.center) + f.value };
            let sides = ext::extended(&n.solid.sides, &n.geom, &end, &plane, None).map_err(|e| e.message().to_owned())?;
            if dry {
                return Ok(());
            }
            state.doc.replace_solid_sides(label, vec![(solid, sides)]).map_err(|e| e.to_string())
        }
        InspectKind::Coplanar => Err("move one of the two faces by hand: only you know which one is meant".to_owned()),
    }
}

/// The lines that stand for several findings, with how many and the first of each.
pub(crate) fn groups(list: &[InspectFinding]) -> std::collections::BTreeMap<InspectGroup, (usize, usize)> {
    let mut out = std::collections::BTreeMap::new();
    for (i, f) in list.iter().enumerate() {
        if let Some(g) = &f.group {
            out.entry(g.clone()).or_insert((0, i)).0 += 1;
        }
    }
    out
}

/// Puts the result where the panel and the tools read it.
pub(crate) fn store(state: &mut AppState, serial: u64, found: Vec<InspectFinding>, millis: u64) {
    let i = &mut state.runtime.precision.inspect;
    i.running = false;
    i.findings = found;
    i.serial = Some(serial);
    i.selected = None;
    i.millis = millis;
}

/// Marks a finding as intended for this map (or takes it back); kept in the map's sidecar.
pub(crate) fn accept(state: &mut AppState, key: &str, on: bool) {
    let mut a: hp_app::runtime::AcceptedContacts = state.sidecar.get();
    let changed = if on { a.keys.insert(key.to_owned()) } else { a.keys.remove(key) };
    if changed {
        state.sidecar.set(&a);
    }
}

pub(crate) fn accepted(state: &AppState) -> std::collections::BTreeSet<String> {
    state.sidecar.get::<hp_app::runtime::AcceptedContacts>().keys
}

/// Count per kind of those listed one by one.
pub(crate) fn totals(list: &[InspectFinding]) -> HashMap<InspectKind, usize> {
    let mut out = HashMap::new();
    for f in list.iter().filter(|f| f.group.is_none()) {
        *out.entry(f.kind).or_insert(0) += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::semantic_tests::ok;
    use super::*;
    use serde_json::json;

    fn block(s: &mut AppState, mut min: [f64; 3], mut max: [f64; 3]) -> u32 {
        // Far from what the test map holds.
        min[0] += 5000.0;
        max[0] += 5000.0;
        let b = ok(s, "create_primitive", json!({ "min": min, "max": max, "material": "BRICK/BRICKWALL001A" }));
        b["solid_ids"][0].as_u64().unwrap() as u32
    }

    fn scan(s: &AppState) -> Vec<InspectFinding> {
        let job = prepare(s, InspectOptions { all_coplanar: true, beam_gap: 8.0, ..InspectOptions::default() });
        let mut f = run(job, None, &AtomicBool::new(false)).expect("not cancelled");
        f.retain(|x| x.at.x > 3000.0);
        f
    }

    #[test]
    fn gaps_lips_and_coplanar_faces_are_found_and_corrected() {
        let mut s = hp_app::testing::test_state();
        let floor = block(&mut s, [-200.0, -200.0, -16.0], [200.0, 200.0, 0.0]);
        assert!(scan(&s).is_empty(), "{:?}", scan(&s));
        let beam = block(&mut s, [0.0, 0.0, 3.0], [8.0, 8.0, 100.0]);
        let wall = block(&mut s, [100.0, -64.0, 0.25], [116.0, 64.0, 100.0]);
        let tile = block(&mut s, [-300.0, -200.0, -16.0], [-200.0, 200.0, -0.25]);
        let f = scan(&s);
        let of = |k: InspectKind| f.iter().filter(|x| x.kind == k).collect::<Vec<_>>();
        let b = of(InspectKind::BeamGap);
        assert_eq!((b.len(), b[0].value, b[0].objects[0]), (1, 3.0, ObjRef::Solid(beam)), "{f:?}");
        let g = of(InspectKind::BrushGap);
        assert_eq!((g.len(), g[0].value, g[0].objects[0]), (1, 0.25, ObjRef::Solid(wall)), "{f:?}");
        let m = of(InspectKind::Misaligned);
        assert_eq!((m.len(), m[0].value), (1, 0.25), "{f:?}");
        assert_eq!(m[0].objects, vec![ObjRef::Solid(tile), ObjRef::Solid(floor)]);
        for x in &f {
            fix(&mut s, x, "Correct", false).unwrap_or_else(|e| panic!("{:?}: {e}", x.kind));
        }
        let left = scan(&s);
        assert!(left.is_empty(), "{left:?}");
        block(&mut s, [50.0, 50.0, -8.0], [90.0, 90.0, 0.0]);
        let f = scan(&s);
        let c: Vec<_> = f.iter().filter(|x| x.kind == InspectKind::Coplanar).collect();
        assert_eq!((c.len(), c[0].value), (1, 1600.0), "{f:?}");
    }

    #[test]
    fn a_joint_used_all_over_the_map_is_one_line() {
        let mut s = hp_app::testing::test_state();
        block(&mut s, [-200.0, -200.0, -16.0], [200.0, 200.0, 0.0]);
        for x in [0.0, 40.0] {
            block(&mut s, [x, 0.0, 1.0], [x + 8.0, 8.0, 100.0]);
        }
        let beams = |s: &AppState| {
            let f = scan(s);
            let of = |g: fn(&Option<InspectGroup>) -> bool| {
                f.iter().filter(|f| f.kind == InspectKind::BeamGap && g(&f.group)).count()
            };
            (of(|g| matches!(g, Some(InspectGroup::Same { .. }))), of(|g| !matches!(g, Some(InspectGroup::Same { .. }))))
        };
        assert_eq!(beams(&s), (0, 2));
        block(&mut s, [80.0, 0.0, 1.0], [88.0, 8.0, 100.0]);
        assert_eq!(beams(&s), (3, 0));
        block(&mut s, [120.0, 0.0, 1.3], [128.0, 8.0, 100.0]);
        assert_eq!(beams(&s), (3, 1));
    }

    #[test]
    fn a_picture_in_front_of_its_wall_goes_to_the_wall_and_a_box_stays_free() {
        let wall = Receiver::new(
            ReceiverId::Solid(1),
            ReceiverKind::Brush,
            "worldspawn #1".into(),
            Piece::Mesh(Arc::new(hp_shape::TriMesh::convex_box(DVec3::new(-100.0, 0.0, 0.0), DVec3::new(100.0, 8.0, 200.0), 0))),
        );
        let all = Aabb::new(DVec3::splat(-1.0e6), DVec3::splat(1.0e6));
        let scene = ContactScene::new(MovingShape::from_points(&[]), vec![wall], all, HOLD, ContactLevels::default());
        let prop = |a: [f64; 3], b: [f64; 3]| Prop {
            id: 7,
            wild: false,
            loose: false,
            leans: false,
            name: "prop_static #7 (art)".into(),
            pieces: vec![Piece::Mesh(Arc::new(hp_shape::TriMesh::convex_box(a.into(), b.into(), 0)))],
            forward: DVec3::X,
        };
        let picture = |gap: f64| prop([-20.0, -1.0 - gap, 80.0], [20.0, -gap, 110.0]);
        match hold(&scene, &picture(7.0), 80.0) {
            Hold::OffWall(d, _, n, id, _) => assert!((d - 7.0).abs() < 1e-9 && n.y < -0.99 && id == ReceiverId::Solid(1)),
            _ => panic!("belongs on the wall"),
        }
        assert!(matches!(hold(&scene, &picture(1.0), 80.0), Hold::Held));
        assert!(matches!(hold(&scene, &prop([-10.0, -27.0, 80.0], [10.0, -7.0, 100.0]), 80.0), Hold::Free));
    }

    #[test]
    fn accepted_places_are_remembered_by_objects() {
        let mut s = hp_app::testing::test_state();
        accept(&mut s, "beam_gap:s1+s2", true);
        assert!(accepted(&s).contains("beam_gap:s1+s2"));
        accept(&mut s, "beam_gap:s1+s2", false);
        assert!(accepted(&s).is_empty());
    }
}
