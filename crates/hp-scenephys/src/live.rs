//! The physics of a scene that is playing.
//!
//! Nothing is built until an input needs it (EnableMotion, Break, Explode, ForceSpawn, a death). Collision is loaded
//! around the bodies as they move, so a big map costs what the bodies can reach. Time runs in fixed steps and every
//! list is walked in the order of the entity ids: the same inputs at the same times give the same result.
//!
//! The numbers follow SDK 2013: `props.cpp`, `physobj.cpp`, `explode.cpp`, `env_entity_maker.cpp`,
//! `point_template.cpp`, `takedamageinfo.cpp` and vbsp's `ivp.cpp`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use glam::{DMat4, DVec3};
use hp_editor::{Document, Owner, Scene, SolidNode};
use hp_geom::Aabb;
use hp_physics::{Body, BodyId, STEP, Settings, Simulation, Transform};
use hp_seq::actor::ActorPose;
use hp_vmf::{Entity, Id};

use crate::build::{self, ModelBody, Ragdoll};

/// `sv_gravity`.
const GRAVITY: f64 = 600.0;
/// Collision triangles one scene may load; what is further from the bodies is left out and counted.
pub const MAX_TRIANGLES: usize = 250_000;
/// Moving things one scene may have.
pub const MAX_BODIES: usize = 256;
/// How far around a body collision is loaded.
const REACH: DVec3 = DVec3::new(384.0, 384.0, 192.0);
const REACH_DOWN: f64 = 1024.0;
/// New collision is loaded when a body comes this close to the end of what it has.
const MARGIN: f64 = 48.0;
/// Past this a body has left the world.
const WORLD: f64 = 32768.0;
/// `VPHYSICS_MAX_MASS` and the density of the `default` surface.
const MAX_MASS: f64 = 50_000.0;
const DEFAULT_DENSITY: f64 = 2000.0;
const CUBIC_METERS: f64 = 0.0254 * 0.0254 * 0.0254;

const SF_PROP_ASLEEP: i64 = 0x1;
const SF_PROP_MOTION_DISABLED: i64 = 0x8;
const SF_PHYSBOX_ASLEEP: i64 = 0x1000;
const SF_PHYSBOX_MOTION_DISABLED: i64 = 0x8000;
const SF_TEMPLATE_KEEP: i64 = 0x1;
const SF_PHYSEXPLOSION_RADIAL: i64 = 0x4;
const SF_PHYSEXPLOSION_TEST_LOS: i64 = 0x8;
const SF_EXPLOSION_NO_DAMAGE: i64 = 0x1;
const SF_EXPLOSION_REPEATABLE: i64 = 0x2;

/// What the simulation reads: the map (never changed) and the game's files.
#[derive(Clone, Copy)]
pub struct Map<'a> {
    pub doc: &'a Document,
    pub scene: &'a Scene,
    pub fs: Option<&'a hp_fs::GameFs>,
}

impl<'a> Map<'a> {
    pub fn new(doc: &'a Document, fs: Option<&'a hp_fs::GameFs>) -> Self {
        Self { doc, scene: doc.scene(), fs }
    }
}

/// How an NPC dies. The default falls from where the map has it, in the model's own ragdoll pose.
#[derive(Clone, Debug, Default)]
pub struct Death {
    /// The model when the entity has no `model` key (the class decides).
    pub model: Option<String>,
    /// Where it stands now, when the scene moved it.
    pub placement: Option<DMat4>,
    /// The sequence and cycle (0 to 1) it is in.
    pub sequence: Option<(String, f32)>,
    /// Its speed at that moment, in units per second.
    pub velocity: DVec3,
    /// The push of the blow, in kg times units per second (the game's damage force).
    pub impulse: DVec3,
}

/// What the live physics holds and what it left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub bodies: usize,
    pub triangles: usize,
    /// Objects without collision because a limit was reached.
    pub left_out: usize,
    /// Models that cannot move: no usable `.phy`.
    pub skipped: Vec<String>,
}

struct Tracked {
    body: BodyId,
    /// Where the map has the entity.
    home: DMat4,
    motion: bool,
    /// Placed with "start asleep": wakes with an output.
    asleep: bool,
    radius: f64,
    covered: Aabb,
}

struct Mesh {
    bounds: Aabb,
    at: Transform,
}

#[derive(Default)]
struct Index {
    parent: BTreeMap<Id, Id>,
    children: BTreeMap<Id, Vec<Id>>,
    /// Props that are solid.
    props: Vec<Id>,
    /// Entities that only exist once their point_template spawns them.
    templated: HashSet<Id>,
}

#[derive(Default)]
pub struct LivePhysics {
    sim: Option<Simulation>,
    index: Option<Index>,
    next_body: BodyId,
    bodies: BTreeMap<Id, Tracked>,
    ragdolls: BTreeMap<Id, (Ragdoll, Aabb)>,
    meshes: BTreeMap<Id, Mesh>,
    /// Spawned things without physics, as a transform from their place in the map.
    placed: BTreeMap<Id, DMat4>,
    gone: BTreeSet<Id>,
    seen: HashSet<Id>,
    hidden: HashSet<Id>,
    moved: HashMap<Id, DMat4>,
    models: HashMap<String, Option<Arc<ModelBody>>>,
    rigs: HashMap<(String, u32), Option<Arc<hp_ragdoll::Rig>>>,
    /// Density and thickness of the surfaces of the game.
    surfaces: Option<HashMap<String, (f64, f64)>>,
    /// Explosions that happened and cannot happen again.
    spent: HashSet<Id>,
    blasts: Vec<Blast>,
    clock: f64,
    random: u64,
    outputs: Vec<(Id, &'static str)>,
    visibility: Vec<(Id, bool)>,
    report: Report,
}

impl std::fmt::Debug for LivePhysics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LivePhysics").field("started", &self.sim.is_some()).field("report", &self.report).finish()
    }
}

fn number(e: &Entity, key: &str) -> f64 {
    e.get(key).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite()).unwrap_or(0.0)
}

fn flag(e: &Entity, bit: i64) -> bool {
    number(e, "spawnflags") as i64 & bit != 0
}

fn name(e: &Entity, key: &str) -> Option<String> {
    e.get(key).map(|v| v.trim().to_ascii_lowercase()).filter(|v| !v.is_empty())
}

fn vector(e: &Entity, key: &str) -> DVec3 {
    let v: Vec<f64> = e.get(key).unwrap_or("").split_whitespace().filter_map(|v| v.parse().ok()).collect();
    let at = |i: usize| v.get(i).copied().filter(|v| v.is_finite()).unwrap_or(0.0);
    DVec3::new(at(0), at(1), at(2))
}

fn named(value: &str, wanted: &str) -> bool {
    match wanted.strip_suffix('*') {
        Some(prefix) => value.starts_with(prefix),
        None => value == wanted,
    }
}

fn is_physbox(class: &str) -> bool {
    class.starts_with("func_physbox")
}

/// Classes that move by physics on their own.
pub fn is_physical(class: &str) -> bool {
    let class = class.to_ascii_lowercase();
    class.starts_with("prop_physics") || class == "physics_prop" || is_physbox(&class)
}

fn is_ragdoll(class: &str) -> bool {
    matches!(class, "prop_ragdoll" | "physics_prop_ragdoll")
}

fn is_npc(class: &str) -> bool {
    class.starts_with("npc_") || class.starts_with("monster_") || class == "generic_actor" || class == "cycler_actor"
}

/// Inputs [`LivePhysics::input`] answers. Both in lower case.
pub fn accepts(class: &str, input: &str) -> bool {
    match input {
        "enablemotion" | "disablemotion" | "wake" | "sleep" => is_physical(class) || is_ragdoll(class),
        "break" => is_physical(class) || class.starts_with("prop_dynamic") || class.starts_with("func_breakable"),
        "explode" => matches!(class, "env_explosion" | "env_physexplosion"),
        "forcespawn" => matches!(class, "env_entity_maker" | "point_template"),
        "forcespawnatentityorigin" => class == "env_entity_maker",
        "becomeragdoll" => is_npc(class) || class.starts_with("prop_dynamic"),
        _ => false,
    }
}

fn boxed(center: DVec3, radius: f64, reach: DVec3, down: f64) -> Aabb {
    let side = reach + DVec3::splat(radius);
    Aabb::new(center - DVec3::new(side.x, side.y, radius + down), center + side)
}

fn blend(from: Transform, to: Transform, t: f64) -> Transform {
    Transform { position: from.position.lerp(to.position, t), rotation: from.rotation.slerp(to.rotation, t) }
}

/// An explosion waiting for the next step, when its surroundings are in the simulation.
#[derive(Clone, Copy)]
struct Blast {
    by: Id,
    center: DVec3,
}

impl LivePhysics {
    pub fn started(&self) -> bool {
        self.sim.is_some()
    }

    pub fn report(&self) -> &Report {
        &self.report
    }

    /// True for what the physics moves or took away: the map no longer says where it is.
    pub fn owns(&self, id: Id) -> bool {
        self.bodies.contains_key(&id)
            || self.ragdolls.contains_key(&id)
            || self.gone.contains(&id)
            || self.placed.contains_key(&id)
    }

    /// Entities whose collision is loaded and follows [`Self::step`]'s `moved`.
    pub fn carriers(&self) -> impl Iterator<Item = Id> + '_ {
        self.meshes.keys().copied()
    }

    /// Outputs that fired since the last call.
    pub fn take_outputs(&mut self) -> Vec<(Id, &'static str)> {
        std::mem::take(&mut self.outputs)
    }

    /// Entities that appeared (true) or are gone (false) since the last call, children included.
    pub fn take_visibility(&mut self) -> Vec<(Id, bool)> {
        std::mem::take(&mut self.visibility)
    }

    fn index(&mut self, map: Map<'_>) -> &Index {
        self.index.get_or_insert_with(|| {
            let mut ids: Vec<Id> = map.scene.entities().keys().copied().collect();
            ids.sort_unstable();
            let entities = || ids.iter().filter_map(|id| map.scene.entity(*id).map(|n| &n.entity));
            let mut names: BTreeMap<String, Id> = BTreeMap::new();
            for e in entities() {
                if let Some(n) = name(e, "targetname") {
                    names.entry(n).or_insert(e.id);
                }
            }
            let mut index = Index::default();
            for e in entities() {
                let class = e.classname.to_ascii_lowercase();
                let solid = e.get("solid").is_none_or(|s| s.trim() != "0");
                if class.starts_with("prop_") && !is_ragdoll(&class) && class != "prop_detail" && solid {
                    index.props.push(e.id);
                }
                if let Some(parent) = name(e, "parentname")
                    && let Some(parent) = names.get(parent.split(',').next().unwrap_or("").trim()).copied()
                    && parent != e.id
                {
                    index.parent.insert(e.id, parent);
                    index.children.entry(parent).or_default().push(e.id);
                }
                if e.classname.eq_ignore_ascii_case("point_template") && !flag(e, SF_TEMPLATE_KEEP) {
                    index.templated.extend(template_members(map, e));
                }
            }
            index
        })
    }

    fn start(&mut self, map: Map<'_>) {
        self.index(map);
        if self.sim.is_none() {
            let mut sim = Simulation::new(Settings { gravity: GRAVITY, ..Default::default() });
            sim.paused = false;
            self.sim = Some(sim);
        }
    }

    /// The entity and everything attached to it, directly or not.
    fn family(&self, id: Id) -> Vec<Id> {
        let mut out = vec![id];
        let mut at = 0;
        while let Some(id) = out.get(at).copied() {
            at += 1;
            for child in self.index.as_ref().and_then(|i| i.children.get(&id)).into_iter().flatten() {
                if !out.contains(child) {
                    out.push(*child);
                }
            }
        }
        out
    }

    /// How far the entity is from its place in the map, or None when it is still there.
    pub fn delta(&self, id: Id) -> Option<DMat4> {
        let mut at = id;
        for _ in 0..32 {
            if let Some(b) = self.bodies.get(&at) {
                let now = self.sim.as_ref()?.transform(b.body)?;
                return Some(build::matrix(now) * b.home.inverse());
            }
            if let Some(m) = self.placed.get(&at) {
                return Some(*m);
            }
            if let Some(m) = self.moved.get(&at) {
                return Some(*m);
            }
            at = *self.index.as_ref()?.parent.get(&at)?;
        }
        None
    }

    /// Where the entity is now, as origin and angles in a matrix. Lights on a falling prop follow it.
    pub fn transform(&self, map: Map<'_>, id: Id) -> Option<DMat4> {
        if let Some((ragdoll, _)) = self.ragdolls.get(&id) {
            return self.sim.as_ref()?.transform(*ragdoll.bodies.first()?).map(build::matrix);
        }
        let home = build::matrix(build::placement(&map.scene.entity(id)?.entity));
        Some(self.delta(id).map_or(home, |delta| delta * home))
    }

    /// Everything the physics shows elsewhere than the map does, children included. Brush entities are in
    /// [`Self::transforms`], the bones of ragdolls in [`Self::bones`].
    pub fn poses(&self, map: Map<'_>) -> Vec<ActorPose> {
        let mut out = BTreeMap::new();
        for id in self.shown() {
            if map.scene.is_brush_entity(id) {
                continue;
            }
            if let Some(at) = self.transform(map, id) {
                let at = build::transform(at);
                out.insert(id, (at, true));
            }
        }
        for id in &self.gone {
            if let Some(n) = map.scene.entity(*id).filter(|_| !map.scene.is_brush_entity(*id)) {
                out.insert(*id, (build::placement(&n.entity), false));
            }
        }
        out.into_iter()
            .map(|(entity, (at, visible))| ActorPose {
                entity,
                origin: at.position,
                angles: hp_geom::quat_to_angles(at.rotation),
                sequence: None,
                cycle: 0.0,
                visible,
            })
            .collect()
    }

    /// Brush entities the physics moves (physboxes and what is attached), as transforms from their place in the map.
    pub fn transforms(&self, map: Map<'_>) -> Vec<(Id, DMat4)> {
        let brushes = self.shown().into_iter().filter(|id| map.scene.is_brush_entity(*id));
        brushes.filter_map(|id| Some((id, self.delta(id)?))).collect()
    }

    /// World matrices of the bones of every ragdoll.
    pub fn bones(&self) -> Vec<(Id, Arc<Vec<hp_mdl::SkinMatrix>>)> {
        let Some(sim) = &self.sim else { return Vec::new() };
        self.ragdolls.iter().filter_map(|(id, (r, _))| Some((*id, Arc::new(r.bones(sim)?)))).collect()
    }

    fn shown(&self) -> BTreeSet<Id> {
        let roots = self.bodies.keys().chain(self.placed.keys());
        let mut out: BTreeSet<Id> = roots.flat_map(|id| self.family(*id)).collect();
        out.extend(self.ragdolls.keys());
        out.retain(|id| !self.gone.contains(id));
        out
    }

    /// An input from the map's logic; class and input in lower case. False when it is not for the physics.
    /// `moved` is where doors, trains and the script have taken things.
    pub fn input(
        &mut self,
        map: Map<'_>,
        id: Id,
        input: &str,
        param: &str,
        moved: &HashMap<Id, DMat4>,
        hidden: &HashSet<Id>,
    ) -> bool {
        let Some(node) = map.scene.entity(id) else { return false };
        let e = &node.entity;
        let class = e.classname.to_ascii_lowercase();
        if !accepts(&class, input) {
            return false;
        }
        self.moved.clone_from(moved);
        self.start(map);
        self.sync(hidden);
        if self.gone.contains(&id) || self.hidden.contains(&id) {
            return true;
        }
        match input {
            "enablemotion" | "disablemotion" | "wake" | "sleep" => self.motion(map, id, input),
            "break" => self.break_entity(map, id),
            "explode" if self.spent.contains(&id) => {}
            "explode" => {
                if class == "env_explosion" && !flag(e, SF_EXPLOSION_REPEATABLE) {
                    self.spent.insert(id);
                }
                let center = self.transform(map, id).map_or(DVec3::ZERO, |m| m.w_axis.truncate());
                let radius = blast_radius(e, &class);
                self.cover(map, boxed(center, radius.min(2048.0), DVec3::ZERO, 0.0), center);
                self.blasts.push(Blast { by: id, center });
            }
            "becomeragdoll" => {
                self.kill(map, id, &Death::default());
            }
            _ => self.make(map, e, &class, input, param),
        }
        true
    }

    fn motion(&mut self, map: Map<'_>, id: Id, input: &str) {
        let Some(e) = map.scene.entity(id).map(|n| &n.entity) else { return };
        if is_ragdoll(&e.classname.to_ascii_lowercase()) {
            if matches!(input, "enablemotion" | "wake") && !self.ragdolls.contains_key(&id) {
                self.kill(map, id, &Death::default());
            }
            let bodies = self.ragdolls.get(&id).map(|(r, _)| r.bodies.clone()).unwrap_or_default();
            let Some(sim) = &mut self.sim else { return };
            for body in bodies {
                match input {
                    "disablemotion" => sim.set_motion(body, false),
                    "enablemotion" => sim.set_motion(body, true),
                    "sleep" => sim.sleep(body),
                    _ => sim.wake(body),
                }
            }
            return;
        }
        if !self.add_body(map, id) {
            return;
        }
        let (Some(b), Some(sim)) = (self.bodies.get_mut(&id), &mut self.sim) else { return };
        match input {
            "enablemotion" => {
                b.motion = true;
                sim.set_motion(b.body, true);
                sim.wake(b.body);
                self.outputs.push((id, "OnMotionEnabled"));
            }
            "disablemotion" => {
                b.motion = false;
                sim.set_motion(b.body, false);
            }
            "wake" => sim.wake(b.body),
            _ => sim.sleep(b.body),
        }
    }
}

/// The entities a point_template spawns, in the order of its keys.
fn template_members(map: Map<'_>, template: &Entity) -> Vec<Id> {
    let mut ids: Vec<Id> = map.scene.entities().keys().copied().filter(|id| *id != template.id).collect();
    ids.sort_unstable();
    let mut out = Vec::new();
    for k in 1..=16 {
        let Some(wanted) = name(template, &format!("Template{k:02}")) else { continue };
        for id in &ids {
            let fits = map.scene.entity(*id).and_then(|n| name(&n.entity, "targetname"));
            if fits.is_some_and(|n| named(&n, &wanted)) && !out.contains(id) {
                out.push(*id);
            }
        }
    }
    out
}

fn blast_radius(e: &Entity, class: &str) -> f64 {
    let (radius, power) = match class {
        "env_explosion" => (number(e, "iRadiusOverride"), number(e, "iMagnitude")),
        _ => (number(e, "radius"), number(e, "magnitude")),
    };
    if radius > 0.0 { radius } else { power * 2.5 }
}

/// Bodies and collision.
impl LivePhysics {
    fn skip(&mut self, what: &str) {
        if !self.report.skipped.iter().any(|s| s == what) {
            self.report.skipped.push(what.to_owned());
        }
    }

    fn model(&mut self, map: Map<'_>, path: &str) -> Option<Arc<ModelBody>> {
        let load = || build::load_model(map.fs?, path).map(Arc::new);
        self.models.entry(path.to_ascii_lowercase()).or_insert_with(load).clone()
    }

    /// kg of a brush, from the `$surfaceprop` of its first material like vbsp does it.
    fn brush_mass(&mut self, map: Map<'_>, node: &SolidNode) -> f64 {
        let surface = map.fs.and_then(|fs| {
            let material = fs.material(&node.solid.sides.first()?.material)?;
            let name = material.surface_prop()?.to_ascii_lowercase();
            self.surfaces.get_or_insert_with(|| surfaces(fs)).get(&name).copied()
        });
        let (density, thickness) = surface.unwrap_or((DEFAULT_DENSITY, 0.0));
        let amount = if thickness > 0.0 { node.geom.surface_area() * thickness } else { node.geom.volume().abs() };
        amount * density * CUBIC_METERS
    }

    /// Makes the entity a body of the simulation. It sleeps until something touches or wakes it.
    fn add_body(&mut self, map: Map<'_>, id: Id) -> bool {
        if self.bodies.contains_key(&id) {
            return true;
        }
        let Some(node) = map.scene.entity(id) else { return false };
        let e = &node.entity;
        let class = e.classname.to_ascii_lowercase();
        // A child of something is carried, it does not fall on its own.
        if self.index.as_ref().is_some_and(|i| i.parent.contains_key(&id)) {
            return false;
        }
        if self.bodies.len() >= MAX_BODIES {
            self.report.left_out += 1;
            return false;
        }
        let script = e.get("overridescript").unwrap_or("").to_ascii_lowercase();
        let script: Vec<&str> = script.split(',').map(str::trim).collect();
        let scripted = |key: &str| {
            let at = script.iter().position(|k| *k == key)?;
            script.get(at + 1)?.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)
        };
        let (parts, mass, home, damping, turning);
        if is_physbox(&class) {
            let ids = map.scene.entity_solid_ids(id);
            let solids: Vec<_> = ids.iter().filter_map(|s| map.scene.solid(*s)).filter(|n| n.geom.valid).collect();
            let mut bounds = Aabb::EMPTY;
            let mut weight = 0.0;
            for n in &solids {
                n.geom.faces.iter().flat_map(|f| &f.vertices).for_each(|v| bounds.extend(*v));
                weight += self.brush_mass(map, n);
            }
            if solids.is_empty() {
                return false;
            }
            let center = bounds.center();
            parts = build::brush_parts(solids.iter().map(|n| &*n.geom), center);
            (mass, home, damping, turning) = (weight, DMat4::from_translation(center), 0.0, 0.0);
        } else {
            let path = e.get("model").unwrap_or("").trim().replace('\\', "/");
            let Some(model) = self.model(map, &path) else {
                self.skip(&path);
                return false;
            };
            parts = build::model_parts(&model.collision, build::model_scale(e));
            home = build::matrix(build::placement(e));
            (mass, damping, turning) = (model.mass, model.damping, model.angular_damping);
        }
        let now = self.delta(id).map_or(home, |delta| delta * home);
        let radius = parts.iter().flat_map(|p| &p.points).map(|p| p.length()).fold(0.0, f64::max);
        let mass = scripted("mass").unwrap_or(mass * build::mass_scale(e)).clamp(0.1, MAX_MASS);
        let body = self.next_body;
        let Some(sim) = &mut self.sim else { return false };
        let made = sim.add_body(&Body {
            id: body,
            transform: build::transform(now),
            parts,
            mass,
            friction: 0.8,
            restitution: 0.0,
        });
        if made.is_err() {
            let what = e.get("model").map_or_else(|| format!("{class} {id}"), str::to_owned);
            self.skip(&what);
            return false;
        }
        self.next_body += 1;
        let turning = scripted("rotdamping").unwrap_or(turning).max(0.05);
        sim.set_damping(body, scripted("damping").unwrap_or(damping), turning);
        let held = number(e, "damagetoenablemotion") > 0.0 || number(e, "forcetoenablemotion") > 0.0;
        let (asleep, stuck) = if is_physbox(&class) {
            (SF_PHYSBOX_ASLEEP, SF_PHYSBOX_MOTION_DISABLED)
        } else {
            (SF_PROP_ASLEEP, SF_PROP_MOTION_DISABLED)
        };
        let motion = !(held || flag(e, stuck));
        sim.set_motion(body, motion);
        sim.sleep(body);
        self.report.bodies += 1;
        let covered = Aabb::EMPTY;
        self.bodies.insert(id, Tracked { body, home, motion, asleep: flag(e, asleep), radius, covered });
        true
    }

    /// Loads the collision in a box, nearest first, and the physics props in it as sleeping bodies.
    fn cover(&mut self, map: Map<'_>, area: Aabb, center: DVec3) {
        let mut found: Vec<(f64, Id, bool)> = Vec::new();
        let distance = |b: &Aabb| center.distance_squared(center.clamp(b.min, b.max));
        let mut entities: BTreeSet<Id> = BTreeSet::new();
        for (id, n) in map.scene.solids() {
            if n.bounds.is_empty() || !n.bounds.intersects(&area) {
                continue;
            }
            match n.owner {
                Owner::World if !self.seen.contains(id) && map.doc.is_solid_visible(*id) => {
                    found.push((distance(&n.bounds), *id, true));
                }
                Owner::World => {}
                Owner::Entity(e) => {
                    entities.insert(e);
                }
            }
        }
        let wide = Aabb::new(area.min - DVec3::splat(256.0), area.max + DVec3::splat(256.0));
        for id in self.index.as_ref().map_or(&[][..], |i| &i.props) {
            let at = self.transform(map, *id).map_or(DVec3::ZERO, |m| m.w_axis.truncate());
            if wide.contains_point(at) {
                entities.insert(*id);
            }
        }
        for id in entities {
            if self.seen.contains(&id) || self.owns(id) || !map.doc.is_entity_visible(id) || !self.solid_now(map, id) {
                continue;
            }
            let at = map.scene.entity_solid_ids(id).into_iter().filter_map(|s| map.scene.solid(s)).map(|n| n.bounds);
            let near = at.map(|b| distance(&b)).fold(f64::INFINITY, f64::min);
            let near = if near.is_finite() {
                near
            } else {
                self.transform(map, id).map_or(near, |m| m.w_axis.truncate().distance_squared(center))
            };
            found.push((near, id, false));
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let (mut vertices, mut triangles) = (Vec::new(), Vec::new());
        for (_, id, world) in found {
            self.seen.insert(id);
            let physical = !world && map.scene.entity(id).is_some_and(|n| is_physical(&n.entity.classname));
            if physical && self.add_body(map, id) {
                continue;
            }
            if self.report.triangles + triangles.len() >= MAX_TRIANGLES {
                self.report.left_out += 1;
                continue;
            }
            if world {
                self.add_brush(map, id, &mut vertices, &mut triangles);
            } else {
                self.add_mesh(map, id);
            }
        }
        if !triangles.is_empty()
            && let Some(sim) = &mut self.sim
            && sim.add_static_mesh(&vertices, &triangles).is_ok()
        {
            self.report.triangles += triangles.len();
        }
    }
}

/// Density and thickness by surface name, with the `base` a surface builds on.
fn surfaces(fs: &hp_fs::GameFs) -> HashMap<String, (f64, f64)> {
    let mut out: HashMap<String, (f64, f64)> = HashMap::new();
    for (path, bytes) in fs.surface_property_files() {
        if path.ends_with("_manifest.txt") {
            continue;
        }
        let Ok(root) = hp_kv::parse_bytes(&bytes) else { continue };
        for block in &root.children {
            let base = block.get("base").map(str::to_ascii_lowercase);
            let from = base.and_then(|b| out.get(&b).copied()).or_else(|| out.get("default").copied());
            let (density, thickness) = from.unwrap_or((DEFAULT_DENSITY, 0.0));
            let read =
                |key: &str, or: f64| block.get_parsed::<f64>(key).filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(or);
            let value = (read("density", density), read("thickness", thickness));
            out.insert(block.name.trim().to_ascii_lowercase(), value);
        }
    }
    out
}

fn moved_box(b: &Aabb, m: &DMat4) -> Aabb {
    Aabb::from_points((0..8).map(|k| {
        let pick = |bit: usize, lo: f64, hi: f64| if k & bit == 0 { lo } else { hi };
        m.transform_point3(DVec3::new(pick(1, b.min.x, b.max.x), pick(2, b.min.y, b.max.y), pick(4, b.min.z, b.max.z)))
    }))
}

/// Collision that is not a body: brushes, doors, props that stay.
impl LivePhysics {
    fn solid_now(&self, map: Map<'_>, id: Id) -> bool {
        let Some(e) = map.scene.entity(id).map(|n| &n.entity) else { return false };
        let templated = self.index.as_ref().is_some_and(|i| i.templated.contains(&id));
        if templated || !build::solid_class(&e.classname) {
            return false;
        }
        // Solidity: 0 toggles with the entity, 1 never, 2 always.
        let solidity = e.get("Solidity").map(str::trim).filter(|_| e.classname.eq_ignore_ascii_case("func_brush"));
        solidity != Some("1") && (solidity == Some("2") || !self.hidden.contains(&id))
    }

    fn add_brush(&mut self, map: Map<'_>, solid: Id, vertices: &mut Vec<DVec3>, triangles: &mut Vec<[u32; 3]>) {
        let Some(n) = map.scene.solid(solid) else { return };
        if build::is_water(&n.solid, map.fs) {
            if let Some(sim) = &mut self.sim {
                let _ = sim.add_water(build::water_volume(&n.geom));
            }
            return;
        }
        // A displacement that could not be built has no surface, and no brush under it.
        if n.solid.sides.iter().all(|s| build::non_solid_material(&s.material))
            || (n.has_disp() && n.disp.iter().all(Option::is_none))
        {
            return;
        }
        build::append_solid(vertices, triangles, &n.geom, &n.disp, |side| {
            let disp = n.solid.sides.get(side).and_then(|s| s.disp.as_ref());
            disp.is_some_and(|d| d.flags & hp_geom::DISP_FLAG_NO_PHYSICS != 0)
        });
    }

    fn add_mesh(&mut self, map: Map<'_>, id: Id) {
        let Some(e) = map.scene.entity(id).map(|n| &n.entity) else { return };
        let (mut vertices, mut triangles) = (Vec::new(), Vec::new());
        let solids = map.scene.entity_solid_ids(id);
        for solid in &solids {
            self.add_brush(map, *solid, &mut vertices, &mut triangles);
        }
        if solids.is_empty() {
            let path = e.get("model").unwrap_or("").trim().replace('\\', "/");
            let Some(model) = self.model(map, &path) else { return };
            let home = build::matrix(build::placement(e));
            build::append_model(&mut vertices, &mut triangles, &model.collision, home, build::model_scale(e));
        }
        if triangles.is_empty() {
            return;
        }
        let at = build::transform(self.delta(id).unwrap_or(DMat4::IDENTITY));
        let Some(sim) = &mut self.sim else { return };
        if sim.add_moving_mesh(u64::from(id), &vertices, &triangles, at).is_ok() {
            self.report.triangles += triangles.len();
            self.meshes.insert(id, Mesh { bounds: Aabb::from_points(vertices), at });
        }
    }

    /// Takes the collision of an entity away; what leaned on it moves again.
    fn drop_mesh(&mut self, id: Id) {
        let Some(mesh) = self.meshes.remove(&id) else { return };
        self.seen.remove(&id);
        if let Some(sim) = &mut self.sim {
            sim.remove_mesh(u64::from(id));
        }
        self.wake_near(moved_box(&mesh.bounds, &build::matrix(mesh.at)));
    }

    fn wake_near(&mut self, area: Aabb) {
        let Some(sim) = &mut self.sim else { return };
        let ragdolls = self.ragdolls.values().flat_map(|(r, _)| r.bodies.iter().map(|b| (*b, 16.0)));
        let bodies = self.bodies.values().filter(|b| b.motion).map(|b| (b.body, b.radius));
        for (body, radius) in bodies.chain(ragdolls) {
            let reach = DVec3::splat(radius + 4.0);
            let near = Aabb::new(area.min - reach, area.max + reach);
            if sim.transform(body).is_some_and(|t| near.contains_point(t.position)) {
                sim.wake(body);
            }
        }
    }

    /// Follows what the map's logic hid and showed since the last look.
    fn sync(&mut self, hidden: &HashSet<Id>) {
        if self.hidden == *hidden {
            return;
        }
        let mut new: Vec<Id> = hidden.difference(&self.hidden).copied().collect();
        new.sort_unstable();
        let shown = self.hidden.iter().any(|id| !hidden.contains(id));
        self.hidden.clone_from(hidden);
        for id in new {
            if self.bodies.contains_key(&id) || self.placed.contains_key(&id) {
                self.remove(id);
            } else {
                self.drop_mesh(id);
            }
        }
        if shown {
            self.forget_cover();
        }
    }

    fn forget_cover(&mut self) {
        self.bodies.values_mut().for_each(|b| b.covered = Aabb::EMPTY);
        self.ragdolls.values_mut().for_each(|(_, covered)| *covered = Aabb::EMPTY);
    }

    /// The entity leaves the scene and takes what is attached to it along, like UTIL_Remove.
    fn remove(&mut self, id: Id) {
        for id in self.family(id) {
            self.drop_body(id);
            self.drop_mesh(id);
            self.placed.remove(&id);
            if self.gone.insert(id) {
                self.visibility.push((id, false));
            }
        }
    }

    fn drop_body(&mut self, id: Id) {
        let (Some(b), Some(sim)) = (self.bodies.remove(&id), &mut self.sim) else { return };
        let from = sim.transform(b.body).map(|t| t.position);
        sim.remove_body(b.body);
        self.report.bodies = self.report.bodies.saturating_sub(1);
        if let Some(at) = from {
            let reach = DVec3::splat(b.radius);
            self.wake_near(Aabb::new(at - reach, at + reach));
        }
    }

    /// Breaks the entity: it disappears and what stood on it falls. Gibs are not simulated.
    fn break_entity(&mut self, map: Map<'_>, id: Id) {
        self.lose(map, id);
        self.outputs.push((id, "OnBreak"));
        self.remove(id);
    }

    /// Brings what stands on an entity into the simulation before the entity goes.
    fn lose(&mut self, map: Map<'_>, id: Id) {
        let Some(area) = self.bounds(map, id) else { return };
        let area = Aabb::new(area.min - DVec3::splat(8.0), area.max + DVec3::splat(8.0));
        self.cover(map, area, area.center());
        self.wake_near(area);
    }

    fn bounds(&mut self, map: Map<'_>, id: Id) -> Option<Aabb> {
        let e = &map.scene.entity(id)?.entity;
        let solids = map.scene.entity_solid_ids(id);
        let mut out = Aabb::EMPTY;
        for n in solids.into_iter().filter_map(|solid| map.scene.solid(solid)) {
            out = out.union(&n.bounds);
        }
        if out.is_empty() {
            let path = e.get("model")?.trim().replace('\\', "/");
            let model = self.model(map, &path)?;
            let (home, scale) = (build::matrix(build::placement(e)), build::model_scale(e));
            for p in model.collision.solids.iter().flat_map(|s| &s.vertices) {
                out.extend(home.transform_point3(DVec3::from(p.map(f64::from)) * scale));
            }
        }
        let delta = self.delta(id);
        Some(delta.map_or(out, |delta| moved_box(&out, &delta))).filter(|b| !b.is_empty())
    }

    /// Kill and Disable on something solid: call it before the entity is hidden. Starts the physics only when a
    /// physics prop or a physbox is close enough to stand on it.
    pub fn support_lost(&mut self, map: Map<'_>, id: Id, moved: &HashMap<Id, DMat4>, hidden: &HashSet<Id>) {
        let Some(e) = map.scene.entity(id).map(|n| &n.entity) else { return };
        let solid = map.scene.is_brush_entity(id) || e.classname.to_ascii_lowercase().starts_with("prop_");
        if self.sim.is_some() || !solid || !build::solid_class(&e.classname) || hidden.contains(&id) {
            return;
        }
        self.moved.clone_from(moved);
        let Some(area) = self.bounds(map, id) else { return };
        let near = Aabb::new(area.min - DVec3::splat(64.0), area.max + DVec3::splat(64.0));
        let touches = |solid: Id| map.scene.solid(solid).is_some_and(|n| n.bounds.intersects(&near));
        let leaning = map.scene.entities().values().map(|n| &n.entity).any(|e| {
            e.id != id
                && is_physical(&e.classname)
                && (e.origin().is_some_and(|o| near.contains_point(o))
                    || map.scene.entity_solid_ids(e.id).into_iter().any(touches))
        });
        if leaning {
            self.start(map);
            self.sync(hidden);
            self.lose(map, id);
        }
    }
}

/// Spawns and deaths.
impl LivePhysics {
    /// `random->RandomFloat`, but the same numbers in every run.
    fn random(&mut self, low: f64, high: f64) -> f64 {
        self.random = self.random.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.random;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        low + (high - low) * ((z >> 11) as f64 / (1u64 << 53) as f64)
    }

    /// ForceSpawn of a point_template or an env_entity_maker.
    fn make(&mut self, map: Map<'_>, e: &Entity, class: &str, input: &str, param: &str) {
        let find = |wanted: &str, class: Option<&str>| {
            let wanted = wanted.trim().to_ascii_lowercase();
            let fits = map.scene.entities().values().map(|n| &n.entity).filter(|e| {
                class.is_none_or(|c| e.classname.eq_ignore_ascii_case(c))
                    && name(e, "targetname").is_some_and(|n| named(&n, &wanted))
            });
            fits.min_by_key(|e| e.id)
        };
        let mut at = self.transform(map, e.id).unwrap_or(DMat4::IDENTITY);
        let maker = class == "env_entity_maker";
        let template =
            if maker { find(e.get("EntityTemplate").unwrap_or(""), Some("point_template")) } else { Some(e) };
        let Some(template) = template else { return };
        if input == "forcespawnatentityorigin" {
            let Some(target) = find(param, None).and_then(|t| self.transform(map, t.id)) else { return };
            at = target;
        }
        let from = build::matrix(build::placement(template));
        let members = template_members(map, template);
        let roots = self.spawn(map, &members, at * from.inverse());
        if maker {
            self.launch(map, e, &roots);
        }
        if !members.is_empty() {
            self.outputs.push((e.id, "OnEntitySpawned"));
        }
    }

    /// The push an env_entity_maker gives what it spawned.
    pub fn launch(&mut self, map: Map<'_>, e: &Entity, roots: &[Id]) {
        let speed = number(e, "PostSpawnSpeed");
        if speed != 0.0 {
            let variance = number(e, "PostSpawnDirectionVariance");
            let mut angles = vector(e, "PostSpawnDirection");
            if number(e, "PostSpawnInheritAngles") != 0.0 {
                let me = self.transform(map, e.id).unwrap_or(DMat4::IDENTITY);
                angles += hp_geom::quat_to_angles(build::transform(me).rotation);
            }
            let q = hp_geom::angles_to_quat(angles);
            let (forward, right, up) = (q * DVec3::X, q * -DVec3::Y, q * DVec3::Z);
            for id in roots.iter().copied() {
                let mut direction = forward + right * self.random(-1.0, 1.0) * variance;
                direction += forward * self.random(-1.0, 1.0) * variance;
                direction += up * self.random(-1.0, 1.0) * variance;
                self.throw(id, direction.normalize_or_zero() * speed);
            }
        }
    }

    /// Puts entities of the map into the scene, moved by `delta` from where the map has them. What has physics and no
    /// parent starts to move; the answer names those. A second copy replaces the first.
    pub fn spawn(&mut self, map: Map<'_>, ids: &[Id], delta: DMat4) -> Vec<Id> {
        self.start(map);
        let mut roots = Vec::new();
        for id in ids {
            let parent = self.index.as_ref().and_then(|i| i.parent.get(id));
            if map.scene.entity(*id).is_none() || parent.is_some_and(|p| ids.contains(p)) {
                continue;
            }
            for id in self.family(*id) {
                self.gone.remove(&id);
                self.hidden.remove(&id);
                self.visibility.push((id, true));
            }
            self.drop_body(*id);
            self.placed.insert(*id, delta);
            let physical = map.scene.entity(*id).is_some_and(|n| is_physical(&n.entity.classname));
            if physical && self.add_body(map, *id) {
                self.placed.remove(id);
                if let (Some(b), Some(sim)) = (self.bodies.get(id), &mut self.sim)
                    && b.motion
                    && !b.asleep
                {
                    sim.wake(b.body);
                }
                roots.push(*id);
            }
        }
        roots
    }

    /// Adds speed to a body, in units per second.
    pub fn throw(&mut self, id: Id, velocity: DVec3) {
        if let (Some(b), Some(sim)) = (self.bodies.get(&id).filter(|b| b.motion), &mut self.sim) {
            let now = sim.velocity(b.body).unwrap_or(DVec3::ZERO);
            sim.set_velocity(b.body, now + velocity);
        }
    }

    pub fn velocity(&self, id: Id) -> Option<DVec3> {
        self.sim.as_ref()?.velocity(self.bodies.get(&id)?.body)
    }

    /// Turns an NPC (or a prop with a ragdoll) into a ragdoll. False when its model has none.
    pub fn kill(&mut self, map: Map<'_>, id: Id, death: &Death) -> bool {
        let Some(e) = map.scene.entity(id).map(|n| &n.entity) else { return false };
        if self.ragdolls.contains_key(&id) {
            return false;
        }
        self.start(map);
        let path = e.get("model").map(str::trim).filter(|m| !m.is_empty()).or(death.model.as_deref()).unwrap_or("");
        let path = path.replace('\\', "/");
        let body = number(e, "body").max(0.0) as u32;
        let load = || {
            let fs = map.fs?;
            hp_ragdoll::Rig::load(&path, |path| fs.read(path), body).ok().map(Arc::new)
        };
        let Some(rig) = self.rigs.entry((path.to_ascii_lowercase(), body)).or_insert_with(load).clone() else {
            self.skip(&path);
            return false;
        };
        let at = death.placement.or_else(|| self.transform(map, id)).unwrap_or(DMat4::IDENTITY);
        let at = build::transform(at);
        let scale = DVec3::splat(build::model_scale(e));
        let initial = DMat4::from_scale_rotation_translation(scale, at.rotation, at.position);
        let posed = death.sequence.as_ref().and_then(|(sequence, cycle)| {
            let fs = map.fs?;
            let set = hp_mdl::AnimSet::load(&fs.read(&path)?, |path| fs.read(path))?;
            let anim = set.sequence(sequence, &[])?;
            let frame = f64::from(cycle.clamp(0.0, 1.0)) * anim.clip.frames.saturating_sub(1) as f64;
            rig.body_poses_from(initial, &set.skin(&anim, frame as usize, frame.fract() as f32)?)
        });
        let poses = posed.unwrap_or_else(|| rig.body_poses(initial, e.get("angleOverride").unwrap_or("")));
        let Some(sim) = &mut self.sim else { return false };
        let first = self.next_body;
        self.next_body += rig.bodies.len() as u64;
        let Ok(ragdoll) = build::spawn_ragdoll(e, rig, initial, &poses, first, sim) else {
            (first..self.next_body).for_each(|body| {
                sim.remove_body(body);
            });
            self.skip(&path);
            return false;
        };
        let mass: f64 = ragdoll.bodies.iter().filter_map(|b| sim.mass(*b)).sum();
        for body in &ragdoll.bodies {
            sim.set_velocity(*body, death.velocity + death.impulse / mass.max(0.1));
        }
        self.report.bodies += ragdoll.bodies.len();
        self.ragdolls.insert(id, (ragdoll, Aabb::EMPTY));
        true
    }
}

/// Time and explosions.
impl LivePhysics {
    /// Advances to the next moment. `moved` is where doors, trains and the script have taken things.
    pub fn step(&mut self, map: Map<'_>, dt: f64, moved: &HashMap<Id, DMat4>, hidden: &HashSet<Id>) {
        if self.sim.is_none() || !dt.is_finite() || dt <= 0.0 {
            return;
        }
        self.moved.clone_from(moved);
        self.sync(hidden);
        self.clock += dt.min(0.25);
        let count = ((self.clock + 1e-9) / STEP).floor();
        self.clock = (self.clock - count * STEP).max(0.0);
        if count < 1.0 {
            return;
        }
        let mut travels = Vec::new();
        for (id, mesh) in &self.meshes {
            let to = build::transform(self.delta(*id).unwrap_or(DMat4::IDENTITY));
            if to != mesh.at {
                travels.push((*id, mesh.at, to));
            }
        }
        for k in 1..=count as usize {
            self.follow(map);
            let Some(sim) = &mut self.sim else { return };
            for (id, from, to) in &travels {
                sim.move_mesh(u64::from(*id), blend(*from, *to, k as f64 / count));
            }
            sim.step();
            for blast in std::mem::take(&mut self.blasts) {
                self.burst(map, blast);
            }
        }
        for (id, _, to) in travels {
            if let Some(mesh) = self.meshes.get_mut(&id) {
                mesh.at = to;
            }
        }
        self.settle();
    }

    /// Outputs of bodies that woke up or left the world.
    fn settle(&mut self) {
        let Some(sim) = &mut self.sim else { return };
        for (id, b) in &mut self.bodies {
            if b.asleep && b.motion && !sim.is_sleeping(b.body) {
                b.asleep = false;
                self.outputs.push((*id, "OnAwakened"));
            }
            if b.motion && sim.transform(b.body).is_some_and(|t| t.position.abs().max_element() > WORLD) {
                b.motion = false;
                sim.set_motion(b.body, false);
                self.outputs.push((*id, "OnOutOfWorld"));
            }
        }
    }

    /// Loads collision for the bodies that come near the end of what they have.
    fn follow(&mut self, map: Map<'_>) {
        let Some(sim) = &self.sim else { return };
        let reach = |body: BodyId, radius: f64| {
            let at = sim.transform(body)?.position;
            let margin = MARGIN + sim.velocity(body)?.length() * STEP * 4.0;
            Some((at, boxed(at, radius, DVec3::splat(margin), margin), boxed(at, radius, REACH, REACH_DOWN)))
        };
        let mut wanted = Vec::new();
        for (id, b) in &self.bodies {
            if b.motion
                && !sim.is_sleeping(b.body)
                && let Some((at, need, area)) = reach(b.body, b.radius)
                && !b.covered.contains_aabb(&need)
            {
                wanted.push((*id, at, area.union(&need)));
            }
        }
        for (id, (r, covered)) in &self.ragdolls {
            if let Some((at, need, area)) = r.bodies.first().and_then(|body| reach(*body, 48.0))
                && !covered.contains_aabb(&need)
            {
                wanted.push((*id, at, area.union(&need)));
            }
        }
        for (id, at, area) in wanted {
            self.cover(map, area, at);
            if let Some(b) = self.bodies.get_mut(&id) {
                b.covered = area;
            } else if let Some((_, covered)) = self.ragdolls.get_mut(&id) {
                *covered = area;
            }
        }
    }

    /// env_physexplosion pushes through walls unless told otherwise; env_explosion needs a clear line.
    fn burst(&mut self, map: Map<'_>, blast: Blast) {
        let Some(e) = map.scene.entity(blast.by).map(|n| &n.entity) else { return };
        let class = e.classname.to_ascii_lowercase();
        let damage = class == "env_explosion";
        if damage && flag(e, SF_EXPLOSION_NO_DAMAGE) {
            return;
        }
        let power = number(e, if damage { "iMagnitude" } else { "magnitude" });
        let limit = number(e, "radius");
        let radius = blast_radius(e, &class);
        let force = number(e, "DamageForce");
        let only = name(e, "targetentityname").filter(|_| !damage);
        let mut targets: Vec<(Option<Id>, BodyId)> = Vec::new();
        for (id, b) in &self.bodies {
            let fits = only.as_ref().is_none_or(|only| {
                let target = map.scene.entity(*id).map(|n| &n.entity);
                target.is_some_and(|t| {
                    name(t, "targetname").is_some_and(|n| named(&n, only)) || t.classname.eq_ignore_ascii_case(only)
                })
            });
            if fits {
                targets.push((Some(*id), b.body));
            }
        }
        // Ragdolls of the map are entities of the game. Those of dead NPCs live on the client: nothing pushes them.
        for (id, (r, _)) in &self.ragdolls {
            if map.scene.entity(*id).is_some_and(|n| is_ragdoll(&n.entity.classname.to_ascii_lowercase()))
                && only.is_none()
                && let Some(root) = r.bodies.first()
            {
                targets.push((None, *root));
            }
        }
        for (id, body) in targets {
            let Some(sim) = &self.sim else { return };
            let Some(spot) = sim.center(body) else { continue };
            let mut from = blast.center;
            if !damage && flag(e, SF_PHYSEXPLOSION_RADIAL) {
                from.z = spot.z;
            }
            let mut distance = from.distance(spot);
            if (damage || flag(e, SF_PHYSEXPLOSION_TEST_LOS)) && sim.walled(blast.center, spot) {
                continue;
            }
            // The damage counts from where the blast meets the thing, not from its middle.
            let hit = sim.ray_hit(blast.center, spot - blast.center, WORLD * 2.0).filter(|_| damage);
            if let Some(hit) = hit.filter(|hit| hit.body == Some(body)) {
                distance = distance.min(from.distance(hit.point));
            }
            if distance > radius && (damage || limit > 0.0 || only.is_none()) {
                continue;
            }
            let push = if damage && force != 0.0 {
                force.abs() * power / radius.max(1.0)
            } else {
                let falloff = if damage { power / radius.max(1.0) } else { 1.0 / 2.5 };
                let left = power - distance * falloff;
                if damage && left <= 0.0 {
                    continue;
                }
                // CalculateExplosiveDamageForce: 4 inches per second for 75 kg per point, at most 400.
                (left.max(if damage { 0.0 } else { 1.0 }) * 300.0).min(30_000.0) * self.random(0.85, 1.15)
            };
            self.shove(map, id, body, (spot - from).normalize_or(DVec3::Z) * push, from);
        }
    }

    fn shove(&mut self, map: Map<'_>, id: Option<Id>, body: BodyId, impulse: DVec3, from: DVec3) {
        let Some(sim) = &mut self.sim else { return };
        if let Some(id) = id
            && let Some(b) = self.bodies.get_mut(&id)
            && !b.motion
        {
            // "Force to enable motion" lets go without a push, like OnTakeDamage does.
            let needed = map.scene.entity(id).map_or(0.0, |n| number(&n.entity, "forcetoenablemotion"));
            if needed > 0.0 && impulse.length() >= needed {
                b.motion = true;
                sim.set_motion(body, true);
                self.outputs.push((id, "OnMotionEnabled"));
            }
            return;
        }
        sim.push(body, impulse, from);
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
