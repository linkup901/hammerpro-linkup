//! CSEET: the Budget panel (every engine limit live, with its biggest users) and the in-game performance budget
//! (what the engine would draw from the 3D camera, and a heatmap of the map).
//!
//! The limit rows reuse the live checks' estimates (`HealthRuntime::checks`) and the compiled BSP's exact counts
//! (`HealthRuntime::exact`): no limit math here. The view estimate lives in `hp_editor::limits::view_cost`; this
//! module gathers what the mounted content says about models and materials, builds the scene on a low-priority
//! thread (the same rules as the live checks: it waits while the user drags, stops while the window is
//! minimized) and keeps the results.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use glam::DVec3;
use hp_editor::ObjRef;
use hp_editor::limits::view_cost::{Heatmap, ModelFacts, SceneInput, ViewCost, ViewPoint, ViewScene, texture_bytes};
use hp_editor::limits::{Limit, LimitUse};

use crate::state::{AppState, ModelState};

/// Points kept for each limit's sparkline.
pub const HISTORY: usize = 48;
/// Model or material lookups per frame while gathering facts.
const LOOKUPS_PER_FRAME: usize = 96;
/// Give up waiting for the content after this long (models still loading count as unknown).
const FACTS_PATIENCE: Duration = Duration::from_secs(12);
/// The view estimate is computed at most this often while the camera moves.
const VIEW_EVERY: Duration = Duration::from_millis(150);
/// How long an MCP request keeps the performance estimate running without the panel or overlay.
pub const MCP_WANT: Duration = Duration::from_secs(120);

/// One limit row of the Budget panel (and get_budget_panel).
#[derive(Clone, Debug, PartialEq)]
pub struct BudgetRow {
    pub limit: Limit,
    /// The live checks' estimate (None: not estimated, for example the hunk).
    pub used: Option<u64>,
    /// The last compile's exact count, when its BSP is known.
    pub exact: Option<u64>,
    pub max: u64,
    /// Share of the maximum: the estimate, else the exact count.
    pub fraction: f64,
    pub pinned: bool,
    /// Change of the estimate since the map was opened.
    pub delta: i64,
    pub history: Vec<u64>,
    pub top: Vec<(ObjRef, u64)>,
}

struct Job<T> {
    cancel: Arc<AtomicBool>,
    rx: Receiver<Option<T>>,
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn spawn<T: Send + 'static>(name: &str, work: impl FnOnce(&AtomicBool) -> Option<T> + Send + 'static) -> Option<Job<T>> {
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::channel();
    let flag = cancel.clone();
    let spawned = std::thread::Builder::new().name(name.to_owned()).spawn(move || {
        crate::checks::lowest_priority();
        let out = crate::checks::run(|| work(&flag));
        let _ = tx.send(out);
    });
    if spawned.is_err() {
        return None;
    }
    crate::checks::watch(&cancel);
    Some(Job { cancel, rx })
}

#[derive(Default)]
pub struct BudgetRuntime {
    /// Rows expanded in the panel (their biggest users listed).
    pub expanded: HashSet<Limit>,
    baseline: Vec<LimitUse>,
    history: HashMap<Limit, VecDeque<u64>>,
    seen_serial: Option<u64>,
    models: HashMap<String, Option<ModelFacts>>,
    textures: HashMap<String, u64>,
    gathering_since: Option<Instant>,
    pub scene: Option<Arc<ViewScene>>,
    scene_key: Option<(u64, usize, usize, usize)>,
    scene_job: Option<Job<ViewScene>>,
    /// The last view estimate and where it was taken.
    pub view: Option<(ViewPoint, ViewCost)>,
    view_key: Option<(u64, [i64; 5])>,
    view_at: Option<Instant>,
    pub heatmap: Option<Arc<Heatmap>>,
    /// Content serial the heatmap was sampled on.
    pub heatmap_serial: u64,
    heat_job: Option<Job<Heatmap>>,
    /// Sample the heatmap as soon as the scene is ready.
    pub heat_request: bool,
    /// Keep the performance estimate running (MCP) until then.
    pub wanted_until: Option<Instant>,
    /// A cell of the heatmap was picked: the app moves the cameras there.
    pub jump: Option<(DVec3, f64)>,
}

impl std::fmt::Debug for BudgetRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BudgetRuntime")
            .field("scene", &self.scene.is_some())
            .field("heatmap", &self.heatmap.as_ref().map(|h| h.cells.len()))
            .finish_non_exhaustive()
    }
}

impl BudgetRuntime {
    /// A new map: forget its baseline, history, scene and heatmap (the content facts stay).
    pub fn map_loaded(&mut self) {
        let models = std::mem::take(&mut self.models);
        let textures = std::mem::take(&mut self.textures);
        *self = BudgetRuntime { models, textures, ..BudgetRuntime::default() };
    }

    pub fn scene_building(&self) -> bool {
        self.scene_job.is_some() || self.gathering_since.is_some()
    }

    pub fn heat_running(&self) -> bool {
        self.heat_job.is_some()
    }

    pub fn history(&self, limit: Limit) -> Vec<u64> {
        self.history.get(&limit).map(|h| h.iter().copied().collect()).unwrap_or_default()
    }

    fn note_checks(&mut self, serial: u64, limits: &[LimitUse]) {
        if self.seen_serial == Some(serial) {
            return;
        }
        self.seen_serial = Some(serial);
        if self.baseline.is_empty() {
            self.baseline = limits.to_vec();
        }
        for u in limits {
            let h = self.history.entry(u.limit).or_default();
            if h.back() != Some(&u.used) || h.is_empty() {
                h.push_back(u.used);
            }
            while h.len() > HISTORY {
                h.pop_front();
            }
        }
    }

    fn baseline_of(&self, limit: Limit) -> Option<u64> {
        self.baseline.iter().find(|u| u.limit == limit).map(|u| u.used)
    }
}

// The displacement maximum of a hand-picked limit profile (0: the Automatic profile), as last seen by
// `displacement_max`. Lets the places that only know the game id (the Mesh to displacement dialog and
// its MCP tools, upstream code) show the same number as the Budget panel: see `displacement_max_for`.
// Per thread: the editor reads and writes it on the main thread only (and tests stay independent).
thread_local! {
    static HAND_PICKED_DISPLACEMENTS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The one displacement maximum: from the active limit profile (`health.limit_profile`), which on Automatic
/// follows the active game (`hp_fs::games::displacement_limit`). See `hp_editor::limits::budget::displacement_max`.
pub fn displacement_max(state: &AppState) -> u64 {
    use hp_editor::limits::budget::displacement_max as one;
    let hand = state.settings.health.profile();
    let profile = crate::runtime::HealthRuntime::profile_for(state);
    let own = hand.map_or(0, |p| p.max(Limit::Displacements));
    HAND_PICKED_DISPLACEMENTS.with(|c| c.set(own));
    one(profile, hand.is_some(), hp_fs::games::displacement_limit(state.settings.game.active_game()) as u64)
}

/// [`displacement_max`] for callers that only hold the game id: the game's number, capped by the hand-picked
/// profile the health pass saw last (it runs every frame and before every check).
pub fn displacement_max_for(game: &str) -> usize {
    let game_max = hp_fs::games::displacement_limit(game);
    match HAND_PICKED_DISPLACEMENTS.with(std::cell::Cell::get) {
        0 => game_max,
        own => game_max.min(own as usize),
    }
}

/// The hand-picked maximum the health pass saw last on this thread (0: Automatic). A tool that plans on a
/// worker thread reads it on the main thread and hands it to the worker with `set_hand_picked_displacements`,
/// so `displacement_max_for` gives the same number there.
pub fn hand_picked_displacements() -> u64 {
    HAND_PICKED_DISPLACEMENTS.with(std::cell::Cell::get)
}

pub fn set_hand_picked_displacements(max: u64) {
    HAND_PICKED_DISPLACEMENTS.with(|c| c.set(max));
}

/// Every limit of the active profile (those with a maximum), with its estimate, exact count and history.
/// `all` ignores the panel's threshold filter. Pinned rows come first, then by percent (or engine order).
pub fn rows(state: &AppState, all: bool) -> Vec<BudgetRow> {
    let h = &state.runtime.health;
    let b = &state.runtime.budget;
    let s = &state.settings.budget;
    let profile = h.profile;
    let est = h.checks.as_ref().map(|c| c.limits.as_slice()).unwrap_or(&[]);
    let exact = h.exact.as_ref().map(|e| e.uses.as_slice()).unwrap_or(&[]);
    let mut out: Vec<BudgetRow> = Limit::ALL
        .into_iter()
        .filter_map(|limit| {
            let max = profile.max(limit);
            if max == 0 {
                return None;
            }
            let e = est.iter().find(|u| u.limit == limit);
            let x = exact.iter().find(|u| u.limit == limit).map(|u| u.used);
            let used = e.map(|u| u.used);
            let shown = used.or(x)?;
            let base = b.baseline_of(limit).unwrap_or(shown);
            Some(BudgetRow {
                limit,
                used,
                exact: x,
                max,
                fraction: shown as f64 / max as f64,
                pinned: s.is_pinned(limit.id()),
                delta: used.map_or(0, |u| u as i64 - base as i64),
                history: b.history(limit),
                top: e.map(|u| u.top.clone()).unwrap_or_default(),
            })
        })
        .collect();
    if !all {
        let min = s.min_fraction();
        out.retain(|r| r.pinned || r.fraction >= min);
    }
    if s.sort_by_percent {
        out.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.fraction.total_cmp(&a.fraction)));
    } else {
        out.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(a.limit.cmp(&b.limit)));
    }
    out
}

/// Whether the performance estimate should run (overlay, panel, heatmap or an MCP request).
pub fn perf_wanted(state: &AppState) -> bool {
    let s = &state.settings.budget;
    let b = &state.runtime.budget;
    s.perf_overlay
        || s.show_panel
        || b.heat_request
        || b.heat_job.is_some()
        || b.wanted_until.is_some_and(|t| Instant::now() < t)
}

fn model_facts(info: &crate::state::ModelInfo) -> ModelFacts {
    ModelFacts {
        triangles: info.triangles,
        lods: info.stats.lods.max(1),
        meshes: info.stats.meshes.max(1),
        radius: ((info.bounds_max - info.bounds_min).length() * 0.5).max(1.0),
        materials: info.materials.iter().map(|m| m.to_ascii_lowercase().replace('\\', "/")).collect(),
    }
}

fn norm(s: &str) -> String {
    s.trim().to_ascii_lowercase().replace('\\', "/")
}

/// Ask the content about the models and materials of the snapshot. Returns true when everything is known
/// (or the patience ran out).
fn gather(state: &mut AppState, snap: &hp_editor::limits::snapshot::MapSnapshot) -> bool {
    let AppState { assets, runtime, .. } = state;
    let b = &mut runtime.budget;
    let mut budget = LOOKUPS_PER_FRAME;
    let mut pending = false;
    let mut models: Vec<String> = Vec::new();
    for r in &snap.entities {
        if let Some(m) = r.entity.get("model").map(norm).filter(|m| m.ends_with(".mdl"))
            && !b.models.contains_key(&m)
        {
            models.push(m);
        }
    }
    models.sort_unstable();
    models.dedup();
    for m in models {
        if budget == 0 {
            pending = true;
            break;
        }
        budget -= 1;
        match assets.model_info(&m) {
            ModelState::Ready(info) => {
                b.models.insert(m, Some(model_facts(&info)));
            }
            ModelState::Failed(_) => {
                b.models.insert(m, None);
            }
            ModelState::Loading => pending = true,
        }
    }
    let mut names: Vec<String> = snap.materials.iter().map(|m| norm(&m.key)).collect();
    names.extend(b.models.values().flatten().flat_map(|f| f.materials.iter().cloned()));
    for name in names {
        if b.textures.contains_key(&name) {
            continue;
        }
        if budget == 0 {
            pending = true;
            break;
        }
        budget -= 1;
        let bytes = assets
            .material_info(&name)
            .filter(|i| !i.missing && i.tool.is_none())
            .map_or(0, |i| texture_bytes(i.width, i.height, i.translucent || i.alpha_test));
        b.textures.insert(name, bytes);
    }
    let since = *b.gathering_since.get_or_insert_with(Instant::now);
    if !pending || since.elapsed() > FACTS_PATIENCE {
        b.gathering_since = None;
        return true;
    }
    false
}

/// Called every frame: history of the limits, scene builds, view estimate and heatmap. Returns true while
/// background work runs (the app polls again soon).
pub fn tick(state: &mut AppState) -> bool {
    let Some(checks) = state.runtime.health.checks.clone() else { return false };
    state.runtime.budget.note_checks(checks.serial, &checks.limits);
    if !perf_wanted(state) {
        state.runtime.budget.scene_job = None;
        return false;
    }
    let busy = crate::runtime::HealthRuntime::user_busy(state);
    // The scene.
    if let Some(job) = &state.runtime.budget.scene_job {
        match job.rx.try_recv() {
            Ok(scene) => {
                let b = &mut state.runtime.budget;
                b.scene_job = None;
                if let Some(s) = scene {
                    b.scene = Some(Arc::new(s));
                    b.view_key = None;
                } else {
                    b.scene_key = None;
                }
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => state.runtime.budget.scene_job = None,
        }
    }
    let snap = checks.snapshot.clone();
    let vis = state.runtime.health.vis.clone();
    let vis_id = vis.as_ref().map_or(0, |v| Arc::as_ptr(v) as usize);
    let known = (state.runtime.budget.models.len(), state.runtime.budget.textures.len());
    let key = (snap.content_serial, vis_id, known.0, known.1);
    if state.runtime.budget.scene_job.is_none() && state.runtime.budget.scene_key.map(|k| (k.0, k.1)) != Some((key.0, key.1)) && !busy
    {
        if gather(state, &snap) {
            let b = &mut state.runtime.budget;
            let models: HashMap<String, ModelFacts> =
                b.models.iter().filter_map(|(k, v)| v.clone().map(|v| (k.clone(), v))).collect();
            let textures = b.textures.clone();
            b.scene_key = Some(key);
            b.scene_job = spawn("hp-budget-scene", move |cancel| {
                let input = SceneInput { snap: &snap, models: &models, texture_bytes: &textures, vis };
                ViewScene::build(&input, cancel)
            });
        }
    }
    // The view estimate (on this thread: one pass over the scene, throttled, never while dragging).
    let s = &state.settings.budget;
    if (s.perf_overlay || s.show_panel)
        && !busy
        && let Some(scene) = state.runtime.budget.scene.clone()
    {
        let cam = state.cameras.cam3d;
        let q = |v: f64, step: f64| (v / step).round() as i64;
        let vk = (scene.serial ^ (Arc::as_ptr(&scene) as u64), [
            q(cam.pos.x, 16.0),
            q(cam.pos.y, 16.0),
            q(cam.pos.z, 16.0),
            q(cam.yaw_deg, 2.0),
            q(cam.pitch_deg, 2.0),
        ]);
        let b = &mut state.runtime.budget;
        if b.view_key != Some(vk) && b.view_at.is_none_or(|t| t.elapsed() >= VIEW_EVERY) {
            let v = ViewPoint::looking(cam.pos, cam.forward(), cam.fov_y_deg, 16.0 / 9.0);
            b.view = Some((v, scene.cost(&v)));
            b.view_key = Some(vk);
            b.view_at = Some(Instant::now());
        }
    }
    // The heatmap.
    if let Some(job) = &state.runtime.budget.heat_job {
        match job.rx.try_recv() {
            Ok(h) => {
                let b = &mut state.runtime.budget;
                b.heat_job = None;
                match h {
                    Some(h) => {
                        b.heatmap = Some(Arc::new(h));
                        b.heatmap_serial = b.scene.as_ref().map_or(0, |s| s.serial);
                    }
                    None => b.heat_request = true,
                }
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => state.runtime.budget.heat_job = None,
        }
    }
    if state.runtime.budget.heat_request
        && state.runtime.budget.heat_job.is_none()
        && state.runtime.budget.scene_job.is_none()
        && !busy
        && let Some(scene) = state.runtime.budget.scene.clone()
    {
        let t = state.settings.budget.thresholds();
        let cell = f64::from(state.settings.budget.heat_cell.clamp(64.0, 16384.0));
        let max = state.settings.budget.heat_samples.clamp(16, 20_000) as usize;
        let b = &mut state.runtime.budget;
        b.heat_request = false;
        b.heat_job = spawn("hp-budget-heat", move |cancel| scene.heatmap(&t, cell, max, cancel));
    }
    let b = &state.runtime.budget;
    b.scene_job.is_some() || b.heat_job.is_some() || b.gathering_since.is_some()
}

/// The estimate from a given point (MCP): needs a built scene.
pub fn view_cost_at(state: &mut AppState, v: &ViewPoint) -> Result<ViewCost, &'static str> {
    state.runtime.budget.wanted_until = Some(Instant::now() + MCP_WANT);
    match &state.runtime.budget.scene {
        Some(s) => Ok(s.cost(v)),
        None => Err("The scene is being built from the live checks and the content: call again in a moment."),
    }
}

/// Pick a heatmap cell: the 3D camera goes to its eye, looking along its worst view, and the 2D views center on it.
pub fn jump_to(state: &mut AppState, eye: DVec3, yaw: f64) {
    let cam = &mut state.cameras.cam3d;
    cam.pos = eye;
    cam.yaw_deg = yaw;
    cam.pitch_deg = 0.0;
    state.cameras.center_2d(eye);
    state.runtime.budget.jump = Some((eye, yaw));
}

/// Select objects in the map (a limit's or the view's biggest users).
pub fn select(state: &mut AppState, objs: &[ObjRef]) {
    let objs: Vec<ObjRef> = objs.iter().copied().filter(|o| state.doc.scene().contains(*o)).collect();
    if !objs.is_empty() {
        state.doc.set_selection(&objs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hp_editor::limits::view_cost::Metric;

    fn wait(state: &mut AppState, until: impl Fn(&AppState) -> bool) {
        let start = Instant::now();
        loop {
            crate::runtime::HealthRuntime::tick(state);
            tick(state);
            if until(state) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(60), "timed out");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn rows_follow_the_live_checks_with_pins_filter_and_history() {
        let mut state = crate::testing::test_state();
        wait(&mut state, |s| s.runtime.health.checks.is_some() && !s.runtime.health.checking);
        let all = rows(&state, true);
        assert!(all.iter().any(|r| r.limit == Limit::Brushes));
        assert!(all.iter().any(|r| r.limit == Limit::Edicts));
        assert!(all.iter().all(|r| r.max > 0));
        assert!(all.windows(2).all(|w| w[0].fraction >= w[1].fraction), "sorted by percent");
        state.settings.budget.set_pinned("planes", true);
        assert_eq!(rows(&state, true)[0].limit, Limit::Planes);
        state.settings.budget.min_percent = 150.0;
        let shown = rows(&state, false);
        assert_eq!(shown.iter().map(|r| r.limit).collect::<Vec<_>>(), vec![Limit::Planes], "only the pin is left");
        assert!(!state.runtime.budget.history(Limit::Brushes).is_empty());
    }

    #[test]
    fn the_scene_builds_and_the_view_and_heatmap_follow() {
        let mut state = crate::testing::test_state();
        state.settings.budget.perf_overlay = true;
        wait(&mut state, |s| s.runtime.budget.scene.is_some() && s.runtime.budget.view.is_some());
        let v = ViewPoint { eye: DVec3::ZERO, forward: None, fov_y_deg: 75.0, aspect: 1.0 };
        let c = view_cost_at(&mut state, &v).expect("cost");
        assert!(c.value(Metric::WorldTris) >= 0.0);
        state.runtime.budget.heat_request = true;
        wait(&mut state, |s| s.runtime.budget.heatmap.is_some());
        state.runtime.budget.map_loaded();
        assert!(state.runtime.budget.scene.is_none());
    }
}
