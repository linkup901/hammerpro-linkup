//! CSEET Sequence Preview: plays a scripted scene without a view, for the MCP tool `play_scene`.

use glam::DVec3;
use hp_app::AppState;
use hp_app::runtime::{SceneFrame, SceneMove};
use hp_vmf::Id;

use super::doors::{Doorways, Passage};
use super::replay::{ReplayEvent, Trace};
use super::scene::report::doing;
use super::surroundings::{GraphState, Surroundings};
use super::{IoSim, Pending};
use crate::player::{self, DoorPhase, Doors};
use crate::trains::Trains;

const TICK: f64 = 0.05;
/// Seconds a run may take in the scene.
pub const LONGEST: f64 = 180.0;
const TRACE_LIMIT: usize = 20_000;
/// Seconds that each of the earlier starts may take.
const LEAD: f64 = 120.0;
/// Where nobody sees the player and he touches nothing.
const NOWHERE: DVec3 = DVec3::new(0.0, 0.0, -60_000.0);

/// Where the player is at a time. He walks straight from one point to the next, through anything.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerPoint {
    pub at: f64,
    pub feet: DVec3,
    /// Where he looks. None: where he goes, else at the first actor.
    pub yaw: Option<f64>,
    pub crouch: bool,
}

/// `target` "#12" and an input that starts with "On" fire that output of entity 12: what the player does to a trigger.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FireInput {
    pub at: f64,
    pub target: String,
    pub input: String,
    pub parameter: String,
}

impl FireInput {
    /// The entity and output, when it stands for one.
    pub fn output(&self) -> Option<(Id, &str)> {
        let id = self.target.strip_prefix('#')?.parse().ok()?;
        self.input.get(..2).is_some_and(|s| s.eq_ignore_ascii_case("on")).then_some((id, self.input.as_str()))
    }

    pub(super) fn is_output(&self, entity: Id, output: &str) -> bool {
        self.output().is_some_and(|(id, o)| id == entity && o.eq_ignore_ascii_case(output))
    }
}

#[derive(Clone, Debug, Default)]
pub struct SceneRunOptions {
    /// Played through quickly before the scene, one after the other: what happened in the map until then.
    pub before: Vec<FireInput>,
    pub fire: Vec<FireInput>,
    /// In the order of time, at least one.
    pub player: Vec<PlayerPoint>,
    pub seconds: f64,
    /// Seconds between two samples of the actors.
    pub every: f64,
    /// `OnNewGame`, `OnMapTransition` or empty.
    pub startup: &'static str,
    /// Other entities to follow: lights, targets.
    pub watch: Vec<Id>,
    /// Also what the views would show, for the Scene timeline.
    pub frames: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActorSample {
    pub id: Id,
    pub name: String,
    pub origin: DVec3,
    pub yaw: f64,
    /// None: its idle.
    pub sequence: Option<String>,
    pub cycle: f32,
    pub doing: &'static str,
    /// Its light: degrees per second, and degrees to the left of where it faces.
    pub light: Option<(f64, f64)>,
    /// That light, and whether it is on.
    pub light_id: Option<(Id, bool)>,
    pub script: Option<String>,
    pub script_id: Option<Id>,
    /// It walks straight on, as the node graph has no way there.
    pub guess: bool,
    pub seen: bool,
    pub sight: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WatchSample {
    pub id: Id,
    pub origin: DVec3,
    pub angles: DVec3,
    pub exists: bool,
    /// For a light: on or off, when an input has set it.
    pub on: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub time: f64,
    pub player: DVec3,
    pub actors: Vec<ActorSample>,
    pub watched: Vec<WatchSample>,
    /// `ai_script_conditions` that are on, with what they still miss.
    pub conditions: Vec<String>,
    pub camera: Option<(DVec3, DVec3)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightRun {
    pub id: Id,
    pub actor: Id,
    /// The fastest turn in degrees per second, and when.
    pub fastest: f64,
    pub fastest_at: f64,
    /// The most it pointed away from where the actor faced, in degrees; to the left is positive.
    pub off_facing: f64,
}

#[derive(Debug)]
pub struct SceneRun {
    pub samples: Vec<Sample>,
    pub events: Vec<ReplayEvent>,
    pub limited: bool,
    /// The lights that actors carried, and how they moved while they were on.
    pub lights: Vec<LightRun>,
    pub graph: GraphState,
    pub time: f64,
    /// One for each sample, when asked for.
    pub frames: Vec<SceneFrame>,
    pub around: Surroundings,
    /// What each door did, from the time on, when frames were asked for. Closed ones say nothing until they move.
    pub doors: Vec<(f64, Id, DoorPhase)>,
    /// NPCs that walked through doors that were not open.
    pub passages: Vec<Passage>,
    /// Seconds that were played before the start.
    pub lead: f64,
}

/// The logic with the doors and trains it moves.
struct Stage {
    sim: IoSim,
    doors: Doors,
    trains: Trains,
}

impl Stage {
    fn push(&mut self, state: &AppState, f: &FireInput) {
        match f.output() {
            Some((id, output)) => {
                self.sim.fire(state, id, output);
                // As if the player had walked in, once.
                let class = state.doc.scene().entity(id).map(|n| super::class(&n.entity));
                if class.as_deref() == Some("trigger_once") {
                    self.sim.disabled.insert(id);
                }
            }
            None => self.sim.send(&f.target, &f.input, &f.parameter),
        }
    }

    /// Returns what moved, for the views.
    fn advance(&mut self, state: &mut AppState, feet: DVec3, height: f64, dt: f64) -> Vec<(Id, glam::DMat4)> {
        let Stage { sim, doors, trains } = self;
        doors.animate(dt);
        sim.refresh(state, doors, trains, feet, dt);
        sim.step(state, doors, feet, height, dt);
        for (id, input, param) in sim.take_train_inputs() {
            trains.input(id, &input, &param);
        }
        trains.step(dt, sim.hidden());
        for (id, output) in trains.take_fired() {
            sim.fire(state, id, output);
        }
        let mut moved = sim.set_carried(doors, trains);
        moved.extend(sim.physics_transforms(state));
        moved
    }

    /// Plays what happened before the scene: each start until nothing it sent is on its way and the doors rest. When
    /// the last one leads to the start of the scene itself, the scene begins at that moment, with what else is coming.
    fn lead(
        &mut self,
        state: &mut AppState,
        options: &SceneRunOptions,
        go_on: &mut dyn FnMut(f64) -> bool,
    ) -> Result<f64, String> {
        self.sim.awaited = options.fire.first().cloned();
        self.sim.set_look(0.0, 0.0);
        for (i, f) in options.before.iter().enumerate() {
            self.sim.reached = false;
            self.sim.leading = true;
            self.push(state, f);
            self.sim.leading = false;
            for tick in 0..(LEAD / TICK) as usize {
                if !go_on(0.0) {
                    return Err("stopped".into());
                }
                self.advance(state, NOWHERE, player::HEIGHT, TICK);
                let resting = |p: DoorPhase| matches!(p, DoorPhase::Open | DoorPhase::Closed);
                let quiet = !self.sim.queue.iter().any(|p| p.lead) && self.doors.phases().all(|d| resting(d.1));
                if (self.sim.reached && i + 1 == options.before.len()) || (quiet && tick > 0) {
                    break;
                }
            }
        }
        if let Some(trace) = &mut self.sim.trace {
            trace.events.clear();
            trace.limited = false;
        }
        Ok(self.sim.time)
    }
}

impl IoSim {
    /// An input from outside the map, like `ent_fire`.
    pub fn send(&mut self, target: &str, input: &str, param: &str) {
        self.queue.push(Pending {
            at: self.time,
            target: target.to_owned(),
            input: input.to_owned(),
            param: param.to_owned(),
            caller: None,
            link: None,
            lead: self.leading,
        });
    }

    /// The same for one entity, named or not.
    pub fn send_to(&mut self, id: hp_vmf::Id, input: &str, param: &str) {
        self.queue.push(Pending {
            at: self.time,
            target: "!self".to_owned(),
            input: input.to_owned(),
            param: param.to_owned(),
            caller: Some(id),
            link: None,
            lead: self.leading,
        });
    }
}

fn player_at(points: &[PlayerPoint], time: f64) -> (DVec3, bool, Option<f64>) {
    let i = points.iter().rposition(|p| p.at <= time + 1e-9).unwrap_or(0);
    let Some(a) = points.get(i) else { return (DVec3::ZERO, false, None) };
    let Some(b) = points.get(i + 1).filter(|b| b.at > a.at) else { return (a.feet, a.crouch, a.yaw) };
    let way = b.feet - a.feet;
    let ahead = (way.truncate().length() > 1.0).then(|| way.y.atan2(way.x).to_degrees());
    let share = ((time - a.at) / (b.at - a.at)).clamp(0.0, 1.0);
    (a.feet.lerp(b.feet, share), a.crouch, a.yaw.or(ahead))
}

/// Plays the scene of the open map from its start. The document, the player view and the camera stay as they are.
pub fn run_scene(state: &mut AppState, options: &SceneRunOptions) -> Result<SceneRun, String> {
    // Props that are still loading would let the NPCs see through them.
    let mut prep = super::job::Preparation::new(state, options.clone());
    prep.wait(state);
    run_scene_in(state, options, prep.into_surroundings())
}

pub(super) fn run_scene_in(
    state: &mut AppState,
    options: &SceneRunOptions,
    around: Surroundings,
) -> Result<SceneRun, String> {
    run_scene_watched(state, options, around, &mut |_| true)
}

/// `go_on` hears the time in the scene, and ends the run when it says false.
pub(super) fn run_scene_watched(
    state: &mut AppState,
    options: &SceneRunOptions,
    around: Surroundings,
    go_on: &mut dyn FnMut(f64) -> bool,
) -> Result<SceneRun, String> {
    let times = |at: f64| at.is_finite() && (0.0..=LONGEST).contains(&at);
    if options.player.is_empty() || !options.player.iter().all(|p| p.feet.is_finite() && times(p.at)) {
        return Err(format!("Supply a player position, with times from 0 to {LONGEST} seconds"));
    }
    if options.player.windows(2).any(|w| w[1].at < w[0].at) {
        return Err("The points of the player must be in the order of time".into());
    }
    if !times(options.seconds) || options.seconds < TICK || !options.fire.iter().all(|f| times(f.at)) {
        return Err(format!("A scene runs {TICK} to {LONGEST} seconds"));
    }
    if let Some(id) = options.watch.iter().find(|id| state.doc.scene().entity(**id).is_none()) {
        return Err(format!("Unknown entity {id}"));
    }
    let trace = Trace { limit: TRACE_LIMIT, ..Default::default() };
    let sim = IoSim::start_in(state, Some(trace), options.startup, around);
    let mut stage = Stage { sim, doors: Doors::default(), trains: Trains::new(state) };
    let lead = if options.before.is_empty() { 0.0 } else { stage.lead(state, options, go_on)? };
    let mut doorways = Doorways::new(state, options.frames);
    let mut centers = std::collections::HashMap::new();
    let mut fire = options.fire.clone();
    fire.sort_by(|a, b| b.at.total_cmp(&a.at));
    let mut lights = std::collections::BTreeMap::new();
    let mut samples = Vec::new();
    let mut frames = Vec::new();
    let mut next = 0.0;
    let ticks = (options.seconds / TICK).round() as usize;
    for tick in 0..=ticks {
        let time = tick as f64 * TICK;
        if !go_on(time) {
            return Err("stopped".into());
        }
        let dt = if tick == 0 { 0.0 } else { TICK };
        let (feet, crouch, yaw) = player_at(&options.player, time);
        while fire.last().is_some_and(|f| f.at <= time + 1e-9) {
            let Some(f) = fire.pop() else { break };
            stage.push(state, &f);
        }
        let to_actor = || {
            let to = stage.sim.with_scene(state, &stage.doors, feet, |s, _| s.centers(feet).get(1).copied())??;
            Some((to.y - feet.y).atan2(to.x - feet.x).to_degrees())
        };
        let yaw = yaw.or_else(to_actor).unwrap_or(0.0);
        stage.sim.set_look(0.0, yaw);
        let height = if crouch { player::CROUCH_HEIGHT } else { player::HEIGHT };
        let moved = stage.advance(state, feet, height, dt);
        let Stage { sim, doors, .. } = &mut stage;
        doorways.watch(state, sim, doors, time);
        if time + 1e-9 >= next || tick == ticks {
            next += options.every.max(TICK);
            sim.with_scene(state, doors, feet, |s, _| {
                for (id, b) in s.beams() {
                    let (fastest, fastest_at) = (b.fastest, (b.fastest_at - lead).max(0.0));
                    let light = LightRun { id: *id, actor: b.actor, fastest, fastest_at, off_facing: b.most_off };
                    lights.insert(*id, light);
                }
            });
            samples.push(sample(state, sim, doors, feet, time, &options.watch));
            if options.frames {
                let mut frame = frame(state, sim, doors, feet, time);
                frame.moved = moved
                    .into_iter()
                    .map(|(entity, matrix)| {
                        let center = *centers.entry(entity).or_insert_with(|| center(state, entity));
                        SceneMove { entity, center, matrix }
                    })
                    .collect();
                frames.push(frame);
            }
        }
        if stage.sim.trace.as_ref().is_some_and(|t| t.limited) {
            break;
        }
    }
    let mut sim = stage.sim;
    let graph = sim.around.graph_state;
    let time = sim.time - lead;
    let mut trace = sim.trace.take().unwrap_or_default();
    for e in &mut trace.events {
        e.time -= lead;
        if let Some(link) = &mut e.link {
            link.fired_at -= lead;
        }
    }
    let (doors, passages) = doorways.done();
    Ok(SceneRun { samples, lights: lights.into_values().collect(), events: trace.events, limited: trace.limited, graph, time, frames, around: std::mem::take(&mut sim.around), doors, passages, lead })
}

/// The middle of an entity in the map.
fn center(state: &AppState, id: Id) -> DVec3 {
    let scene = state.doc.scene();
    let mut bounds = hp_geom::Aabb::EMPTY;
    for s in scene.entity_solid_ids(id).into_iter().filter_map(|s| scene.solid(s)) {
        bounds.extend(s.bounds.min);
        bounds.extend(s.bounds.max);
    }
    if !bounds.is_empty() {
        return bounds.center();
    }
    scene.entity(id).and_then(|n| n.entity.origin()).filter(|o| o.is_finite()).unwrap_or_default()
}

fn frame(state: &AppState, sim: &IoSim, doors: &Doors, feet: DVec3, time: f64) -> SceneFrame {
    let mut poses = sim.scene_poses(state, doors, feet);
    for p in &mut poses {
        p.visible &= !sim.hidden().contains(&p.entity);
    }
    let report = std::sync::Arc::new(sim.scene_report(state, doors, feet));
    SceneFrame { time, poses, lights: sim.projector_overrides(), moved: Vec::new(), player: feet, report }
}

fn sample(state: &AppState, sim: &IoSim, doors: &Doors, feet: DVec3, time: f64, watch: &[Id]) -> Sample {
    let report = sim.scene_report(state, doors, feet);
    let lights = sim.projector_overrides();
    let look = |id: Id| report.npcs.iter().find(|n| n.id == id);
    let actors = sim.with_scene(state, doors, feet, |scene, now| {
        let there = scene.stage.actors.values().filter(|a| a.present);
        there
            .map(|a| ActorSample {
                id: a.id,
                name: a.name.clone(),
                origin: a.origin,
                yaw: a.angles.y,
                sequence: a.sequence.clone(),
                cycle: a.cycle,
                doing: doing(now, scene, a.id).0,
                light: scene.beams().values().find(|b| b.actor == a.id).map(|b| (b.speed, b.off)),
                light_id: scene.beams().iter().find(|b| b.1.actor == a.id).map(|(id, b)| (*id, b.on)),
                script: scene.stage.held_by(a.id).map(|s| s.name.clone()),
                script_id: scene.stage.held_by(a.id).map(|s| s.id),
                guess: a.moving() && !a.route.from_graph,
                seen: look(a.id).is_some_and(|n| n.seen),
                sight: look(a.id).map(|n| n.sight.clone()).unwrap_or_default(),
            })
            .collect()
    });
    let watched = watch
        .iter()
        .map(|&id| {
            let (origin, angles) =
                sim.with_scene(state, doors, feet, |scene, now| scene.where_is(now, id)).unwrap_or_else(|| {
                    let e = state.doc.scene().entity(id).map(|n| &n.entity);
                    let place = |v: Option<DVec3>| v.unwrap_or_default();
                    (place(e.and_then(|e| e.origin())), place(e.and_then(|e| e.angles())))
                });
            let on = lights.iter().find(|l| l.id == id).and_then(|l| l.on);
            WatchSample { id, origin, angles, exists: !sim.gone().contains(&id), on }
        })
        .collect();
    Sample {
        time,
        player: feet,
        actors: actors.unwrap_or_default(),
        watched,
        conditions: report.rings.into_iter().map(|r| r.text).chain(report.notes).collect(),
        camera: sim.scene_view().map(|v| (v.0, v.1)),
    }
}