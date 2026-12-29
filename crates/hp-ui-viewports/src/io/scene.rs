//! CSEET Sequence Preview: the scripted scenes of the player view and of the MCP replays.
//!
//! The scripts themselves are in `hp_seq::script`. This part ties them to the map: templates, parents,
//! `logic_measure_movement`, `ai_script_conditions`, what the NPCs see, prop animations and scene cameras.
//! Nothing here exists for a map without any of these, and nothing changes the document.

use std::collections::{BTreeMap, HashMap, HashSet};

use glam::{DMat4, DVec3};
use hp_app::{AppState, tf};
use hp_seq::actor::ActorPose;
use hp_seq::ain::hull_of_class;
use hp_seq::script::{Actor, Event, Mind, ScriptDef, Services, Stage, THINK, is_npc, normalized};
use hp_seq::sight::{
    ActorNow, Attention, ConditionEvent, ConditionRun, Evaluation, Look, NpcState, ScriptConditions, SightRules,
    Situation, TargetNow, look_from, player_eye, player_notices,
};
use hp_vmf::{Entity, Id};

use super::surroundings::{MapWorld, Surroundings};
use super::{class, flag, float, key_true, label};
use crate::player::Doors;

pub(crate) mod report;
pub use report::{LIGHT_ASIDE, LIGHT_FAST};

/// How often an NPC looks (the game: every think, ten times a second).
const LOOK_EVERY: f64 = 0.1;
/// Parents of parents, at most.
const DEEP: usize = 16;

/// The moment, as the simulation has it.
pub struct Now<'a> {
    pub state: &'a AppState,
    pub around: &'a Surroundings,
    pub doors: &'a Doors,
    pub hidden: &'a HashSet<Id>,
    /// Entities that do not exist: not spawned yet, or killed.
    pub gone: &'a HashSet<Id>,
    /// Lights that inputs have changed.
    pub lights: &'a HashMap<Id, hp_app::state::ProjectorOverride>,
    pub physics: &'a hp_scenephys::LivePhysics,
    /// What trains carry, from where the map has it.
    pub moved: &'a HashMap<Id, DMat4>,
    pub feet: DVec3,
    pub crouched: bool,
    /// Pitch and yaw of the player.
    pub look: (f64, f64),
}

impl Now<'_> {
    fn world(&self) -> MapWorld<'_> {
        MapWorld { state: self.state, around: self.around, doors: self.doors, hidden: self.hidden }
    }

    fn entity(&self, id: Id) -> Option<&Entity> {
        self.state.doc.scene().entity(id).map(|n| &n.entity).filter(|_| !self.gone.contains(&id))
    }

    /// The first entity with this name.
    fn find(&self, name: &str) -> Option<Id> {
        self.all(name).into_iter().min()
    }

    fn all(&self, name: &str) -> Vec<Id> {
        let name = name.trim();
        if name.is_empty() {
            return Vec::new();
        }
        let entities = self.state.doc.scene().entities().values().map(|n| &n.entity);
        entities.filter(|e| !self.gone.contains(&e.id) && is_named(e, name)).map(|e| e.id).collect()
    }

    fn eye(&self) -> DVec3 {
        player_eye(self.feet, self.crouched)
    }

    fn forward(&self) -> DVec3 {
        let (sp, cp) = self.look.0.to_radians().sin_cos();
        let (sy, cy) = self.look.1.to_radians().sin_cos();
        DVec3::new(cp * cy, cp * sy, -sp)
    }

    fn label(&self, id: Id) -> String {
        self.state.doc.scene().entity(id).map_or_else(|| format!("#{id}"), |n| label(&n.entity))
    }
}

fn is_named(e: &Entity, name: &str) -> bool {
    e.get("targetname").map(str::trim).is_some_and(|n| match name.strip_suffix('*') {
        Some(start) => n.get(..start.len()).is_some_and(|n| n.eq_ignore_ascii_case(start)),
        None => n.eq_ignore_ascii_case(name),
    })
}

fn matrix(origin: DVec3, angles: DVec3) -> DMat4 {
    DMat4::from_rotation_translation(hp_geom::angles_to_quat(angles), origin)
}

fn angles_of(m: &DMat4) -> DVec3 {
    hp_geom::matrix_angles(&glam::DMat3::from_mat4(*m))
}

pub(super) fn home(e: &Entity) -> DMat4 {
    let finite = |v: Option<DVec3>| v.filter(|v| v.is_finite()).unwrap_or_default();
    matrix(finite(e.origin()), finite(e.angles()))
}

fn text<'a>(e: &'a Entity, key: &str) -> &'a str {
    e.get(key).unwrap_or_default().trim()
}

/// Something that happened, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Did {
    Output(Id, &'static str),
    Note(String),
    Sight { npc: Id, seen: bool, text: String },
}

/// An entity whose place the scene decides.
#[derive(Clone, Debug)]
struct Node {
    /// From the parent (or its attachment), else in the world.
    local: DMat4,
    parent: Option<(Id, Option<String>)>,
    home: DMat4,
    /// What a projected light points at, whatever its angles are.
    aim: Option<Spot>,
}

#[derive(Clone, Debug)]
struct Eyes {
    rules: SightRules,
    hostile: bool,
    look: Option<Look>,
    /// Has the player as its enemy.
    found: bool,
    next: f64,
}

#[derive(Clone, Debug)]
struct Watcher {
    conditions: ScriptConditions,
    enabled: bool,
    /// `m_bLeaveAsleep`: a spawned NPC does not wake it.
    asleep: bool,
    runs: Vec<(Option<Id>, ConditionRun)>,
    last: Option<Evaluation>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Spot {
    Player,
    Entity(Id),
}

/// `logic_measure_movement`. Like the game, it looks its entities up when it appears or is told to.
#[derive(Clone, Debug, Default)]
struct Measure {
    measured: Option<Spot>,
    reference: Option<Spot>,
    target: Option<Id>,
    target_name: String,
    target_reference: Option<Spot>,
    target_reference_name: String,
    scale: f64,
    eyes: bool,
    on: bool,
}

#[derive(Clone, Debug)]
struct PropAnim {
    actor: Actor,
    default: String,
    running: bool,
}

/// The `point_viewcontrol` that has the view.
#[derive(Clone, Debug)]
struct Camera {
    id: Id,
    origin: DVec3,
    angles: DVec3,
    target: Option<Spot>,
    attachment: String,
    until: Option<f64>,
    snap: bool,
    /// Comes from the eyes of the player: from where, since when.
    from: Option<(DVec3, f64)>,
    holds_player: bool,
}

/// How the light an actor carries moves.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Beam {
    pub actor: Id,
    /// Degrees per second now, and the most so far while it was on.
    pub speed: f64,
    pub fastest: f64,
    pub fastest_at: f64,
    /// Degrees from where the actor faces, seen from above; to the left is positive. And the most so far.
    pub off: f64,
    pub most_off: f64,
    pub on: bool,
    forward: DVec3,
}

#[derive(Default, Debug)]
pub struct Play {
    time: f64,
    pub stage: Stage,
    nodes: BTreeMap<Id, Node>,
    eyes: BTreeMap<Id, Eyes>,
    watchers: BTreeMap<Id, Watcher>,
    measures: BTreeMap<Id, Measure>,
    props: BTreeMap<Id, PropAnim>,
    templates: BTreeMap<Id, Vec<Id>>,
    /// Entities by the lower case name of their parent.
    children: HashMap<String, Vec<Id>>,
    /// Template entities that are not there yet.
    waiting: HashSet<Id>,
    /// Templates that spawned.
    spawned: HashSet<Id>,
    killed: HashSet<Id>,
    beams: BTreeMap<Id, Beam>,
    camera: Option<Camera>,
    did: Vec<Did>,
    /// What was said already: a script that finds nobody tries again every second.
    told: HashSet<Event>,
    first: Vec<Id>,
    /// Distances of conditions that the user changes while the scene runs.
    tuned: HashMap<(Id, &'static str), f64>,
}

/// NPCs that attack the player when they see him. An `ai_relationship` can change it.
fn hostile_class(class: &str) -> bool {
    const FRIENDS: &str = " npc_citizen npc_alyx npc_barney npc_eli npc_kleiner npc_monk npc_vortigaunt npc_mossman \
        npc_magnusson npc_dog npc_gman npc_breen npc_fisherman npc_crow npc_pigeon npc_seagull npc_bullseye \
        npc_furniture npc_launcher npc_puppet npc_missiledefense ";
    class.starts_with("npc_") && !FRIENDS.contains(&format!(" {class} "))
}

fn is_prop(class: &str) -> bool {
    class.starts_with("prop_dynamic")
}
impl Play {
    /// The scene of the map, or None when it has nothing of the kind. [Play::begin] starts it.
    pub fn new(now: &Now<'_>) -> Option<Play> {
        let mut play = Play::default();
        let mut ids = Vec::new();
        let mut npcs = Vec::new();
        let mut wanted: Vec<String> = Vec::new();
        for n in now.state.doc.scene().entities().values() {
            let e = &n.entity;
            if let Some(parent) = e.get("parentname").map(str::trim).filter(|p| !p.is_empty()) {
                let name = parent.split(',').next().unwrap_or(parent).trim().to_ascii_lowercase();
                play.children.entry(name).or_default().push(e.id);
            }
            let wants = match class(e).as_str() {
                "scripted_sequence" => "m_iszEntity",
                "ai_script_conditions" => "Actor",
                "logic_measure_movement" => "MeasureTarget",
                "point_viewcontrol" => "target",
                "point_template" => {
                    play.templates.insert(e.id, Vec::new());
                    continue;
                }
                c => {
                    if is_npc(c) {
                        npcs.push(e.id);
                    }
                    continue;
                }
            };
            ids.push(e.id);
            wanted.push(text(e, wants).to_owned());
        }
        if ids.is_empty() && npcs.is_empty() && play.templates.is_empty() {
            return None;
        }
        wanted.retain(|w| !w.is_empty());
        for (template, members) in &mut play.templates {
            let Some(e) = now.entity(*template) else { continue };
            for i in 1..=16 {
                members.extend(now.all(text(e, &format!("Template{i:02}"))));
            }
            members.sort_unstable();
            members.dedup();
            // "Don't remove template entities" leaves the originals in the map.
            if !flag(e, 1) {
                play.waiting.extend(members.iter().copied());
            }
        }
        for list in play.children.values_mut() {
            list.sort_unstable();
        }
        // Only the NPCs of a scene act. The others stand as in the editor.
        npcs.retain(|id| {
            let Some(e) = now.entity(*id) else { return false };
            let sees = |c: &hp_vmf::Connection| {
                let o = c.output.to_ascii_lowercase();
                o.starts_with("onfound") || o.starts_with("onlost")
            };
            wanted.iter().any(|w| is_named(e, w) || e.classname.eq_ignore_ascii_case(w)) || e.connections.iter().any(sees)
        });
        ids.extend(npcs);
        if ids.is_empty() && play.templates.is_empty() {
            return None;
        }
        ids.retain(|id| !play.waiting.contains(id));
        ids.sort_unstable();
        play.first = ids;
        Some(play)
    }

    /// Puts the entities on stage that are in the map from the start. Call it once those of the templates are gone.
    pub fn begin(&mut self, now: &Now<'_>) {
        let ids = std::mem::take(&mut self.first);
        self.appear(now, &ids, None);
    }

    /// Entities that wait for their template.
    pub fn waiting(&self) -> &HashSet<Id> {
        &self.waiting
    }

    /// Changes a distance of an `ai_script_conditions` from now on, also when it appears again.
    pub fn tune(&mut self, id: Id, key: &'static str, value: f64) {
        self.tuned.insert((id, key), value);
        if let Some(w) = self.watchers.get_mut(&id) {
            report::set_distance(&mut w.conditions, key, value);
        }
    }

    /// The places the scene happens at.
    pub fn centers(&self, feet: DVec3) -> Vec<DVec3> {
        let mut out = vec![feet];
        out.extend(self.stage.actors.values().filter(|a| a.present && a.mind != Mind::Dead).map(|a| a.origin));
        out
    }

    pub fn take_did(&mut self) -> Vec<Did> {
        std::mem::take(&mut self.did)
    }

    fn note(&mut self, text: String) {
        self.did.push(Did::Note(text));
    }

    fn node(&mut self, now: &Now<'_>, id: Id) {
        if self.nodes.contains_key(&id) {
            return;
        }
        let Some(e) = now.entity(id) else { return };
        let home = home(e);
        self.nodes.insert(id, Node { local: home, parent: None, home, aim: None });
        self.aim(now, id, text(e, "target"));
        self.adopt_children(now, id, e);
    }

    fn adopt_children(&mut self, now: &Now<'_>, id: Id, e: &Entity) {
        let name = text(e, "targetname").to_ascii_lowercase();
        if self.children.contains_key(&name) && now.find(&name) == Some(id) {
            for child in self.children.get(&name).cloned().unwrap_or_default() {
                if now.entity(child).is_some() && self.nodes.get(&child).is_none_or(|n| n.parent.is_none()) {
                    self.node(now, child);
                    self.adopt(now, child);
                }
            }
        }
    }

    /// `parentname` of the map: "name" keeps the place, "name,attachment" goes onto the attachment.
    fn adopt(&mut self, now: &Now<'_>, id: Id) {
        let Some(e) = now.entity(id) else { return };
        let mut parts = text(e, "parentname").split(',').map(str::trim);
        let Some(parent) = parts.next().and_then(|p| now.find(p)).filter(|p| *p != id) else { return };
        self.link(now, id, parent);
        if let Some(attachment) = parts.next().filter(|a| !a.is_empty()) {
            self.attach(now, id, attachment, false);
        }
    }

    fn link(&mut self, now: &Now<'_>, id: Id, parent: Id) {
        let world = self.world_of(now, id, 0);
        let frame = self.world_of(now, parent, 0);
        if let Some(n) = self.nodes.get_mut(&id) {
            n.parent = Some((parent, None));
            n.local = frame.inverse() * world;
        }
    }

    fn unlink(&mut self, now: &Now<'_>, id: Id) {
        let world = self.world_of(now, id, 0);
        if let Some(n) = self.nodes.get_mut(&id) {
            n.parent = None;
            n.local = world;
        }
    }

    fn attach(&mut self, now: &Now<'_>, id: Id, attachment: &str, keep: bool) {
        let world = self.world_of(now, id, 0);
        let Some((parent, _)) = self.nodes.get(&id).and_then(|n| n.parent.clone()) else {
            self.note(tf!("viewport.scene.no_parent", now.label(id)));
            return;
        };
        let Some(point) = self.attachment(now, parent, attachment) else {
            self.note(tf!("viewport.scene.no_attachment", now.label(parent), attachment));
            return;
        };
        let frame = self.world_of(now, parent, 0) * point;
        if let Some(n) = self.nodes.get_mut(&id) {
            n.parent = Some((parent, Some(attachment.to_owned())));
            n.local = if keep { frame.inverse() * world } else { DMat4::IDENTITY };
        }
    }

    /// An attachment of an animated entity, from its origin.
    fn attachment(&self, now: &Now<'_>, id: Id, name: &str) -> Option<DMat4> {
        let anim = &now.around.anim;
        let actor = self.stage.actors.get(&id).or_else(|| self.props.get(&id).map(|p| &p.actor));
        let (model, sequence, cycle) = match actor {
            Some(a) => (a.model.clone(), a.sequence.clone(), a.cycle),
            None => (now.entity(id)?.get("model")?.trim().to_owned(), None, 0.0),
        };
        let sequence = sequence.or_else(|| anim.idle(&model)).unwrap_or_default();
        anim.attachment(&model, &sequence, cycle, name)
    }

    fn world_of(&self, now: &Now<'_>, id: Id, depth: usize) -> DMat4 {
        if let Some(a) = self.stage.actors.get(&id) {
            return matrix(a.origin, a.angles);
        }
        if now.physics.owns(id)
            && let Some((delta, e)) = now.physics.delta(id).zip(now.entity(id))
        {
            return delta * home(e);
        }
        let Some(node) = self.nodes.get(&id) else {
            let place = now.entity(id).map_or(DMat4::IDENTITY, home);
            return now.moved.get(&id).map_or(place, |m| *m * place);
        };
        match &node.parent {
            Some((parent, attachment)) if depth < DEEP => {
                let frame = self.world_of(now, *parent, depth + 1);
                let point = attachment.as_deref().and_then(|a| self.attachment(now, *parent, a));
                frame * point.unwrap_or(DMat4::IDENTITY) * node.local
            }
            _ => now.moved.get(&id).map_or(node.local, |m| *m * node.local),
        }
    }

    /// The `target` of an `env_projectedtexture`.
    fn aim(&mut self, now: &Now<'_>, id: Id, target: &str) {
        let light = now.entity(id).is_some_and(|e| e.classname.eq_ignore_ascii_case("env_projectedtexture"));
        let spot = self.spot(now, target).filter(|_| light);
        if let Some(n) = self.nodes.get_mut(&id) {
            n.aim = spot;
        }
    }

    /// Where an entity is shown: as [`Self::world_of`], and a light turned to its target.
    fn shown(&self, now: &Now<'_>, id: Id) -> DMat4 {
        let world = self.world_of(now, id, 0);
        let Some(aim) = self.nodes.get(&id).and_then(|n| n.aim) else { return world };
        let Some(target) = self.spot_matrix(now, aim, false) else { return world };
        let origin = world.w_axis.truncate();
        let to = target.w_axis.truncate() - origin;
        if to.length() < 1e-3 {
            return world;
        }
        let pitch = -to.z.atan2(to.truncate().length()).to_degrees();
        matrix(origin, DVec3::new(pitch, to.y.atan2(to.x).to_degrees(), 0.0))
    }

    fn move_to(&mut self, now: &Now<'_>, id: Id, world: DMat4) {
        self.node(now, id);
        if let Some(a) = self.stage.actors.get_mut(&id) {
            a.origin = world.w_axis.truncate();
            a.angles = angles_of(&world);
            return;
        }
        let parent = self.nodes.get(&id).and_then(|n| n.parent.clone());
        let frame = parent.map(|(p, a)| {
            let point = a.and_then(|a| self.attachment(now, p, &a)).unwrap_or(DMat4::IDENTITY);
            self.world_of(now, p, 0) * point
        });
        if let Some(n) = self.nodes.get_mut(&id) {
            n.local = frame.map_or(world, |f| f.inverse() * world);
        }
    }
    fn prop(&mut self, now: &Now<'_>, e: &Entity) {
        self.node(now, e.id);
        let mut actor = Actor::new(e.id, &class(e), text(e, "targetname"), text(e, "model"), DVec3::ZERO, DVec3::ZERO);
        let default = text(e, "DefaultAnim").to_owned();
        let running = !default.is_empty() && actor.show(&*now.around.anim, Some(default.clone()));
        self.props.entry(e.id).or_insert(PropAnim { actor, default, running });
    }

    /// Entities come into the world: at the map start, or from a template (`placement` moves them).
    fn appear(&mut self, now: &Now<'_>, ids: &[Id], placement: Option<DMat4>) {
        let place = |e: &Entity| placement.map_or_else(|| home(e), |p| p * home(e));
        let mut scripts = Vec::new();
        let mut npcs = Vec::new();
        let mut watchers = Vec::new();
        let mut measures = Vec::new();
        for e in ids.iter().filter_map(|id| now.entity(*id)) {
            self.waiting.remove(&e.id);
            self.killed.remove(&e.id);
            let world = place(e);
            let origin = world.w_axis.truncate();
            self.nodes.insert(e.id, Node { local: world, parent: None, home: home(e), aim: None });
            match class(e).as_str() {
                "scripted_sequence" => {
                    scripts.push(ScriptDef::read(e.id, origin, angles_of(&world).y, |k| e.get(k)));
                }
                "ai_script_conditions" => {
                    let mut conditions = ScriptConditions::from_keyvalues(&|k| e.get(k).map(str::to_owned));
                    for ((_, key), value) in self.tuned.iter().filter(|(k, _)| k.0 == e.id) {
                        report::set_distance(&mut conditions, key, *value);
                    }
                    let asleep = conditions.start_disabled;
                    watchers.push((e.id, asleep));
                    self.watchers
                        .insert(e.id, Watcher { conditions, enabled: false, asleep, runs: Vec::new(), last: None });
                }
                "logic_measure_movement" => {
                    let scale = float(e, "TargetScale", 0.0);
                    let eyes = text(e, "MeasureType") == "1";
                    self.measures.insert(e.id, Measure { scale, eyes, on: true, ..Default::default() });
                    measures.push(e);
                }
                c if is_npc(c) => {
                    let mut a = Actor::new(e.id, c, text(e, "targetname"), text(e, "model"), origin, angles_of(&world));
                    if let Some(z) = hp_seq::actor::SceneWorld::ground(&now.world(), origin + DVec3::Z * 8.0, 264.0) {
                        a.origin.z = z;
                    }
                    self.stage.add_actor(a);
                    let bits = float(e, "spawnflags", 0.0) as u32;
                    let rules = SightRules::for_class(c, bits, &|k| e.get(k).map(str::to_owned));
                    let hostile = self.relation(now, e).unwrap_or_else(|| hostile_class(c));
                    self.eyes.insert(e.id, Eyes { rules, hostile, look: None, found: false, next: 0.0 });
                    npcs.push(e);
                }
                _ => {}
            }
        }
        for e in ids.iter().filter_map(|id| now.entity(*id)) {
            if is_prop(&class(e)) && !text(e, "DefaultAnim").is_empty() {
                self.props.remove(&e.id);
                self.prop(now, e);
            }
            if self.nodes.get(&e.id).is_some_and(|n| n.parent.is_none()) {
                self.adopt(now, e.id);
            }
            self.adopt_children(now, e.id, e);
            self.aim(now, e.id, text(e, "target"));
        }
        self.stage.add_scripts(scripts);
        for e in measures {
            self.set_measure(now, e.id, "setmeasuretarget", text(e, "MeasureTarget"));
            self.set_measure(now, e.id, "setmeasurereference", text(e, "MeasureReference"));
            self.set_measure(now, e.id, "settarget", text(e, "target"));
            self.set_measure(now, e.id, "settargetreference", text(e, "TargetReference"));
        }
        for e in npcs {
            self.wake_watchers(now, e, &watchers);
        }
        for (id, asleep) in watchers {
            if !asleep {
                self.watch(now, id);
            }
        }
    }

    /// The disposition an `ai_relationship` that is active from the start gives this NPC to the player.
    fn relation(&self, now: &Now<'_>, npc: &Entity) -> Option<bool> {
        let entities = now.state.doc.scene().entities().values().map(|n| &n.entity);
        let active = entities.filter(|e| {
            e.classname.eq_ignore_ascii_case("ai_relationship") && key_true(e, "StartActive") && !now.gone.contains(&e.id)
        });
        let mut found: Vec<_> = active.filter(|e| relates(e, npc)).collect();
        found.sort_by_key(|e| e.id);
        found.last().map(|e| hates(e))
    }

    /// `ForceSpawn`: `at` is where the template is thought to be, else it is where it is.
    pub fn spawn(&mut self, now: &Now<'_>, template: Id, at: Option<DMat4>) {
        let Some(e) = now.entity(template) else { return };
        let members = self.members(template).to_vec();
        if !self.spawned.insert(template) {
            self.note(tf!("viewport.scene.second_copy", label(e)));
        }
        for id in &members {
            self.remove(*id);
        }
        // Without "Preserve entity names" the game adds a number to the names that the group itself uses.
        if !flag(e, 2) {
            let group: Vec<&Entity> = members.iter().filter_map(|id| now.entity(*id)).collect();
            let used = |name: &str| {
                !name.is_empty() && group.iter().flat_map(|e| &e.connections).any(|c| c.target.eq_ignore_ascii_case(name))
            };
            if let Some(renamed) = group.iter().map(|e| text(e, "targetname")).find(|n| used(n)) {
                self.note(tf!("viewport.scene.renamed", label(e), renamed));
            }
        }
        self.appear(now, &members, at.map(|at| at * home(e).inverse()));
    }

    pub fn members(&self, template: Id) -> &[Id] {
        self.templates.get(&template).map_or(&[], Vec::as_slice)
    }

    /// Where an entity is now, for `ForceSpawnAtEntityOrigin`.
    pub fn place_of(&self, now: &Now<'_>, id: Id) -> DMat4 {
        self.world_of(now, id, 0)
    }

    pub fn where_is(&self, now: &Now<'_>, id: Id) -> (DVec3, DVec3) {
        split(&self.shown(now, id))
    }

    /// What goes when this entity is killed: itself and everything parented to it.
    pub fn family(&self, id: Id) -> Vec<Id> {
        let mut out = vec![id];
        let mut i = 0;
        while let Some(&parent) = out.get(i) {
            let children = self.nodes.iter().filter(|(_, n)| n.parent.as_ref().is_some_and(|p| p.0 == parent));
            let new: Vec<Id> = children.map(|(c, _)| *c).filter(|c| !out.contains(c)).collect();
            out.extend(new);
            i += 1;
        }
        out
    }

    pub fn kill(&mut self, id: Id) {
        self.remove(id);
        if self.nodes.contains_key(&id) {
            self.killed.insert(id);
        }
    }

    fn remove(&mut self, id: Id) {
        self.stage.kill(id);
        self.stage.remove_script(id);
        self.watchers.remove(&id);
        self.measures.remove(&id);
        self.props.remove(&id);
        self.eyes.remove(&id);
        self.camera.take_if(|c| c.id == id);
    }

    /// Runs the scripts with the services of the map.
    fn direct<R>(&mut self, now: &Now<'_>, f: impl FnOnce(&mut Stage, &Services<'_>) -> R) -> R {
        let world = now.world();
        let route = |class: &str, a: DVec3, b: DVec3| world.route(class, a, b);
        let out = f(&mut self.stage, &Services { anim: &*now.around.anim, world: &world, route: &route });
        self.drain(now);
        out
    }

    fn drain(&mut self, now: &Now<'_>) {
        for event in self.stage.take_events() {
            let text = match &event {
                Event::Output { entity, output } => {
                    if *output == "OnBeginSequence" {
                        self.told.retain(|t| !matches!(t, Event::NoActor { script } | Event::Busy { script, .. } if script == entity));
                    }
                    self.did.push(Did::Output(*entity, output));
                    continue;
                }
                Event::NoSequence { actor, sequence } => tf!("viewport.scene.no_sequence", now.label(*actor), sequence),
                Event::NoActor { script } => {
                    let who = self.stage.script(*script).map(|s| s.entity.clone()).unwrap_or_default();
                    tf!("viewport.scene.no_actor", now.label(*script), who)
                }
                Event::Busy { script, actor } => tf!("viewport.scene.busy", now.label(*script), now.label(*actor)),
                Event::Attacks { actor } => tf!("viewport.scene.starts_attack", now.label(*actor)),
            };
            if matches!(event, Event::Attacks { .. }) || self.told.insert(event) {
                self.note(text);
            }
        }
    }
    fn wake_watchers(&mut self, now: &Now<'_>, npc: &Entity, new: &[(Id, bool)]) {
        let ids: Vec<Id> = self.watchers.keys().copied().filter(|id| !new.iter().any(|n| n.0 == *id)).collect();
        for id in ids {
            let Some(w) = self.watchers.get_mut(&id) else { continue };
            if (!w.enabled && w.asleep) || !is_named(npc, &w.conditions.actor) {
                continue;
            }
            if !w.runs.iter().any(|r| r.0 == Some(npc.id)) {
                w.runs.push((Some(npc.id), ConditionRun::new(&w.conditions, self.time, 0.5)));
            }
            if !w.enabled {
                self.watch(now, id);
            }
        }
    }

    /// `CAI_ScriptConditions::Enable`.
    fn watch(&mut self, now: &Now<'_>, id: Id) {
        let time = self.time;
        let Some(w) = self.watchers.get_mut(&id) else { return };
        let actors: Vec<Option<Id>> = if w.conditions.actor.trim().is_empty() {
            vec![None]
        } else {
            let mut all = now.all(&w.conditions.actor);
            all.retain(|id| self.stage.actors.get(id).is_some_and(|a| a.present && a.mind != Mind::Dead));
            all.sort_unstable();
            all.into_iter().map(Some).collect()
        };
        if actors.is_empty() && w.runs.is_empty() {
            w.enabled = false;
            self.did.push(Did::Output(id, "NoValidActors"));
            return;
        }
        for actor in actors {
            if !w.runs.iter().any(|r| r.0 == actor) {
                w.runs.push((actor, ConditionRun::new(&w.conditions, time, 0.5)));
            }
        }
        w.enabled = true;
    }

    fn spot(&self, now: &Now<'_>, name: &str) -> Option<Spot> {
        if name.trim().to_ascii_lowercase().starts_with("!player") {
            return Some(Spot::Player);
        }
        now.find(name).map(Spot::Entity)
    }

    fn set_measure(&mut self, now: &Now<'_>, id: Id, input: &str, name: &str) -> bool {
        let spot = self.spot(now, name);
        let entity = now.find(name);
        for id in [spot, entity.map(Spot::Entity)].into_iter().flatten() {
            if let Spot::Entity(id) = id {
                self.node(now, id);
            }
        }
        if spot.is_none() {
            self.note(tf!("viewport.scene.measure_missing", now.label(id), name));
        }
        let Some(m) = self.measures.get_mut(&id) else { return false };
        match input {
            "setmeasuretarget" => {
                m.measured = spot;
                // The game looks the other two up again here.
                let (target, reference) = (m.target_name.clone(), m.target_reference_name.clone());
                m.target = now.find(&target).or(m.target);
                m.target_reference = now.find(&reference).map(Spot::Entity).or(m.target_reference);
            }
            "setmeasurereference" => m.reference = spot,
            "settarget" => {
                m.target = entity;
                name.clone_into(&mut m.target_name);
            }
            "settargetreference" => {
                m.target_reference = spot;
                name.clone_into(&mut m.target_reference_name);
            }
            _ => return false,
        }
        true
    }

    /// Inputs of a scene. False: not one of them.
    pub fn input(&mut self, now: &Now<'_>, id: Id, input: &str, param: &str) -> bool {
        let Some(e) = now.entity(id) else { return false };
        let c = class(e);
        let param = param.trim();
        match (input, c.as_str()) {
            ("beginsequence", "scripted_sequence") => self.direct(now, |stage, sv| stage.begin(id, sv)),
            ("movetoposition", "scripted_sequence") => self.direct(now, |stage, sv| stage.move_to_position(id, sv)),
            ("cancelsequence", "scripted_sequence") => self.direct(now, |stage, _| stage.cancel(id)),
            ("setanimation", c) if is_prop(c) => {
                self.prop(now, e);
                if let Some(p) = self.props.get_mut(&id) {
                    p.running = p.actor.show(&*now.around.anim, Some(param.to_owned()));
                    if p.running {
                        self.did.push(Did::Output(id, "OnAnimationBegun"));
                    } else {
                        self.note(tf!("viewport.scene.no_sequence", label(e), param));
                    }
                }
            }
            ("setdefaultanimation", c) if is_prop(c) => {
                self.prop(now, e);
                if let Some(p) = self.props.get_mut(&id) {
                    param.clone_into(&mut p.default);
                }
            }
            ("setparent", _) => {
                self.node(now, id);
                match now.find(param).filter(|p| *p != id) {
                    Some(parent) if !self.family(id).contains(&parent) => {
                        self.node(now, parent);
                        self.link(now, id, parent);
                    }
                    _ => self.unlink(now, id),
                }
            }
            ("clearparent", _) => {
                self.node(now, id);
                self.unlink(now, id);
            }
            ("setparentattachment", _) => self.attach_input(now, id, param, false),
            ("setparentattachmentmaintainoffset", _) => self.attach_input(now, id, param, true),
            ("enable", "ai_script_conditions") => {
                if let Some(w) = self.watchers.get_mut(&id) {
                    w.asleep = false;
                }
                self.watch(now, id);
            }
            ("disable", "ai_script_conditions") => {
                if let Some(w) = self.watchers.get_mut(&id) {
                    w.asleep = true;
                    w.enabled = false;
                }
            }
            ("enable" | "disable", "logic_measure_movement") => {
                if let Some(m) = self.measures.get_mut(&id) {
                    m.on = input == "enable";
                }
            }
            ("settargetscale", "logic_measure_movement") => {
                if let Some(m) = self.measures.get_mut(&id) {
                    m.scale = param.parse().unwrap_or(0.0);
                }
            }
            (_, "logic_measure_movement") => return self.set_measure(now, id, input, param),
            ("enable", "point_viewcontrol") => self.take_view(now, e),
            ("disable", "point_viewcontrol") => {
                self.camera.take_if(|c| c.id == id);
                self.did.push(Did::Output(id, "OnEndFollow"));
            }
            ("target", "env_projectedtexture") => {
                self.node(now, id);
                self.aim(now, id, param);
            }
            ("applyrelationship" | "revertrelationship" | "reverttodefaultrelationship", "ai_relationship") => {
                let ids: Vec<Id> = self.eyes.keys().copied().collect();
                for npc in ids {
                    let Some(n) = now.entity(npc).filter(|n| relates(e, n)) else { continue };
                    let npc_class = class(n);
                    if let Some(eyes) = self.eyes.get_mut(&npc)
                    {
                        eyes.hostile = if input == "applyrelationship" { hates(e) } else { hostile_class(&npc_class) };
                    }
                }
            }
            ("updateenemymemory", c) if is_npc(c) => {
                self.join(now, id);
                if param.to_ascii_lowercase().starts_with("!player") {
                    self.stage.alert(id);
                }
            }
            ("interrupt", c) if is_npc(c) => {
                self.join(now, id);
                self.direct(now, |stage, _| stage.interrupt(id));
            }
            _ => return false,
        }
        true
    }

    /// An NPC that was not in the scene until now.
    fn join(&mut self, now: &Now<'_>, id: Id) {
        if !self.stage.actors.contains_key(&id) {
            self.appear(now, &[id], None);
        }
    }

    fn attach_input(&mut self, now: &Now<'_>, id: Id, attachment: &str, keep: bool) {
        self.node(now, id);
        self.attach(now, id, attachment, keep);
    }

    fn take_view(&mut self, now: &Now<'_>, e: &Entity) {
        if let Some(old) = &self.camera {
            if old.id == e.id {
                return;
            }
            self.did.push(Did::Output(old.id, "OnEndFollow"));
        }
        let (origin, angles) = split(&self.world_of(now, e.id, 0));
        let target = if flag(e, 2) { Some(Spot::Player) } else { self.spot(now, text(e, "target")) };
        let glide = key_true(e, "interpolatepositiontoplayer");
        let at_player = glide || flag(e, 1);
        let eye = now.eye();
        self.camera = Some(Camera {
            id: e.id,
            origin: if at_player { eye } else { origin },
            angles: if at_player { DVec3::new(now.look.0, now.look.1, 0.0) } else { angles },
            // Without a target nothing in the game ends it but Disable.
            until: (target.is_some() && !flag(e, 8)).then(|| self.time + float(e, "wait", 0.0)),
            target,
            attachment: text(e, "targetattachment").to_owned(),
            snap: flag(e, 16),
            from: (glide && target.is_some()).then_some((eye, self.time)),
            holds_player: flag(e, 4),
        });
    }
    pub fn step(&mut self, now: &Now<'_>, dt: f64) {
        self.time += dt;
        self.direct(now, |stage, sv| stage.step(dt, sv, now.feet));
        self.step_props(now, dt);
        let scripts: Vec<Id> = self
            .nodes
            .iter()
            .filter(|(id, n)| n.parent.is_some() && self.stage.has_script(**id))
            .map(|(id, _)| *id)
            .collect();
        for id in scripts {
            let (origin, angles) = split(&self.world_of(now, id, 0));
            self.stage.place_script(id, origin, angles.y);
        }
        self.look(now);
        self.test_conditions(now);
        self.measure(now);
        self.step_beams(now, dt);
        self.step_camera(now, dt);
    }

    fn step_props(&mut self, now: &Now<'_>, dt: f64) {
        for (id, p) in &mut self.props {
            if !p.running {
                continue;
            }
            p.actor.animate(dt, false);
            let looping = p.actor.cycle < 1.0;
            if p.actor.finished() && !looping {
                self.did.push(Did::Output(*id, "OnAnimationDone"));
                p.running = !p.default.is_empty() && p.actor.show(&*now.around.anim, Some(p.default.clone()));
            }
        }
    }

    /// The actor an entity hangs on, in the end.
    fn carrier(&self, mut id: Id) -> Option<Id> {
        for _ in 0..DEEP {
            if self.stage.actors.contains_key(&id) {
                return Some(id);
            }
            id = self.nodes.get(&id)?.parent.as_ref()?.0;
        }
        None
    }

    fn step_beams(&mut self, now: &Now<'_>, dt: f64) {
        let mut carried: Vec<(Id, Id)> = Vec::new();
        for m in self.measures.values().filter(|m| m.on) {
            if let (Some(Spot::Entity(measured)), Some(light), Some(_), Some(home)) =
                (m.measured, m.target, m.reference, m.target_reference)
                && let Some(actor) = self.carrier(measured).or_else(|| match home {
                    // The angles come from something else (a train that glides), the place from the actor.
                    Spot::Entity(h) => self.carrier(h),
                    Spot::Player => None,
                })
            {
                carried.push((light, actor));
            }
        }
        carried.extend(self.nodes.keys().filter_map(|id| Some((*id, self.carrier(*id)?))));
        let mut old = std::mem::take(&mut self.beams);
        for (id, actor) in carried {
            let Some(e) = now.entity(id).filter(|e| e.classname.eq_ignore_ascii_case("env_projectedtexture")) else {
                continue;
            };
            let on = now.lights.get(&id).and_then(|l| l.on).unwrap_or_else(|| flag(e, 1));
            let Some(a) = self.stage.actors.get(&actor).filter(|a| a.present && a.mind != Mind::Dead) else { continue };
            let forward = self.shown(now, id).x_axis.truncate().normalize_or_zero();
            let known = old.remove(&id);
            let mut beam = known.unwrap_or(Beam { forward, ..Default::default() });
            beam.actor = actor;
            beam.on = on;
            if dt > 0.0 {
                beam.speed = beam.forward.angle_between(forward).to_degrees() / dt;
                if !beam.speed.is_finite() {
                    beam.speed = 0.0;
                }
            }
            beam.forward = forward;
            beam.off = normalized(forward.y.atan2(forward.x).to_degrees() - a.angles.y);
            if on {
                if beam.speed > beam.fastest {
                    beam.fastest = beam.speed;
                    beam.fastest_at = self.time;
                }
                if beam.off.abs() > beam.most_off.abs() {
                    beam.most_off = beam.off;
                }
            }
            self.beams.insert(id, beam);
        }
    }

    /// The lights that actors carry.
    pub fn beams(&self) -> &BTreeMap<Id, Beam> {
        &self.beams
    }

    /// Where an NPC looks: its head when the model tells, else its body.
    fn gaze(&self, now: &Now<'_>, a: &Actor) -> DVec3 {
        let body = facing(a);
        let head = self.attachment(now, a.id, "eyes").map(|m| (matrix(a.origin, a.angles) * m).x_axis.truncate());
        let head = head.map(|h| h.with_z(0.0)).filter(|h| h.length() > 0.3).map(DVec3::normalize);
        // An attachment whose axes point elsewhere says nothing.
        head.filter(|h| h.dot(body) > -0.2).unwrap_or(body)
    }

    fn look(&mut self, now: &Now<'_>) {
        let world = now.world();
        let gazes: HashMap<Id, DVec3> =
            self.eyes.keys().filter_map(|id| Some((*id, self.gaze(now, self.stage.actors.get(id)?)))).collect();
        for (id, eyes) in &mut self.eyes {
            let Some(a) = self.stage.actors.get(id).filter(|a| a.present && a.mind != Mind::Dead) else { continue };
            if self.time + 1e-6 >= eyes.next {
                eyes.next = self.time + LOOK_EVERY;
                if eyes.rules.attention == Attention::WaitsTillSeen {
                    let hull = hull_of_class(&a.class).unwrap_or(hp_seq::ain::Hull::Human);
                    if player_notices(now.eye(), now.forward(), a.origin, hull, &world) {
                        eyes.rules.attention = Attention::Awake;
                    }
                }
                let eye = a.origin + eyes.rules.eye_offset;
                let gaze = gazes.get(id).copied().unwrap_or_else(|| facing(a));
                let look = look_from(&eyes.rules, a.origin, eye, gaze, now.feet, now.crouched, &world);
                let before = eyes.look.as_ref().is_some_and(|l| l.seen);
                if look.seen != before {
                    let text = report::sight_text(now.state, &look, &eyes.rules);
                    self.did.push(Did::Sight { npc: *id, seen: look.seen, text });
                    if !look.seen && eyes.found && a.mind != Mind::Script {
                        self.did.push(Did::Output(*id, "OnLostEnemyLOS"));
                        self.did.push(Did::Output(*id, "OnLostPlayerLOS"));
                    }
                }
                eyes.look = Some(look);
            }
            let seen = eyes.look.as_ref().is_some_and(|l| l.seen);
            // In a script the game does not choose an enemy (`ChooseEnemy`), so nothing is found yet.
            if !eyes.found && a.mind != Mind::Script && a.free > THINK + 1e-6 && (a.enemy || (eyes.hostile && seen)) {
                eyes.found = true;
                self.stage.alert(*id);
                self.did.push(Did::Output(*id, "OnFoundEnemy"));
                self.did.push(Did::Output(*id, "OnFoundPlayer"));
            }
        }
    }

    fn actor_now(&self, now: &Now<'_>, id: Id) -> Option<ActorNow> {
        let a = self.stage.actors.get(&id).filter(|a| a.present && a.mind != Mind::Dead)?;
        let rules = self.eyes.get(&id)?.rules.clone();
        Some(ActorNow {
            origin: a.origin,
            eye: a.origin + rules.eye_offset,
            forward: self.gaze(now, a),
            rules,
            state: match a.mind {
                Mind::Ai => NpcState::Idle,
                Mind::Script => NpcState::Script,
                Mind::Attack => NpcState::Combat,
                Mind::Dead => NpcState::Other,
            },
            in_player_pvs: true,
            in_vehicle: false,
        })
    }

    fn test_conditions(&mut self, now: &Now<'_>) {
        let world = now.world();
        let mut watchers = std::mem::take(&mut self.watchers);
        for (id, w) in &mut watchers {
            if !w.enabled {
                continue;
            }
            let count = w.runs.len();
            w.runs.retain(|(actor, _)| actor.is_none_or(|a| self.actor_now(now, a).is_some()));
            if w.runs.is_empty() && count > 0 {
                if count == 1 {
                    self.did.push(Did::Output(*id, "NoValidActors"));
                }
                w.enabled = false;
                continue;
            }
            let target = now.find(&w.conditions.target).map(|t| {
                let origin = self.world_of(now, t, 0).w_axis.truncate();
                let eye = self.actor_now(now, t).map_or(origin, |a| a.eye);
                TargetNow { origin, eye, center: origin.midpoint(eye) }
            });
            for (actor, run) in &mut w.runs {
                let actor = actor.and_then(|a| self.actor_now(now, a));
                let event = run.step(self.time, || {
                    let situation = Situation {
                        player_feet: now.feet,
                        player_crouching: now.crouched,
                        player_forward: now.forward(),
                        player_in_vehicle: false,
                        actor,
                        target,
                    };
                    let result = w.conditions.evaluate(&situation, &world);
                    let pass = result.all_pass();
                    w.last = Some(result);
                    pass
                });
                match event {
                    Some(ConditionEvent::Satisfied) => self.did.push(Did::Output(*id, "OnConditionsSatisfied")),
                    Some(ConditionEvent::TimedOut) => self.did.push(Did::Output(*id, "OnConditionsTimeout")),
                    None => {}
                }
            }
            if w.runs.iter().all(|r| r.1.is_done()) {
                w.enabled = false;
                w.runs.clear();
            }
        }
        self.watchers = watchers;
    }

    fn spot_matrix(&self, now: &Now<'_>, spot: Spot, eyes: bool) -> Option<DMat4> {
        Some(match (spot, eyes) {
            (Spot::Player, true) => matrix(now.eye(), DVec3::new(now.look.0, now.look.1, 0.0)),
            (Spot::Player, false) => matrix(now.feet, DVec3::new(0.0, now.look.1, 0.0)),
            (Spot::Entity(id), eyes) => {
                now.entity(id)?;
                let up = self.eyes.get(&id).filter(|_| eyes).map_or(DVec3::ZERO, |e| e.rules.eye_offset);
                DMat4::from_translation(up) * self.world_of(now, id, 0)
            }
        })
    }

    /// `MeasureThink`: the target is to its reference what the measured entity is to the measure reference.
    fn measure(&mut self, now: &Now<'_>) {
        let mut moves = Vec::new();
        for m in self.measures.values().filter(|m| m.on) {
            let (Some(measured), Some(reference), Some(target), Some(home)) =
                (m.measured, m.reference, m.target, m.target_reference)
            else {
                continue;
            };
            let (Some(measured), Some(reference), Some(home)) = (
                self.spot_matrix(now, measured, m.eyes),
                self.spot_matrix(now, reference, false),
                self.spot_matrix(now, home, false),
            ) else {
                continue;
            };
            let mut back = measured.inverse() * reference;
            if m.scale != 0.0 && m.scale != 1.0 {
                back.w_axis = (back.w_axis.truncate() / m.scale).extend(1.0);
            }
            if now.entity(target).is_some() {
                moves.push((target, home * back.inverse()));
            }
        }
        for (id, world) in moves {
            self.move_to(now, id, world);
        }
    }

    fn step_camera(&mut self, now: &Now<'_>, dt: f64) {
        let Some(mut c) = self.camera.take() else { return };
        if c.until.is_some_and(|t| t < self.time) {
            self.did.push(Did::Output(c.id, "OnEndFollow"));
            return;
        }
        if let Some((from, since)) = c.from {
            let t = ((self.time - since) / 2.0).clamp(0.0, 1.0);
            let end = self.world_of(now, c.id, 0).w_axis.truncate();
            c.origin = from.lerp(end, t * t * (3.0 - 2.0 * t));
            if t >= 1.0 {
                c.from = None;
            }
        }
        if let Some(spot) = c.target {
            let point = match spot {
                Spot::Entity(id) if !c.attachment.is_empty() => {
                    self.attachment(now, id, &c.attachment).map(|a| self.world_of(now, id, 0) * a)
                }
                _ => None,
            };
            if let Some(at) = point.or_else(|| self.spot_matrix(now, spot, false)) {
                let to = at.w_axis.truncate() - c.origin;
                let goal = (-to.z.atan2(to.truncate().length()).to_degrees(), to.y.atan2(to.x).to_degrees());
                // FollowTarget: the turning speed is 40 times the frame time times the difference.
                let share = if std::mem::take(&mut c.snap) { 1.0 } else { (40.0 * 0.015 * dt).min(1.0) };
                c.angles.x += normalized(goal.0 - c.angles.x) * share;
                c.angles.y = normalized(c.angles.y + normalized(goal.1 - c.angles.y) * share);
            }
        }
        self.camera = Some(c);
    }

    /// Where the scene camera looks from (place, pitch yaw roll), and whether the player is held still.
    pub fn view(&self) -> Option<(Id, DVec3, DVec3, bool)> {
        self.camera.as_ref().map(|c| (c.id, c.origin, c.angles, c.holds_player))
    }

    /// What is not as in the map.
    pub fn poses(&self, now: &Now<'_>) -> Vec<ActorPose> {
        let mut out: BTreeMap<Id, ActorPose> = BTreeMap::new();
        for a in self.stage.actors.values() {
            out.insert(a.id, a.pose());
        }
        for (id, node) in &self.nodes {
            if out.contains_key(id) || self.killed.contains(id) || self.waiting.contains(id) {
                continue;
            }
            let world = self.shown(now, *id);
            let anim = self.props.get(id).filter(|p| p.actor.sequence.is_some());
            if anim.is_none() && world.abs_diff_eq(node.home, 1e-6) {
                continue;
            }
            let (origin, angles) = split(&world);
            let mut pose = ActorPose { entity: *id, origin, angles, sequence: None, cycle: 0.0, visible: true };
            if let Some(p) = anim {
                pose.sequence.clone_from(&p.actor.sequence);
                pose.cycle = p.actor.cycle;
            }
            out.insert(*id, pose);
        }
        for id in self.killed.iter().chain(&self.waiting) {
            let place = now.state.doc.scene().entity(*id).map(|n| home(&n.entity)).unwrap_or_default();
            let (origin, angles) = split(&place);
            out.insert(*id, ActorPose { entity: *id, origin, angles, sequence: None, cycle: 0.0, visible: false });
        }
        out.into_values().collect()
    }
}

fn facing(a: &Actor) -> DVec3 {
    let (s, c) = a.angles.y.to_radians().sin_cos();
    DVec3::new(c, s, 0.0)
}

/// Origin and angles of a place.
fn split(m: &DMat4) -> (DVec3, DVec3) {
    (m.w_axis.truncate(), angles_of(m))
}

fn relates(relationship: &Entity, npc: &Entity) -> bool {
    let subject = text(relationship, "subject");
    text(relationship, "target").to_ascii_lowercase().trim_start_matches('!').starts_with("player")
        && (is_named(npc, subject) || npc.classname.eq_ignore_ascii_case(subject))
}

fn hates(relationship: &Entity) -> bool {
    text(relationship, "disposition") == "1"
}
#[cfg(test)]
pub(super) mod tests;
