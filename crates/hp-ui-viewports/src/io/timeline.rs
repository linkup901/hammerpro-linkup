//! CSEET Sequence Preview: a scene that was played without a view, as lanes over time: what every actor does and when,
//! the lights, the sounds, and every output with the connection that sent it, so that it can be moved.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use glam::DVec3;
use hp_app::AppState;
use hp_app::runtime::SceneFrame;
use hp_seq::script::normalized;
use hp_vmf::{Entity, Id};

use super::doors::Passage;
use super::replay::ReplayEvent;
use super::run::{ActorSample, Sample, SceneRun, SceneRunOptions};
use super::surroundings::GraphState;
use super::{class, flag, float, key_true, label};
use crate::player::DoorPhase;

/// Lanes of the logic at most.
const LOGIC_LANES: usize = 200;
/// Events of the same moment.
const SAME: f64 = 1e-6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaneKind {
    Actor,
    /// A door that moved.
    Door,
    Light,
    Sound,
    /// The `ai_script_conditions` that fired.
    Conditions,
    /// The outputs of one entity.
    Logic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarKind {
    Walk,
    Run,
    Turn,
    Wait,
    Play,
    PostIdle,
    /// No script holds the NPC.
    Free,
    Attack,
    Dead,
    LightOn,
    Closed,
    Opening,
    Open,
    Closing,
}

/// The connection of the map that sent an input, and when its output fired.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Link {
    pub entity: Id,
    pub connection: usize,
    pub fired_at: f64,
    /// As the map has it. The input can come a step of the simulation later.
    pub delay: f64,
}

/// What decides when a bar ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    /// The delay of an output.
    Delay(Link),
    /// The interval of a `logic_timer`, in seconds.
    Timer { entity: Id, interval: f64 },
    /// A train reaches this `path_track`: its speed and the way decide.
    Train(Id),
    /// The way to the mark.
    Walk,
    Turn,
    /// The way of a door and its speed.
    Door,
    /// The door closes by itself after a while.
    Reset(Id),
    Animation,
    /// Another script ends: its walk or animation decides.
    Script(Id),
    Conditions(Id),
    Player,
    /// The input that started the simulation, or the end of it.
    Start,
    Other,
}

impl End {
    pub fn can_drag(&self) -> bool {
        matches!(self, End::Delay(_) | End::Timer { .. })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub from: f64,
    pub to: f64,
    pub kind: BarKind,
    /// What a click selects: the script, else the actor or light.
    pub entity: Id,
    /// The name of the script or of the sequence.
    pub label: String,
    pub sequence: Option<String>,
    pub end: End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkKind {
    Output,
    Sound,
    /// Nothing in the map has the name.
    Missing,
    Alarm,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub at: f64,
    pub kind: MarkKind,
    /// The entity it comes from, and the first it goes to.
    pub from: Id,
    pub to: Option<Id>,
    pub label: String,
    pub link: Option<Link>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    pub kind: LaneKind,
    pub entity: Option<Id>,
    pub name: String,
    pub bars: Vec<Bar>,
    pub marks: Vec<Mark>,
    /// When the actor sees the player.
    pub seen: Vec<(f64, f64)>,
    /// Logic of the map that the start of the scene did not set off.
    pub other: bool,
}

/// How a light moved with its carrier.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BeamPoint {
    pub at: f64,
    pub on: bool,
    /// Degrees per second, and degrees to the left of where the actor faces.
    pub speed: f64,
    pub off: f64,
}

/// An input that came to an entity, or to a name that nothing had then. For the comparison with the game.
#[derive(Clone, Debug, PartialEq)]
pub struct Happened {
    pub at: f64,
    pub entity: Option<Id>,
    pub input: String,
    pub link: Option<Link>,
}

#[derive(Debug, Default)]
pub struct Timeline {
    pub lanes: Vec<Lane>,
    pub seconds: f64,
    /// What the views show, evenly spaced.
    pub frames: Vec<SceneFrame>,
    pub beams: BTreeMap<(Id, Id), Vec<BeamPoint>>,
    pub notes: Vec<(f64, String)>,
    /// Marks an actor walked to by guess, as the node graph has no way there.
    pub guessed: Vec<Id>,
    pub graph: GraphState,
    pub limited: bool,
    pub warnings: Vec<super::checks::Warning>,
    /// How many lanes are other logic of the map.
    pub others: usize,
    pub options: SceneRunOptions,
    pub happened: Vec<Happened>,
    /// What the start of the scene set off, and its actors.
    pub part: HashSet<Id>,
    /// NPCs that walked through doors that were not open.
    pub passages: Vec<Passage>,
    /// Seconds that were played before the start.
    pub lead: f64,
}

fn bar_kind(doing: &str) -> BarKind {
    match doing {
        "walks" => BarKind::Walk,
        "runs" => BarKind::Run,
        "turns" => BarKind::Turn,
        "waits" | "waits_for_group" => BarKind::Wait,
        "plays" => BarKind::Play,
        "post_idle" => BarKind::PostIdle,
        "attacks" => BarKind::Attack,
        "dead" => BarKind::Dead,
        _ => BarKind::Free,
    }
}

pub(super) fn is_sound(input: &str) -> bool {
    let i = input.to_ascii_lowercase();
    matches!(i.as_str(), "playsound" | "stopsound" | "togglesound" | "fadein" | "fadeout" | "volume" | "pitch")
}

/// Intervals in which `on` holds, up to the end of the last sample.
fn intervals(list: impl Iterator<Item = (f64, bool)>, end: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let mut since = None;
    for (at, on) in list {
        match (on, since) {
            (true, None) => since = Some(at),
            (false, Some(from)) => {
                out.push((from, at));
                since = None;
            }
            _ => {}
        }
    }
    out.extend(since.filter(|s| *s < end).map(|from| (from, end)));
    out
}

struct Logic<'a> {
    state: &'a AppState,
    events: &'a [ReplayEvent],
}

impl Logic<'_> {
    fn entity(&self, id: Id) -> Option<&Entity> {
        self.state.doc.scene().entity(id).map(|n| &n.entity)
    }

    fn name(&self, id: Id) -> String {
        self.entity(id).map_or_else(|| format!("#{id}"), label)
    }

    /// The entities that the start of the scene sets off, one after the other, and those about its actors.
    fn set_off(&self, options: &SceneRunOptions, actors: &[Id]) -> HashSet<Id> {
        let all = || self.state.doc.scene().entities().values().map(|n| &n.entity);
        if options.fire.is_empty() {
            return all().map(|e| e.id).collect();
        }
        let mut out: HashSet<Id> = actors.iter().copied().collect();
        for f in options.fire.iter().chain(&options.before) {
            match f.target.strip_prefix('#').and_then(|id| id.parse().ok()) {
                Some(id) => {
                    out.insert(id);
                }
                None => out.extend(all().filter(|e| super::names(e, &f.target)).map(|e| e.id)),
            }
        }
        let npcs: Vec<&Entity> = actors.iter().filter_map(|id| self.entity(*id)).collect();
        let about = |e: &&Entity| {
            let key = match class(e).as_str() {
                "ai_script_conditions" => "Actor",
                "scripted_sequence" => "m_iszEntity",
                _ => return false,
            };
            npcs.iter().any(|n| super::names(n, e.get(key).unwrap_or_default()))
        };
        out.extend(all().filter(about).map(|e| e.id));
        // A train sets its path off without an input: a track that directs the scene is part of it, with all it sends.
        let track = |id: Id| self.entity(id).is_some_and(|e| class(e).starts_with("path_"));
        for _ in 0..2 {
            for e in self.events.iter().filter(|e| e.kind == "input") {
                let (Some(to), Some(link)) = (e.entity, e.link) else { continue };
                if out.contains(&to) && track(link.entity) {
                    out.insert(link.entity);
                }
                if out.contains(&link.entity) {
                    out.insert(to);
                }
            }
        }
        out
    }

    /// The value that decides when an input came: the delay of its output, or of the one before in the chain.
    fn decides(&self, mut index: usize) -> End {
        for _ in 0..16 {
            let Some(event) = self.events.get(index) else { return End::Other };
            let (Some(link), Some(caller)) = (event.link, event.caller) else { return End::Start };
            if link.delay > 1e-3 {
                return End::Delay(link);
            }
            let Some(sender) = self.entity(caller) else { return End::Other };
            let output = sender.connections.get(link.connection).map(|c| c.output.to_ascii_lowercase()).unwrap_or_default();
            let class = class(sender);
            // The input the sender answered with this output.
            let asked = || {
                let same = |e: &ReplayEvent| {
                    e.kind == "input" && e.entity == Some(caller) && (e.time - link.fired_at).abs() < SAME
                };
                self.events[..index].iter().rposition(same)
            };
            match output.as_str() {
                "ontimer" => match asked().filter(|i| self.events[*i].name.eq_ignore_ascii_case("firetimer")) {
                    Some(i) => index = i,
                    None if key_true(sender, "UseRandomTime") => return End::Other,
                    None => {
                        return End::Timer { entity: caller, interval: float(sender, "RefireTime", 1.0) };
                    }
                },
                o if class == "scripted_sequence" && o != "oncancelsequence" => return End::Script(caller),
                "onpass" => return End::Train(caller),
                "onconditionssatisfied" | "onconditionstimeout" => return End::Conditions(caller),
                o if class.starts_with("trigger_") && !o.starts_with("onuser") => return End::Player,
                o if o.starts_with("onfound") || o.starts_with("onlost") => return End::Player,
                "onmapspawn" | "onnewgame" | "onmaptransition" => return End::Start,
                _ => match asked() {
                    Some(i) => index = i,
                    None => return End::Other,
                },
            }
        }
        End::Other
    }

    /// The input that moved an actor on: the start of its next script or the end of this one.
    fn moved_on(&self, at: f64, every: f64, next: Option<Id>, script: Option<Id>) -> Option<usize> {
        let near = |e: &ReplayEvent| e.kind == "input" && e.time <= at + SAME && e.time > at - every - 0.051;
        self.events.iter().rposition(|e| {
            let to = e.entity;
            near(e)
                && match e.name.to_ascii_lowercase().as_str() {
                    "beginsequence" | "movetoposition" => to.is_some() && (to == next || to == script),
                    "cancelsequence" => to.is_some() && to == script,
                    _ => false,
                }
        })
    }

    /// What told an actor about the player: conditions that were met just before, else that it saw him.
    fn alarmed(&self, at: f64) -> End {
        let fired = |e: &&ReplayEvent| {
            e.kind == "output"
                && e.name.eq_ignore_ascii_case("OnConditionsSatisfied")
                && (at - 1.0..=at + SAME).contains(&e.time)
        };
        let conditions = self.events.iter().rev().find(fired).and_then(|e| e.entity);
        conditions.map_or(End::Player, End::Conditions)
    }

    fn actor_lane(&self, id: Id, samples: &[Sample], every: f64, end: f64) -> Lane {
        let mut bars: Vec<Bar> = Vec::new();
        let mut scripts: Vec<Option<Id>> = Vec::new();
        let mut last: Option<(&'static str, Option<Id>, Option<&str>)> = None;
        for s in samples {
            let Some(a) = s.actors.iter().find(|a| a.id == id) else {
                last = None;
                continue;
            };
            let shown = matches!(a.doing, "plays" | "post_idle").then_some(a.sequence.as_deref()).flatten();
            let key = (a.doing, a.script_id, shown);
            if last == Some(key) {
                if let Some(b) = bars.last_mut() {
                    b.to = s.time;
                }
                continue;
            }
            if let (Some(b), Some(_)) = (bars.last_mut(), last) {
                b.to = s.time;
            }
            last = Some(key);
            let script = a.script_id.map(|s| self.name(s)).unwrap_or_default();
            bars.push(Bar {
                from: s.time,
                to: s.time,
                kind: bar_kind(a.doing),
                entity: a.script_id.unwrap_or(id),
                label: shown.map_or(script, str::to_owned),
                sequence: a.sequence.clone(),
                end: End::Other,
            });
            scripts.push(a.script_id);
        }
        for i in 0..bars.len() {
            let next = scripts.get(i + 1).copied().flatten().filter(|n| Some(*n) != scripts[i]);
            let own = match bars[i].kind {
                BarKind::Walk | BarKind::Run => End::Walk,
                BarKind::Turn => End::Turn,
                BarKind::Play => End::Animation,
                _ => End::Other,
            };
            let to = bars[i].to;
            if to >= end - SAME && i + 1 == bars.len() {
                bars[i].end = End::Start;
                continue;
            }
            if bars.get(i + 1).is_some_and(|b| b.kind == BarKind::Attack) {
                bars[i].end = self.alarmed(to);
                continue;
            }
            // An animation or a walk ends by itself, unless an input broke it off.
            let cause = self.moved_on(to, every, next, scripts[i]).filter(|e| {
                own == End::Other || self.events[*e].name.eq_ignore_ascii_case("cancelsequence")
            });
            bars[i].end = match cause {
                Some(e) => self.decides(e),
                None => own,
            };
        }
        let seen = intervals(
            samples.iter().map(|s| (s.time, s.actors.iter().any(|a| a.id == id && a.seen))),
            end,
        );
        Lane { kind: LaneKind::Actor, entity: Some(id), name: self.name(id), bars, marks: Vec::new(), seen, other: false }
    }

    /// The input that made a door open or close at a time.
    fn turned(&self, door: Id, at: f64) -> Option<usize> {
        self.events.iter().rposition(|e| {
            e.kind == "input"
                && e.entity == Some(door)
                && (at - 0.051..=at + SAME).contains(&e.time)
                && matches!(e.name.to_ascii_lowercase().as_str(), "open" | "close" | "toggle")
        })
    }

    fn door_lane(&self, id: Id, changes: &[(f64, DoorPhase)], end: f64, other: bool) -> Lane {
        let kind = |p: DoorPhase| match p {
            DoorPhase::Closed => BarKind::Closed,
            DoorPhase::Opening => BarKind::Opening,
            DoorPhase::Open => BarKind::Open,
            DoorPhase::Closing => BarKind::Closing,
        };
        let bar = |from: f64, to: f64, p: DoorPhase| {
            let end = if p == DoorPhase::Opening || p == DoorPhase::Closing { End::Door } else { End::Start };
            Bar { from, to, kind: kind(p), entity: id, label: String::new(), sequence: None, end }
        };
        let mut bars = vec![bar(0.0, 0.0, DoorPhase::Closed)];
        for (at, phase) in changes {
            if let Some(last) = bars.last_mut() {
                last.to = *at;
                let input = self.turned(id, *at);
                if last.end != End::Door || input.is_some() {
                    let by_itself = if last.kind == BarKind::Open { End::Reset(id) } else { End::Player };
                    last.end = input.map_or(by_itself, |i| self.decides(i));
                }
            }
            let mut next = bar(*at, *at, *phase);
            let sent = self.turned(id, *at).and_then(|i| self.events.get(i)).and_then(|e| self.mark(e));
            if let Some(m) = sent.filter(|_| next.end == End::Door) {
                next.label = format!("{}: {}", self.name(m.from), m.label);
            }
            bars.push(next);
        }
        if let Some(last) = bars.last_mut() {
            last.to = end;
            last.end = End::Start;
        }
        bars.retain(|b| b.to - b.from > SAME);
        Lane { kind: LaneKind::Door, entity: Some(id), name: self.name(id), bars, marks: Vec::new(), seen: Vec::new(), other }
    }

    fn mark(&self, e: &ReplayEvent) -> Option<Mark> {
        let link = e.link?;
        let sender = self.entity(link.entity)?;
        let c = sender.connections.get(link.connection)?;
        let param = if c.param.is_empty() { String::new() } else { format!(" ({})", c.param) };
        let kind = match e.kind {
            "unresolved" => MarkKind::Missing,
            _ if is_sound(&c.input) => MarkKind::Sound,
            _ => MarkKind::Output,
        };
        let label = format!("{} > {}.{}{param}", c.output, c.target, c.input);
        Some(Mark { at: e.time, kind, from: link.entity, to: e.entity, label, link: Some(link) })
    }
}

/// Whether a projected light is on in a frame.
pub(super) fn light_on(e: &Entity, f: &SceneFrame) -> bool {
    let there = f.poses.iter().find(|p| p.entity == e.id).is_none_or(|p| p.visible);
    there && f.lights.iter().find(|l| l.id == e.id).and_then(|l| l.on).unwrap_or_else(|| flag(e, 1))
}

fn light_lane(logic: &Logic<'_>, e: &Entity, frames: &[SceneFrame], end: f64, carried: bool) -> Option<Lane> {
    let list = intervals(frames.iter().map(|f| (f.time, light_on(e, f))), end);
    // A light that is the same all the time says nothing, unless somebody carries it.
    let always = list.len() == 1 && list[0].0 <= SAME && list[0].1 >= end - SAME;
    if list.is_empty() || (always && !carried) {
        return None;
    }
    let bars = list.into_iter().map(|(from, to)| {
        let end = if to >= end - SAME { End::Start } else { End::Other };
        let mut bar =
            Bar { from, to, kind: BarKind::LightOn, entity: e.id, label: String::new(), sequence: None, end };
        let off = |ev: &ReplayEvent| {
            ev.kind == "input"
                && ev.entity == Some(e.id)
                && (ev.time - to).abs() < 0.11
                && matches!(ev.name.to_ascii_lowercase().as_str(), "turnoff" | "kill")
        };
        if end == End::Other
            && let Some(i) = logic.events.iter().rposition(off)
        {
            bar.end = logic.decides(i);
        }
        bar
    });
    let bars = bars.collect();
    Some(Lane { kind: LaneKind::Light, entity: Some(e.id), name: label(e), bars, marks: Vec::new(), seen: Vec::new(), other: false })
}

/// The lanes of a run. `run` must have frames.
pub fn build(state: &AppState, options: &SceneRunOptions, run: SceneRun) -> Timeline {
    let logic = Logic { state, events: &run.events };
    let end = run.samples.last().map_or(0.0, |s| s.time);
    let every = options.every;
    let mut lanes = Vec::new();
    let mut ids: Vec<Id> = Vec::new();
    let mut beams: BTreeMap<(Id, Id), Vec<BeamPoint>> = BTreeMap::new();
    let mut guessed: Vec<Id> = Vec::new();
    for s in &run.samples {
        for a in &s.actors {
            if !ids.contains(&a.id) {
                ids.push(a.id);
            }
            if let (Some((light, on)), Some((speed, off))) = (a.light_id, a.light) {
                beams.entry((light, a.id)).or_default().push(BeamPoint { at: s.time, on, speed, off });
            }
            if let Some(script) = a.script_id.filter(|s| a.guess && !guessed.contains(s)) {
                guessed.push(script);
            }
        }
    }
    // An actor that nothing moves all the time only fills the panel.
    ids.retain(|id| {
        let acts = |a: &ActorSample| a.id == *id && (a.doing != "ai" || a.seen);
        run.samples.iter().any(|s| s.actors.iter().any(acts))
    });
    ids.sort_by_key(|id| (logic.name(*id).to_ascii_lowercase(), *id));
    lanes.extend(ids.iter().map(|id| logic.actor_lane(*id, &run.samples, every, end)));

    let entities = state.doc.scene().entities();
    let mut lights: Vec<&Entity> = entities
        .values()
        .map(|n| &n.entity)
        .filter(|e| e.classname.eq_ignore_ascii_case("env_projectedtexture"))
        .collect();
    lights.sort_by_key(|e| (label(e).to_ascii_lowercase(), e.id));
    for e in lights {
        let carried = beams.keys().any(|k| k.0 == e.id);
        lanes.extend(light_lane(&logic, e, &run.frames, end, carried));
    }

    let part = logic.set_off(options, &ids);
    let mut doors: BTreeMap<Id, Vec<(f64, DoorPhase)>> = BTreeMap::new();
    for (at, id, phase) in &run.doors {
        doors.entry(*id).or_default().push((*at, *phase));
    }
    let mut doors: Vec<Lane> = doors
        .iter()
        // Open or moving from the start, it is what the earlier starts did, or the map.
        .map(|(id, list)| logic.door_lane(*id, list, end, !part.contains(id) && list[0].0 > SAME))
        .collect();
    doors.sort_by_key(|l| (l.other, l.name.to_ascii_lowercase(), l.entity));
    lanes.extend(doors);

    let mut sounds = Vec::new();
    let mut alarms = Vec::new();
    let mut by_sender: HashMap<Id, Vec<Mark>> = HashMap::new();
    let mut order: Vec<Id> = Vec::new();
    let mut told = HashSet::new();
    let mut notes = Vec::new();
    for e in &run.events {
        match e.kind {
            "note" => notes.push((e.time, e.name.clone())),
            "output" if e.name.eq_ignore_ascii_case("OnConditionsSatisfied") || e.name == "OnFoundPlayer" => {
                if let Some(from) = e.entity {
                    let label = format!("{}.{}", logic.name(from), e.name);
                    alarms.push(Mark { at: e.time, kind: MarkKind::Alarm, from, to: None, label, link: None });
                }
            }
            "input" | "unresolved" | "unsupported" => {
                let Some(mark) = logic.mark(e) else { continue };
                // One output to several entities of a name is one mark.
                let Some(link) = mark.link else { continue };
                if !told.insert((link.entity, link.connection, link.fired_at.to_bits())) {
                    continue;
                }
                if mark.kind == MarkKind::Sound {
                    sounds.push(mark.clone());
                }
                if !by_sender.contains_key(&mark.from) {
                    order.push(mark.from);
                }
                by_sender.entry(mark.from).or_default().push(mark);
            }
            _ => {}
        }
    }
    let plain = |kind, entity, name, marks, other| Lane { kind, entity, name, bars: Vec::new(), marks, seen: Vec::new(), other };
    let (own, rest): (Vec<Mark>, Vec<Mark>) = sounds.into_iter().partition(|m| part.contains(&m.from));
    if !own.is_empty() {
        lanes.push(plain(LaneKind::Sound, None, String::new(), own, false));
    }
    if !alarms.is_empty() {
        lanes.push(plain(LaneKind::Conditions, None, String::new(), alarms, false));
    }
    if !rest.is_empty() {
        lanes.push(plain(LaneKind::Sound, None, String::new(), rest, true));
    }
    order.sort_by_key(|id| !part.contains(id));
    for id in order.into_iter().take(LOGIC_LANES) {
        let marks = by_sender.remove(&id).unwrap_or_default();
        lanes.push(plain(LaneKind::Logic, Some(id), logic.name(id), marks, !part.contains(&id)));
    }
    let came = run.events.iter().filter(|e| matches!(e.kind, "input" | "unresolved" | "unsupported"));
    let happened =
        came.map(|e| Happened { at: e.time, entity: e.entity, input: e.name.clone(), link: e.link }).collect();
    let mut out = Timeline {
        lanes,
        seconds: end,
        frames: run.frames,
        beams,
        notes,
        guessed,
        graph: run.graph,
        limited: run.limited,
        warnings: Vec::new(),
        others: 0,
        options: options.clone(),
        happened,
        part,
        passages: run.passages,
        lead: run.lead,
    };
    out.others = out.lanes.iter().filter(|l| l.other).count();
    out.warnings = super::checks::check(state, &run.around, &out);
    out
}

impl Timeline {
    /// The moment `at`, between two frames where that makes sense.
    pub fn frame_at(&self, at: f64) -> Option<SceneFrame> {
        let i = self.frames.partition_point(|f| f.time <= at + SAME).saturating_sub(1);
        let a = self.frames.get(i)?;
        let mut out = a.clone();
        out.time = at;
        let Some(b) = self.frames.get(i + 1).filter(|b| b.time > a.time) else { return Some(out) };
        let share = ((at - a.time) / (b.time - a.time)).clamp(0.0, 1.0);
        for m in &mut out.moved {
            let Some(n) = b.moved.iter().find(|n| n.entity == m.entity) else { continue };
            let middle = |m: &hp_app::runtime::SceneMove| m.matrix.transform_point3(m.center);
            let (from, to) = (middle(m), middle(n));
            if from.distance(to) < 96.0 {
                let turn = |m: &glam::DMat4| glam::DQuat::from_mat3(&glam::DMat3::from_mat4(*m)).normalize();
                let turned = turn(&m.matrix).slerp(turn(&n.matrix), share);
                m.matrix = glam::DMat4::from_rotation_translation(turned, from.lerp(to, share))
                    * glam::DMat4::from_translation(-m.center);
            }
        }
        out.player = a.player.lerp(b.player, share);
        for (k, p) in out.poses.iter_mut().enumerate() {
            let next = b.poses.get(k).filter(|n| n.entity == p.entity);
            let next = next.or_else(|| b.poses.iter().find(|n| n.entity == p.entity));
            let Some(n) = next.filter(|n| n.visible && p.visible) else { continue };
            // A jump is a jump.
            if n.origin.distance(p.origin) < 96.0 {
                p.origin = p.origin.lerp(n.origin, share);
                let turn = |a: f64, b: f64| normalized(a + normalized(b - a) * share);
                p.angles = DVec3::new(
                    turn(p.angles.x, n.angles.x),
                    turn(p.angles.y, n.angles.y),
                    turn(p.angles.z, n.angles.z),
                );
            }
            if n.sequence == p.sequence {
                let ahead = if n.cycle < p.cycle { n.cycle + 1.0 } else { n.cycle };
                // From the end of one round to the start of the next, not back through a new one.
                if ahead - p.cycle < 0.6 {
                    p.cycle = (p.cycle + (ahead - p.cycle) * share as f32).fract();
                }
            }
        }
        if share > 0.5 {
            out.report = Arc::clone(&b.report);
        }
        Some(out)
    }
}

/// An edit of a time in the map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TimeEdit {
    Delay { entity: Id, connection: usize, seconds: f64 },
    Interval { entity: Id, seconds: f64 },
}

/// The edit that moves what `end` decides by `shift` seconds.
pub fn edit_end(end: &End, shift: f64) -> Option<TimeEdit> {
    let moved = |seconds: f64, least: f64| ((seconds + shift).max(least) * 100.0).round() / 100.0;
    match end {
        End::Delay(l) => {
            Some(TimeEdit::Delay { entity: l.entity, connection: l.connection, seconds: moved(l.delay, 0.0) })
        }
        End::Timer { entity, interval } => {
            Some(TimeEdit::Interval { entity: *entity, seconds: moved(*interval, 0.05) })
        }
        _ => None,
    }
}

/// Writes the edit as one undo step. False when nothing changed.
pub fn apply(doc: &mut hp_editor::Document, edit: TimeEdit) -> hp_editor::EditResult<bool> {
    match edit {
        TimeEdit::Delay { entity, connection, seconds } => doc.transaction("Change output delay", |doc| {
            doc.edit_entity(entity, |e| {
                if let Some(c) = e.connections.get_mut(connection) {
                    c.delay = seconds as f32;
                }
            })
        }),
        TimeEdit::Interval { entity, seconds } => doc.transaction("Change timer interval", |doc| {
            doc.set_entity_key(&[entity], "RefireTime", &format!("{seconds}")).map(|n| n > 0)
        }),
    }
}

#[cfg(test)]
#[path = "timeline_tests.rs"]
pub(super) mod tests;
