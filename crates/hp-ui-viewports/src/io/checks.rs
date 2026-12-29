//! CSEET Sequence Preview: mistakes in the design of a scene, found while it is simulated.

use std::collections::{BTreeMap, HashSet};

use glam::DVec3;
use hp_app::AppState;
use hp_app::runtime::SceneFrame;
use hp_seq::ain::{Hull, hull_of_class};
use hp_seq::script::{MoveTo, ScriptDef, flags, is_npc};
use hp_vmf::{Entity, Id};

use super::scene::report::{LIGHT_ASIDE, LIGHT_FAST};
use super::surroundings::{GraphState, MapWorld, Surroundings};
use super::timeline::{BeamPoint, LaneKind, MarkKind, Timeline, light_on};
use super::{class, key_true, label, names};
use crate::player::Doors;

/// Units a script may be off the floor.
const OFF_FLOOR: f64 = 4.0;
/// Seconds a light may point aside.
const ASIDE_FOR: f64 = 0.5;
/// Warnings of one kind at most.
const MOST: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarnKind {
    /// Units above the floor.
    Floating,
    /// Units below it.
    Sunk,
    /// Something solid where the NPC has to stand.
    NoRoom,
    /// The node graph has no way to the mark.
    NoRoute,
    /// The model lacks a sequence.
    NoSequence,
    /// No NPC for the script.
    NoActor,
    /// An output to a name that nothing has at that moment.
    NoTarget,
    /// "No Interruptions" on a script of an NPC that an alarm watches.
    NoInterruptions,
    /// Degrees per second.
    LightFast,
    /// Degrees off the way the actor faces.
    LightAside,
    /// Several lights with shadows at once.
    Shadows,
    /// An NPC walks through a door that is closed at that moment. Something opens it, or nothing does.
    ClosedDoor,
    LockedDoor,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Warning {
    pub kind: WarnKind,
    pub entity: Id,
    /// When, for those that depend on the time.
    pub at: Option<f64>,
    pub value: f64,
    /// The names in the text.
    pub names: Vec<String>,
    /// Not of this scene, but of other logic of the map.
    pub other: bool,
}

/// The first interval and the worst value for which `bad` holds at least `least` seconds.
fn spells(points: &[BeamPoint], least: f64, bad: impl Fn(&BeamPoint) -> Option<f64>) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let mut now: Option<(f64, f64, f64)> = None;
    let mut close = |s: Option<(f64, f64, f64)>| {
        if let Some((from, to, worst)) = s.filter(|s| s.1 - s.0 >= least) {
            let _ = to;
            out.push((from, worst));
        }
    };
    for p in points {
        match (bad(p), now) {
            (Some(v), None) => now = Some((p.at, p.at, v)),
            (Some(v), Some((from, _, worst))) => now = Some((from, p.at, if v.abs() > worst.abs() { v } else { worst })),
            (None, Some(_)) => close(now.take()),
            (None, None) => {}
        }
    }
    close(now);
    out
}

struct Checker<'a> {
    state: &'a AppState,
    world: MapWorld<'a>,
    around: &'a Surroundings,
    out: Vec<Warning>,
}

impl Checker<'_> {
    fn warn(&mut self, kind: WarnKind, entity: Id, at: Option<f64>, value: f64, names: Vec<String>) {
        if self.out.iter().filter(|w| w.kind == kind).count() < MOST {
            self.out.push(Warning { kind, entity, at, value, names, other: false });
        }
    }

    fn script(&mut self, e: &Entity, npc: &Entity, watched: bool) {
        let origin = e.origin().filter(|o| o.is_finite()).unwrap_or_default();
        let def = ScriptDef::read(e.id, origin, 0.0, |k| e.get(k));
        let name = label(e);
        let moves = matches!(def.move_to, MoveTo::Walk | MoveTo::Run | MoveTo::Custom | MoveTo::Teleport);
        // A script on a train or a door is where that is.
        if moves && e.get("parentname").is_none_or(|p| p.trim().is_empty()) {
            // The highest floor a person reaches from a little above, so a mark in the floor is found too.
            match self.world.floor(origin + DVec3::Z * 40.0, 1024.0) {
                Some(z) if origin.z - z > OFF_FLOOR => {
                    self.warn(WarnKind::Floating, e.id, None, origin.z - z, vec![name.clone()]);
                }
                Some(z) if z - origin.z > OFF_FLOOR => {
                    self.warn(WarnKind::Sunk, e.id, None, z - origin.z, vec![name.clone()]);
                }
                Some(z) => {
                    let hull = hull_of_class(&npc.classname).unwrap_or(Hull::Human);
                    if let Some(thing) = self.world.crowded(origin.with_z(z), hull) {
                        self.warn(WarnKind::NoRoom, e.id, None, 0.0, vec![name.clone(), thing]);
                    }
                }
                None => {}
            }
        }
        if watched && def.flags & flags::NO_INTERRUPT != 0 {
            self.warn(WarnKind::NoInterruptions, e.id, None, 0.0, vec![name.clone()]);
        }
        let model = npc.get("model").unwrap_or_default().trim();
        // Without the game content nothing is known about any model.
        if self.around.anim.idle(model).is_none() {
            return;
        }
        let custom = (def.move_to == MoveTo::Custom).then_some(def.custom_move.as_str());
        let mut told = HashSet::new();
        for sequence in [&def.pre_idle, &def.entry, &def.play, &def.post_idle].map(String::as_str).into_iter().chain(custom) {
            if !sequence.is_empty() && told.insert(sequence) && self.around.anim.clip(model, sequence).is_none() {
                self.warn(WarnKind::NoSequence, e.id, None, 0.0, vec![name.clone(), label(npc), sequence.to_owned()]);
            }
        }
    }

    fn shadows(&mut self, frames: &[SceneFrame]) {
        let scene = self.state.doc.scene();
        let lights: Vec<&Entity> = scene
            .entities()
            .values()
            .map(|n| &n.entity)
            .filter(|e| e.classname.eq_ignore_ascii_case("env_projectedtexture"))
            .collect();
        if lights.len() < 2 {
            return;
        }
        let mut before: Vec<Id> = Vec::new();
        for f in frames {
            let shadowed = |e: &Entity| {
                let input = f.lights.iter().find(|l| l.id == e.id).and_then(|l| l.shadows);
                light_on(e, f) && input.unwrap_or_else(|| key_true(e, "enableshadows"))
            };
            let mut on: Vec<Id> = lights.iter().filter(|e| shadowed(e)).map(|e| e.id).collect();
            on.sort_unstable();
            if on.len() > 1 && on != before {
                let names = on.iter().filter_map(|id| scene.entity(*id)).map(|n| label(&n.entity)).collect::<Vec<_>>();
                self.warn(WarnKind::Shadows, on[1], Some(f.time), on.len() as f64, vec![names.join(", ")]);
            }
            before = on;
        }
    }
}

/// Checks the scripts of the NPCs that took part, and what happened in the simulation.
pub fn check(state: &AppState, around: &Surroundings, t: &Timeline) -> Vec<Warning> {
    let doors = Doors::default();
    let hidden = HashSet::new();
    let world = MapWorld { state, around, doors: &doors, hidden: &hidden };
    let mut c = Checker { state, world, around, out: Vec::new() };
    let entities: BTreeMap<Id, &Entity> = state.doc.scene().entities().values().map(|n| (n.entity.id, &n.entity)).collect();
    let actors: HashSet<Id> = t.lanes.iter().filter(|l| l.kind == LaneKind::Actor).filter_map(|l| l.entity).collect();
    // Scripts of the scene: those the actors were in, and all others that name one of them.
    let mut used: HashSet<Id> = t.lanes.iter().flat_map(|l| &l.bars).map(|b| b.entity).collect();
    used.extend(t.lanes.iter().flat_map(|l| &l.marks).filter_map(|m| m.to));
    for e in entities.values().filter(|e| e.classname.eq_ignore_ascii_case("scripted_sequence")) {
        let wanted = e.get("m_iszEntity").unwrap_or_default();
        let npc = entities.values().find(|n| is_npc(&n.classname) && names(n, wanted)).copied();
        let part = used.contains(&e.id) || npc.is_some_and(|n| actors.contains(&n.id) && !names_class(n, wanted));
        if !part {
            continue;
        }
        let Some(npc) = npc else {
            c.warn(WarnKind::NoActor, e.id, None, 0.0, vec![label(e), wanted.trim().to_owned()]);
            continue;
        };
        let watched = entities.values().any(|w| {
            class(w) == "ai_script_conditions" && names(npc, w.get("Actor").unwrap_or_default())
        });
        c.script(e, npc, watched);
    }
    if t.graph != GraphState::Missing {
        for id in &t.guessed {
            let name = entities.get(id).map(|e| label(e)).unwrap_or_default();
            c.warn(WarnKind::NoRoute, *id, None, 0.0, vec![name]);
        }
    }
    let mut told = HashSet::new();
    let missing = t.lanes.iter().filter(|l| l.kind == LaneKind::Logic).flat_map(|l| l.marks.iter().map(|m| (l.other, m)));
    // Those of the scene first, as there is a limit.
    let mut missing: Vec<_> = missing.filter(|m| m.1.kind == MarkKind::Missing).collect();
    missing.sort_by_key(|m| m.0);
    for (other, m) in missing {
        if m.link.is_none_or(|l| told.insert((l.entity, l.connection))) {
            let name = entities.get(&m.from).map(|e| label(e)).unwrap_or_default();
            c.warn(WarnKind::NoTarget, m.from, Some(m.at), 0.0, vec![name, m.label.clone()]);
            if let Some(w) = c.out.last_mut().filter(|w| w.kind == WarnKind::NoTarget && w.entity == m.from) {
                w.other = other;
            }
        }
    }
    for ((light, actor), points) in &t.beams {
        let name = |id: &Id| entities.get(id).map(|e| label(e)).unwrap_or_default();
        let names = vec![name(light), name(actor)];
        for (at, worst) in spells(points, 0.0, |p| (p.on && p.speed > LIGHT_FAST).then_some(p.speed)) {
            c.warn(WarnKind::LightFast, *light, Some(at), worst, names.clone());
        }
        for (at, worst) in spells(points, ASIDE_FOR, |p| (p.on && p.off.abs() > LIGHT_ASIDE).then_some(p.off)) {
            c.warn(WarnKind::LightAside, *light, Some(at), worst, names.clone());
        }
    }
    c.shadows(&t.frames);
    for p in &t.passages {
        let name = |id: Id| entities.get(&id).map(|e| label(e)).unwrap_or_default();
        let opens = super::doors::openers(state, p.door).into_iter().map(|o| o.1).collect::<Vec<_>>().join(", ");
        let kind = if p.locked { WarnKind::LockedDoor } else { WarnKind::ClosedDoor };
        c.warn(kind, p.door, Some(p.at), 0.0, vec![name(p.actor), name(p.door), opens]);
    }
    let mut out = c.out;
    out.sort_by(|a, b| a.at.unwrap_or(-1.0).total_cmp(&b.at.unwrap_or(-1.0)));
    out
}

/// The script takes any NPC of a class, which says nothing about this scene.
fn names_class(npc: &Entity, wanted: &str) -> bool {
    npc.classname.eq_ignore_ascii_case(wanted.trim())
}
