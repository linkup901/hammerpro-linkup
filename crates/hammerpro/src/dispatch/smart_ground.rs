//! CSEET: the background Smart ground suggestion. Every `placement.smart_ground_interval` minutes (default 15;
//! 5, 15, 30, 60 or off) and only when the map changed since the last analysis, the map's props are gathered
//! in short slices on the UI thread, then analysed on an hp-sched background pool (never on the UI thread).
//! When tall or wide-based props would move, a non-blocking prompt offers Preview, Smart ground, Not now and
//! Don't ask for this map (kept in the map's sidecar). Nothing here depends on a game or a mod.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use hp_app::i18n::TrTable;
use hp_app::runtime::{HealthRuntime, SmartOffer, SmartOfferAction};
use hp_app::state::AssetStatus;
use hp_app::view::ViewInfo;
use hp_app::{AppState, Severity, tf};
use hp_editor::ObjRef;
use hp_editor::smart_ground::SmartMode;
use hp_render::Overlay;
use hp_ui_viewports::layers::OverlayLayer;
use hp_ui_viewports::overlay::thick_line_on_top;

use crate::dispatch::mcp::{self, MapScanBuilder, SmartMove};

const SLICE: Duration = Duration::from_millis(4);

struct Job {
    serial: u64,
    cancel: Arc<AtomicBool>,
    rx: Receiver<Option<Vec<SmartMove>>>,
}

#[derive(Default)]
pub(crate) struct SmartChecks {
    since: Option<Instant>,
    checked: Option<u64>,
    builder: Option<MapScanBuilder>,
    job: Option<Job>,
    forced: bool,
    /// Analyses run (for tests and the log).
    pub(crate) runs: usize,
}

impl Drop for SmartChecks {
    fn drop(&mut self) {
        if let Some(j) = &self.job {
            j.cancel.store(true, Ordering::Relaxed);
        }
    }
}

fn pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| hp_sched::pool("hp-smartground", hp_sched::background_threads().max(1), hp_sched::Level::Idle))
        .as_ref()
}

/// The mode the suggestion uses: the Smart ground level of Checks and automation (Lean unless changed),
/// else the Drop to ground mode.
pub(crate) fn mode(state: &AppState) -> SmartMode {
    SmartMode::parse(hp_app::automation::level(state, "smart_ground")).unwrap_or_else(|| state.settings.placement.drop_mode())
}

fn visgroup(state: &AppState) -> Option<&'static str> {
    state.settings.placement.smart_ground_visgroup.then_some(mcp::SMART_VISGROUP)
}

impl SmartChecks {
    pub(crate) fn map_loaded(&mut self) {
        if let Some(j) = self.job.take() {
            j.cancel.store(true, Ordering::Relaxed);
        }
        *self = SmartChecks::default();
    }

    /// Run the analysis on the next tick, whatever the interval.
    #[cfg(test)]
    pub(crate) fn force(&mut self) {
        self.checked = None;
        self.forced = true;
    }

    pub(crate) fn on_worker(&self) -> bool {
        self.job.is_some()
    }

    fn stop(&mut self) {
        if let Some(j) = self.job.take() {
            j.cancel.store(true, Ordering::Relaxed);
        }
        self.builder = None;
    }

    /// Returns true while work is going on (gathering on the UI thread or analysing on the pool).
    pub(crate) fn tick(&mut self, state: &mut AppState) -> bool {
        answer(self, state);
        if std::mem::take(&mut state.runtime.health.smart_check_now) {
            self.forced = true;
            self.checked = None;
        }
        let on = state.settings.placement.smart_interval().is_some() || self.forced;
        if !on || state.runtime.health.smart_mute.never || mode(state) == SmartMode::Flat {
            self.stop();
            self.forced = false;
            return false;
        }
        if let Some(job) = &self.job {
            match job.rx.try_recv() {
                Ok(result) => {
                    let serial = job.serial;
                    self.job = None;
                    if let Some(moves) = result {
                        self.checked = Some(serial);
                        log::info!("smart ground suggestion: {} props could be smart grounded", moves.len());
                        if !moves.is_empty() && state.runtime.health.smart_offer.is_none() {
                            state.runtime.health.smart_offer = Some(SmartOffer {
                                ids: moves.iter().map(|m| m.id).collect(),
                                serial,
                                ..SmartOffer::default()
                            });
                        }
                    }
                }
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => self.job = None,
            }
        }
        let now = Instant::now();
        if self.since.is_none() {
            // A map just opened: the first suggestion waits a full interval.
            self.since = Some(now);
            hp_app::automation::task_ran(state, "smart_ground");
        }
        let serial = state.doc.content_serial();
        if state.runtime.health.smart_offer.is_some() {
            return false;
        }
        if self.builder.as_ref().is_some_and(|b| b.serial() != serial) {
            self.builder = None;
        }
        if self.builder.is_none() {
            let force = self.forced;
            if self.checked == Some(serial) && !force {
                return false;
            }
            // CSEET: the interval, Quiet mode and Off come from Checks and automation.
            let due = hp_app::automation::task_due(state, "smart_ground");
            if !(due || force)
                || HealthRuntime::user_busy(state)
                || !matches!(state.assets.status(), AssetStatus::Ready | AssetStatus::NotConfigured)
            {
                return false;
            }
            self.forced = false;
            self.builder = Some(MapScanBuilder::new(state));
        }
        let Some(builder) = self.builder.as_mut() else { return false };
        let Some(scan) = builder.step(state, SLICE) else { return true };
        self.builder = None;
        self.since = Some(now);
        self.runs += 1;
        hp_app::automation::task_ran(state, "smart_ground");
        let fs = state.assets.fs().cloned();
        let m = mode(state);
        let p = mcp::smart_params(state);
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let (tx, rx) = std::sync::mpsc::channel();
        let work = move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                mcp::run_smart_scan(scan, fs.as_ref(), m, p, &flag)
            }));
            let _ = tx.send(r.unwrap_or_else(|_| {
                log::error!("the smart ground analysis failed (panic)");
                None
            }));
        };
        match pool() {
            Some(p) => p.spawn(work),
            None => {
                if let Err(e) = std::thread::Builder::new().name("hp-smartground".into()).spawn(work) {
                    log::error!("cannot start the smart ground analysis: {e}");
                    self.checked = Some(serial);
                    return false;
                }
            }
        }
        self.job = Some(Job { serial, cancel, rx });
        true
    }
}

fn refs(ids: &[u32]) -> Vec<ObjRef> {
    ids.iter().map(|id| ObjRef::Entity(*id)).collect()
}

/// Smart ground the selected props with the mode of the settings (Drop to ground).
pub(crate) fn run_on(state: &mut AppState, objs: &[ObjRef], label: &str) -> Result<mcp::SmartReport, String> {
    let m = mode(state);
    let tol = state.settings.placement.ground_tolerance();
    let vg = visgroup(state);
    // CSEET Review and approvals: staged when "Stage automatic fixes for review" is on.
    hp_app::review::run_fix(state, hp_app::review::Source::SmartGround, "smart_ground", label, |s| {
        mcp::smart_ground(s, objs, m, tol, false, vg, label)
    })
    .0
}

/// The one "Drop to ground" command on a selection: props in the mode of the settings (in the Smart ground
/// visgroup unless the mode is Flat), other objects settled flat, all in one undo step `label`.
pub(crate) fn drop_selection(state: &mut AppState, objs: &[ObjRef], label: &str) -> Result<mcp::DropReport, String> {
    // As before the fold: Flat when the Drop to ground mode says so, else the Smart ground level.
    let flat = state.settings.placement.drop_mode() == SmartMode::Flat;
    let m = if flat { SmartMode::Flat } else { mode(state) };
    let tol = state.settings.placement.ground_tolerance();
    let vg = if m == SmartMode::Flat { None } else { visgroup(state) };
    // CSEET Review and approvals: staged when "Stage automatic fixes for review" is on.
    hp_app::review::run_fix(state, hp_app::review::Source::SmartGround, "smart_ground", label, |s| {
        mcp::drop_selection(s, objs, m, tol, vg, label)
    })
    .0
}

/// The toast of [`drop_selection`]: the Smart ground summary when props were seated on a slope, else the
/// plain lowered / lifted counts.
pub(crate) fn drop_text(r: &mcp::DropReport) -> String {
    if r.props.smart_moves() == 0 {
        return tf!("placeops.dropped", r.props.flat.floating + r.others.floating, r.props.flat.sunk + r.others.sunk);
    }
    let mut all = r.props.clone();
    all.flat.floating += r.others.floating;
    all.flat.sunk += r.others.sunk;
    report_text(&all)
}

pub(crate) fn report_text(r: &mcp::SmartReport) -> String {
    let smart = r.smart_moves();
    let mut text = tf!("smartground.done", smart, r.leaned(), r.flat.floating, r.flat.sunk);
    let skipped: usize = r.skipped.values().sum();
    if skipped > 0 {
        text.push_str(&tf!("smartground.skipped", skipped));
    }
    text
}

fn answer(checks: &mut SmartChecks, state: &mut AppState) {
    let Some(req) = state.runtime.health.smart_offer.as_mut().and_then(|o| o.request.take()) else { return };
    let Some(offer) = state.runtime.health.smart_offer.clone() else { return };
    let objs = refs(&offer.ids);
    match req {
        SmartOfferAction::Preview => {
            let live: Vec<ObjRef> = objs.iter().copied().filter(|r| state.doc.scene().contains(*r)).collect();
            state.doc.set_selection(&live);
            let tol = state.settings.placement.ground_tolerance();
            let m = mode(state);
            let ghost = match mcp::smart_ground(state, &live, m, tol, true, None, "Smart ground") {
                Ok(r) => {
                    let mut g: [Vec<[glam::DVec3; 2]>; 2] = [Vec::new(), Vec::new()];
                    for mv in r.moves.iter().filter(|m| m.smart()).take(MAX_GHOSTS) {
                        let (a, b) = mcp::ghost_lines(mv);
                        g[0].extend(a);
                        g[1].extend(b);
                    }
                    g
                }
                Err(e) => {
                    state.notify(Severity::Warning, tf!("smartground.failed", e));
                    [Vec::new(), Vec::new()]
                }
            };
            if let Some(o) = state.runtime.health.smart_offer.as_mut() {
                o.ghost = ghost;
                o.previewing = true;
            }
        }
        SmartOfferAction::Apply => {
            state.runtime.health.smart_offer = None;
            match run_on(state, &objs, "Smart ground") {
                Ok(r) => state.notify(Severity::Success, report_text(&r)),
                Err(e) => state.notify(Severity::Warning, tf!("smartground.failed", e)),
            }
            checks.checked = Some(state.doc.content_serial());
            state.runtime.health.recheck = true;
        }
        SmartOfferAction::NotNow | SmartOfferAction::Never => {
            state.runtime.health.smart_offer = None;
            checks.checked = Some(state.doc.content_serial());
        }
    }
}

const MAX_GHOSTS: usize = 256;
const BEFORE: [f32; 4] = [1.0, 0.55, 0.2, 0.9];
const AFTER: [f32; 4] = [0.35, 1.0, 0.45, 1.0];

/// Draws the Smart ground preview: the base rings and up axes before (orange) and after (green).
pub(crate) struct SmartGhostLayer;

impl OverlayLayer for SmartGhostLayer {
    fn name(&self) -> &'static str {
        "smart_ground_preview"
    }

    fn add(&self, state: &AppState, view: &ViewInfo, out: &mut Overlay) {
        let Some(o) = state.runtime.health.smart_offer.as_ref().filter(|o| o.previewing) else { return };
        for (lines, color) in [(&o.ghost[0], BEFORE), (&o.ghost[1], AFTER)] {
            for [a, b] in lines {
                thick_line_on_top(out, view, *a, *b, color);
            }
        }
    }
}

pub(crate) const TR: TrTable = &[
    (
        "smartground.done",
        "Smart ground: {0} props seated on the slope ({1} leaned), {2} small props lowered, {3} lifted",
        "Pose intelligente : {0} props calés dans la pente ({1} inclinés), {2} petits props descendus, {3} remontés",
    ),
    (
        "smartground.skipped",
        "; {0} left alone (far from the surface, already leaning or in the 3D skybox)",
        "; {0} laissés tels quels (loin de la surface, déjà inclinés ou dans la skybox 3D)",
    ),
    ("smartground.failed", "Smart ground failed: {0}", "La pose intelligente a échoué : {0}"),
    ("smartground.nothing", "Nothing to smart ground", "Rien à poser intelligemment"),
];

#[cfg(test)]
mod tests {
    use glam::DVec3;
    use hp_shape::{ModelShape, TriMesh};

    use super::*;

    fn tree(path: &str) -> ModelShape {
        // A trunk of radius 8 on a root flare of radius 40 (bottom band), 400 units tall.
        let mut m = TriMesh::convex_box(DVec3::new(-40.0, -40.0, 0.0), DVec3::new(40.0, 40.0, 2.0), 0);
        m.append(&TriMesh::convex_box(DVec3::new(-8.0, -8.0, 2.0), DVec3::new(8.0, 8.0, 400.0), 0));
        ModelShape { path: path.to_owned(), render: m, ..ModelShape::default() }
    }

    fn ramp(path: &str, deg: f64) -> ModelShape {
        // A wedge 2048 wide sloping down toward +x through z = 0 at x = 0.
        let t = deg.to_radians().tan();
        let p = |x: f64, y: f64, z: f64| DVec3::new(x, y, z);
        let (x0, x1, y0, y1) = (-1024.0, 1024.0, -1024.0, 1024.0);
        let bottom = -1024.0 * t - 64.0;
        let top = |x: f64| -x * t;
        let mut m = TriMesh::new();
        let a = [p(x0, y0, bottom), p(x1, y0, bottom), p(x1, y0, top(x1)), p(x0, y0, top(x0))];
        let b = a.map(|v| v + DVec3::new(0.0, y1 - y0, 0.0));
        m.add_polygon_facing(&a, DVec3::NEG_Y, 0);
        m.add_polygon_facing(&b, DVec3::Y, 0);
        m.add_polygon_facing(&[a[0], a[1], b[1], b[0]], DVec3::NEG_Z, 0);
        m.add_polygon_facing(&[a[3], a[2], b[2], b[3]], DVec3::new(t, 0.0, 1.0), 0);
        m.add_polygon_facing(&[a[1], a[2], b[2], b[1]], DVec3::X, 0);
        m.add_polygon_facing(&[a[0], a[3], b[3], b[0]], DVec3::NEG_X, 0);
        m.closed = true;
        ModelShape { path: path.to_owned(), render: m, ..ModelShape::default() }
    }

    #[test]
    fn the_suggestion_runs_off_the_ui_thread_and_only_after_edits() {
        let t = "models/hp_test/sg_bg_tree.mdl";
        let g = "models/hp_test/sg_bg_ramp.mdl";
        crate::dispatch::mcp::pin_shape(t, 0, tree(t));
        crate::dispatch::mcp::pin_shape(g, 0, ramp(g, 30.0));
        let mut state = hp_app::testing::test_state();
        state.doc = hp_editor::Document::new_empty();
        state.doc.set_path(Some(std::path::PathBuf::from("smart_ground_suggestion_test.vmf")));
        let kv = |m: &str| [("model".to_owned(), m.to_owned())];
        state.doc.create_point_entity("prop_static", DVec3::ZERO, &kv(g)).expect("ground");
        let id = state.doc.create_point_entity("prop_static", DVec3::new(0.0, 0.0, 0.0), &kv(t)).expect("tree");
        let mut checks = SmartChecks::default();
        // Not due yet: the interval has not passed.
        assert!(!checks.tick(&mut state));
        assert_eq!(checks.runs, 0);
        checks.force();
        let start = Instant::now();
        while state.runtime.health.smart_offer.is_none() {
            checks.tick(&mut state);
            assert!(start.elapsed() < Duration::from_secs(20), "no suggestion");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(state.runtime.health.smart_offer.as_ref().unwrap().ids, vec![id]);
        HealthRuntime::answer_smart_offer(&mut state, SmartOfferAction::Preview);
        checks.tick(&mut state);
        let offer = state.runtime.health.smart_offer.clone().expect("the preview keeps the prompt");
        assert!(offer.previewing && !offer.ghost[1].is_empty());
        assert_eq!(state.doc.selection().objects.iter().copied().collect::<Vec<_>>(), vec![ObjRef::Entity(id)]);
        HealthRuntime::answer_smart_offer(&mut state, SmartOfferAction::NotNow);
        checks.tick(&mut state);
        assert!(state.runtime.health.smart_offer.is_none());
        // Unchanged map: no new analysis even when due.
        state.runtime.health.automation.task_ran_at("smart_ground", Instant::now() - Duration::from_secs(3600));
        for _ in 0..5 {
            checks.tick(&mut state);
        }
        assert_eq!(checks.runs, 1, "an unchanged map is not analysed again");
        // Apply from a new suggestion after an edit.
        state.doc.translate(&[ObjRef::Entity(id)], DVec3::new(0.0, 0.0, 1.0)).expect("edit");
        let start = Instant::now();
        while state.runtime.health.smart_offer.is_none() {
            checks.tick(&mut state);
            assert!(start.elapsed() < Duration::from_secs(20), "no suggestion after the edit");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(checks.runs, 2);
        let before = state.doc.history_len();
        HealthRuntime::answer_smart_offer(&mut state, SmartOfferAction::Apply);
        checks.tick(&mut state);
        assert_eq!(state.doc.history_len().0, before.0 + 1, "one undo step");
        let e = state.doc.scene().entity(id).unwrap();
        let a = e.entity.get("angles").unwrap_or("0 0 0").to_owned();
        assert!(e.entity.origin().unwrap().z < -20.0, "sunk into the slope");
        assert_ne!(a.trim(), "0 0 0", "leaned");
        let vg = state.doc.visgroup_by_name(mcp::SMART_VISGROUP).expect("visgroup");
        assert_eq!(state.doc.visgroup_members(vg), [ObjRef::Entity(id)]);
        // Don't ask again for this map.
        state.doc.translate(&[ObjRef::Entity(id)], DVec3::new(0.0, 0.0, 30.0)).expect("edit");
        state.runtime.health.smart_offer = Some(SmartOffer { ids: vec![id], ..SmartOffer::default() });
        HealthRuntime::answer_smart_offer(&mut state, SmartOfferAction::Never);
        checks.tick(&mut state);
        assert!(state.runtime.health.smart_mute.never);
        checks.force();
        assert!(!checks.tick(&mut state), "muted for this map");
        let saved: hp_app::runtime::SmartGroundMute = state.sidecar.get();
        assert!(saved.never, "kept in the sidecar");
    }

    #[test]
    fn the_interval_setting_turns_it_off() {
        let mut state = hp_app::testing::test_state();
        state.settings.placement.smart_ground_interval = 0;
        let mut checks = SmartChecks::default();
        checks.since = Some(Instant::now() - Duration::from_secs(36000));
        assert!(!checks.tick(&mut state));
        assert_eq!(checks.runs, 0);
    }
}
