//! CSEET Sequence Preview: plays a scripted scene without a view, for the MCP tool `play_scene`.

use glam::DVec3;
use hp_app::AppState;
use hp_app::runtime::SceneFrame;
use hp_vmf::Id;

use super::replay::{ReplayEvent, Trace};
use super::scene::report::doing;
use super::surroundings::{GraphState, Surroundings};
use super::{IoSim, Pending};
use crate::player::{self, Doors};

const TICK: f64 = 0.05;
/// Seconds a run may take in the scene.
pub const LONGEST: f64 = 180.0;
const TRACE_LIMIT: usize = 20_000;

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

#[derive(Clone, Debug, Default)]
pub struct SceneRunOptions {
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
    let mut sim = IoSim::start_in(state, Some(trace), options.startup, around);
    let mut doors = Doors::default();
    let mut trains = crate::trains::Trains::new(state);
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
            let output = f.target.strip_prefix('#').and_then(|id| id.parse::<Id>().ok());
            match output.filter(|_| f.input.get(..2).is_some_and(|s| s.eq_ignore_ascii_case("on"))) {
                Some(id) => sim.fire(state, id, &f.input),
                None => sim.send(&f.target, &f.input, &f.parameter),
            }
        }
        let to_actor = || {
            let to = sim.with_scene(state, &doors, feet, |s, _| s.centers(feet).get(1).copied())??;
            Some((to.y - feet.y).atan2(to.x - feet.x).to_degrees())
        };
        let yaw = yaw.or_else(to_actor).unwrap_or(0.0);
        sim.set_look(0.0, yaw);
        doors.animate(dt);
        sim.refresh(state, &doors, &trains, feet, dt);
        let height = if crouch { player::CROUCH_HEIGHT } else { player::HEIGHT };
        sim.step(state, &mut doors, feet, height, dt);
        for (id, input, param) in sim.take_train_inputs() {
            trains.input(id, &input, &param);
        }
        trains.step(dt, sim.hidden());
        for (id, output) in trains.take_fired() {
            sim.fire(state, id, output);
        }
        sim.set_moved(&trains.transforms());
        sim.set_frames(&trains.frames());
        if time + 1e-9 >= next || tick == ticks {
            next += options.every.max(TICK);
            sim.with_scene(state, &doors, feet, |s, _| {
                for (id, b) in s.beams() {
                    let (fastest, fastest_at) = (b.fastest, b.fastest_at);
                    let light = LightRun { id: *id, actor: b.actor, fastest, fastest_at, off_facing: b.most_off };
                    lights.insert(*id, light);
                }
            });
            samples.push(sample(state, &sim, &doors, feet, time, &options.watch));
            if options.frames {
                frames.push(frame(state, &sim, &doors, feet, time));
            }
        }
        if sim.trace.as_ref().is_some_and(|t| t.limited) {
            break;
        }
    }
    let graph = sim.around.graph_state;
    let time = sim.time;
    let trace = sim.trace.take().unwrap_or_default();
    Ok(SceneRun { samples, lights: lights.into_values().collect(), events: trace.events, limited: trace.limited, graph, time, frames, around: std::mem::take(&mut sim.around) })
}

fn frame(state: &AppState, sim: &IoSim, doors: &Doors, feet: DVec3, time: f64) -> SceneFrame {
    let mut poses = sim.scene_poses(state, doors, feet);
    for p in &mut poses {
        p.visible &= !sim.hidden().contains(&p.entity);
    }
    let report = std::sync::Arc::new(sim.scene_report(state, doors, feet));
    SceneFrame { time, poses, lights: sim.projector_overrides(), player: feet, report }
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