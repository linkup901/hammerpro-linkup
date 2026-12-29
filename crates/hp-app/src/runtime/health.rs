mod engine;
mod knowledge;

use std::path::PathBuf;
use std::sync::Arc;

use glam::DVec3;
use hp_editor::edicts::edict_problems;
use hp_editor::limits::budget::{BUDGET_NEAR, BudgetRise, SNOOZE_SECS, budget_muted, budget_rises};
use hp_editor::limits::cost::{RenderCost, RenderCosts};
use hp_editor::limits::leak::LeakPath;
use hp_editor::limits::portals::{BspVis, PortalFile};
use hp_editor::limits::{LimitProfile, LimitUse, limit_problems, worst};
use hp_editor::{ObjRef, Problem, Severity};
use serde::{Deserialize, Serialize};

pub use engine::{CheckResult, LeakResult};

use hp_editor::limits::checks::{CheckPlan, CheckRun};

use crate::automation::{EntryKind, Interval, Layers, Timing, Trigger};
use crate::sidecar::SidecarSection;
use crate::state::AppState;

const MAX_IGNORED: usize = 4096;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IgnoredProblems {
    pub keys: Vec<String>,
    pub codes: Vec<String>,
}

impl SidecarSection for IgnoredProblems {
    const NAME: &'static str = "health_ignored";
}

/// CSEET: per-map mute state of the budget-near-limit popup ("Don't show again for this map",
/// "Snooze for 1 hour"), kept in the map's sidecar so it follows the map, not the game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BudgetMute {
    pub never: bool,
    pub snooze_until: u64,
}

impl SidecarSection for BudgetMute {
    const NAME: &'static str = "budget_popup";
}

impl BudgetMute {
    pub fn muted(&self, now: u64) -> bool {
        budget_muted(self.never, self.snooze_until, now)
    }
}

/// CSEET: per-map choice of the Smart ground suggestion ("Don't ask for this map"), kept in the map's sidecar
/// like the budget popup's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SmartGroundMute {
    pub never: bool,
}

impl SidecarSection for SmartGroundMute {
    const NAME: &'static str = "smart_ground_prompt";
}

/// What the user chose in the Smart ground suggestion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmartOfferAction {
    /// Select the props and show where they would go.
    Preview,
    /// Smart ground them now (one undo step).
    Apply,
    /// Close; ask again after the next edits.
    NotNow,
    /// Never ask again for this map.
    Never,
}

/// CSEET: the background Smart ground suggestion: these props could be smart grounded.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SmartOffer {
    /// The props (entity ids) that would move.
    pub ids: Vec<u32>,
    /// Content serial of the map the analysis ran on.
    pub serial: u64,
    /// The user's choice, handled by the app on its next frame.
    pub request: Option<SmartOfferAction>,
    /// Preview ghost: base rings and up axes before (index 0) and after (index 1) the move.
    pub ghost: [Vec<[DVec3; 2]>; 2],
    /// The preview is on (the popup stays, with the props selected).
    pub previewing: bool,
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProblemCounts {
    pub errors: usize,
    pub warnings: usize,
    pub infos: usize,
    pub ignored: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExactLimits {
    pub path: PathBuf,
    pub modified: u64,
    pub uses: Vec<LimitUse>,
    pub areas: usize,
    pub clusters: u32,
}

const WINDOW_FADE_BUFFER: f64 = 10.0;

type PlayKey = (u32, Vec<String>, Vec<(String, bool)>, Vec<bool>);

#[derive(Debug, Default)]
pub struct HealthRuntime {
    pub problems: Vec<Problem>,
    pub counts: ProblemCounts,
    pub revision: u64,
    pub checks: Option<Arc<CheckResult>>,
    pub leak: Option<Arc<LeakResult>>,
    pub exact: Option<ExactLimits>,
    pub ignored: IgnoredProblems,
    pub recheck: bool,
    pub checking: bool,
    pub leak_checking: bool,
    pub profile: LimitProfile,
    /// CSEET: the one displacement maximum (`crate::budget::displacement_max`), 0 before the first pass.
    pub disp_max: u64,
    pub show_leak: bool,
    pub leak_requested: bool,
    pub leak_version: u64,

    pub portals: Option<Arc<PortalFile>>,
    pub portal_path: Option<PathBuf>,
    pub portal_version: u64,
    pub portal_offer: Option<PathBuf>,
    pub show_portal_window: bool,
    pub vis: Option<Arc<BspVis>>,
    pub vis_path: Option<PathBuf>,
    pub pvs: bool,
    pub pvs_point: Option<DVec3>,
    pub pvs_cluster: Option<u32>,
    pub pvs_visible: Option<Arc<Vec<bool>>>,
    pub pvs_version: u64,
    pub portal_build_running: bool,
    pub portal_build_request: bool,
    pub portal_load_request: Option<PathBuf>,
    pub portal_doc_revision: Option<u64>,
    pub portal_reload_request: bool,
    pub bsp_reload_request: bool,
    pub portal_cancel_request: bool,
    pub show_detail: bool,
    pub costs: Option<Arc<RenderCosts>>,
    pub world: Option<Arc<hp_editor::limits::world::BspWorld>>,
    pub live_world: Option<Arc<hp_editor::limits::world::BspWorld>>,
    pub live_serial: u64,
    pub pvs_cost: Option<RenderCost>,
    pub play_from: Option<DVec3>,
    pub play_open_doors: Vec<String>,
    pub play_view: Option<hp_editor::limits::portals::ViewCone>,
    pub play_flow: Option<Arc<hp_editor::limits::portals::AreaFlow>>,
    pub play_portal_states: Vec<(String, bool)>,
    pub play_cluster: Option<u32>,
    pub play_area: Option<u16>,
    pub play_visible: Option<Arc<Vec<bool>>>,
    pub play_cost: Option<RenderCost>,
    pub play_version: u64,
    play_key: Option<PlayKey>,
    pub placement: Vec<Problem>,
    pub placement_serial: Option<u64>,
    pub placement_checking: bool,
    pub placement_ms: u64,
    /// CSEET: the rows of the 3D skybox alignment check (crate::sky_align) and the content they belong to.
    pub sky_align: Vec<Problem>,
    pub sky_align_serial: Option<u64>,
    /// CSEET: limits the last edit raised while near their maximum (shown as a popup).
    pub budget_popup: Vec<BudgetRise>,
    pub budget_mute: BudgetMute,
    /// CSEET: Checks and automation (map layer, timers, pending save pass).
    pub automation: crate::automation::AutomationRuntime,
    /// The last result of each check group (groups skipped by a pass keep theirs).
    carried: Vec<CheckRun>,
    /// Severity and skip choices of the checks outside the check groups (limits, edicts, leak).
    extra_plan: CheckPlan,
    /// CSEET: the Smart ground suggestion waiting for an answer.
    pub smart_offer: Option<SmartOffer>,
    pub smart_mute: SmartGroundMute,
    /// CSEET: run the Smart ground analysis on the next frame, whatever the interval (MCP).
    pub smart_check_now: bool,

    engine: engine::Engine,
    /// CSEET: the neighbour maps read for the transition pair checks.
    pub transitions: crate::transition_sync::LiveCache,
}

impl HealthRuntime {
    pub fn profile_for(state: &AppState) -> LimitProfile {
        let auto = if state.settings.game.is_gmod() { LimitProfile::Gmod64 } else { LimitProfile::Stock };
        state.settings.health.profile().unwrap_or(auto)
    }

    /// Plan the next pass from the Checks and automation choices: which checks run (live, on save,
    /// timer checks that are due), their severity, and whether a pass must be forced.
    fn plan_pass(state: &mut AppState, trigger: Trigger) -> (bool, bool) {
        let now = std::time::Instant::now();
        let layers = Layers { global: &state.settings.automation, map: &state.runtime.health.automation.map };
        let quiet = layers.quiet();
        let rt_auto = &state.runtime.health.automation;
        let due_ids: Vec<String> = if quiet && trigger != Trigger::Manual {
            Vec::new()
        } else {
            crate::automation::entries()
                .into_iter()
                .filter(|e| e.kind == EntryKind::Check)
                .filter_map(|e| {
                    let c = layers.check(e.id);
                    (c.enabled && c.timing == Timing::Timer && rt_auto.timer_due(e.id, c.every, now))
                        .then(|| e.id.to_owned())
                })
                .collect()
        };
        let due = |id: &str, _: Interval| due_ids.iter().any(|d| d == id);
        let plan = layers.plan(trigger, &due);
        let leak_on = plan.runs("leak");
        let key = layers.key();
        let extra = CheckPlan {
            skip: plan.skip.iter().copied().filter(|id| matches!(*id, "engine_limits" | "edicts")).collect(),
            severity: plan.severity.clone(),
        };
        let rt = &mut state.runtime.health;
        rt.extra_plan = extra;
        rt.engine.set_plan(plan, key);
        let a = &mut rt.automation;
        let force = !a.pass_forced && (!due_ids.is_empty() || (a.save_pending && !quiet));
        if force || trigger == Trigger::Manual {
            a.pass_forced = true;
            a.pending_timers = due_ids;
        }
        (force, leak_on)
    }

    /// CSEET: called after the map is saved; the next pass runs the on-save checks.
    pub fn map_saved(state: &mut AppState) {
        state.runtime.health.automation.save_pending = true;
    }

    pub fn tick(state: &mut AppState) -> bool {
        let profile = Self::profile_for(state);
        let quiet = crate::automation::quiet(state);
        let saved = state.runtime.health.automation.save_pending && !quiet;
        let (timers, leak_on) = Self::plan_pass(state, if saved { Trigger::Save } else { Trigger::Live });
        let live = state.settings.health.live_checks && !quiet;
        let leak = (state.settings.health.live_leak_check && leak_on && !quiet) || state.runtime.health.leak_requested;
        let mode = Self::leak_mode(state, leak);
        let disp_max = crate::budget::displacement_max(state);
        let seen = std::mem::replace(&mut state.runtime.health.disp_max, disp_max);
        let recap = seen != 0 && seen != disp_max; // the game or the profile changed: new maximum, check again
        let force = std::mem::take(&mut state.runtime.health.recheck) || timers || recap;
        let pace = engine::Pace { force, ..Self::pace(state) };
        let budget_allowed = crate::automation::task_due(state, "budget_popup");
        let mut cache = std::mem::take(&mut state.runtime.health.transitions);
        if cache.refresh(state) {
            state.runtime.health.engine.set_transitions(cache.current.clone());
        }
        state.runtime.health.transitions = cache;
        let AppState { doc, assets, runtime, settings, .. } = state;
        let rt = &mut runtime.health;
        let tick = rt.engine.tick(doc, assets.as_mut(), profile, live, mode, pace);
        rt.profile = profile;
        let mut changed = false;
        if let Some(mut c) = tick.checks {
            hp_editor::limits::budget::cap_displacements(&mut c.limits, disp_max);
            let map = rt.automation.map.clone();
            rt.absorb(&mut c, Layers { global: &settings.automation, map: &map });
            rt.automation.pass_done(std::time::Instant::now());
            if rt.note_budget(&c, unix_now(), budget_allowed) && rt.drop_warned_rises(doc.undo_label()) {
                rt.automation.task_ran_at("budget_popup", std::time::Instant::now());
            }
            rt.checks = Some(Arc::new(c));
            if !leak && rt.leak.take().is_some() {
                rt.leak_version += 1;
            }
            changed = true;
        }
        if let Some(l) = tick.leak {
            let path = l.report.leak.clone();
            if rt.leak.as_ref().map(|old| &old.report.leak) != Some(&path) {
                rt.leak_version += 1;
            }
            rt.leak = Some(Arc::new(l));
            changed = true;
        }
        rt.checking = tick.busy;
        rt.leak_checking = rt.engine.leak_pending();
        if changed {
            rt.merge();
        }
        tick.busy
    }

    /// Compare a new check result with the previous one and queue the budget popup when an edit
    /// raised a limit that is near its maximum (unless muted for this map).
    /// `allowed` is the Checks and automation choice for the popup (off, Quiet mode, or shown less
    /// than its interval ago). Returns whether the popup was raised.
    pub fn note_budget(&mut self, new: &CheckResult, now: u64, allowed: bool) -> bool {
        let Some(old) = &self.checks else { return false };
        if !allowed || old.serial == new.serial || self.budget_mute.muted(now) {
            return false;
        }
        let rises = budget_rises(&old.limits, &new.limits, BUDGET_NEAR);
        if rises.is_empty() {
            return false;
        }
        self.budget_popup = rises;
        true
    }

    /// CSEET: no second warning for an edit whose own dialog warned already (Mesh to displacement shows a
    /// toast about the displacement maximum). Returns whether a popup is still due.
    pub fn drop_warned_rises(&mut self, last_step: Option<&str>) -> bool {
        self.budget_popup = hp_editor::limits::budget::without_warned(std::mem::take(&mut self.budget_popup), last_step);
        !self.budget_popup.is_empty()
    }

    /// Keep the last result of each check group: the groups this pass ran replace theirs, disabled
    /// checks lose theirs; the result's problems become the union.
    fn absorb(&mut self, c: &mut CheckResult, layers: Layers<'_>) {
        let empty = c.runs.iter().any(|r| r.id == "empty_map");
        if empty {
            self.carried.clear();
        } else {
            self.carried.retain(|r| r.id != "empty_map");
        }
        for run in c.runs.drain(..) {
            match self.carried.iter_mut().find(|r| r.id == run.id) {
                Some(old) => *old = run,
                None => self.carried.push(run),
            }
        }
        self.carried.retain(|r| r.id == "empty_map" || layers.check(r.id).enabled);
        let mut all: Vec<Problem> = self.carried.iter().flat_map(|r| r.problems.iter().cloned()).collect();
        all.sort_by_key(|p| std::cmp::Reverse(p.severity));
        c.problems = all;
    }

    /// Close the budget popup; `never` mutes it for this map, `snooze` for an hour. Saved in the sidecar.
    pub fn dismiss_budget(state: &mut AppState, never: bool, snooze: bool) {
        let rt = &mut state.runtime.health;
        rt.budget_popup.clear();
        if never {
            rt.budget_mute.never = true;
        }
        if snooze {
            rt.budget_mute.snooze_until = unix_now().saturating_add(SNOOZE_SECS);
        }
        if never || snooze {
            let mute = rt.budget_mute;
            state.sidecar.set(&mute);
        }
    }

    /// Ask again (or not) for this map; saved in the map's sidecar.
    pub fn set_smart_ask(state: &mut AppState, ask: bool) {
        state.runtime.health.smart_mute.never = !ask;
        let mute = state.runtime.health.smart_mute;
        state.sidecar.set(&mute);
    }

    /// Answer the Smart ground suggestion; "Don't ask for this map" is saved in the map's sidecar.
    pub fn answer_smart_offer(state: &mut AppState, action: SmartOfferAction) {
        let rt = &mut state.runtime.health;
        if let Some(o) = rt.smart_offer.as_mut() {
            o.request = Some(action);
        }
        if action == SmartOfferAction::Never {
            rt.smart_mute.never = true;
            let mute = rt.smart_mute;
            state.sidecar.set(&mute);
        }
    }

    fn leak_mode(state: &AppState, on: bool) -> engine::LeakMode {
        engine::LeakMode { on, cordons: state.settings.compile.compile_cordon_only && state.doc.cordons_in_use() }
    }

    pub fn user_busy(state: &AppState) -> bool {
        state.doc.in_transaction() || state.runtime.selection.drag.is_some() || crate::checks::window_away()
    }

    fn pace(state: &AppState) -> engine::Pace {
        crate::checks::set_pause_minimized(state.settings.health.pause_minimized);
        engine::Pace { delay: state.settings.health.check_delay(), hold: Self::user_busy(state), force: false }
    }

    pub fn check_now(state: &mut AppState) {
        let profile = Self::profile_for(state);
        state.runtime.health.disp_max = crate::budget::displacement_max(state);
        let (_, leak_on) = Self::plan_pass(state, Trigger::Manual);
        let mode = Self::leak_mode(state, state.settings.health.live_leak_check && leak_on);
        let AppState { doc, assets, runtime, settings, .. } = state;
        let rt = &mut runtime.health;
        let (mut checks, leak_result) = rt.engine.check_now(doc, assets.as_mut(), profile, mode);
        hp_editor::limits::budget::cap_displacements(&mut checks.limits, rt.disp_max);
        let map = rt.automation.map.clone();
        rt.absorb(&mut checks, Layers { global: &settings.automation, map: &map });
        rt.automation.pass_done(std::time::Instant::now());
        rt.profile = profile;
        rt.checks = Some(Arc::new(checks));
        rt.leak = leak_result.map(Arc::new);
        rt.leak_version += 1;
        rt.checking = false;
        rt.leak_checking = false;
        rt.recheck = false;
        rt.merge();
    }

    fn merge(&mut self) {
        let mut all: Vec<Problem> = Vec::new();
        let plan = &self.extra_plan;
        let mut extra = |id: &str, mut found: Vec<Problem>| {
            if plan.runs(id) {
                plan.severity_of(id).apply(&mut found);
                all.extend(found);
            }
        };
        if let Some(c) = &self.checks {
            extra("engine_limits", limit_problems(&c.limits));
            extra("edicts", edict_problems(&c.edicts));
        }
        if let Some(l) = &self.leak {
            extra("leak", l.problems.clone());
        }
        if let Some(c) = &self.checks {
            all.extend(c.problems.iter().cloned());
        }
        all.extend(self.placement.iter().cloned());
        let mut sky = self.sky_align.clone();
        self.extra_plan.severity_of(crate::sky_align::CHECK_ID).apply(&mut sky);
        all.extend(sky);
        // CSEET: hidden objects are not compiled, so problems that are only about them are no errors now.
        if let Some(snap) = self.checks.as_ref().map(|c| std::sync::Arc::clone(&c.snapshot)) {
            let solids: std::collections::HashSet<u32> = snap.solids.iter().map(|s| s.id).collect();
            let entities: std::collections::HashSet<u32> = snap.entities.iter().map(|r| r.entity.id).collect();
            for p in &mut all {
                p.mark_hidden(|o| {
                    let known = match o {
                        hp_editor::ObjRef::Solid(id) => solids.contains(&id),
                        hp_editor::ObjRef::Entity(id) => entities.contains(&id),
                    };
                    !known || snap.is_visible(o)
                });
            }
        }
        all.sort_by_key(|p| std::cmp::Reverse(p.severity));
        self.problems = all;
        self.recount();
    }

    pub fn set_placement(&mut self, problems: Vec<Problem>, serial: Option<u64>, ms: u64) {
        self.placement = problems;
        self.placement_serial = serial;
        self.placement_ms = ms;
        self.merge();
    }

    pub fn set_sky_align(&mut self, problems: Vec<Problem>, serial: Option<u64>) {
        self.sky_align = problems;
        self.sky_align_serial = serial;
        self.merge();
    }

    pub fn busy(&self) -> bool {
        self.checking || self.placement_checking
    }

    fn recount(&mut self) {
        let mut c = ProblemCounts::default();
        for p in &self.problems {
            if self.is_ignored(p) {
                c.ignored += 1;
                continue;
            }
            match p.severity {
                Severity::Error => c.errors += 1,
                Severity::Warning => c.warnings += 1,
                Severity::Info => c.infos += 1,
            }
        }
        self.counts = c;
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn is_ignored(&self, p: &Problem) -> bool {
        self.ignored.codes.iter().any(|c| c == p.code) || self.ignored.keys.contains(&p.key())
    }

    fn store_ignored(state: &mut AppState) {
        let rt = &mut state.runtime.health;
        let over = rt.ignored.keys.len().saturating_sub(MAX_IGNORED);
        rt.ignored.keys.drain(..over);
        state.sidecar.set(&rt.ignored);
        rt.recount();
    }

    pub fn ignore(state: &mut AppState, p: &Problem) {
        let key = p.key();
        let rt = &mut state.runtime.health;
        if !rt.ignored.keys.contains(&key) {
            rt.ignored.keys.push(key);
        }
        Self::store_ignored(state);
    }

    pub fn ignore_code(state: &mut AppState, code: &str) {
        let rt = &mut state.runtime.health;
        if !rt.ignored.codes.iter().any(|c| c == code) {
            rt.ignored.codes.push(code.to_owned());
        }
        Self::store_ignored(state);
    }

    pub fn unignore(state: &mut AppState, p: &Problem) {
        let key = p.key();
        let rt = &mut state.runtime.health;
        rt.ignored.keys.retain(|k| *k != key);
        rt.ignored.codes.retain(|c| c != p.code);
        Self::store_ignored(state);
    }

    pub fn clear_ignored(state: &mut AppState) {
        state.runtime.health.ignored = IgnoredProblems::default();
        Self::store_ignored(state);
    }

    pub fn map_loaded(state: &mut AppState) {
        state.runtime.budget.map_loaded();
        let ignored: IgnoredProblems = state.sidecar.get();
        let budget_mute: BudgetMute = state.sidecar.get();
        let map: crate::automation::AutomationSettings = state.sidecar.get();
        let smart_mute: SmartGroundMute = state.sidecar.get();
        let rt = &mut state.runtime.health;
        let show_window = rt.show_portal_window;
        let show_detail = rt.show_detail;
        *rt = HealthRuntime {
            ignored,
            budget_mute,
            automation: crate::automation::AutomationRuntime::for_map(map),
            smart_mute,
            show_portal_window: show_window,
            show_detail,
            ..HealthRuntime::default()
        };
        rt.recount();
    }

    pub fn show_detail_suggestions(state: &mut AppState) {
        let rt = &mut state.runtime.health;
        rt.show_detail = true;
        if !state.settings.health.live_leak_check && !rt.leak_requested {
            rt.leak_requested = true;
            rt.recheck = true;
        }
    }

    pub fn seal_input(state: &mut AppState) -> hp_editor::limits::leak::LeakInput {
        let mut cache: std::collections::HashMap<String, hp_editor::limits::checks::MaterialFacts> =
            std::collections::HashMap::new();
        for n in state.doc.scene().solids().values() {
            for side in &n.solid.sides {
                if cache.contains_key(&side.material) {
                    continue;
                }
                let facts = match state.assets.material_info(&side.material) {
                    Some(info) => knowledge::material_facts(&info),
                    None => hp_editor::limits::checks::MaterialFacts::guess(&side.material),
                };
                cache.insert(side.material.clone(), facts);
            }
        }
        state.doc.leak_input(&|m: &str| {
            cache.get(m).copied().unwrap_or_else(|| hp_editor::limits::checks::MaterialFacts::guess(m))
        })
    }

    pub fn current_leak_report(state: &AppState) -> Option<&hp_editor::limits::leak::LeakReport> {
        state.runtime.health.leak.as_ref().filter(|l| l.serial == state.doc.content_serial()).map(|l| &l.report)
    }

    pub fn detail_candidates(&self) -> &[ObjRef] {
        self.leak
            .as_ref()
            .and_then(|l| l.problems.iter().find(|p| p.code == "detail_candidate"))
            .map_or(&[], |p| p.objects.as_slice())
    }

    pub fn leak_path(&self) -> Option<&LeakPath> {
        self.leak.as_ref()?.report.leak.as_ref()
    }

    pub fn worst_limit(&self) -> Option<&LimitUse> {
        worst(&self.checks.as_ref()?.limits)
    }

    pub fn on_visible(doc: &hp_editor::Document, p: &Problem) -> bool {
        if p.objects.is_empty() {
            return true;
        }
        p.objects.iter().any(|o| doc.scene().contains(*o) && doc.is_visible(*o))
    }

    pub fn existing_objects(doc: &hp_editor::Document, p: &Problem) -> Vec<ObjRef> {
        p.objects.iter().copied().filter(|o| doc.scene().contains(*o)).collect()
    }

    pub fn set_portals(&mut self, path: PathBuf, file: PortalFile) {
        self.portals = Some(Arc::new(file));
        self.portal_path = Some(path);
        self.portal_version = self.portal_version.wrapping_add(1);
        self.portal_offer = None;
    }

    pub fn clear_portals(&mut self) {
        if self.portals.take().is_some() {
            self.portal_version = self.portal_version.wrapping_add(1);
        }
        self.portal_path = None;
    }

    pub fn set_vis(&mut self, path: PathBuf, vis: BspVis) {
        self.vis = Some(Arc::new(vis));
        self.vis_path = Some(path);
        self.costs = None;
        self.pvs_cost = None;
        self.pvs_cluster = None;
        self.pvs_visible = None;
        self.pvs_version = self.pvs_version.wrapping_add(1);
    }

    pub fn set_costs(&mut self, costs: RenderCosts) {
        self.costs = Some(Arc::new(costs));
        self.pvs_cost = None;
        self.pvs_cluster = None;
        self.pvs_visible = None;
        self.pvs_version = self.pvs_version.wrapping_add(1);
    }

    pub fn set_exact(&mut self, path: PathBuf, modified: u64, counts: &[(&str, u64)], areas: usize, clusters: u32) {
        let mut uses = hp_editor::limits::exact_limits(counts, self.profile);
        hp_editor::limits::budget::cap_displacements(&mut uses, self.disp_max);
        self.exact = Some(ExactLimits { path, modified, uses, areas, clusters });
    }

    pub fn update_play(state: &mut AppState) {
        let rt = &mut state.runtime.health;
        let (Some(from), Some(vis)) = (rt.play_from, rt.vis.clone()) else {
            if rt.play_visible.take().is_some() || rt.play_key.take().is_some() || rt.play_flow.take().is_some() {
                rt.play_cluster = None;
                rt.play_area = None;
                rt.play_cost = None;
                rt.play_version = rt.play_version.wrapping_add(1);
            }
            return;
        };
        let cluster = vis.cluster_at(from);
        let open_doors = &rt.play_open_doors;
        let states = &rt.play_portal_states;
        let portal_open = |number: u16| match vis.portal_entities().iter().find(|p| p.number == number) {
            Some(p) if !p.name.is_empty() && states.iter().any(|(n, _)| n.eq_ignore_ascii_case(&p.name)) => {
                states.iter().find(|(n, _)| n.eq_ignore_ascii_case(&p.name)).is_some_and(|(_, o)| *o)
            }
            Some(p) if p.window => {
                vis.portal_distance(number, from).is_none_or(|d| d <= f64::from(p.fade_dist) + WINDOW_FADE_BUFFER)
            }
            Some(p) if !p.door.is_empty() => open_doors.iter().any(|d| d.eq_ignore_ascii_case(&p.door)),
            Some(p) => p.start_open,
            None => true,
        };
        let cone = rt.play_view.unwrap_or(hp_editor::limits::portals::ViewCone {
            eye: from,
            forward: DVec3::X,
            right: DVec3::NEG_Y,
            up: DVec3::Z,
            tan_x: 1.0e3,
            tan_y: 1.0e3,
        });
        let flow = vis.flow_areas(&cone, portal_open);
        let areas = flow.visible.clone();
        rt.play_area = flow.own_area.or_else(|| vis.area_at(from));
        rt.play_flow = Some(Arc::new(flow));
        let mut portal_states = rt.play_portal_states.clone();
        portal_states.sort();
        let key = cluster.map(|c| (c, rt.play_open_doors.clone(), portal_states, areas.clone()));
        if key == rt.play_key && (key.is_none() || rt.play_visible.is_some()) {
            return;
        }
        rt.play_key = key;
        rt.play_cluster = cluster;
        let cluster_areas = vis.cluster_areas();
        rt.play_visible = cluster.and_then(|c| vis.visible_from(c)).map(|mut seen| {
            for (c, v) in seen.iter_mut().enumerate() {
                let area = cluster_areas.get(c).copied().unwrap_or(0);
                *v &= areas.get(usize::from(area)).copied().unwrap_or(true);
            }
            Arc::new(seen)
        });
        rt.play_cost = rt.costs.as_ref().zip(rt.play_visible.as_ref()).map(|(c, v)| c.cost(v));
        rt.play_version = rt.play_version.wrapping_add(1);
    }

    pub fn update_pvs(state: &mut AppState) {
        let rt = &mut state.runtime.health;
        if !rt.pvs {
            if rt.pvs_visible.take().is_some() {
                rt.pvs_cluster = None;
                rt.pvs_cost = None;
                rt.pvs_version = rt.pvs_version.wrapping_add(1);
            }
            return;
        }
        let Some(vis) = rt.vis.clone() else { return };
        let from = rt.pvs_point.unwrap_or(state.cameras.cam3d.pos);
        let cluster = vis.cluster_at(from);
        if cluster == rt.pvs_cluster && (cluster.is_none() || rt.pvs_visible.is_some()) {
            return;
        }
        rt.pvs_cluster = cluster;
        rt.pvs_visible = cluster.and_then(|c| vis.visible_from(c)).map(Arc::new);
        rt.pvs_cost = rt.costs.as_ref().zip(rt.pvs_visible.as_ref()).map(|(c, v)| c.cost(v));
        rt.pvs_version = rt.pvs_version.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_sides(min: glam::DVec3, max: glam::DVec3) -> Vec<hp_vmf::Side> {
        use glam::DVec3;
        let (x0, y0, z0, x1, y1, z1) = (min.x, min.y, min.z, max.x, max.y, max.z);
        let v = DVec3::new;
        let faces = [
            ([v(x0, y1, z1), v(x1, y1, z1), v(x1, y0, z1)], (DVec3::X, DVec3::NEG_Y)),
            ([v(x0, y0, z0), v(x1, y0, z0), v(x1, y1, z0)], (DVec3::X, DVec3::NEG_Y)),
            ([v(x1, y1, z1), v(x0, y1, z1), v(x0, y1, z0)], (DVec3::X, DVec3::NEG_Z)),
            ([v(x1, y0, z0), v(x0, y0, z0), v(x0, y0, z1)], (DVec3::X, DVec3::NEG_Z)),
            ([v(x1, y1, z0), v(x1, y0, z0), v(x1, y0, z1)], (DVec3::Y, DVec3::NEG_Z)),
            ([v(x0, y1, z1), v(x0, y0, z1), v(x0, y0, z0)], (DVec3::Y, DVec3::NEG_Z)),
        ];
        faces
            .iter()
            .map(|(plane, (u, w))| hp_vmf::Side {
                plane: *plane,
                material: "BRICK/WALL".to_owned(),
                uaxis: hp_vmf::TexAxis { axis: *u, shift: 0.0, scale: 0.25 },
                vaxis: hp_vmf::TexAxis { axis: *w, shift: 0.0, scale: 0.25 },
                ..Default::default()
            })
            .collect()
    }

    fn wait_for_results(state: &mut AppState) {
        let start = std::time::Instant::now();
        loop {
            HealthRuntime::tick(state);
            let rt = &state.runtime.health;
            if rt.checks.is_some() && rt.leak.is_some() && !rt.checking {
                break;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(30), "no results");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[test]
    fn live_checks_find_and_follow_problems() {
        let mut state = crate::testing::test_state();
        wait_for_results(&mut state);
        let before = state.runtime.health.revision;
        let n = state.runtime.health.problems.len();
        state.doc.delete(&[ObjRef::Entity(4)]).expect("delete");
        HealthRuntime::tick(&mut state);
        assert!(state.runtime.health.checking, "waiting for the map to stay still");
        let start = std::time::Instant::now();
        while !state.runtime.health.problems.iter().any(|p| p.code == "no_player_spawn") {
            HealthRuntime::tick(&mut state);
            assert!(start.elapsed() < std::time::Duration::from_secs(30));
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(state.runtime.health.revision != before);
        assert!(state.runtime.health.problems.len() > n);
        assert!(state.runtime.health.counts.warnings >= 1);
    }

    #[test]
    fn ignored_problems_are_counted_apart_and_saved() {
        let mut state = crate::testing::test_state();
        state.doc.delete(&[ObjRef::Entity(4)]).expect("delete");
        HealthRuntime::check_now(&mut state);
        let p = state.runtime.health.problems.iter().find(|p| p.code == "no_player_spawn").cloned().expect("spawn");
        let warnings = state.runtime.health.counts.warnings;
        HealthRuntime::ignore(&mut state, &p);
        assert!(state.runtime.health.is_ignored(&p));
        assert_eq!(state.runtime.health.counts.warnings, warnings - 1);
        assert_eq!(state.runtime.health.counts.ignored, 1);
        let saved: IgnoredProblems = state.sidecar.get();
        assert_eq!(saved.keys, vec![p.key()]);
        HealthRuntime::ignore_code(&mut state, "no_player_spawn");
        assert_eq!(state.sidecar.get::<IgnoredProblems>().codes, vec!["no_player_spawn".to_owned()]);
        HealthRuntime::clear_ignored(&mut state);
        assert_eq!(state.runtime.health.counts.warnings, warnings);
        state.sidecar.set(&IgnoredProblems { keys: vec!["x".into()], codes: Vec::new() });
        HealthRuntime::map_loaded(&mut state);
        assert_eq!(state.runtime.health.ignored.keys, vec!["x".to_owned()]);
        assert!(state.runtime.health.problems.is_empty());
    }

    #[test]
    fn automation_choices_hide_skip_and_carry_checks() {
        let mut state = crate::testing::test_state();
        state.doc.delete(&[ObjRef::Entity(4)]).expect("delete");
        HealthRuntime::check_now(&mut state);
        let has = |s: &AppState| s.runtime.health.problems.iter().any(|p| p.code == "no_player_spawn");
        assert!(has(&state));
        let owner = state
            .runtime
            .health
            .carried
            .iter()
            .find(|r| r.problems.iter().any(|p| p.code == "no_player_spawn"))
            .expect("a group found it")
            .id;
        let cmd = |s: &mut AppState, rest: &str| crate::automation::apply_command(s, &format!("{owner} {rest}")).unwrap();
        cmd(&mut state, "severity hidden");
        HealthRuntime::check_now(&mut state);
        assert!(!has(&state), "hidden");
        cmd(&mut state, "severity info");
        HealthRuntime::check_now(&mut state);
        assert!(state.runtime.health.problems.iter().any(|p| p.code == "no_player_spawn" && p.severity == Severity::Info));
        cmd(&mut state, "severity inherit");
        cmd(&mut state, "timing manual");
        HealthRuntime::check_now(&mut state);
        assert!(has(&state), "by hand every enabled check runs");
        let plan = Layers { global: &state.settings.automation, map: &state.runtime.health.automation.map }
            .plan(Trigger::Live, &|_, _| false);
        assert!(!plan.runs(owner), "the live pass skips it");
        let mut c = (*state.runtime.health.checks.clone().expect("checks")).clone();
        c.runs.clear();
        let map = state.runtime.health.automation.map.clone();
        state.runtime.health.absorb(&mut c, Layers { global: &state.settings.automation, map: &map });
        assert!(c.problems.iter().any(|p| p.code == "no_player_spawn"), "a skipped check keeps its last result");
        cmd(&mut state, "enabled off");
        HealthRuntime::check_now(&mut state);
        assert!(!has(&state), "disabled");
        assert!(state.runtime.health.carried.iter().all(|r| r.id != owner));
        crate::automation::apply_command(&mut state, "reset").unwrap();
        HealthRuntime::check_now(&mut state);
        assert!(has(&state));
    }

    #[test]
    fn saving_and_quiet_mode_drive_the_background_pass() {
        let mut state = crate::testing::test_state();
        wait_for_results(&mut state);
        HealthRuntime::map_saved(&mut state);
        let (force, _) = HealthRuntime::plan_pass(&mut state, Trigger::Save);
        assert!(force && state.runtime.health.automation.pass_forced);
        let (again, _) = HealthRuntime::plan_pass(&mut state, Trigger::Save);
        assert!(!again, "one forced pass per save");
        state.runtime.health.automation.pass_done(std::time::Instant::now());
        assert!(!state.runtime.health.automation.save_pending);
        crate::automation::apply_command(&mut state, "map quiet on").unwrap();
        HealthRuntime::map_saved(&mut state);
        let (quiet_force, _) = HealthRuntime::plan_pass(&mut state, Trigger::Live);
        assert!(!quiet_force, "quiet mode pauses the background checks");
        assert!(!crate::automation::task_due(&state, "budget_popup"));
        HealthRuntime::map_loaded(&mut state);
        assert!(crate::automation::quiet(&state), "the map layer is kept in the sidecar");
    }

    #[test]
    fn budget_popup_follows_rises_and_per_map_mutes() {
        use hp_editor::limits::Limit;
        let mut state = crate::testing::test_state();
        HealthRuntime::check_now(&mut state);
        let base = (*state.runtime.health.checks.clone().expect("checks")).clone();
        let with = |serial: u64, used: u64| {
            let mut c = base.clone();
            c.serial = serial;
            c.limits = vec![LimitUse { limit: Limit::Displacements, used, max: 2048, top: Vec::new() }];
            c
        };
        let rt = &mut state.runtime.health;
        rt.checks = Some(Arc::new(with(1, 1900)));
        rt.note_budget(&with(1, 1950), 0, true);
        assert!(rt.budget_popup.is_empty(), "same content serial: not an edit");
        assert!(!rt.note_budget(&with(2, 1950), 0, false), "off, quiet or shown recently");
        assert!(rt.budget_popup.is_empty());
        assert!(rt.note_budget(&with(2, 1950), 0, true));
        assert_eq!(rt.budget_popup.len(), 1);
        assert_eq!(rt.budget_popup[0].delta(), 50);
        HealthRuntime::dismiss_budget(&mut state, false, true);
        assert!(state.runtime.health.budget_popup.is_empty());
        assert!(state.sidecar.get::<BudgetMute>().snooze_until > unix_now());
        state.runtime.health.note_budget(&with(3, 1990), unix_now(), true);
        assert!(state.runtime.health.budget_popup.is_empty(), "snoozed");
        HealthRuntime::dismiss_budget(&mut state, true, false);
        HealthRuntime::map_loaded(&mut state);
        assert!(state.runtime.health.budget_mute.never, "never again is kept per map");
        state.sidecar.set(&BudgetMute::default());
        HealthRuntime::map_loaded(&mut state);
        assert!(!state.runtime.health.budget_mute.muted(unix_now()));
        // Mesh to displacement warned in its own toast: no popup for the displacements of that step.
        let rt = &mut state.runtime.health;
        rt.checks = Some(Arc::new(with(4, 1900)));
        assert!(rt.note_budget(&with(5, 1990), unix_now(), true));
        assert!(!rt.drop_warned_rises(Some("Mesh to displacement")));
        assert!(rt.budget_popup.is_empty());
        assert!(rt.note_budget(&with(5, 1990), unix_now(), true));
        assert!(rt.drop_warned_rises(Some("Subdivide")), "any other edit still raises it");
        assert_eq!(rt.budget_popup.len(), 1);
    }

    #[test]
    fn one_displacement_maximum_for_the_checks_the_budget_and_the_dialog() {
        use hp_editor::limits::Limit;
        let disp = |s: &AppState| {
            let c = s.runtime.health.checks.clone().expect("checks");
            c.limits.iter().find(|l| l.limit == Limit::Displacements).expect("row").max
        };
        let mut state = crate::testing::test_state();
        for (game, auto) in [("sdk2013sp", 2_048), ("gmod", 16_384), ("cstrike", 32_768), ("dod", 32_768), ("hl2mp", 32_768)] {
            state.settings.game.game = game.to_owned();
            state.settings.game.map_game = None;
            state.settings.health.set_profile(None);
            HealthRuntime::check_now(&mut state);
            assert_eq!(disp(&state), auto, "{game}, automatic profile");
            assert_eq!(crate::budget::displacement_max(&state), auto);
            assert_eq!(crate::budget::displacement_max_for(game) as u64, auto, "the dialog's number");
            state.settings.health.set_profile(Some(LimitProfile::Stock));
            HealthRuntime::check_now(&mut state);
            assert_eq!(disp(&state), 2_048, "{game}, Valve's limits picked by hand");
            assert_eq!(crate::budget::displacement_max_for(game), 2_048);
            state.settings.health.set_profile(Some(LimitProfile::PlusPlus));
            HealthRuntime::check_now(&mut state);
            assert_eq!(disp(&state), auto.min(16_384), "{game}, VBSP++ picked by hand: never above the game");
        }
        state.settings.health.set_profile(None);
        let _ = crate::budget::displacement_max(&state);
    }

    #[test]
    fn profile_follows_the_setting() {
        let mut state = crate::testing::test_state();
        assert_eq!(HealthRuntime::profile_for(&state), LimitProfile::Gmod64);
        state.settings.game.map_game = Some("tf".to_owned());
        assert_eq!(HealthRuntime::profile_for(&state), LimitProfile::Stock, "another game: Valve's limits");
        state.settings.game.map_game = None;
        state.settings.health.set_profile(Some(LimitProfile::Stock));
        assert_eq!(HealthRuntime::profile_for(&state), LimitProfile::Stock);
        state.settings.health.set_profile(None);
        assert_eq!(HealthRuntime::profile_for(&state), LimitProfile::Gmod64);
    }

    #[test]
    fn sealed_rooms_get_verified_detail_candidates() {
        use glam::DVec3;
        use hp_editor::Owner;
        let mut state = crate::testing::test_state();
        let mut doc = hp_editor::Document::new_empty();
        let (s, t) = (256.0, 16.0);
        let wall = |doc: &mut hp_editor::Document, a: DVec3, b: DVec3| {
            doc.create_solid(box_sides(a, b), Owner::World).expect("wall")
        };
        wall(&mut doc, DVec3::new(-s - t, -s - t, -s - t), DVec3::new(-s, s + t, s + t));
        wall(&mut doc, DVec3::new(s, -s - t, -s - t), DVec3::new(s + t, s + t, s + t));
        wall(&mut doc, DVec3::new(-s, -s - t, -s - t), DVec3::new(s, -s, s + t));
        wall(&mut doc, DVec3::new(-s, s, -s - t), DVec3::new(s, s + t, s + t));
        wall(&mut doc, DVec3::new(-s, -s, -s - t), DVec3::new(s, s, -s));
        wall(&mut doc, DVec3::new(-s, -s, s), DVec3::new(s, s, s + t));
        let pillar = wall(&mut doc, DVec3::new(-32.0, -32.0, -256.0), DVec3::new(32.0, 32.0, -200.0));
        doc.create_point_entity("info_player_start", DVec3::new(100.0, 100.0, -240.0), &[]).expect("spawn");
        state.doc = doc;
        HealthRuntime::check_now(&mut state);
        let leak = state.runtime.health.leak.clone().expect("leak result");
        assert!(!leak.report.leaks(), "{:?}", leak.report);
        assert!(!leak.report.hull.contains(&pillar), "the pillar does not touch the void");
        let d = state.runtime.health.problems.iter().find(|p| p.code == "detail_candidate").expect("candidate");
        assert_eq!(d.objects, vec![ObjRef::Solid(pillar)]);
    }

    #[test]
    fn the_leak_check_runs_with_the_checks() {
        let mut state = crate::testing::test_state();
        HealthRuntime::check_now(&mut state);
        let leak = state.runtime.health.leak.clone().expect("leak result");
        assert!(leak.report.leaks() || leak.report.no_world, "{:?}", leak.report);
        state.settings.health.live_leak_check = false;
        HealthRuntime::check_now(&mut state);
        assert!(state.runtime.health.leak.is_none());
    }

    #[test]
    fn outputs_aimed_at_instance_contents_are_not_missing_targets() {
        use glam::DVec3;
        use hp_vmf::Connection;
        let dir = std::env::temp_dir().join(format!("hp_health_instances_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let text = "world
{
	\"id\" \"1\"
	\"classname\" \"worldspawn\"
}
entity
{
	\"id\" \"2\"
	\"classname\" \"func_button\"
	\"targetname\" \"button\"
	\"origin\" \"0 0 0\"
}
";
        std::fs::write(dir.join("panel.vmf"), text).expect("write");
        let mut state = crate::testing::test_state();
        state.doc.set_path(Some(dir.join("main.vmf")));
        let at = DVec3::new(0.0, 0.0, 64.0);
        let kv = [("file".to_owned(), "panel.vmf".to_owned()), ("targetname".to_owned(), "lift".to_owned())];
        state.doc.create_point_entity("func_instance", at, &kv).expect("instance");
        let relay = state.doc.create_point_entity("logic_relay", at, &[]).expect("relay");
        for target in ["lift-button", "ghost"] {
            let c = Connection::parse("OnTrigger", &format!("{target},Press,,0,-1"));
            state.doc.add_connection(&[relay], &c).expect("output");
        }
        let start = std::time::Instant::now();
        let args = loop {
            HealthRuntime::check_now(&mut state);
            let p = state.runtime.health.problems.iter().find(|p| p.code == "missing_output_target").cloned();
            let args = p.map(|p| p.args).unwrap_or_default();
            if args == vec!["ghost".to_owned()] {
                break args;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(20), "instance names never known: {args:?}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert_eq!(args, vec!["ghost".to_owned()]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
