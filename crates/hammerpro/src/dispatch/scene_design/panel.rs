//! The Scene timeline: simulates a scripted scene beside the editor, shows it as lanes and in the views, and moves the
//! times that one value of the map decides.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crossbeam_channel::{Receiver, TryRecvError};
use egui::{Align2, Color32, CursorIcon, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use glam::DVec3;
use hp_app::data_colors as dc;
use hp_app::runtime::WalkPoint;
use hp_app::{AppState, Severity, t, tf};
use hp_cine::timeline::TimelineView;
use hp_editor::ObjRef;
use hp_ui_viewports::io::checks::{WarnKind, Warning};
use hp_ui_viewports::io::gamelog::{Comparison, GameLog, Row, RowKind, compare};
use hp_ui_viewports::io::job::{Preparation, SceneJob};
use hp_ui_viewports::io::run::{FireInput, LONGEST, PlayerPoint, SceneRunOptions};
use hp_ui_viewports::io::surroundings::GraphState;
use hp_ui_viewports::io::timeline::{
    self, Bar, BarKind, End, Lane, LaneKind, Mark, MarkKind, TimeEdit, Timeline, edit_end,
};
use hp_vmf::{Entity, Id};

use crate::dispatch::time_axis::{Axis, diamond};

const NAMES: f32 = 170.0;
const ROW: f32 = 20.0;
/// Points at the end of a bar that take hold of it.
const GRIP: f32 = 7.0;
/// Seconds without an edit before the scene is simulated again.
const REST: f64 = 0.7;
/// Where nobody sees the player.
const NOWHERE: DVec3 = DVec3::new(0.0, 0.0, -60_000.0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Who {
    #[default]
    Nobody,
    Test,
    Walk,
}

impl Who {
    pub const ALL: [Who; 3] = [Who::Nobody, Who::Test, Who::Walk];

    pub fn id(self) -> &'static str {
        match self {
            Who::Nobody => "nobody",
            Who::Test => "test_player",
            Who::Walk => "recorded_walk",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Who::Nobody => t!("scene_tl.nobody"),
            Who::Test => t!("scene_tl.test_player"),
            Who::Walk => t!("scene_tl.walk"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Drag {
    end: End,
    /// Seconds between the pointer and what it holds.
    grip: f64,
    /// The time before and now.
    from: f64,
    at: f64,
}

/// The log of a played scene beside the simulated one.
pub(crate) struct Game {
    pub path: PathBuf,
    pub log: Rc<GameLog>,
    /// Which start in the log.
    pub start: usize,
    pub result: Rc<Comparison>,
}

enum Reading {
    Pick(Receiver<Option<PathBuf>>),
    File(PathBuf, Receiver<Result<GameLog, String>>),
}

pub(crate) struct Panel {
    pub target: String,
    pub input: String,
    pub who: Who,
    pub seconds: f64,
    pub auto: bool,
    pub shown: bool,
    pub view: TimelineView,
    pub playhead: f64,
    /// Since when it plays, and from where.
    playing: Option<(f64, f64)>,
    prep: Option<Preparation>,
    job: Option<SceneJob>,
    /// The map the timeline belongs to.
    revision: u64,
    pub timeline: Option<Rc<Timeline>>,
    pub error: Option<String>,
    drag: Option<Drag>,
    /// The map changed: seen at this revision, since this moment.
    changed: Option<(u64, f64)>,
    filter: String,
    fit: bool,
    pub list: bool,
    /// Also the logic that has nothing to do with the scene.
    pub all: bool,
    pub game: Option<Game>,
    reading: Option<Reading>,
    game_error: Option<String>,
    pub game_list: bool,
    /// Earlier starts, as target and input: what happened in the map before the scene.
    pub before: Vec<(String, String)>,
    /// The same of the maps that were open in this session.
    kept: HashMap<PathBuf, Vec<(String, String)>>,
    /// Earlier starts that would open doors in the way, as label, target and input.
    pub suggested: Vec<(String, String, String)>,
}

impl Default for Panel {
    fn default() -> Self {
        Panel {
            target: String::new(),
            input: String::new(),
            who: Who::Nobody,
            seconds: 40.0,
            auto: true,
            shown: true,
            view: TimelineView::default(),
            playhead: 0.0,
            playing: None,
            prep: None,
            job: None,
            revision: 0,
            timeline: None,
            error: None,
            drag: None,
            changed: None,
            filter: String::new(),
            fit: false,
            list: true,
            all: false,
            game: None,
            reading: None,
            game_error: None,
            game_list: true,
            before: Vec::new(),
            kept: HashMap::new(),
            suggested: Vec::new(),
        }
    }
}

thread_local! {
    static PANEL: RefCell<Panel> = RefCell::new(Panel::default());
}

pub(crate) fn with<R>(f: impl FnOnce(&mut Panel) -> R) -> R {
    PANEL.with(|p| f(&mut p.borrow_mut()))
}

/// Shows (true), hides (false) or toggles (None) the panel.
pub(crate) fn open(state: &mut AppState, on: Option<bool>) {
    let d = &mut state.runtime.scene_design;
    d.timeline_open = on.unwrap_or(!d.timeline_open);
    let opened = d.timeline_open;
    let test = d.player.is_some();
    with(|p| {
        if !opened {
            p.playing = None;
            p.prep = None;
            p.job = None;
            p.reading = None;
        } else if p.target.is_empty()
            && p.timeline.is_none()
            && let Some((target, input)) = guess_start(state)
        {
            p.target = target;
            p.input = input;
            if test {
                p.who = Who::Test;
            }
        }
    });
}

/// Another map: nothing of the old one stays.
pub(crate) fn forget(state: &mut AppState) {
    let before = |p: &Panel| state.doc.path().and_then(|path| p.kept.get(path)).cloned().unwrap_or_default();
    with(|p| {
        let kept = std::mem::take(&mut p.kept);
        *p = Panel { shown: p.shown, auto: p.auto, seconds: p.seconds, kept, ..Default::default() };
        p.before = before(p);
    });
    let d = &mut state.runtime.scene_design;
    d.frame = None;
    d.walk.clear();
    d.player = None;
    d.tuned.clear();
    if d.timeline_open {
        d.timeline_open = false;
        open(state, Some(true));
    }
}

fn name(e: &Entity) -> &str {
    e.get("targetname").map(str::trim).unwrap_or_default()
}

/// The input that starts a scene at an entity. A trigger has none, so its output is fired, as if the player walked in.
fn start_of(e: &Entity) -> Option<(String, String)> {
    let class = e.classname.to_ascii_lowercase();
    let number = || format!("#{}", e.id);
    let named = |input: &str| (!name(e).is_empty()).then(|| (name(e).to_owned(), input.to_owned()));
    match class.as_str() {
        "logic_relay" | "point_template" | "env_entity_maker" | "scripted_sequence" => {
            named(hp_ui_viewports::scene_start::start_input(&class))
        }
        "func_button" | "func_rot_button" => Some((number(), "OnPressed".into())),
        "ai_script_conditions" => Some((number(), "OnConditionsSatisfied".into())),
        "logic_timer" => Some((number(), "OnTimer".into())),
        "func_breakable" | "func_breakable_surf" => named("Break").or_else(|| Some((number(), "OnBreak".into()))),
        c if c.starts_with("trigger_") => {
            let first = e.connections.first().map_or("OnTrigger", |c| c.output.as_str());
            Some((number(), first.to_owned()))
        }
        _ => None,
    }
}

/// "name.Input", "#12.OnOutput", or a name alone with its usual input.
pub(crate) fn earlier_start(state: &AppState, text: &str) -> Option<(String, String)> {
    let text = text.trim();
    let entities = || state.doc.scene().entities().values().map(|n| &n.entity);
    let named = |target: &str| match target.strip_prefix('#') {
        Some(id) => id.parse::<Id>().is_ok_and(|id| state.doc.scene().entity(id).is_some()),
        None => entities().any(|e| name(e).eq_ignore_ascii_case(target)),
    };
    if let Some((target, input)) = text.rsplit_once('.').filter(|(t, i)| named(t) && !i.is_empty()) {
        return Some((target.to_owned(), input.to_owned()));
    }
    let known = |e: &&Entity| text.strip_prefix('#').map_or(name(e).eq_ignore_ascii_case(text), |id| id == e.id.to_string());
    entities().filter(known).find_map(start_of)
}

/// Every place a scene can start at: a label, the target and the input.
fn starts(state: &AppState) -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = Vec::new();
    for n in state.doc.scene().entities().values() {
        let e = &n.entity;
        let Some((target, input)) = start_of(e).filter(|_| !e.connections.is_empty() || !name(e).is_empty()) else {
            continue;
        };
        let shown = if name(e).is_empty() { format!("{} #{}", e.classname, e.id) } else { name(e).to_owned() };
        out.push((format!("{shown}   {}", e.classname), target, input));
    }
    out.sort();
    out.dedup();
    out
}

/// The selected entity, else the relay that spawns or directs most NPCs.
fn guess_start(state: &AppState) -> Option<(String, String)> {
    let scene = state.doc.scene();
    let selected = state.doc.selected_entity_ids();
    if let Some(s) = selected.iter().filter_map(|id| scene.entity(*id)).find_map(|n| start_of(&n.entity)) {
        return Some(s);
    }
    let directs = |input: &str| matches!(input.to_ascii_lowercase().as_str(), "forcespawn" | "beginsequence");
    let relays = scene.entities().values().map(|n| &n.entity).filter(|e| e.classname.eq_ignore_ascii_case("logic_relay"));
    let score = |e: &Entity| {
        let own = e.connections.iter().filter(|c| directs(&c.input)).count();
        // One relay further: the usual "start" that triggers the parts.
        let next = |target: &str| {
            let relay = |n: &&hp_vmf::Entity| {
                n.classname.eq_ignore_ascii_case("logic_relay") && name(n).eq_ignore_ascii_case(target) && n.id != e.id
            };
            let relay = scene.entities().values().map(|n| &n.entity).find(relay);
            relay.map_or(0, |r| r.connections.iter().filter(|c| directs(&c.input)).count())
        };
        let triggers = e.connections.iter().filter(|c| c.input.eq_ignore_ascii_case("trigger"));
        own + triggers.map(|c| next(c.target.trim())).sum::<usize>()
    };
    let best = relays.map(|e| (score(e), std::cmp::Reverse(e.id), e)).filter(|b| b.0 > 0).max_by_key(|b| (b.0, b.1))?;
    start_of(best.2)
}

impl Panel {
    pub fn busy(&self) -> bool {
        self.prep.is_some() || self.job.is_some()
    }

    fn options(&self, state: &AppState) -> SceneRunOptions {
        let d = &state.runtime.scene_design;
        let stay = |p: hp_app::runtime::TestPlayer| {
            vec![PlayerPoint { at: 0.0, feet: p.feet, yaw: Some(p.yaw), crouch: p.crouched }]
        };
        let nobody = || vec![PlayerPoint { feet: NOWHERE, yaw: Some(0.0), ..Default::default() }];
        let player = match self.who {
            Who::Test => d.player.map_or_else(nobody, stay),
            Who::Walk if !d.walk.is_empty() => walk_points(&d.walk),
            _ => nobody(),
        };
        let fire = FireInput { target: self.target.trim().into(), input: self.input.trim().into(), ..Default::default() };
        let known = !fire.target.is_empty() && !fire.input.is_empty();
        let earlier = |(target, input): &(String, String)| FireInput {
            target: target.clone(),
            input: input.clone(),
            ..Default::default()
        };
        SceneRunOptions {
            before: self.before.iter().map(earlier).collect(),
            fire: known.then_some(fire).into_iter().collect(),
            player,
            seconds: self.seconds.clamp(1.0, LONGEST),
            every: 0.1,
            startup: "OnNewGame",
            watch: Vec::new(),
            frames: true,
        }
    }

    pub fn simulate(&mut self, state: &AppState) {
        let options = self.options(state);
        self.job = None;
        self.error = None;
        self.revision = state.doc.revision();
        self.changed = None;
        self.prep = Some(Preparation::new(state, options));
    }

    /// Waits for the simulation. For the MCP tool.
    pub fn simulate_now(&mut self, state: &mut AppState) -> Result<Rc<Timeline>, String> {
        let options = self.options(state);
        self.prep = None;
        self.job = None;
        self.changed = None;
        self.revision = state.doc.revision();
        let result = hp_ui_viewports::io::job::simulate_now(state, &options);
        self.take(state, result);
        match (&self.timeline, &self.error) {
            (_, Some(e)) => Err(e.clone()),
            (Some(t), None) => Ok(Rc::clone(t)),
            (None, None) => Err("no result".into()),
        }
    }

    fn take(&mut self, state: &AppState, result: Result<Timeline, String>) {
        match result {
            Ok(t) => {
                let first = self.timeline.as_ref().is_none_or(|o| o.seconds != t.seconds);
                self.playhead = self.playhead.min(t.seconds);
                self.timeline = Some(Rc::new(t));
                self.error = None;
                self.fit |= first;
                self.suggest(state);
                self.compare(state);
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn suggest(&mut self, state: &AppState) {
        let Some(t) = &self.timeline else { return };
        let ids = hp_ui_viewports::io::doors::earlier_starts(state, t, |e| start_of(e).is_some());
        let start = |id: Id| {
            let (target, input) = start_of(&state.doc.scene().entity(id)?.entity)?;
            Some((entity_name(state, id), target, input))
        };
        self.suggested = ids.into_iter().filter_map(start).collect();
    }

    /// Another list of earlier starts: kept for this map, and played.
    pub fn set_before(&mut self, state: &AppState, before: Vec<(String, String)>) {
        self.before = before;
        if let Some(path) = state.doc.path() {
            self.kept.insert(path.to_path_buf(), self.before.clone());
        }
    }

    /// Puts the log beside the timeline.
    pub fn compare(&mut self, state: &AppState) {
        if let (Some(g), Some(t)) = (&mut self.game, &self.timeline) {
            g.result = Rc::new(compare(state, t, &g.log, g.start));
            g.start = g.result.start;
        }
    }

    pub fn set_game(&mut self, state: &AppState, path: &Path, log: GameLog, start: usize) {
        self.game = Some(Game { path: path.to_owned(), log: Rc::new(log), start, result: Rc::default() });
        self.game_error = None;
        self.game_list = true;
        self.compare(state);
    }

    /// Goes on with choosing and reading a log. Both have their own threads.
    fn read_game(&mut self, state: &AppState, ctx: &egui::Context) {
        let Some(reading) = self.reading.take() else { return };
        self.reading = match reading {
            Reading::Pick(rx) => match rx.try_recv() {
                Ok(Some(path)) => {
                    let (tx, rx) = crossbeam_channel::bounded(1);
                    let file = path.clone();
                    let run = move || {
                        let _ = tx.send(GameLog::read(&file));
                    };
                    match std::thread::Builder::new().name("hp-game-log".into()).spawn(run) {
                        Ok(_) => Some(Reading::File(path, rx)),
                        Err(e) => {
                            self.game_error = Some(e.to_string());
                            None
                        }
                    }
                }
                Err(TryRecvError::Empty) => Some(Reading::Pick(rx)),
                _ => None,
            },
            Reading::File(path, rx) => match rx.try_recv() {
                Ok(Ok(log)) => {
                    self.set_game(state, &path, log, usize::MAX);
                    None
                }
                Ok(Err(e)) => {
                    self.game_error = Some(e);
                    None
                }
                Err(TryRecvError::Empty) => Some(Reading::File(path, rx)),
                Err(TryRecvError::Disconnected) => None,
            },
        };
        if self.reading.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// Goes on with what runs beside the panel.
    pub fn tick(&mut self, state: &mut AppState, ctx: &egui::Context) {
        if let Some(prep) = &mut self.prep {
            if prep.poll(state) {
                let ctx = ctx.clone();
                self.job = self.prep.take().map(|p| p.start(state, move || ctx.request_repaint()));
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(30));
            }
        }
        if let Some(result) = self.job.as_mut().and_then(SceneJob::poll) {
            self.job = None;
            self.take(state, result);
        }
        self.read_game(state, ctx);
        if self.job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
        let now = state.frame.time;
        let revision = state.doc.revision();
        if self.auto && self.timeline.is_some() && revision != self.revision && self.drag.is_none() && !state.doc.in_transaction() {
            match self.changed {
                Some((seen, since)) if seen == revision => {
                    if now - since >= REST {
                        self.simulate(state);
                    }
                }
                _ => self.changed = Some((revision, now)),
            }
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(REST));
        }
        if let (Some((started, from)), Some(t)) = (self.playing, &self.timeline) {
            self.playhead = from + (now - started);
            if self.playhead >= t.seconds {
                self.playhead = t.seconds;
                self.playing = None;
            }
            ctx.request_repaint();
        }
    }

    pub fn play(&mut self, now: f64, on: bool) {
        let end = self.timeline.as_ref().map_or(0.0, |t| t.seconds);
        let from = if self.playhead >= end - 0.05 { 0.0 } else { self.playhead };
        self.playing = (on && end > 0.0).then_some((now, from));
    }

    pub fn is_playing(&self) -> bool {
        self.playing.is_some()
    }

    pub fn seek(&mut self, now: f64, at: f64) {
        self.playhead = at.clamp(0.0, self.timeline.as_ref().map_or(0.0, |t| t.seconds));
        if self.playing.is_some() {
            self.playing = Some((now, self.playhead));
        }
    }

    pub fn is_old(&self, state: &AppState) -> bool {
        self.timeline.is_some() && self.revision != state.doc.revision()
    }

    /// The moment the views show.
    fn frame(&self) -> Option<hp_app::runtime::SceneFrame> {
        let t = self.timeline.as_ref().filter(|_| self.shown)?;
        let mut frame = t.frame_at(self.playhead)?;
        if t.options.player.iter().all(|p| p.feet == NOWHERE) {
            // Nobody is there to be seen or not.
            let report = std::sync::Arc::make_mut(&mut frame.report);
            report.rings.clear();
            for npc in &mut report.npcs {
                npc.sight.clear();
                npc.distance = 0.0;
                npc.blocked = None;
            }
        }
        Some(frame)
    }
}

/// The recorded walk with as few points as a straight line needs.
fn walk_points(walk: &[WalkPoint]) -> Vec<PlayerPoint> {
    let point = |w: &WalkPoint| PlayerPoint { at: w.at, feet: w.feet, yaw: Some(w.yaw), crouch: w.crouched };
    let mut out: Vec<PlayerPoint> = Vec::new();
    for (i, w) in walk.iter().enumerate() {
        let same = |a: &PlayerPoint| a.feet == w.feet && a.yaw == Some(w.yaw) && a.crouch == w.crouched;
        let ends = walk.get(i + 1).is_none_or(|n| n.feet != w.feet || n.yaw != w.yaw || n.crouched != w.crouched);
        if ends || !out.last().is_some_and(same) {
            out.push(point(w));
        }
    }
    out
}

/// Every frame, open or not.
pub(crate) fn tick(state: &mut AppState, ctx: &egui::Context) {
    let open = state.runtime.scene_design.timeline_open;
    let frame = with(|p| {
        if !open {
            return None;
        }
        p.tick(state, ctx);
        p.frame()
    });
    state.runtime.scene_design.frame = frame;
}

fn kind_color(kind: BarKind) -> Color32 {
    match kind {
        BarKind::Walk => dc::SCENE_WALK,
        BarKind::Run => dc::SCENE_RUN,
        BarKind::Turn => dc::SCENE_TURN,
        BarKind::Play => dc::SCENE_PLAY,
        BarKind::Wait | BarKind::PostIdle => dc::SCENE_WAIT,
        BarKind::Free => Color32::from_gray(58),
        BarKind::Attack => dc::SCENE_ALARM,
        BarKind::Dead => Color32::from_gray(30),
        BarKind::LightOn => dc::SCENE_LIGHT,
        BarKind::Closed => Color32::from_gray(74),
        BarKind::Open => dc::SCENE_DOOR,
        BarKind::Opening | BarKind::Closing => dc::SCENE_DOOR_MOVES,
    }
}

fn mark_color(kind: MarkKind) -> Color32 {
    match kind {
        MarkKind::Output => dc::CINE_ROTATION,
        MarkKind::Sound => dc::CINE_FOV,
        MarkKind::Missing | MarkKind::Alarm => dc::SCENE_ALARM,
    }
}

fn kind_text(kind: BarKind) -> &'static str {
    match kind {
        BarKind::Walk => t!("scene_tl.walks"),
        BarKind::Run => t!("scene_tl.runs"),
        BarKind::Turn => t!("scene_tl.turns"),
        BarKind::Wait => t!("scene_tl.waits"),
        BarKind::Play => t!("scene_tl.plays"),
        BarKind::PostIdle => t!("scene_tl.idles"),
        BarKind::Free => t!("scene_tl.free"),
        BarKind::Attack => t!("scene_tl.attacks"),
        BarKind::Dead => t!("scene_tl.dead"),
        BarKind::LightOn => t!("scene_tl.light_on"),
        BarKind::Closed => t!("scene_tl.door_closed"),
        BarKind::Opening => t!("scene_tl.door_opening"),
        BarKind::Open => t!("scene_tl.door_open"),
        BarKind::Closing => t!("scene_tl.door_closing"),
    }
}

fn entity_name(state: &AppState, id: Id) -> String {
    let e = state.doc.scene().entity(id).map(|n| &n.entity);
    e.map_or_else(|| format!("#{id}"), |e| if name(e).is_empty() { format!("{} #{id}", e.classname) } else { name(e).to_owned() })
}

/// Why a bar ends when it ends, and what to do about it.
pub(crate) fn end_text(state: &AppState, end: &End) -> String {
    match end {
        End::Delay(l) => {
            let c = state.doc.scene().entity(l.entity).and_then(|n| n.entity.connections.get(l.connection).cloned());
            let what = c.map(|c| format!("{} > {}.{}", c.output, c.target, c.input)).unwrap_or_default();
            tf!("scene_tl.end_delay", entity_name(state, l.entity), what)
        }
        End::Timer { entity, .. } => tf!("scene_tl.end_timer", entity_name(state, *entity)),
        End::Walk => t!("scene_tl.end_walk").to_owned(),
        End::Turn => t!("scene_tl.end_turn").to_owned(),
        End::Door => t!("scene_tl.end_door").to_owned(),
        End::Reset(id) => tf!("scene_tl.end_reset", entity_name(state, *id)),
        End::Animation => t!("scene_tl.end_animation").to_owned(),
        End::Script(id) => tf!("scene_tl.end_script", entity_name(state, *id)),
        End::Train(id) => tf!("scene_tl.end_train", entity_name(state, *id)),
        End::Conditions(id) => tf!("scene_tl.end_conditions", entity_name(state, *id)),
        End::Player => t!("scene_tl.end_player").to_owned(),
        End::Start => t!("scene_tl.end_start").to_owned(),
        End::Other => t!("scene_tl.end_other").to_owned(),
    }
}

fn select(state: &mut AppState, id: Id) {
    if state.doc.scene().entity(id).is_some() {
        state.doc.set_selection(&[ObjRef::Entity(id)]);
    }
}

/// The value of a drag as it would be written.
fn drag_text(state: &AppState, d: &Drag) -> String {
    let before = match d.end {
        End::Delay(l) => {
            let e = state.doc.scene().entity(l.entity);
            e.and_then(|n| n.entity.connections.get(l.connection)).map_or(0.0, |c| f64::from(c.delay))
        }
        End::Timer { entity, .. } => {
            let e = state.doc.scene().entity(entity);
            e.and_then(|n| n.entity.get("RefireTime")?.trim().parse().ok()).unwrap_or(0.0)
        }
        _ => 0.0,
    };
    match edit_end(&d.end, d.at - d.from) {
        Some(TimeEdit::Delay { seconds, .. }) => tf!("scene_tl.new_delay", format!("{before:.2}"), format!("{seconds:.2}")),
        Some(TimeEdit::Interval { seconds, .. }) => {
            tf!("scene_tl.new_interval", format!("{before:.2}"), format!("{seconds:.2}"))
        }
        None => String::new(),
    }
}

/// The panel. The state of the panel is taken out while it draws, as the views and the tools do not need it then.
pub(crate) fn ui(ui: &mut egui::Ui, state: &mut AppState) {
    let mut p = with(std::mem::take);
    header(ui, state, &mut p);
    if let Some(e) = &p.error {
        ui.colored_label(ui.visuals().error_fg_color, tf!("scene_tl.failed", e));
    }
    if let Some(e) = &p.game_error {
        ui.colored_label(ui.visuals().error_fg_color, tf!("scene_tl.game_failed", e));
    }
    match p.timeline.clone() {
        Some(t) => {
            if p.game_list && p.game.is_some() {
                egui::Panel::right("scene_tl_game").resizable(true).default_size(340.0).min_size(180.0).show(ui, |ui| {
                    game_ui(ui, state, &mut p);
                });
            }
            if p.list && t.warnings.iter().any(|w| p.all || !w.other) {
                egui::Panel::right("scene_tl_warnings").resizable(true).default_size(330.0).min_size(160.0).show(ui, |ui| {
                    warnings(ui, state, &mut p, &t);
                });
            }
            lanes(ui, state, &mut p, &t);
        }
        None => {
            ui.add_space(8.0);
            ui.weak(t!("scene_tl.intro"));
        }
    }
    with(|kept| *kept = p);
}

fn header(ui: &mut egui::Ui, state: &mut AppState, p: &mut Panel) {
    let now = state.frame.time;
    ui.horizontal_wrapped(|ui| {
        ui.strong(t!("action.scene_timeline"));
        ui.label(t!("scene_tl.start"));
        let shown = if p.target.trim().is_empty() {
            t!("scene_tl.map_start").to_owned()
        } else {
            match p.target.strip_prefix('#').and_then(|id| id.parse().ok()) {
                Some(id) => entity_name(state, id),
                None => p.target.clone(),
            }
        };
        hp_app::widgets::dropdown(ui, "scene_tl_start", &shown, false, |ui| {
            ui.set_min_width(340.0);
            hp_app::widgets::search_box(ui, &mut p.filter, t!("scene_tl.filter"));
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                if ui.button(t!("scene_tl.map_start")).clicked() {
                    p.target.clear();
                    p.input.clear();
                    ui.close();
                }
                let words = p.filter.to_ascii_lowercase();
                let fits = |s: &str| words.split_whitespace().all(|w| s.to_ascii_lowercase().contains(w));
                for (label, target, input) in starts(state).into_iter().filter(|s| fits(&s.0)).take(200) {
                    if ui.button(format!("{label}   {input}")).clicked() {
                        p.target = target;
                        p.input = input;
                        ui.close();
                    }
                }
            });
        })
        .on_hover_text(t!("scene_tl.start_tip"));
        if !p.target.trim().is_empty() {
            ui.add(egui::TextEdit::singleline(&mut p.input).desired_width(110.0)).on_hover_text(t!("scene_tl.input_tip"));
        }
        before_ui(ui, state, p);
        let selected = state.doc.selected_entity_ids();
        let from = selected.iter().filter_map(|id| state.doc.scene().entity(*id)).find_map(|n| start_of(&n.entity));
        let button = ui.add_enabled(from.is_some(), egui::Button::new(t!("scene_tl.from_selection")));
        if button.on_hover_text(t!("scene_tl.from_selection_tip")).clicked()
            && let Some((target, input)) = from
        {
            p.target = target;
            p.input = input;
        }
        hp_app::widgets::vsep(ui);
        ui.label(t!("scene_tl.player"));
        let walk = state.runtime.scene_design.walk.last().map_or(0.0, |w| w.at);
        let before = p.who;
        egui::ComboBox::from_id_salt("scene_tl_player").selected_text(p.who.label()).show_ui(ui, |ui| {
            for who in Who::ALL {
                let there = match who {
                    Who::Nobody => true,
                    Who::Test => state.runtime.scene_design.player.is_some(),
                    Who::Walk => walk > 0.0,
                };
                let label = if who == Who::Walk && there { tf!("scene_tl.walk_of", format!("{walk:.0}")) } else { who.label().to_owned() };
                ui.add_enabled_ui(there, |ui| ui.selectable_value(&mut p.who, who, label));
            }
        })
        .response
        .on_hover_text(t!("scene_tl.player_tip"));
        ui.add(egui::DragValue::new(&mut p.seconds).range(1.0..=LONGEST).speed(0.5).suffix(" s"))
            .on_hover_text(t!("scene_tl.length_tip"));
        if p.busy() {
            let progress = p.job.as_ref().map_or(0.0, SceneJob::progress);
            ui.add(hp_app::widgets::progress_bar(progress).desired_width(110.0));
            if ui.button(t!("cine.cancel")).clicked() {
                p.prep = None;
                p.job = None;
            }
        } else if hp_app::widgets::primary_button(ui, t!("scene_tl.simulate")).on_hover_text(t!("scene_tl.simulate_tip")).clicked()
            || (before != p.who && p.timeline.is_some())
        {
            p.simulate(state);
        }
        ui.checkbox(&mut p.auto, t!("scene_tl.auto")).on_hover_text(t!("scene_tl.auto_tip"));
        hp_app::widgets::vsep(ui);
        let ready = p.timeline.is_some();
        let play = if p.is_playing() { t!("cine.pause") } else { t!("cine.play") };
        if ui.add_enabled(ready, egui::Button::new(play)).clicked() {
            let on = !p.is_playing();
            p.play(now, on);
        }
        if let Some(t) = &p.timeline {
            ui.monospace(format!("{:>5.1} / {:.1} s", p.playhead, t.seconds));
        }
        ui.checkbox(&mut p.shown, t!("scene_tl.shown")).on_hover_text(t!("scene_tl.shown_tip"));
        if ui.add_enabled(ready, egui::Button::new(t!("cine.fit"))).clicked() {
            p.fit = true;
        }
        if p.timeline.as_ref().is_some_and(|t| t.others > 0) {
            let before = p.all;
            ui.checkbox(&mut p.all, t!("scene_tl.all")).on_hover_text(t!("scene_tl.all_tip"));
            p.fit |= before != p.all;
        }
        if p.is_old(state) && !p.busy() && !p.auto {
            ui.colored_label(ui.visuals().warn_fg_color, t!("scene_tl.old"));
        }
        if let Some(t) = &p.timeline {
            let text = match t.graph {
                GraphState::Current => "",
                GraphState::Old => t!("viewport.scene.old_graph"),
                GraphState::Missing => t!("scene_tl.no_graph"),
            };
            if !text.is_empty() {
                ui.colored_label(ui.visuals().warn_fg_color, "!").on_hover_text(text);
            }
        }
        if let Some(n) = p.timeline.as_ref().map(|t| t.warnings.iter().filter(|w| p.all || !w.other).count()).filter(|n| *n > 0) {
            ui.toggle_value(&mut p.list, tf!("scene_tl.warnings", n)).on_hover_text(t!("scene_tl.warnings_tip"));
        }
        if let Some(n) = p.game.as_ref().map(|g| g.result.rows.len()) {
            ui.toggle_value(&mut p.game_list, tf!("scene_tl.game", n)).on_hover_text(format!("{}\n{}", t!("scene_tl.game_tip"), t!("scene_tl.game_help")));
        } else {
            let button = ui.add_enabled(ready && p.reading.is_none(), egui::Button::new(t!("scene_tl.game_open")));
            let tip = format!("{}\n{}", t!("scene_tl.game_open_tip"), t!("scene_tl.game_help"));
            if button.on_hover_text(&tip).on_disabled_hover_text(&tip).clicked() {
                let start = state.assets.fs().and_then(|fs| fs.game_dir().map(PathBuf::from)).filter(|p| p.is_dir());
                let filter = t!("scene_tl.game_files").to_owned();
                p.game_error = None;
                p.reading = Some(Reading::Pick(crate::dispatch::lab::pick_from(start, filter, &["log", "txt"], ui.ctx())));
            }
            if matches!(p.reading, Some(Reading::File(..))) {
                ui.spinner();
            }
        }
        if ui.button("\u{2715}").on_hover_text(t!("scene_tl.close")).clicked() {
            state.runtime.scene_design.timeline_open = false;
        }
    });
}

/// The earlier starts: those that are played, those that would open doors in the way, and all others.
fn before_ui(ui: &mut egui::Ui, state: &AppState, p: &mut Panel) {
    let mut list = p.before.clone();
    let name = |target: &str| match target.strip_prefix('#').and_then(|id| id.parse().ok()) {
        Some(id) => entity_name(state, id),
        None => target.to_owned(),
    };
    let shown = match p.before.as_slice() {
        [] => t!("scene_tl.before").to_owned(),
        some => tf!("scene_tl.before_n", some.iter().map(|b| name(&b.0)).collect::<Vec<_>>().join(", ")),
    };
    hp_app::widgets::dropdown(ui, "scene_tl_before", &shown, !p.before.is_empty(), |ui| {
        ui.set_min_width(340.0);
        for (i, (target, input)) in p.before.iter().enumerate() {
            if ui.button(format!("\u{2715}   {}. {}   {input}", i + 1, name(target))).on_hover_text(t!("scene_tl.before_remove")).clicked() {
                list.remove(i);
                ui.close();
            }
        }
        let fresh = |target: &String, input: &String| !p.before.iter().any(|b| b.0 == *target && b.1 == *input);
        let mut head = true;
        for (label, target, input) in p.suggested.iter().filter(|s| fresh(&s.1, &s.2)) {
            if std::mem::take(&mut head) {
                ui.weak(t!("scene_tl.before_doors"));
            }
            if ui.button(format!("+   {label}   {input}")).clicked() {
                list.push((target.clone(), input.clone()));
                ui.close();
            }
        }
        ui.separator();
        hp_app::widgets::search_box(ui, &mut p.filter, t!("scene_tl.filter"));
        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            let words = p.filter.to_ascii_lowercase();
            let fits = |s: &str| words.split_whitespace().all(|w| s.to_ascii_lowercase().contains(w));
            let own = |target: &str| target == p.target.trim();
            for (label, target, input) in starts(state).into_iter().filter(|s| fits(&s.0) && !own(&s.1)).take(200) {
                if ui.button(format!("{label}   {input}")).clicked() {
                    list.push((target, input));
                    ui.close();
                }
            }
        });
    })
    .on_hover_text(t!("scene_tl.before_tip"));
    if list != p.before {
        p.set_before(state, list);
        if p.timeline.is_some() {
            p.simulate(state);
        }
    }
}

pub(crate) fn warning_text(w: &Warning) -> String {
    let name = |i: usize| w.names.get(i).cloned().unwrap_or_default();
    let value = format!("{:.0}", w.value.abs());
    match w.kind {
        WarnKind::Floating => tf!("scene_tl.warn_floating", name(0), value),
        WarnKind::Sunk => tf!("scene_tl.warn_sunk", name(0), value),
        WarnKind::NoRoom => tf!("scene_tl.warn_room", name(0), name(1)),
        WarnKind::NoRoute => tf!("scene_tl.warn_route", name(0)),
        WarnKind::NoSequence => tf!("scene_tl.warn_sequence", name(0), name(1), name(2)),
        WarnKind::NoActor => tf!("scene_tl.warn_actor", name(0), name(1)),
        WarnKind::NoTarget => tf!("scene_tl.warn_target", name(0), name(1)),
        WarnKind::NoInterruptions => tf!("scene_tl.warn_interrupt", name(0)),
        WarnKind::LightFast => tf!("scene_tl.warn_fast", name(0), value),
        WarnKind::LightAside => {
            let side = if w.value > 0.0 { t!("viewport.scene.left") } else { t!("viewport.scene.right") };
            tf!("scene_tl.warn_aside", name(0), value, side, name(1))
        }
        WarnKind::Shadows => tf!("scene_tl.warn_shadows", value, name(0)),
        WarnKind::ClosedDoor | WarnKind::LockedDoor => {
            let locked = w.kind == WarnKind::LockedDoor;
            let text = if locked { t!("scene_tl.warn_locked") } else { t!("scene_tl.warn_closed") };
            let text = text.replace("{0}", &name(0)).replace("{1}", &name(1));
            let why = if name(2).is_empty() { t!("scene_tl.warn_no_opener").to_owned() } else { tf!("scene_tl.warn_opener", name(2)) };
            format!("{text}. {why}")
        }
    }
}

fn warnings(ui: &mut egui::Ui, state: &mut AppState, p: &mut Panel, t: &Timeline) {
    let mut go = None;
    let all = p.all;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.set_width(ui.available_width());
        for w in t.warnings.iter().filter(|w| all || !w.other) {
            let time = w.at.map(|at| format!("{at:.1} s  ")).unwrap_or_default();
            let text = egui::RichText::new(format!("{time}{}", warning_text(w))).size(12.0);
            let chosen = state.doc.is_selected(ObjRef::Entity(w.entity));
            let button = egui::Button::selectable(chosen, text).wrap().min_size(vec2(ui.available_width(), 0.0));
            if ui.add(button).on_hover_text(t!("scene_tl.go")).clicked() {
                go = Some(w.clone());
            }
        }
    });
    if let Some(w) = go {
        go_to(state, p, Some(w.entity), w.at);
    }
}

pub(crate) fn row_text(r: &Row) -> String {
    match r.kind {
        RowKind::Input => format!("{} {}", r.input, r.name),
        RowKind::Script => tf!("scene_tl.game_script", r.name),
    }
}

/// When the game and the preview did it.
fn row_times(r: &Row) -> String {
    let time = |t: f64| format!("{t:.2}");
    match (r.game, r.preview) {
        (Some(g), Some(p)) => tf!("scene_tl.game_both", time(g), time(p), format!("{:+.2}", p - g)),
        (Some(g), None) => tf!("scene_tl.game_only", time(g)),
        (None, p) => tf!("scene_tl.preview_only", time(p.unwrap_or_default())),
    }
}

fn game_ui(ui: &mut egui::Ui, state: &mut AppState, p: &mut Panel) {
    let Some(g) = &p.game else { return };
    let (result, before, mut start) = (Rc::clone(&g.result), g.start, g.start);
    let file = g.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut remove = false;
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(dc::SCENE_GAME, file).on_hover_text(g.path.display().to_string());
        if result.starts.len() > 1 {
            ui.label(t!("scene_tl.game_start"));
            let time = |i: usize| format!("{:.2} s", result.starts.get(i).copied().unwrap_or_default());
            egui::ComboBox::from_id_salt("scene_tl_game_start").selected_text(time(start)).width(80.0).show_ui(ui, |ui| {
                for i in 0..result.starts.len() {
                    ui.selectable_value(&mut start, i, time(i));
                }
            });
        }
        remove = ui.button(t!("scene_tl.game_remove")).clicked();
    });
    let problem = if g.log.lines.is_empty() {
        Some(t!("scene_tl.game_empty"))
    } else {
        result.starts.is_empty().then_some(t!("scene_tl.game_no_start"))
    };
    if let Some(text) = problem {
        ui.colored_label(ui.visuals().warn_fg_color, text);
    } else {
        let (both, biggest, middle) = result.sums();
        ui.label(tf!("scene_tl.game_sums", both, format!("{biggest:.2}"), format!("{middle:.2}")));
    }
    let mut hints = vec![t!("scene_tl.game_help").to_owned()];
    if g.log.cut {
        hints.push(t!("scene_tl.game_cut").to_owned());
    }
    if result.unknown > 0 {
        hints.push(tf!("scene_tl.game_unknown", result.unknown));
    }
    let mut go = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.set_width(ui.available_width());
        for r in result.rows.iter().take(500) {
            let text = egui::RichText::new(format!("{}\n{}", row_text(r), row_times(r))).size(12.0);
            let chosen = r.entity.is_some_and(|id| state.doc.is_selected(ObjRef::Entity(id)));
            let button = egui::Button::selectable(chosen, text).wrap().min_size(vec2(ui.available_width(), 0.0));
            if ui.add(button).on_hover_text(t!("scene_tl.go")).clicked() {
                go = Some((r.entity, r.at()));
            }
        }
        for hint in hints {
            ui.weak(hint);
        }
    });
    if remove {
        p.game = None;
    } else if start != before {
        if let Some(g) = &mut p.game {
            g.start = start;
        }
        p.compare(state);
    }
    if let Some((entity, at)) = go {
        go_to(state, p, entity, Some(at));
    }
}

/// Selects something of the scene, goes to its moment, and brings it into the views.
fn go_to(state: &mut AppState, p: &mut Panel, entity: Option<Id>, at: Option<f64>) {
    if let Some(at) = at {
        p.play(state.frame.time, false);
        p.seek(state.frame.time, at);
    }
    let Some(id) = entity else { return };
    select(state, id);
    let pose = p.frame().and_then(|f| f.poses.iter().find(|x| x.entity == id && x.visible).map(|x| x.origin));
    let place = pose.or_else(|| state.doc.scene().entity(id)?.entity.origin()).filter(|o| o.is_finite());
    if let Some(at) = place {
        state.cameras.center_2d(at);
        state.cameras.cam3d.frame_box(at - DVec3::new(64.0, 64.0, 8.0), at + DVec3::new(64.0, 64.0, 96.0));
    }
}

/// What the pointer did in the lanes.
#[derive(Default)]
struct Asked {
    select: Option<Id>,
    grab: Option<Drag>,
    /// A label for the pointer.
    tip: Option<String>,
}

fn lane_name(state: &AppState, lane: &Lane) -> String {
    match lane.kind {
        LaneKind::Sound => t!("scene_tl.sounds").to_owned(),
        LaneKind::Conditions => t!("scene_tl.alarms").to_owned(),
        _ => lane.entity.map_or_else(|| lane.name.clone(), |id| entity_name(state, id)),
    }
}

fn lanes(ui: &mut egui::Ui, state: &mut AppState, p: &mut Panel, t: &Timeline) {
    let shown: Vec<(usize, &Lane)> = t.lanes.iter().enumerate().filter(|(_, l)| p.all || !l.other).collect();
    let game = p.game.as_ref().map(|g| Rc::clone(&g.result));
    let mut played: Vec<Vec<&Row>> = vec![Vec::new(); t.lanes.len()];
    for r in game.iter().flat_map(|g| &g.rows).filter(|r| r.game.is_some()) {
        for lane in &r.lanes {
            if let Some(list) = played.get_mut(*lane) {
                list.push(r);
            }
        }
    }
    let area = ui.available_rect_before_wrap();
    if area.width() < NAMES + 60.0 || area.height() < 30.0 {
        return;
    }
    if std::mem::take(&mut p.fit) {
        // Not further than something happens.
        let busy = |l: &Lane| {
            // The last state of a door lasts to the end.
            let door = l.kind == LaneKind::Door;
            let bars = l.bars.iter().filter(|b| b.kind != BarKind::Free).map(|b| if door { b.from } else { b.to });
            bars.chain(l.marks.iter().map(|m| m.at)).fold(0.0, f64::max)
        };
        let last = shown.iter().map(|(_, l)| busy(l)).fold(0.0, f64::max);
        p.view.start = -0.3;
        p.view.end = (last + 1.0).clamp(2.0, t.seconds.max(2.0)) + 0.2;
    }
    let now = state.frame.time;
    let axis = Axis::new(area, NAMES, &p.view);
    let ruler = Rect::from_min_size(area.min, vec2(area.width(), 18.0));
    let painter = ui.painter_at(area);
    painter.rect_filled(area, 0.0, Color32::from_gray(20));
    axis.ruler(&painter, ruler);
    // The names cover what the ruler draws left of zero.
    painter.rect_filled(Rect::from_min_max(ruler.min, pos2(axis.left(), ruler.bottom())), 0.0, Color32::from_gray(32));
    let on_ruler = ui.interact(ruler, ui.scope_id().with("scene_tl_ruler"), Sense::click_and_drag());
    let scrub = |r: &egui::Response| {
        let at = r.interact_pointer_pos().filter(|_| r.dragged() || r.clicked())?;
        (at.x >= axis.left()).then(|| axis.t(at.x))
    };
    let mut seek = scrub(&on_ruler);

    let below = Rect::from_min_max(pos2(area.left(), ruler.bottom() + 1.0), area.max);
    let mut asked = Asked::default();
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(below));
    egui::ScrollArea::vertical().id_salt("scene_tl_lanes").auto_shrink([false, false]).show(&mut child, |ui| {
        let size = vec2(below.width(), shown.len() as f32 * ROW);
        let (back, painter) = ui.allocate_painter(size.max(vec2(0.0, below.height() - 4.0)), Sense::click_and_drag());
        if asked_nothing(&p.drag) {
            seek = seek.or_else(|| scrub(&back));
        }
        let top = back.rect.top();
        for (i, (index, lane)) in shown.iter().enumerate() {
            let row = Rect::from_min_size(pos2(back.rect.left(), top + i as f32 * ROW), vec2(back.rect.width(), ROW - 1.0));
            if ui.is_rect_visible(row) {
                lane_ui(ui, &painter, state, &axis, row, i, lane, &played[*index], &p.drag, &mut asked);
            }
        }
        if shown.is_empty() {
            painter.text(back.rect.center(), Align2::CENTER_CENTER, t!("scene_tl.nothing"), FontId::proportional(13.0), Color32::GRAY);
        }
    });
    painter.vline(axis.left(), area.y_range(), Stroke::new(1.0, Color32::from_gray(70)));
    axis.playhead(&painter, p.playhead, ruler.top(), area.bottom());

    // A time in the hand.
    let (pointer, down) = ui.ctx().input(|i| (i.pointer.interact_pos(), i.pointer.primary_down()));
    if let Some(d) = asked.grab.take() {
        p.drag = Some(d);
    }
    if let Some(mut d) = p.drag.take() {
        if let Some(at) = pointer {
            let time = axis.t(at.x) - d.grip;
            // On a tenth of a second; free with Shift.
            let time = if ui.input(|i| i.modifiers.shift) { time } else { (time * 10.0).round() / 10.0 };
            d.at = if (time - d.from).abs() < 0.049 { d.from } else { time.max(0.0) };
        }
        let x = axis.x(d.at);
        painter.vline(x, area.y_range(), Stroke::new(1.5, dc::CINE_KEY_SELECTED));
        asked.tip = Some(drag_text(state, &d));
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        if down {
            p.drag = Some(d);
        } else if d.at != d.from {
            write(state, p, &d);
        }
    } else if let Some(at) = seek {
        p.seek(now, at);
    }
    if let (Some(text), Some(at)) = (asked.tip, pointer.or_else(|| ui.ctx().pointer_latest_pos()))
        && !text.is_empty()
    {
        tip(ui, area, at, &text);
    }
    if let Some(id) = asked.select {
        select(state, id);
    }
    let hover = ui.ctx().input(|i| i.pointer.hover_pos()).filter(|at| area.contains(*at));
    if hover.is_some() {
        axis.zoom_and_pan(ui.ctx(), hover, &mut p.view, true);
        let typing = ui.ctx().memory(|m| m.focused().is_some());
        if !typing && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space)) {
            let on = !p.is_playing();
            p.play(now, on);
        }
    }
    let span = (p.view.end - p.view.start).clamp(0.5, t.seconds.max(2.0) + 2.0);
    p.view.start = p.view.start.clamp(-1.0, t.seconds.max(1.0));
    p.view.end = p.view.start + span;
}

fn asked_nothing(drag: &Option<Drag>) -> bool {
    drag.is_none()
}

/// A text at the pointer that stays inside the window. The usual hover text would hide while the button is down.
fn tip(ui: &egui::Ui, area: Rect, at: Pos2, text: &str) {
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.scope_id().with("scene_tl_tip")));
    let galley = painter.layout(text.to_owned(), FontId::proportional(12.0), Color32::from_gray(235), 420.0);
    let size = galley.size() + vec2(12.0, 8.0);
    let x = (at.x + 14.0).min(area.right() - size.x).max(area.left());
    let rect = Rect::from_min_size(pos2(x, at.y - size.y - 10.0), size);
    painter.rect_filled(rect, 4.0, Color32::from_black_alpha(230));
    painter.rect_stroke(rect, 4.0, Stroke::new(1.0, Color32::from_gray(90)), StrokeKind::Inside);
    painter.galley(rect.min + vec2(6.0, 4.0), galley, Color32::WHITE);
}

#[allow(clippy::too_many_arguments)]
fn lane_ui(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    state: &AppState,
    axis: &Axis,
    row: Rect,
    index: usize,
    lane: &Lane,
    played: &[&Row],
    drag: &Option<Drag>,
    asked: &mut Asked,
) {
    let shade = if index % 2 == 0 { 26 } else { 30 };
    painter.rect_filled(row, 0.0, Color32::from_gray(shade));
    let chosen = |id: Option<Id>| id.is_some_and(|id| state.doc.is_selected(ObjRef::Entity(id)));
    let times = painter.with_clip_rect(Rect::from_min_max(pos2(axis.left(), row.top()), row.max).intersect(painter.clip_rect()));
    for (k, bar) in lane.bars.iter().enumerate() {
        bar_ui(ui, &times, state, axis, row, (index, k), lane, bar, drag, asked);
    }
    for (from, to) in &lane.seen {
        let r = Rect::from_min_max(pos2(axis.x(*from), row.bottom() - 3.0), pos2(axis.x(*to), row.bottom()));
        times.rect_filled(r, 0.0, dc::SCENE_SEEN);
    }
    for (k, mark) in lane.marks.iter().enumerate() {
        mark_ui(ui, &times, state, axis, row, (index, k), mark, drag, asked);
    }
    for (k, r) in played.iter().enumerate() {
        game_mark(ui, &times, axis, row, (index, k), r, drag, asked);
    }
    let cell = Rect::from_min_max(row.min, pos2(axis.left() - 1.0, row.bottom()));
    painter.rect_filled(cell, 0.0, Color32::from_gray(shade + 8));
    let color = match lane.kind {
        LaneKind::Actor => Color32::from_gray(225),
        LaneKind::Light => dc::SCENE_LIGHT,
        LaneKind::Door => dc::SCENE_DOOR_MOVES,
        LaneKind::Sound => dc::CINE_FOV,
        LaneKind::Conditions => dc::SCENE_ALARM,
        LaneKind::Logic => Color32::from_gray(165),
    };
    let text = lane_name(state, lane);
    let font = FontId::proportional(12.0);
    let cells = painter.with_clip_rect(cell.shrink2(vec2(4.0, 0.0)).intersect(painter.clip_rect()));
    let drawn = cells.text(cell.left_center() + vec2(6.0, 0.0), Align2::LEFT_CENTER, &text, font, color);
    if chosen(lane.entity) {
        painter.rect_stroke(cell, 0.0, Stroke::new(1.0, dc::CINE_KEY_SELECTED), StrokeKind::Inside);
    }
    let r = ui.interact(cell, ui.scope_id().with(("scene_tl_name", index)), Sense::click());
    if r.clicked() {
        asked.select = lane.entity;
    }
    if drawn.width() > cell.width() - 8.0 {
        r.on_hover_text(text);
    }
}

#[allow(clippy::too_many_arguments)]
fn bar_ui(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    state: &AppState,
    axis: &Axis,
    row: Rect,
    key: (usize, usize),
    lane: &Lane,
    bar: &Bar,
    drag: &Option<Drag>,
    asked: &mut Asked,
) {
    let (x0, x1) = (axis.x(bar.from), axis.x(bar.to));
    if x1 < axis.left() || x0 > row.right() {
        return;
    }
    let r = Rect::from_min_max(pos2(x0, row.top() + 1.5), pos2((x1 - 1.0).max(x0 + 1.0), row.bottom() - 3.5));
    let color = kind_color(bar.kind);
    painter.rect_filled(r, 2.0, color);
    let selected = state.doc.is_selected(ObjRef::Entity(bar.entity));
    if selected && Some(bar.entity) != lane.entity {
        painter.rect_stroke(r, 2.0, Stroke::new(1.5, dc::CINE_KEY_SELECTED), StrokeKind::Inside);
    }
    let seen = r.intersect(painter.clip_rect());
    if seen.width() > 26.0 && bar.kind != BarKind::LightOn {
        let clip = painter.with_clip_rect(seen.shrink2(vec2(3.0, 0.0)));
        let text = match bar.kind {
            BarKind::Play | BarKind::PostIdle => bar.label.clone(),
            BarKind::Walk | BarKind::Run if !bar.label.is_empty() => format!("> {}", bar.label),
            k => kind_text(k).to_owned(),
        };
        let light = color.r() as u32 + color.g() as u32 + color.b() as u32 > 330;
        let ink = if light { Color32::BLACK } else { Color32::from_gray(210) };
        clip.text(pos2(seen.left() + 4.0, r.center().y), Align2::LEFT_CENTER, text, FontId::proportional(11.0), ink);
    }
    let id = ui.scope_id().with(("scene_tl_bar", key));
    let body = ui.interact(r.intersect(painter.clip_rect()), id, Sense::click());
    if body.clicked() {
        asked.select = Some(bar.entity);
    }
    let length = bar.to - bar.from;
    let text = || {
        let what = format!("{} {}", kind_text(bar.kind), bar.label);
        let times = format!("{:.1} - {:.1} s  ({length:.1} s)", bar.from, bar.to);
        format!("{}: {}\n{times}\n{}", lane.name, what.trim(), end_text(state, &bar.end))
    };
    if body.hovered() && drag.is_none() {
        asked.tip = Some(text());
    }
    if bar.kind == BarKind::Dead || !painter.clip_rect().x_range().contains(x1) {
        return;
    }
    let grip = Rect::from_min_max(pos2(x1 - GRIP.min(r.width()), row.top()), pos2(x1 + 1.0, row.bottom()));
    if bar.end.can_drag() {
        painter.vline(x1 - 2.0, (r.top() + 2.0)..=(r.bottom() - 2.0), Stroke::new(2.0, Color32::WHITE));
        let g = ui.interact(grip, id.with("end"), Sense::click_and_drag());
        if g.hovered() && drag.is_none() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            asked.tip = Some(text());
        }
        if g.drag_started()
            && let Some(at) = ui.input(|i| i.pointer.press_origin())
        {
            asked.grab = Some(Drag { end: bar.end, grip: axis.t(at.x) - bar.to, from: bar.to, at: bar.to });
        }
    } else if body.hovered() && ui.input(|i| i.pointer.hover_pos()).is_some_and(|at| grip.contains(at)) {
        // It ends by itself.
        ui.ctx().set_cursor_icon(CursorIcon::NotAllowed);
    }
}

#[allow(clippy::too_many_arguments)]
fn mark_ui(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    state: &AppState,
    axis: &Axis,
    row: Rect,
    key: (usize, usize),
    mark: &Mark,
    drag: &Option<Drag>,
    asked: &mut Asked,
) {
    let held = drag.filter(|d| mark.link.is_some_and(|l| d.end == End::Delay(l)));
    let c = pos2(axis.x(held.map_or(mark.at, |d| d.at)), row.center().y - 1.0);
    if c.x < axis.left() - 6.0 || c.x > row.right() + 6.0 {
        return;
    }
    let size = if mark.kind == MarkKind::Alarm { 6.5 } else { 5.0 };
    diamond(painter, c, size, mark_color(mark.kind), held.is_some());
    let area = Rect::from_center_size(c, vec2(11.0, row.height())).intersect(painter.clip_rect());
    let r = ui.interact(area, ui.scope_id().with(("scene_tl_mark", key)), Sense::click_and_drag());
    if r.clicked() {
        asked.select = Some(mark.from);
    }
    if r.hovered() && drag.is_none() {
        ui.ctx().set_cursor_icon(if mark.link.is_some() { CursorIcon::ResizeHorizontal } else { CursorIcon::PointingHand });
        let mut text = format!("{:.2} s  {}: {}", mark.at, entity_name(state, mark.from), mark.label);
        if let Some(l) = mark.link {
            text = format!("{text}\n{}", tf!("scene_tl.mark_delay", format!("{:.2}", l.delay)));
        }
        if mark.kind == MarkKind::Missing {
            text = format!("{text}\n{}", t!("scene_tl.mark_missing"));
        }
        asked.tip = Some(text);
    }
    if r.drag_started()
        && let (Some(link), Some(at)) = (mark.link, ui.input(|i| i.pointer.press_origin()))
    {
        let end = End::Delay(link);
        asked.grab = Some(Drag { end, grip: axis.t(at.x) - mark.at, from: mark.at, at: mark.at });
    }
}

/// A small triangle at the bottom of the lane where the game did it, with a line to where the preview does.
#[allow(clippy::too_many_arguments)]
fn game_mark(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    axis: &Axis,
    row: Rect,
    key: (usize, usize),
    r: &Row,
    drag: &Option<Drag>,
    asked: &mut Asked,
) {
    let Some(game) = r.game else { return };
    let (x, y) = (axis.x(game), row.bottom());
    let from = r.preview.map_or(x, |p| axis.x(p));
    if x.max(from) < axis.left() || x.min(from) > row.right() {
        return;
    }
    if (from - x).abs() > 3.0 {
        painter.line_segment([pos2(from, y - 1.0), pos2(x, y - 1.0)], Stroke::new(1.5, dc::SCENE_GAME));
    }
    let points = vec![pos2(x, y - 8.0), pos2(x + 4.0, y), pos2(x - 4.0, y)];
    painter.add(egui::Shape::convex_polygon(points, dc::SCENE_GAME, Stroke::new(1.0, Color32::BLACK)));
    let area = Rect::from_min_max(pos2(x - 5.0, y - 8.0), pos2(x + 5.0, y)).intersect(painter.clip_rect());
    if area.width() <= 0.0 {
        return;
    }
    let hit = ui.interact(area, ui.scope_id().with(("scene_tl_game_mark", key)), Sense::click());
    if hit.clicked() {
        asked.select = r.entity;
    }
    if hit.hovered() && drag.is_none() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        asked.tip = Some(format!("{}\n{}", row_text(r), row_times(r)));
    }
}

/// Writes the time in the hand into the map and simulates again.
fn write(state: &mut AppState, p: &mut Panel, d: &Drag) {
    let text = drag_text(state, d);
    let what = end_text(state, &d.end);
    let Some(edit) = edit_end(&d.end, d.at - d.from) else { return };
    match timeline::apply(&mut state.doc, edit) {
        Ok(true) => {
            state.log(Severity::Info, format!("{what} {text}"));
            p.simulate(state);
        }
        Ok(false) => {}
        Err(e) => state.notify(Severity::Warning, tf!("viewport.edit_failed", e)),
    }
}

#[cfg(test)]
#[path = "panel_tests.rs"]
mod tests;
