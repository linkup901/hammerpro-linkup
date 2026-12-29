//! CSEET Sequence Preview: what the doors do in a simulated scene: when they move, and which NPCs walk through one that
//! is closed.

use std::collections::{BTreeMap, HashMap, HashSet};

use glam::DVec3;
use hp_app::AppState;
use hp_vmf::{Entity, Id};

use super::timeline::Timeline;
use super::{IoSim, class, flag, is_door, label, names};
use crate::player::{self, DoorPhase, Doors};

/// Height above the feet at which an NPC meets a door.
const WAIST: f64 = 36.0;
/// Units in a step above which it is a jump.
const JUMP: f64 = 64.0;
/// Seconds in which the same NPC and door count once.
const ONCE: f64 = 4.0;

/// An NPC walked through a door that was not open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Passage {
    pub at: f64,
    pub actor: Id,
    pub door: Id,
    pub locked: bool,
}

struct Doorway {
    id: Id,
    /// A `prop_door_rotating`: NPCs open it themselves unless it is locked.
    opens: bool,
    tris: Vec<[DVec3; 3]>,
    bounds: hp_geom::Aabb,
}

/// Watches the doors of the map while a scene runs.
pub(super) struct Doorways {
    /// None: nothing to watch.
    ways: Option<Vec<Doorway>>,
    phases: HashMap<Id, DoorPhase>,
    changes: Vec<(f64, Id, DoorPhase)>,
    before: HashMap<Id, DVec3>,
    passages: Vec<Passage>,
}

impl Doorways {
    pub fn new(state: &AppState, watch: bool) -> Doorways {
        let ways = watch.then(|| {
            let entities = state.doc.scene().entities().values().map(|n| &n.entity);
            let mut ways: Vec<Doorway> = entities
                .filter(|e| is_door(&class(e)))
                // Passable.
                .filter(|e| class(e) == "prop_door_rotating" || !flag(e, 8))
                .filter_map(|e| {
                    let (tris, bounds) = player::door_shape(state, e.id)?;
                    Some(Doorway { id: e.id, opens: class(e) == "prop_door_rotating", tris, bounds })
                })
                .collect();
            ways.sort_by_key(|w| w.id);
            ways
        });
        Doorways { ways, phases: HashMap::new(), changes: Vec::new(), before: HashMap::new(), passages: Vec::new() }
    }

    pub fn watch(&mut self, state: &AppState, sim: &IoSim, doors: &Doors, time: f64) {
        let Some(ways) = &self.ways else { return };
        let mut now: Vec<(Id, DoorPhase)> = doors.phases().collect();
        now.sort_by_key(|d| d.0);
        for (id, phase) in now {
            if self.phases.insert(id, phase).unwrap_or(DoorPhase::Closed) != phase {
                self.changes.push((time, id, phase));
            }
        }
        let places: Vec<(Id, DVec3)> = sim
            .with_scene(state, doors, DVec3::ZERO, |s, _| {
                s.stage.actors.values().filter(|a| a.present).map(|a| (a.id, a.origin)).collect()
            })
            .unwrap_or_default();
        for (actor, at) in places {
            let Some(from) = self.before.insert(actor, at) else { continue };
            let length = from.distance(at);
            if !(0.1..=JUMP).contains(&length) {
                continue;
            }
            for w in ways {
                let locked = sim.locked.contains(&w.id);
                let open = self.phases.get(&w.id) == Some(&DoorPhase::Open);
                if open || (w.opens && !locked) || sim.hidden.contains(&w.id) || sim.gone.contains(&w.id) {
                    continue;
                }
                // Where the door is in the map, instead of moving all its faces.
                let back = doors.transform(w.id).inverse();
                let a = back.transform_point3(from + DVec3::Z * WAIST);
                let b = back.transform_point3(at + DVec3::Z * WAIST);
                let ray = hp_geom::Ray::new(a, (b - a).normalize_or_zero());
                if hp_geom::ray_aabb(&ray, &w.bounds).is_none_or(|t| t > length) {
                    continue;
                }
                let hits = |t: &[DVec3; 3]| {
                    hp_geom::ray_triangle(&ray, t[0], t[1], t[2], false).is_some_and(|t| t <= length)
                };
                if !w.tris.is_empty() && !w.tris.iter().any(hits) {
                    continue;
                }
                let last = self.passages.iter().rev().find(|p| p.actor == actor && p.door == w.id);
                if last.is_none_or(|p| time - p.at > ONCE) {
                    self.passages.push(Passage { at: time, actor, door: w.id, locked });
                }
            }
        }
    }

    pub fn done(self) -> (Vec<(f64, Id, DoorPhase)>, Vec<Passage>) {
        (self.changes, self.passages)
    }
}

fn sorted(state: &AppState) -> BTreeMap<Id, &Entity> {
    state.doc.scene().entities().values().map(|n| (n.entity.id, &n.entity)).collect()
}

/// The entities with an output that opens this door, or that sets off one of `inputs`' targets.
fn senders(all: &BTreeMap<Id, &Entity>, to: &Entity, sends: impl Fn(&str) -> bool) -> Vec<Id> {
    let aims = |e: &Entity| {
        e.connections.iter().any(|c| sends(&c.input.trim().to_ascii_lowercase()) && names(to, &c.target))
    };
    all.values().filter(|e| e.id != to.id && aims(e)).map(|e| e.id).collect()
}

/// What opens a door: the names of the entities whose outputs do.
pub fn openers(state: &AppState, door: Id) -> Vec<(Id, String)> {
    let all = sorted(state);
    let Some(e) = all.get(&door) else { return Vec::new() };
    let ids = senders(&all, e, |input| matches!(input, "open" | "toggle"));
    ids.into_iter().filter_map(|id| Some((id, label(all.get(&id)?)))).collect()
}

/// Earlier starts that open the doors which NPCs of this scene walked through while they were closed: the entities
/// that send the opening, or what sets those off when `can_start` does not know how to start them.
pub fn earlier_starts(state: &AppState, t: &Timeline, can_start: impl Fn(&Entity) -> bool) -> Vec<Id> {
    let all = sorted(state);
    let mut out: Vec<Id> = Vec::new();
    let mut seen: HashSet<Id> = HashSet::new();
    let doors: HashSet<Id> = t.passages.iter().map(|p| p.door).collect();
    let mut doors: Vec<Id> = doors.into_iter().collect();
    doors.sort_unstable();
    let mut now: Vec<Id> = doors.iter().flat_map(|d| openers(state, *d)).map(|o| o.0).collect();
    for _ in 0..4 {
        let mut next = Vec::new();
        for id in now {
            let Some(e) = all.get(&id).filter(|_| seen.insert(id)) else { continue };
            // What the scene does itself comes too late.
            if t.part.contains(&id) {
                continue;
            }
            if can_start(e) {
                out.push(id);
            } else {
                next.extend(senders(&all, e, |_| true));
            }
        }
        now = next;
    }
    out
}

#[cfg(test)]
#[path = "doors_tests.rs"]
mod tests;
