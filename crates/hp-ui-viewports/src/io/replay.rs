//! Deterministic dry runs use their own F6 simulation. Never advance the user's player.
use super::{Doors, IoSim};
use crate::player::{self, Collider, DocCollider};
use glam::DVec3;
use hp_app::AppState;
use hp_vmf::Id;

const EVENT_LIMIT: usize = 512;
const TICK: f64 = 0.05;

#[derive(Debug, PartialEq)]
pub struct ReplayEvent {
    pub time: f64,
    pub kind: &'static str,
    pub entity: Option<Id>,
    pub caller: Option<Id>,
    pub name: String,
    pub parameter: String,
    pub target: String,
    /// For an input: the connection that sent it.
    pub link: Option<super::timeline::Link>,
}

#[derive(Debug)]
pub(super) struct Trace {
    pub events: Vec<ReplayEvent>,
    pub limited: bool,
    pub limit: usize,
}

impl Default for Trace {
    fn default() -> Self {
        Trace { events: Vec::new(), limited: false, limit: EVENT_LIMIT }
    }
}

impl Trace {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record(
        &mut self,
        time: f64,
        kind: &'static str,
        entity: Option<Id>,
        caller: Option<Id>,
        name: &str,
        parameter: &str,
        target: &str,
    ) {
        if self.events.len() >= self.limit {
            self.limited = true;
            return;
        }
        let text = |s: &str| s.chars().take(128).collect::<String>();
        self.events.push(ReplayEvent {
            time,
            kind,
            entity,
            caller,
            name: text(name),
            parameter: text(parameter),
            target: text(target),
            link: None,
        });
    }

    /// Where the last event came from.
    pub(super) fn link(&mut self, link: Option<super::timeline::Link>) {
        if let Some(e) = self.events.last_mut().filter(|_| !self.limited) {
            e.link = link;
        }
    }
}

#[derive(Default, Debug)]
pub struct ReplayStep {
    pub feet: DVec3,
    pub travel_ticks: u32,
    pub hold_ticks: u32,
    pub crouch: bool,
    pub use_id: Option<Id>,
}

#[derive(Debug)]
pub struct Watched {
    pub id: Id,
    pub hidden: bool,
    pub disabled: bool,
    pub locked: bool,
    pub counter: Option<f64>,
    pub branch: Option<bool>,
    pub door_target_open: Option<bool>,
}

#[derive(Debug)]
pub struct Replay {
    pub events: Vec<ReplayEvent>,
    pub limited: bool,
    pub time: f64,
    pub pending: usize,
    pub feet: DVec3,
    pub watched: Vec<Watched>,
    pub blocked_step: Option<usize>,
    pub observers: Vec<Observer>,
}

#[derive(Debug)]
pub struct Observer {
    pub id: Id,
    pub visible: bool,
    pub last_seen: Option<DVec3>,
    pub alert: bool,
    origin: DVec3,
    facing: DVec3,
    until: f64,
}

fn travel(c: &dyn Collider, feet: DVec3, goal: DVec3, height: f64) -> (DVec3, bool) {
    let delta = goal - feet;
    let length = delta.length();
    if length <= 1e-8 {
        return (goal, false);
    }
    let dir = delta / length;
    let mut limit = player::sweep(c, feet, height, dir, length).map_or(length, |hit| hit.0);
    if delta.z != 0.0 {
        let cap = if delta.z > 0.0 { height - 0.1 } else { 0.1 };
        let r = player::HALF_WIDTH - 1.0;
        for (x, y) in [(0.0, 0.0), (r, r), (-r, r), (r, -r), (-r, -r)] {
            if let Some(t) = c.trace(feet + DVec3::new(x, y, cap), dir, length) {
                limit = limit.min(t);
            }
        }
    }
    if limit + 1e-6 < length { (feet + dir * (limit - 0.01).max(0.0), true) } else { (goal, false) }
}

impl Observer {
    fn sense(
        &mut self,
        world: &DocCollider<'_>,
        eye: DVec3,
        time: f64,
        range: f64,
        enabled: bool,
    ) -> Option<&'static str> {
        let delta = eye - self.origin;
        let dist = delta.length();
        let dir = delta.normalize_or_zero();
        let sees = enabled
            && dist <= range
            && (dist < 0.01 || (self.facing.dot(dir) >= 0.5 && world.trace(self.origin, dir, dist).is_none()));
        let before = self.visible;
        self.visible = sees;
        if sees {
            self.last_seen = Some(eye);
            self.until = time + 2.0;
            self.alert = true;
            if !before {
                return Some("OnFoundEnemy");
            }
        } else if before {
            return Some("OnLostEnemyLOS");
        } else if self.alert && time + 1e-6 >= self.until {
            self.alert = false;
            return Some("OnLostEnemy");
        }
        None
    }
}

/// Each waypoint supplies an explicit position. Traversal samples a line at 20 Hz,
/// without collision response or pathfinding. A teleport overrides the current position
/// until the next waypoint. Use targets are deliberate test injections.
pub fn replay(state: &AppState, steps: &[ReplayStep], startup: &str, watch: &[Id]) -> Result<Replay, String> {
    replay_with(state, steps, startup, watch, false, &[], 1024.0)
}

pub fn replay_with(
    state: &AppState,
    steps: &[ReplayStep],
    startup: &str,
    watch: &[Id],
    collision: bool,
    npcs: &[Id],
    range: f64,
) -> Result<Replay, String> {
    if npcs.len() > 8 || !(1.0..=8192.0).contains(&range) {
        return Err("Supply up to 8 NPCs and sight range 1 to 8192".into());
    }
    let mut blocked_step = None;
    let mut observers = Vec::<Observer>::new();
    for &id in npcs {
        let e = &state.doc.scene().entity(id).ok_or_else(|| format!("Unknown NPC {id}"))?.entity;
        let class = super::class(e);
        if !class.starts_with("npc_") || class.ends_with("maker") || observers.iter().any(|o| o.id == id) {
            return Err(format!("Expected distinct placed NPCs, got {id}"));
        }
        let origin = e.origin().filter(|v| v.is_finite()).ok_or("Missing NPC origin")? + DVec3::Z * player::EYE;
        let yaw = e.angles().unwrap_or_default().y.to_radians();
        observers.push(Observer {
            id,
            origin,
            facing: DVec3::new(yaw.cos(), yaw.sin(), 0.0),
            visible: false,
            alert: false,
            until: 0.0,
            last_seen: None,
        });
    }
    if steps.is_empty() || steps.len() > 64 || watch.len() > 64 {
        return Err("Supply 1–64 steps and at most 64 watched entities".into());
    }
    let startup = match startup {
        "new_game" => "OnNewGame",
        "transition" => "OnMapTransition",
        "none" => "",
        _ => return Err("Unknown startup mode".into()),
    };
    let mut ticks = 0_u64;
    for (i, step) in steps.iter().enumerate() {
        if !step.feet.is_finite() || (i == 0 && step.travel_ticks != 0) {
            return Err(format!("Invalid feet or travel time at step {i}"));
        }
        ticks += u64::from(step.hold_ticks) + u64::from(step.travel_ticks);
    }
    if ticks > 600 {
        return Err("A route may last at most 600 ticks (30 seconds)".into());
    }
    for id in watch.iter().copied().chain(steps.iter().filter_map(|s| s.use_id)) {
        if state.doc.scene().entity(id).is_none() {
            return Err(format!("Unknown entity {id}"));
        }
    }

    let mut sim = IoSim::start(state, Some(Trace::default()), startup);
    let mut doors = Doors::default();
    let mut trains = crate::trains::Trains::new(state);
    let mut feet = steps[0].feet;
    'route: for (index, step) in steps.iter().enumerate() {
        let start = feet;
        let height = if step.crouch { crate::player::CROUCH_HEIGHT } else { crate::player::HEIGHT };
        // A zero-travel step jumps and samples at the current simulation time.
        for tick in u32::from(step.travel_ticks != 0)..=step.travel_ticks + step.hold_ticks {
            let dt = if tick == 0 { 0.0 } else { TICK };
            let previous = feet;
            if tick <= step.travel_ticks {
                feet = if tick == step.travel_ticks {
                    step.feet
                } else {
                    start.lerp(step.feet, f64::from(tick) / f64::from(step.travel_ticks))
                };
            }
            doors.animate(dt);
            if collision && previous != feet {
                let world = DocCollider {
                    state,
                    props: None,
                    except: None,
                    doors: Some(&doors),
                    hidden: Some(sim.hidden()),
                    trains: Some(&trains),
                };
                let (at, blocked) = travel(&world, previous, feet, height);
                feet = at;
                if blocked {
                    blocked_step = Some(index);
                }
            }
            sim.step(state, &mut doors, feet, height, dt);
            if blocked_step.is_none()
                && tick == step.travel_ticks
                && let Some(id) = step.use_id
            {
                sim.use_entity(state, &mut doors, id, feet);
                sim.dispatch_due(state, &mut doors, feet);
            }
            if let Some((to, _)) = sim.teleport.take() {
                feet = to;
            }
            let eye = feet + DVec3::Z * if step.crouch { player::CROUCH_EYE } else { player::EYE };
            for observer in &mut observers {
                let world = DocCollider {
                    state,
                    props: None,
                    except: None,
                    doors: Some(&doors),
                    hidden: Some(sim.hidden()),
                    trains: Some(&trains),
                };
                let enabled = !sim.disabled.contains(&observer.id) && !sim.hidden.contains(&observer.id);
                if let Some(output) = observer.sense(&world, eye, sim.time, range, enabled) {
                    sim.fire(state, observer.id, output);
                }
            }
            if !observers.is_empty() {
                sim.dispatch_due(state, &mut doors, feet);
            }
            for (id, input, param) in sim.take_train_inputs() {
                trains.input(id, &input, &param);
            }
            trains.step(dt, sim.hidden());
            let mut fired = trains.take_fired();
            fired.sort_by_key(|event| event.0);
            for (id, output) in fired {
                sim.fire(state, id, output);
            }
            sim.set_moved(&trains.transforms());
        sim.set_frames(&trains.frames());
            if blocked_step.is_some() || sim.trace.as_ref().is_some_and(|t| t.limited) {
                break 'route;
            }
        }
    }
    let watched = watch
        .iter()
        .map(|&id| {
            let e = &state.doc.scene().entity(id).unwrap().entity;
            Watched {
                id,
                hidden: sim.hidden.contains(&id),
                disabled: sim.disabled.contains(&id),
                locked: sim.locked.contains(&id),
                counter: sim.counters.get(&id).copied(),
                branch: sim.branches.get(&id).copied(),
                door_target_open: super::is_door(&super::class(e)).then(|| !doors.is_closed(id)),
            }
        })
        .collect();
    let trace = sim.trace.unwrap();
    Ok(Replay {
        observers,
        blocked_step,
        events: trace.events,
        limited: trace.limited,
        time: sim.time,
        pending: sim.queue.len(),
        feet,
        watched,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hp_vmf::{Connection, Entity};

    fn entity(id: Id, class: &str, name: &str, outputs: &[(&str, &str)]) -> Entity {
        let mut e = Entity { id, classname: class.into(), ..Default::default() };
        e.set("targetname", name);
        e.connections = outputs.iter().map(|(output, value)| Connection::parse(output, value)).collect();
        e
    }

    fn state(entities: Vec<Entity>) -> AppState {
        let mut s = hp_app::testing::test_state();
        s.doc = hp_editor::Document::from_map(hp_vmf::Map { entities, ..Default::default() });
        s
    }

    #[test]
    fn replay_crosses_trigger_in_transit_and_leaves_no_state() {
        let mut s = hp_app::testing::test_state();
        s.doc = hp_editor::Document::from_map(hp_vmf::parse(hp_app::testing::TEST_VMF).unwrap());
        let revision = s.doc.revision();
        let route = [
            ReplayStep { feet: DVec3::new(0.0, 32.0, 0.0), ..Default::default() },
            ReplayStep { feet: DVec3::new(192.0, 32.0, 0.0), travel_ticks: 12, ..Default::default() },
        ];
        let a = replay(&s, &route, "none", &[6]).unwrap();
        let b = replay(&s, &route, "none", &[6]).unwrap();
        assert_eq!(a.events, b.events);
        assert!(a.events.iter().any(|e| e.name == "TurnOff" && e.entity == Some(5) && e.caller == Some(6)));
        assert!(a.events.iter().any(|e| e.name == "OnEndTouch"));
        assert!(!a.limited);
        assert_eq!(revision, s.doc.revision());
    }

    #[test]
    fn branch_case_counter_and_delayed_connections_chain_with_data() {
        let mut branch = entity(2, "logic_branch", "switch", &[("OnFalse", "count,Add,2,0.1,-1")]);
        branch.set("InitialValue", "1");
        let mut selector = entity(4, "logic_case", "case", &[("OnCase04", "done,Disable,,0,-1")]);
        selector.set("Case04", "2");
        let s = state(vec![
            branch,
            entity(3, "math_counter", "count", &[("OutValue", "case,InValue,,0,-1")]),
            selector,
            entity(5, "logic_relay", "done", &[]),
            entity(6, "func_button", "button", &[("OnPressed", "switch,ToggleTest,,0,-1")]),
        ]);
        let mut step = ReplayStep { use_id: Some(6), hold_ticks: 1, ..Default::default() };
        let early = replay(&s, std::slice::from_ref(&step), "none", &[3]).unwrap();
        assert_eq!(early.pending, 1);
        assert_eq!(early.watched[0].counter, Some(0.0));
        step.hold_ticks = 2;
        let r = replay(&s, &[step], "none", &[2, 3, 5]).unwrap();
        assert_eq!(r.watched[0].branch, Some(false));
        assert_eq!(r.watched[1].counter, Some(2.0));
        assert!(r.watched[2].disabled);
        assert_eq!(r.pending, 0);
    }

    #[test]
    fn relay_cancels_only_its_own_pending_work_and_transition_differs() {
        let s = state(vec![
            entity(
                2,
                "logic_auto",
                "start",
                &[
                    ("OnMapSpawn", "relay,Trigger,,0,-1"),
                    ("OnNewGame", "relay,CancelPending,,0.1,-1"),
                    ("OnMapTransition", "count,Add,10,0.2,-1"),
                    ("OnMapSpawn", "count,Add,1,0.2,-1"),
                ],
            ),
            entity(3, "logic_relay", "relay", &[("OnTrigger", "count,Add,2,0.2,-1")]),
            entity(4, "math_counter", "count", &[]),
        ]);
        for (mode, expected) in [("none", 0.0), ("new_game", 1.0), ("transition", 13.0)] {
            let r = replay(&s, &[ReplayStep { hold_ticks: 5, ..Default::default() }], mode, &[4]).unwrap();
            assert_eq!(r.watched[0].counter, Some(expected));
        }
    }

    #[test]
    fn timer_toggle_stops_the_timer() {
        let mut timer = entity(2, "logic_timer", "timer", &[("OnTimer", "count,Add,1,0,-1")]);
        timer.set("RefireTime", "0.1");
        let s = state(vec![
            timer,
            entity(3, "math_counter", "count", &[]),
            entity(4, "logic_auto", "start", &[("OnNewGame", "timer,Toggle,,0.15,-1")]),
        ]);
        let r = replay(&s, &[ReplayStep { hold_ticks: 10, ..Default::default() }], "new_game", &[3]).unwrap();
        assert_eq!(r.watched[0].counter, Some(1.0));
    }

    #[test]
    fn timer_interval_persists_and_counter_reset_is_silent() {
        let s = state(vec![
            entity(2, "logic_timer", "timer", &[("OnTimer", "count,Add,1,0,-1")]),
            entity(3, "math_counter", "count", &[]),
            entity(
                4,
                "logic_auto",
                "start",
                &[
                    ("OnNewGame", "count,SetValueNoFire,7,0,-1"),
                    ("OnNewGame", "timer,RefireTime,0.1,0,-1"),
                    ("OnNewGame", "timer,ResetTimer,,0.05,-1"),
                ],
            ),
        ]);
        let r = replay(&s, &[ReplayStep { hold_ticks: 6, ..Default::default() }], "new_game", &[3]).unwrap();
        assert_eq!(r.watched[0].counter, Some(9.0));
        assert_eq!(r.events.iter().filter(|e| e.name == "OutValue").count(), 2);
    }

    #[test]
    fn trace_diagnoses_misses_and_limits_feedback() {
        let s = state(vec![
            entity(
                2,
                "logic_auto",
                "start",
                &[
                    ("OnNewGame", "missing,Trigger,,0,-1"),
                    ("OnNewGame", "relay,Unknown,,0,-1"),
                    ("OnNewGame", "relay,Trigger,,0,-1"),
                ],
            ),
            entity(3, "logic_relay", "relay", &[("OnTrigger", "!self,Trigger,,0,-1")]),
        ]);
        let r = replay(&s, &[ReplayStep { hold_ticks: 2, ..Default::default() }], "new_game", &[]).unwrap();
        assert!(r.limited);
        assert_eq!(r.events.len(), EVENT_LIMIT);
        assert!(r.events.iter().any(|e| e.kind == "unsupported"));
        assert!(r.events.iter().any(|e| e.kind == "unresolved"));
    }
}
