//! Scripted sequences: `scripted_sequence` of SDK 2013 (`scripted.cpp`, the script tasks of
//! `ai_basenpc_schedule.cpp`) as a state machine without the engine.
//!
//! [`Stage`] holds the scripts and the actors. The I/O simulation feeds it inputs, steps it and reads the
//! outputs back. Three rules of the game that surprise mappers are kept on purpose:
//!
//! - An NPC inside a script ignores the player: only damage or `CancelSequence` ends the script. It fights
//!   once no script holds it.
//! - A script without "Override AI" cannot take an NPC that is in another script (or in combat). It fires
//!   `OnCancelSequence`, looks again every second and starts when the NPC is free.
//! - Scripts with the same name wait for each other.

use std::collections::BTreeMap;

use glam::{DVec2, DVec3};

use crate::actor::{ActorPose, AnimSource, ClipInfo, Route, SceneWorld};

/// Spawnflags of `scripted_sequence`.
pub mod flags {
    pub const REPEATABLE: i64 = 4;
    pub const START_ON_SPAWN: i64 = 16;
    pub const NO_INTERRUPT: i64 = 32;
    pub const OVERRIDE_AI: i64 = 64;
    pub const LOOP_POST_IDLE: i64 = 256;
    pub const PRIORITY: i64 = 512;
    pub const CYCLIC: i64 = 1024;
    pub const ALLOW_DEATH: i64 = 4096;
}

/// Speeds used when the model has no walk or run (units per second).
const WALK_SPEED: f64 = 80.0;
const RUN_SPEED: f64 = 200.0;
/// Seconds between two thoughts of an NPC.
pub const THINK: f64 = 0.1;
/// How near an attacking NPC comes.
pub const ATTACK_DISTANCE: f64 = 300.0;
/// Sequences tried, in order, for an NPC that attacks.
const AIM_POSES: [&str; 9] = [
    "CombatIdle1",
    "Idle_Angry_SMG1",
    "Idle_Angry_Ar2",
    "idle_angry",
    "smg1angryidle1",
    "pistolangryidle2",
    "shootAR2s",
    "shootSMG1s",
    "shoot_smg1",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MoveTo {
    /// "No": plays where the NPC stands.
    #[default]
    Wait,
    Walk,
    Run,
    Custom,
    /// "Instantaneous".
    Teleport,
    /// "No - Turn to Face".
    Face,
}

/// One `scripted_sequence` as the map has it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptDef {
    pub id: u32,
    pub name: String,
    pub origin: DVec3,
    pub yaw: f64,
    /// `m_iszEntity`: a name, else a class.
    pub entity: String,
    pub radius: f64,
    pub pre_idle: String,
    pub entry: String,
    pub play: String,
    pub post_idle: String,
    pub custom_move: String,
    pub move_to: MoveTo,
    pub next_script: String,
    pub loop_action: bool,
    pub synch_post_idles: bool,
    pub flags: i64,
}

impl ScriptDef {
    /// Reads the keyvalues (`get` finds a key without regard to case).
    pub fn read<'a>(id: u32, origin: DVec3, yaw: f64, get: impl Fn(&str) -> Option<&'a str>) -> ScriptDef {
        let text = |key: &str| get(key).unwrap_or_default().trim().to_owned();
        let number = |key: &str| text(key).parse::<f64>().ok().filter(|v| v.is_finite()).unwrap_or(0.0);
        ScriptDef {
            id,
            name: text("targetname"),
            origin,
            yaw,
            entity: text("m_iszEntity"),
            radius: number("m_flRadius").max(0.0),
            pre_idle: text("m_iszIdle"),
            entry: text("m_iszEntry"),
            play: text("m_iszPlay"),
            post_idle: text("m_iszPostIdle"),
            custom_move: text("m_iszCustomMove"),
            move_to: match number("m_fMoveTo") as i64 {
                1 => MoveTo::Walk,
                2 => MoveTo::Run,
                3 => MoveTo::Custom,
                4 => MoveTo::Teleport,
                5 => MoveTo::Face,
                _ => MoveTo::Wait,
            },
            next_script: text("m_iszNextScript"),
            loop_action: number("m_bLoopActionSequence") != 0.0,
            synch_post_idles: number("m_bSynchPostIdles") != 0.0,
            flags: number("spawnflags") as i64,
        }
    }

    fn has(&self, flag: i64) -> bool {
        self.flags & flag != 0
    }
}

/// What the scripts ask of the editor.
pub struct Services<'a> {
    pub anim: &'a dyn AnimSource,
    pub world: &'a dyn SceneWorld,
    /// The way of an NPC of this class from one point to another.
    pub route: &'a dyn Fn(&str, DVec3, DVec3) -> Route,
}

/// What controls an actor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mind {
    /// Its AI, with nothing to do: it stands.
    #[default]
    Ai,
    Script,
    /// It fights the player. Only shown: faces, comes near, aims.
    Attack,
    Dead,
}

/// Where an actor is in its script.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    None,
    Moving,
    Facing,
    /// At the mark: waits for `BeginSequence`.
    Ready,
    /// Waits for the scripts with the same name.
    Waiting,
    Playing,
    PostIdle,
}

#[derive(Clone, Debug, Default)]
pub struct Actor {
    pub id: u32,
    pub name: String,
    pub class: String,
    pub model: String,
    pub origin: DVec3,
    pub angles: DVec3,
    /// False before its template spawns and after it is killed.
    pub present: bool,
    pub mind: Mind,
    pub phase: Phase,
    /// The script that holds it.
    pub script: Option<u32>,
    pub sequence: Option<String>,
    pub cycle: f32,
    pub route: Route,
    next: usize,
    /// It knows the player: seen while free, or told with `UpdateEnemyMemory`.
    pub enemy: bool,
    /// Seconds since a script held it. NPCs think ten times a second, so a script that follows within that time
    /// takes it before it notices anybody.
    pub free: f64,
    clip: Option<ClipInfo>,
    frozen: bool,
    finished: bool,
    repath: f64,
}

impl Actor {
    pub fn new(id: u32, class: &str, name: &str, model: &str, origin: DVec3, angles: DVec3) -> Actor {
        Actor {
            id,
            class: class.to_ascii_lowercase(),
            name: name.to_owned(),
            model: model.to_owned(),
            origin,
            angles,
            present: true,
            ..Default::default()
        }
    }

    pub fn pose(&self) -> ActorPose {
        ActorPose {
            entity: self.id,
            origin: self.origin,
            angles: self.angles,
            sequence: self.sequence.clone(),
            cycle: self.cycle,
            visible: self.present && self.mind != Mind::Dead,
        }
    }

    pub fn moving(&self) -> bool {
        self.next < self.route.points.len()
    }

    /// The points still ahead, from where it stands.
    pub fn ahead(&self) -> Vec<DVec3> {
        if !self.moving() {
            return Vec::new();
        }
        std::iter::once(self.origin).chain(self.route.points[self.next..].iter().copied()).collect()
    }
    /// Shows a sequence from its start (None: the idle). False when the model does not have it.
    pub fn show(&mut self, anim: &dyn AnimSource, sequence: Option<String>) -> bool {
        let named = sequence.as_deref().and_then(|s| anim.clip(&self.model, s));
        let known = sequence.is_none() || named.is_some();
        self.sequence = if known { sequence } else { None };
        self.clip = named.or_else(|| anim.idle(&self.model).and_then(|s| anim.clip(&self.model, &s)));
        self.cycle = 0.0;
        self.finished = false;
        self.frozen = false;
        known
    }

    /// The sequence reached its end (a looping one: its end at least once).
    pub fn finished(&self) -> bool {
        self.finished
    }

    /// Plays on, moved by the root movement of the sequence when `carry` is set.
    pub fn animate(&mut self, dt: f64, carry: bool) {
        if self.frozen {
            return;
        }
        let Some(clip) = self.clip.as_ref().filter(|c| c.seconds > 1e-4) else {
            self.finished = true;
            return;
        };
        let from = f64::from(self.cycle);
        let to = from + dt / f64::from(clip.seconds);
        let wrapped = to >= 1.0;
        if carry && !clip.movement.is_empty() {
            let mut parts = vec![(from, to.min(1.0))];
            if wrapped && clip.looping {
                parts.push((0.0, to.fract()));
            }
            for (a, b) in parts {
                let (p0, y0) = movement_at(clip, a);
                let (p1, y1) = movement_at(clip, b);
                self.origin += turned(p1 - p0, self.angles.y - y0);
                self.angles.y = normalized(self.angles.y + y1 - y0);
            }
        }
        self.cycle = match (wrapped, clip.looping) {
            (false, _) => to as f32,
            (true, true) => to.fract() as f32,
            (true, false) => 1.0,
        };
        self.finished |= wrapped;
    }

    fn turn(&mut self, yaw: f64, rate: f64, dt: f64) -> bool {
        let d = normalized(yaw - self.angles.y);
        let step = rate * dt;
        if d.abs() <= step + 1e-6 {
            self.angles.y = normalized(yaw);
            return true;
        }
        self.angles.y = normalized(self.angles.y + step * d.signum());
        false
    }

    fn head_for(&mut self, sv: &Services<'_>, goal: DVec3) {
        self.route = (sv.route)(&self.class, self.origin, goal);
        if self.route.points.len() < 2 {
            self.route = Route { points: vec![self.origin, goal], from_graph: false };
        }
        self.next = 1;
    }

    fn halt(&mut self) {
        self.route = Route::default();
        self.next = 0;
    }

    /// Moves along the route. True at its end.
    fn travel(&mut self, sv: &Services<'_>, speed: f64, rate: f64, dt: f64) -> bool {
        let mut left = speed * dt;
        let mut turned = false;
        while let Some(&goal) = self.route.points.get(self.next) {
            let way = (goal - self.origin).truncate();
            let length = way.length();
            if length > 1e-6 && !turned {
                self.turn(way.y.atan2(way.x).to_degrees(), rate, dt);
                turned = true;
            }
            if length > left {
                let share = left / length;
                let z = self.origin.z + (goal.z - self.origin.z) * share;
                self.origin = grounded(sv, self.origin.truncate() + way * share, z);
                return false;
            }
            left -= length;
            self.origin = grounded(sv, goal.truncate(), goal.z);
            self.next += 1;
        }
        true
    }

    /// The turning speed of the class (`MaxYawSpeed`, applied ten times a second), in degrees per second.
    fn yaw_rate(&self) -> f64 {
        let (still, walk, run) = match self.class.as_str() {
            "npc_combine_s" | "npc_combine" => (35.0, 25.0, 15.0),
            "npc_metropolice" => (45.0, 25.0, 15.0),
            "npc_zombie" | "npc_poisonzombie" | "npc_zombine" => (25.0, 25.0, 15.0),
            "npc_fastzombie" => (25.0, 25.0, 160.0),
            "npc_vortigaunt" => (35.0, 35.0, 45.0),
            "npc_headcrab" => (30.0, 20.0, 20.0),
            "generic_actor" | "monster_generic" => (90.0, 90.0, 90.0),
            _ => (45.0, 45.0, 45.0),
        };
        10.0 * match (self.moving(), self.mind) {
            (false, _) => still,
            (true, Mind::Attack) => run,
            (true, _) => walk,
        }
    }
}

fn grounded(sv: &Services<'_>, at: DVec2, z: f64) -> DVec3 {
    let up = 24.0;
    at.extend(sv.world.ground(at.extend(z + up), up + 64.0).unwrap_or(z))
}

/// An angle from -180 (not included) to 180.
pub fn normalized(yaw: f64) -> f64 {
    let y = (yaw + 180.0).rem_euclid(360.0) - 180.0;
    if y <= -180.0 { 180.0 } else { y }
}

fn turned(v: DVec3, yaw: f64) -> DVec3 {
    let (s, c) = yaw.to_radians().sin_cos();
    DVec3::new(v.x * c - v.y * s, v.x * s + v.y * c, v.z)
}

fn movement_at(clip: &ClipInfo, cycle: f64) -> (DVec3, f64) {
    let mut before = (0.0, DVec3::ZERO, 0.0);
    for &(c, p, y) in &clip.movement {
        let c = f64::from(c);
        if c >= cycle {
            let span = c - before.0;
            let t = if span > 1e-9 { (cycle - before.0) / span } else { 1.0 };
            return (before.1.lerp(p, t), before.2 + (y - before.2) * t);
        }
        before = (c, p, y);
    }
    (before.1, before.2)
}

/// How fast the root movement of a sequence carries an actor.
fn clip_speed(clip: &ClipInfo) -> f64 {
    let far = clip.movement.last().map_or(0.0, |m| m.1.truncate().length());
    if clip.seconds > 0.0 { far / f64::from(clip.seconds) } else { 0.0 }
}

/// Something the stage did.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Event {
    /// An output of a script.
    Output { entity: u32, output: &'static str },
    /// The model has no such sequence: the game shows the first one of the model instead.
    NoSequence { actor: u32, sequence: String },
    /// No NPC with that name or class (in the radius, alive, spawned).
    NoActor { script: u32 },
    /// The NPC is busy: in a script, or fighting, and the script lacks "Override AI".
    Busy { script: u32, actor: u32 },
    Attacks { actor: u32 },
}

#[derive(Clone, Debug, Default)]
struct Script {
    def: ScriptDef,
    target: Option<u32>,
    next: Option<u32>,
    last_found: Option<u32>,
    think: Option<f64>,
    /// `m_bWaitForBeginSequence`.
    hold: bool,
    /// `m_iDelay`: scripts of the same name that are not ready.
    delay: i32,
    started: Option<f64>,
    in_entry: bool,
    gone: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CanPlay {
    Now,
    Enqueued,
    No,
}

#[derive(Clone, Debug, Default)]
pub struct Stage {
    time: f64,
    scripts: BTreeMap<u32, Script>,
    pub actors: BTreeMap<u32, Actor>,
    events: Vec<Event>,
}

/// NPC classes: the ones a script can take. (Props are not: the game ignores them.)
pub fn is_npc(class: &str) -> bool {
    let c = class.to_ascii_lowercase();
    let other = c.ends_with("maker") || c.starts_with("npc_template") || c.starts_with("npc_heli_avoid");
    (c.starts_with("npc_") && !other) || matches!(c.as_str(), "generic_actor" | "cycler_actor" | "monster_generic")
}
impl Stage {
    pub fn has_script(&self, id: u32) -> bool {
        self.scripts.contains_key(&id)
    }

    pub fn script(&self, id: u32) -> Option<&ScriptDef> {
        self.scripts.get(&id).map(|s| &s.def)
    }

    /// The script an actor is held by.
    pub fn held_by(&self, actor: u32) -> Option<&ScriptDef> {
        self.script(self.actors.get(&actor)?.script?)
    }

    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    pub fn add_actor(&mut self, actor: Actor) {
        self.actors.insert(actor.id, actor);
    }

    /// Adds scripts that appear together (at the map start, or a template).
    pub fn add_scripts(&mut self, defs: Vec<ScriptDef>) {
        let ids: Vec<u32> = defs.iter().map(|d| d.id).collect();
        for def in defs {
            let named = !def.name.is_empty();
            let think = (!named || def.has(flags::START_ON_SPAWN)).then_some(self.time + 1.0);
            self.scripts.insert(def.id, Script { hold: named && think.is_some(), think, def, ..Default::default() });
        }
        for id in ids {
            let next = self.scripts.get(&id).map(|s| s.def.next_script.clone()).unwrap_or_default();
            let found = self.named(&next).first().copied();
            if let Some(s) = self.scripts.get_mut(&id) {
                s.next = found;
                if found.is_none() {
                    s.def.next_script.clear();
                }
            }
        }
    }

    /// Moves a script (a parented one).
    pub fn place_script(&mut self, id: u32, origin: DVec3, yaw: f64) {
        if let Some(s) = self.scripts.get_mut(&id) {
            s.def.origin = origin;
            s.def.yaw = yaw;
        }
    }

    fn named(&self, name: &str) -> Vec<u32> {
        if name.is_empty() {
            return Vec::new();
        }
        self.scripts.values().filter(|s| !s.gone && s.def.name.eq_ignore_ascii_case(name)).map(|s| s.def.id).collect()
    }

    fn out(&mut self, entity: u32, output: &'static str) {
        self.events.push(Event::Output { entity, output });
    }

    fn queued(&self, id: u32) -> Option<u32> {
        self.scripts.get(&id)?.next.filter(|n| self.scripts.get(n).is_some_and(|s| !s.gone))
    }

    fn can_play(&self, script: u32, actor: u32) -> CanPlay {
        let (Some(s), Some(a)) = (self.scripts.get(&script), self.actors.get(&actor)) else { return CanPlay::No };
        if !a.present || a.mind == Mind::Dead {
            return CanPlay::No;
        }
        let mut answer = CanPlay::Now;
        if let Some(current) = a.script.and_then(|c| self.scripts.get(&c)) {
            if let Some(queued) = self.queued(current.def.id).and_then(|n| self.scripts.get(&n))
                && (!current.def.next_script.is_empty() || queued.def.has(flags::PRIORITY))
            {
                return CanPlay::No;
            }
            answer = CanPlay::Enqueued;
        }
        // An NPC in a script is in the "script" state, which only an overriding script may take.
        if s.def.has(flags::OVERRIDE_AI) || a.mind == Mind::Ai { answer } else { CanPlay::No }
    }

    fn find_actor(&mut self, script: u32) -> Option<u32> {
        let s = self.scripts.get(&script)?;
        let within = |a: &&Actor| {
            a.present
                && a.mind != Mind::Dead
                && is_npc(&a.class)
                && (s.def.radius == 0.0 || a.origin.distance(s.def.origin) <= s.def.radius)
        };
        let wanted = s.def.entity.as_str();
        let matches = |value: &str| match wanted.strip_suffix('*') {
            Some(start) => value.get(..start.len()).is_some_and(|v| v.eq_ignore_ascii_case(start)),
            None => !wanted.is_empty() && value.eq_ignore_ascii_case(wanted),
        };
        let mut found: Vec<u32> =
            self.actors.values().filter(within).filter(|a| matches(&a.name)).map(|a| a.id).collect();
        if found.is_empty() {
            found = self.actors.values().filter(within).filter(|a| matches(&a.class)).map(|a| a.id).collect();
        }
        if let Some(last) = s.last_found {
            found.retain(|id| *id > last);
        }
        let now = found.iter().copied().find(|a| self.can_play(script, *a) == CanPlay::Now);
        let pick = now.or_else(|| found.iter().copied().rfind(|a| self.can_play(script, *a) == CanPlay::Enqueued));
        if pick.is_none() {
            self.events.push(match found.first() {
                Some(&actor) => Event::Busy { script, actor },
                None => Event::NoActor { script },
            });
        }
        if let Some(s) = self.scripts.get_mut(&script) {
            if s.def.has(flags::CYCLIC) {
                s.last_found = pick;
            }
            s.target = pick;
        }
        pick
    }

    /// `ScriptThink`: takes an NPC, or gives up and tries again in a second.
    fn think(&mut self, id: u32, sv: &Services<'_>) {
        if let Some(s) = self.scripts.get_mut(&id) {
            s.think = None;
        }
        if self.find_actor(id).is_some() {
            self.start(id, sv);
        } else {
            self.cancel_named(id);
            let again = self.time + 1.0;
            if let Some(s) = self.scripts.get_mut(&id) {
                s.think = Some(again);
            }
        }
    }

    /// `StartScript`: takes the NPC, or stands in line after its current script.
    fn start(&mut self, id: u32, sv: &Services<'_>) {
        let Some(actor) = self.scripts.get(&id).and_then(|s| s.target) else { return };
        let Some(current) = self.actors.get(&actor).map(|a| a.script) else { return };
        if let Some(current) = current {
            let kicked = self.scripts.get(&current).and_then(|c| c.next);
            if let Some(kicked) = kicked.filter(|k| *k != current && *k != id)
                && let Some(k) = self.scripts.get_mut(&kicked)
            {
                k.target = None;
            }
            if let Some(c) = self.scripts.get_mut(&current) {
                c.next = Some(id);
            }
            return;
        }
        let Some(s) = self.scripts.get_mut(&id) else { return };
        if s.def.next_script.is_empty() {
            s.next = None;
        }
        let def = s.def.clone();
        let Some(a) = self.actors.get_mut(&actor) else { return };
        a.script = Some(id);
        a.mind = Mind::Script;
        a.free = 0.0;
        a.halt();
        a.phase = match def.move_to {
            MoveTo::Walk | MoveTo::Run | MoveTo::Custom => {
                let own = (def.move_to == MoveTo::Custom && !def.custom_move.is_empty()).then_some(def.custom_move);
                let gait = own.or_else(|| sv.anim.gait(&a.model, def.move_to == MoveTo::Run).map(|g| g.sequence));
                if !a.show(sv.anim, gait.clone()) {
                    self.events.push(Event::NoSequence { actor, sequence: gait.unwrap_or_default() });
                }
                a.head_for(sv, def.origin);
                Phase::Moving
            }
            MoveTo::Teleport => {
                a.origin = def.origin;
                a.angles.y = normalized(def.yaw);
                Phase::Ready
            }
            MoveTo::Face => Phase::Facing,
            MoveTo::Wait => Phase::Ready,
        };
        if a.phase == Phase::Ready {
            self.ready(actor, sv);
        }
        self.delay(id, true);
    }

    /// `DelayStart`: scripts with one name start together.
    fn delay(&mut self, id: u32, wait: bool) {
        let time = self.time;
        let name = self.scripts.get(&id).map(|s| s.def.name.clone()).unwrap_or_default();
        let group = self.named(&name);
        if name.is_empty() {
            if let Some(s) = self.scripts.get_mut(&id) {
                s.delay = i32::from(wait);
                s.started = Some(time);
            }
        } else if wait {
            if let Some(s) = self.scripts.get_mut(&id) {
                s.delay += i32::try_from(group.len()).unwrap_or(1);
            }
        } else {
            for other in group {
                if let Some(s) = self.scripts.get_mut(&other) {
                    s.delay -= 1;
                    if s.delay == 0 {
                        s.started = Some(time);
                    }
                }
            }
        }
    }

    /// `TASK_ENABLE_SCRIPT`: the pre-action idle at the mark.
    fn ready(&mut self, actor: u32, sv: &Services<'_>) {
        let Some(def) = self.held_by(actor).cloned() else { return };
        let Some(a) = self.actors.get_mut(&actor) else { return };
        a.halt();
        a.phase = Phase::Ready;
        if !def.pre_idle.is_empty() {
            let known = a.show(sv.anim, Some(def.pre_idle.clone()));
            a.frozen = known && def.pre_idle.eq_ignore_ascii_case(&def.play);
            if !known {
                self.events.push(Event::NoSequence { actor, sequence: def.pre_idle });
            }
        } else if def.move_to != MoveTo::Custom {
            a.stop_walking(sv.anim);
        }
    }
    /// `StartSequence`. An empty action ends the script at once.
    fn play(&mut self, actor: u32, sequence: String, complete_on_empty: bool, sv: &Services<'_>) {
        let Some(id) = self.actors.get(&actor).and_then(|a| a.script) else { return };
        if let Some(s) = self.scripts.get_mut(&id) {
            s.in_entry = !sequence.is_empty() && sequence == s.def.entry;
        }
        if sequence.is_empty() && complete_on_empty {
            self.action_done(actor, sv);
            return;
        }
        let Some(a) = self.actors.get_mut(&actor) else { return };
        if !a.show(sv.anim, Some(sequence.clone())) {
            self.events.push(Event::NoSequence { actor, sequence });
        }
    }

    /// `SequenceDone`: the post-action idle, or the end.
    fn action_done(&mut self, actor: u32, sv: &Services<'_>) {
        let Some(id) = self.actors.get(&actor).and_then(|a| a.script) else { return };
        let Some(def) = self.script(id).cloned() else { return };
        if def.post_idle.is_empty() || self.queued(id).is_some() {
            self.post_idle_done(actor, sv);
        } else {
            let group: Vec<u32> = if def.synch_post_idles && !def.name.is_empty() {
                self.named(&def.name).iter().filter_map(|o| self.scripts.get(o)?.target).collect()
            } else {
                vec![actor]
            };
            for other in group {
                if let Some(a) = self.actors.get_mut(&other)
                    && a.phase != Phase::PostIdle
                {
                    a.phase = Phase::PostIdle;
                    self.play(other, def.post_idle.clone(), false, sv);
                }
            }
        }
        self.out(id, "OnEndSequence");
    }

    fn post_idle_done(&mut self, actor: u32, sv: &Services<'_>) {
        let Some(id) = self.actors.get(&actor).and_then(|a| a.script) else { return };
        let Some(def) = self.script(id).cloned() else { return };
        let next = self.queued(id);
        if !def.post_idle.is_empty() && def.has(flags::LOOP_POST_IDLE) && next.is_none() {
            if let Some(a) = self.actors.get_mut(&actor) {
                a.phase = Phase::PostIdle;
            }
            self.play(actor, def.post_idle, false, sv);
        } else {
            let again = def.has(flags::REPEATABLE);
            if let Some(s) = self.scripts.get_mut(&id) {
                s.gone |= !again;
            }
            self.release(actor);
            if let Some(next) = next
                && (next != id || again)
            {
                if let Some(s) = self.scripts.get_mut(&next) {
                    s.target = Some(actor);
                }
                self.start(next, sv);
            }
        }
        self.out(id, "OnPostIdleEndSequence");
    }

    /// `CineCleanup`: the NPC goes back to its AI.
    fn release(&mut self, actor: u32) {
        let Some(a) = self.actors.get_mut(&actor) else { return };
        let script = a.script.take();
        a.phase = Phase::None;
        a.halt();
        if a.mind == Mind::Script {
            a.mind = Mind::Ai;
        }
        a.sequence = None;
        a.clip = None;
        a.cycle = 0.0;
        a.frozen = false;
        if let Some(s) = script.and_then(|s| self.scripts.get_mut(&s)) {
            s.target = None;
        }
    }

    /// `ScriptEntityCancel`.
    fn cancel_one(&mut self, id: u32) {
        let Some(s) = self.scripts.get_mut(&id) else { return };
        s.delay = 0;
        let started = s.started.is_some();
        if let Some(actor) = s.target.take() {
            // Like the game, a script still in line ends the script the NPC is in.
            self.release(actor);
        }
        self.out(id, "OnCancelSequence");
        if !started {
            self.out(id, "OnCancelFailedSequence");
        }
    }

    /// `CancelScript`: with every script of the same name.
    fn cancel_named(&mut self, id: u32) {
        let Some(s) = self.scripts.get(&id) else { return };
        let alone = s.def.name.is_empty() || (s.def.has(flags::ALLOW_DEATH) && s.started.is_some());
        let group = if alone { vec![id] } else { self.named(&s.def.name) };
        for other in group {
            self.cancel_one(other);
        }
    }

    pub fn begin(&mut self, id: u32, sv: &Services<'_>) {
        let Some(s) = self.scripts.get_mut(&id).filter(|s| !s.gone) else { return };
        s.hold = false;
        match s.target {
            Some(actor) => {
                self.stand_in_line(id, actor, sv);
            }
            None => self.think(id, sv),
        }
    }

    pub fn move_to_position(&mut self, id: u32, sv: &Services<'_>) {
        let time = self.time;
        let Some(s) = self.scripts.get_mut(&id).filter(|s| !s.gone) else { return };
        let target = s.target;
        if target.is_none() {
            s.think = Some(time);
        }
        if target.is_none_or(|actor| self.stand_in_line(id, actor, sv))
            && let Some(s) = self.scripts.get_mut(&id)
        {
            s.hold = true;
        }
    }

    /// A script that already has its NPC and is played again while the NPC acts: once more after this.
    fn stand_in_line(&mut self, id: u32, actor: u32, sv: &Services<'_>) -> bool {
        let playing = self.actors.get(&actor).is_some_and(|a| matches!(a.phase, Phase::Playing | Phase::PostIdle));
        let can = playing && self.can_play(id, actor) != CanPlay::No;
        if can {
            self.start(id, sv);
        }
        can
    }

    pub fn cancel(&mut self, id: u32) {
        let Some(s) = self.scripts.get_mut(&id).filter(|s| !s.gone) else { return };
        s.think = None;
        self.cancel_one(id);
    }

    /// Damage. True when it ended a script; "No Interruptions" ignores it.
    pub fn interrupt(&mut self, actor: u32) -> bool {
        let Some(id) = self.actors.get(&actor).and_then(|a| a.script) else { return false };
        if self.script(id).is_none_or(|d| d.has(flags::NO_INTERRUPT)) {
            return false;
        }
        self.cancel_named(id);
        true
    }

    /// Takes an actor off the stage: killed, or removed from the map.
    pub fn kill(&mut self, actor: u32) {
        self.release(actor);
        if let Some(a) = self.actors.get_mut(&actor) {
            a.mind = Mind::Dead;
        }
        for s in self.scripts.values_mut().filter(|s| s.target == Some(actor)) {
            s.target = None;
        }
    }

    /// Removes a script, which lets its NPC go.
    pub fn remove_script(&mut self, id: u32) {
        if self.scripts.get(&id).is_some_and(|s| !s.gone) {
            self.cancel(id);
            if let Some(s) = self.scripts.get_mut(&id) {
                s.gone = true;
            }
        }
    }

    /// Tells an NPC about the player. It attacks when no script holds it.
    pub fn alert(&mut self, actor: u32) {
        if let Some(a) = self.actors.get_mut(&actor) {
            a.enemy = true;
        }
    }

    /// Moves every NPC on by `dt`. `player`: the feet of the player.
    pub fn step(&mut self, dt: f64, sv: &Services<'_>, player: DVec3) {
        self.time += dt;
        let time = self.time;
        let due = |s: &&Script| !s.gone && s.think.is_some_and(|t| t <= time + 1e-6);
        let due: Vec<u32> = self.scripts.values().filter(due).map(|s| s.def.id).collect();
        for id in due {
            self.think(id, sv);
        }
        let npc = |a: &&Actor| a.present && a.mind != Mind::Dead && is_npc(&a.class);
        let ids: Vec<u32> = self.actors.values().filter(npc).map(|a| a.id).collect();
        for id in ids {
            if self.actors.get(&id).is_some_and(|a| a.mind == Mind::Script) {
                self.act(id, dt, sv);
            } else {
                self.live(id, dt, sv, player);
            }
        }
    }
    /// One step of an actor in a script.
    fn act(&mut self, actor: u32, dt: f64, sv: &Services<'_>) {
        let mut left = dt;
        // A step can end several tasks that take no time. The limit stops scripts that chain in a circle.
        for _ in 0..8 {
            let Some(id) = self.actors.get(&actor).and_then(|a| a.script) else { return };
            let Some(script) = self.scripts.get(&id) else { return };
            let (def, hold, delay, in_entry) = (script.def.clone(), script.hold, script.delay, script.in_entry);
            let queued = self.queued(id).is_some();
            let Some(a) = self.actors.get_mut(&actor) else { return };
            match a.phase {
                Phase::None => return,
                Phase::Moving => {
                    let run = def.move_to == MoveTo::Run;
                    let custom = def.move_to == MoveTo::Custom && a.sequence.is_some();
                    let own = a.clip.as_ref().filter(|_| custom).map(clip_speed);
                    let gait = || sv.anim.gait(&a.model, run).map(|g| g.speed).filter(|v| *v > 1.0);
                    let speed =
                        own.filter(|v| *v > 1.0).or_else(gait).unwrap_or(if run { RUN_SPEED } else { WALK_SPEED });
                    let rate = a.yaw_rate();
                    a.animate(left, false);
                    if !a.travel(sv, speed, rate, left) {
                        return;
                    }
                    left = 0.0;
                    a.origin = def.origin;
                    a.halt();
                    a.phase = Phase::Facing;
                    if !custom {
                        a.show(sv.anim, None);
                    }
                }
                Phase::Facing => {
                    let rate = a.yaw_rate();
                    a.animate(left, false);
                    if !a.turn(def.yaw, rate, left) {
                        return;
                    }
                    left = 0.0;
                    self.ready(actor, sv);
                }
                Phase::Ready => {
                    if hold {
                        a.animate(left, false);
                        return;
                    }
                    a.phase = Phase::Waiting;
                    self.delay(id, false);
                }
                Phase::Waiting => {
                    if delay != 0 {
                        a.animate(left, false);
                        return;
                    }
                    a.phase = Phase::Playing;
                    self.out(id, "OnBeginSequence");
                    let first = if def.entry.is_empty() { def.play } else { def.entry };
                    self.play(actor, first, true, sv);
                }
                Phase::Playing => {
                    a.animate(left, true);
                    if !a.finished {
                        return;
                    }
                    left = 0.0;
                    if in_entry {
                        self.play(actor, def.play, true, sv);
                        return;
                    } else if def.loop_action {
                        return;
                    }
                    self.action_done(actor, sv);
                }
                Phase::PostIdle => {
                    a.animate(left, true);
                    if !a.finished && !queued {
                        return;
                    }
                    left = 0.0;
                    self.post_idle_done(actor, sv);
                }
            }
            let a = self.actors.get(&actor);
            if left == 0.0 && a.is_some_and(|a| matches!(a.phase, Phase::Playing | Phase::PostIdle | Phase::Moving)) {
                return;
            }
        }
    }

    /// One step of an NPC that no script holds.
    fn live(&mut self, id: u32, dt: f64, sv: &Services<'_>, player: DVec3) {
        let time = self.time;
        let Some(a) = self.actors.get_mut(&id) else { return };
        a.free += dt;
        if a.enemy && a.mind == Mind::Ai && a.free > THINK + 1e-6 {
            a.mind = Mind::Attack;
            a.repath = time;
            self.events.push(Event::Attacks { actor: id });
        }
        if a.mind != Mind::Attack {
            if a.clip.is_none() {
                a.show(sv.anim, None);
            }
            a.animate(dt, false);
            return;
        }
        let eyes = DVec3::Z * 60.0;
        let clear = sv.world.blocks_sight(a.origin + eyes, player + eyes).is_none();
        if a.origin.distance(player) > ATTACK_DISTANCE || !clear {
            if !a.moving() || time + 1e-6 >= a.repath {
                a.head_for(sv, player);
                a.repath = time + 1.0;
            }
            let gait = sv.anim.gait(&a.model, true);
            let speed = gait.as_ref().map(|g| g.speed).filter(|v| *v > 1.0).unwrap_or(RUN_SPEED);
            if let Some(g) = gait
                && a.sequence.as_ref() != Some(&g.sequence)
            {
                a.show(sv.anim, Some(g.sequence));
            }
            let rate = a.yaw_rate();
            a.travel(sv, speed, rate, dt);
        } else {
            if a.moving() || a.sequence.is_none() {
                a.halt();
                let aim = AIM_POSES.iter().find(|s| sv.anim.clip(&a.model, s).is_some());
                a.show(sv.anim, aim.map(|s| (*s).to_owned()));
            }
            let to = player - a.origin;
            let rate = a.yaw_rate();
            a.turn(to.y.atan2(to.x).to_degrees(), rate, dt);
        }
        a.animate(dt, false);
    }
}

impl Actor {
    fn stop_walking(&mut self, anim: &dyn AnimSource) {
        let walks = |run| anim.gait(&self.model, run).is_some_and(|g| Some(&g.sequence) == self.sequence.as_ref());
        if walks(false) || walks(true) {
            self.show(anim, None);
        }
    }
}

#[cfg(test)]
mod tests;