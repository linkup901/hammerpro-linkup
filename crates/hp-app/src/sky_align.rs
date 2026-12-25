//! CSEET: 3D skybox alignment for the open map, shared by the window, the MCP tools and the problem check:
//! `hp_editor::sky_align` with the game's models and the instances of the map.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};

use hp_editor::sky_align::{
    self as core, FindingKind, FindingSeverity, PlacedInstance, PropShape, SkyAlignError, SkyAlignOptions, SkyAlignReport, SkyFixKind, SkyFixPlan,
    SkyFixRequest, SkyScene,
};
use hp_editor::{Problem, Severity};

use crate::AppState;

type ShapeMap = HashMap<(String, u32), Option<Arc<PropShape>>>;
static SHAPES: Mutex<Option<(u64, ShapeMap)>> = Mutex::new(None);

/// The render mesh of a model, read from the game content once.
pub fn load_shape(fs: Option<&hp_fs::GameFs>, model: &str, body: u32) -> Option<PropShape> {
    let fs = fs?;
    let generation = fs.generation();
    let key = (model.trim().replace('\\', "/").to_ascii_lowercase(), body);
    {
        let mut g = SHAPES.lock().unwrap_or_else(PoisonError::into_inner);
        let (have, map) = g.get_or_insert_with(|| (generation, ShapeMap::new()));
        if *have != generation {
            *have = generation;
            map.clear();
        }
        if let Some(s) = map.get(&key) {
            return s.as_deref().cloned();
        }
    }
    let shape = hp_shape::load_shape(&key.0, |p| fs.read(p), body)
        .ok()
        .map(|s| Arc::new(PropShape { tris: (0..s.render.tris.len()).map(|i| s.render.tri(i)).collect() }));
    let mut g = SHAPES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((have, map)) = g.as_mut()
        && *have == generation
    {
        map.insert(key, shape.clone());
    }
    shape.as_deref().cloned()
}

/// One analysis, ready to run on any thread.
#[derive(Clone)]
pub struct SkyAlignJob {
    pub scene: SkyScene,
    pub opts: SkyAlignOptions,
    /// `Document::scene_revision` the copy was made at.
    pub revision: u64,
    fs: Option<hp_fs::GameFs>,
}

impl SkyAlignJob {
    /// Copies what is needed out of the open map (UI thread, fast).
    pub fn new(state: &AppState, opts: &SkyAlignOptions) -> Result<Self, SkyAlignError> {
        let instances = placed_instances(state);
        let known = std::cell::RefCell::new(HashMap::<String, bool>::new());
        let fs = state.assets.fs();
        let water = |m: &str| *known.borrow_mut().entry(m.to_owned()).or_insert_with(|| is_water(fs, m));
        Ok(Self {
            scene: core::collect(&state.doc, opts, &instances, &water)?,
            opts: opts.clone(),
            revision: state.doc.scene_revision(),
            fs: state.assets.fs().cloned(),
        })
    }

    pub fn run(&self, cancel: &AtomicBool) -> Result<SkyAlignReport, SkyAlignError> {
        let fs = self.fs.as_ref();
        core::analyse(&self.scene, &self.opts, &|m, b| load_shape(fs, m, b), cancel)
    }

    /// Plans a repair from this job's report (`state` must still be at `revision`).
    pub fn plan(&self, state: &AppState, report: &SkyAlignReport, req: &SkyFixRequest) -> SkyFixPlan {
        let fs = self.fs.as_ref();
        let mut req = req.clone();
        if req.kind == SkyFixKind::PlantProps && req.only.is_empty() {
            req.only = new_tiles(state, VISGROUP);
        }
        core::plan_fix(&state.doc, &self.scene, report, &req, &|m, b| load_shape(fs, m, b))
    }
}

/// The sky tiles that earlier repairs put into `visgroup`.
fn new_tiles(state: &AppState, visgroup: &str) -> Vec<hp_editor::ObjRef> {
    let doc = &state.doc;
    let Some(v) = doc.visgroup_by_name(visgroup) else { return Vec::new() };
    let tile = |o: &hp_editor::ObjRef| matches!(o, hp_editor::ObjRef::Solid(id) if doc.scene().solid(*id).is_some_and(|n| n.has_disp()));
    doc.visgroup_members(v).into_iter().filter(tile).collect()
}

/// Water by the material itself (shader, `$surfaceprop`), by its name when the material cannot be read.
fn is_water(fs: Option<&hp_fs::GameFs>, material: &str) -> bool {
    match fs.and_then(|f| f.material(material)) {
        Some(m) => m.is_water() || m.surface_prop().is_some_and(|s| s.eq_ignore_ascii_case("water")),
        None => core::water_by_name(material),
    }
}

/// What the instances of the map place in it.
fn placed_instances(state: &AppState) -> Vec<PlacedInstance> {
    let main = crate::runtime::instances::main_map();
    let cache = crate::runtime::instances::InstanceCache::shared();
    let mut out = Vec::new();
    for n in state.doc.scene().entities().values() {
        if !hp_editor::instances::is_instance(&n.entity) {
            continue;
        }
        let exp = crate::runtime::instances::expand_one(&cache, &n.entity, main.as_deref(), state.assets.fgd(), true);
        let mut p = PlacedInstance { entity: n.entity.id, ..Default::default() };
        for piece in &exp.pieces {
            p.solids.extend(piece.world_solids(true));
            for mut e in piece.entities(None, true) {
                if e.solids.is_empty() {
                    p.entities.push(e);
                } else {
                    p.solids.append(&mut e.solids);
                }
            }
        }
        out.push(p);
    }
    out
}

/// An analysis running on its own thread. Dropping it cancels it.
pub struct SkyAlignRun {
    pub job: Arc<SkyAlignJob>,
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<Result<SkyAlignReport, SkyAlignError>>,
}

impl SkyAlignRun {
    /// `wake` is called when the result is there (for example `ctx.request_repaint()`).
    pub fn start(job: SkyAlignJob, wake: impl FnOnce() + Send + 'static) -> Self {
        let job = Arc::new(job);
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (j, c) = (Arc::clone(&job), Arc::clone(&cancel));
        std::thread::spawn(move || {
            let _ = tx.send(j.run(&c));
            wake();
        });
        Self { job, cancel, rx }
    }

    /// The result, once.
    pub fn poll(&self) -> Option<Result<SkyAlignReport, SkyAlignError>> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(SkyAlignError::Cancelled)),
        }
    }
}

impl Drop for SkyAlignRun {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// What [`repair_all`] did, repair by repair.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RepairAll {
    /// (repair, objects changed), in the order they ran.
    pub steps: Vec<(SkyFixKind, usize)>,
    pub skipped: Vec<(Option<hp_editor::ObjRef>, hp_editor::sky_align::SkyFixSkip)>,
    pub before: Option<SkyAlignReport>,
    pub after: Option<SkyAlignReport>,
}

/// Every repair in the order that suits them, again until nothing changes any more (at most `ROUNDS` times), as one
/// undo step `label`. `cliffs` also smooths steep sky ground near the map. With `apply` false the map is put back afterwards: a preview with real results.
pub fn repair_all(
    state: &mut AppState,
    opts: &SkyAlignOptions,
    visgroup: Option<&str>,
    label: &str,
    cliffs: bool,
    apply: bool,
) -> Result<RepairAll, String> {
    repair_all_with(state, opts, visgroup, label, RepairOptions { cliffs, ..RepairOptions::default() }, apply)
}

/// Choices of [`repair_all_with`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RepairOptions {
    /// Also smooth steep sky ground near the map.
    pub cliffs: bool,
    /// Plant the new sky tiles like the ground around them.
    pub plant: bool,
}

/// [`repair_all`] with every choice. [`SkyFixKind::ExtendMapWater`] is no choice here: it adds brushes to the playable
/// map, so it only ever runs when it is asked for by itself.
pub fn repair_all_with(
    state: &mut AppState,
    opts: &SkyAlignOptions,
    visgroup: Option<&str>,
    label: &str,
    choice: RepairOptions,
    apply: bool,
) -> Result<RepairAll, String> {
    if state.doc.in_transaction() {
        return Err("another edit is still open".to_owned());
    }
    state.doc.begin(label.to_owned());
    let done = repair_steps(state, opts, visgroup, label, choice);
    if done.is_ok() && apply {
        state.doc.commit();
    } else {
        state.doc.cancel();
    }
    done
}

const ROUNDS: usize = 4;

fn repair_steps(
    state: &mut AppState,
    opts: &SkyAlignOptions,
    visgroup: Option<&str>,
    label: &str,
    choice: RepairOptions,
) -> Result<RepairAll, String> {
    let mut out = RepairAll::default();
    let go = AtomicBool::new(false);
    // A closer look along the edge than the check itself needs.
    let fine = SkyAlignOptions { edge_step: opts.edge_step.min(64.0), ..opts.clone() };
    out.before = Some(SkyAlignJob::new(state, opts).and_then(|j| j.run(&go)).map_err(|e| e.to_string())?);
    let mut fresh: Option<(SkyAlignJob, SkyAlignReport)> = None;
    for round in 0..ROUNDS {
        let mut changed = 0;
        out.skipped.clear();
        for kind in [
            SkyFixKind::OffsetCamera,
            // Sunk ground beside the map first: new tiles take their height from the ground around them.
            SkyFixKind::MatchEdge,
            SkyFixKind::FillHoles,
            SkyFixKind::MatchWater,
            SkyFixKind::MatchEdge,
            SkyFixKind::RemoveInsideProps,
            SkyFixKind::DropProps,
        ] {
            let (job, report) = match fresh.take() {
                Some(f) => f,
                None => {
                    let job = SkyAlignJob::new(state, &fine).map_err(|e| e.to_string())?;
                    let report = job.run(&go).map_err(|e| e.to_string())?;
                    (job, report)
                }
            };
            if kind == SkyFixKind::OffsetCamera && report.worst(FindingKind::WrongScaleOrCamera).is_none() {
                fresh = Some((job, report));
                continue;
            }
            let plan = job.plan(state, &report, &SkyFixRequest { cliffs: choice.cliffs, ..SkyFixRequest::new(kind) });
            out.skipped.extend(plan.skipped.iter().copied());
            let n = state.doc.apply_sky_fix(&plan, label, visgroup).map_err(|e| e.to_string())?;
            if n > 0 {
                changed += n;
                out.steps.push((kind, n));
            } else {
                fresh = Some((job, report));
            }
        }
        if changed == 0 || round + 1 == ROUNDS {
            break;
        }
    }
    // Once more at the points the check itself looks at.
    let job = SkyAlignJob::new(state, opts).map_err(|e| e.to_string())?;
    let report = job.run(&go).map_err(|e| e.to_string())?;
    let left = |f: &core::Finding| {
        f.severity > FindingSeverity::Low
            && matches!(f.kind, FindingKind::SkyAboveWorld | FindingKind::StepUp | FindingKind::StepDown | FindingKind::SkyCliff)
    };
    if report.findings.iter().any(left) {
        for kind in [SkyFixKind::MatchEdge, SkyFixKind::DropProps] {
            let job = SkyAlignJob::new(state, opts).map_err(|e| e.to_string())?;
            let report = job.run(&go).map_err(|e| e.to_string())?;
            let plan = job.plan(state, &report, &SkyFixRequest { cliffs: choice.cliffs, ..SkyFixRequest::new(kind) });
            let n = state.doc.apply_sky_fix(&plan, label, visgroup).map_err(|e| e.to_string())?;
            if n > 0 {
                out.steps.push((kind, n));
            }
        }
    }
    let tiles = visgroup.map(|v| new_tiles(state, v)).unwrap_or_default();
    if choice.plant && !tiles.is_empty() {
        let kind = SkyFixKind::PlantProps;
        let job = SkyAlignJob::new(state, &fine).map_err(|e| e.to_string())?;
        let report = job.run(&go).map_err(|e| e.to_string())?;
        let plan = job.plan(state, &report, &SkyFixRequest { only: tiles, ..SkyFixRequest::new(kind) });
        out.skipped.extend(plan.skipped.iter().copied());
        let n = state.doc.apply_sky_fix(&plan, label, visgroup).map_err(|e| e.to_string())?;
        if n > 0 {
            out.steps.push((kind, n));
        }
    }
    out.after = Some(SkyAlignJob::new(state, opts).and_then(|j| j.run(&go)).map_err(|e| e.to_string())?);
    Ok(out)
}

/// The row of this check in Checks and automation.
pub const CHECK_ID: &str = "sky_alignment";
/// Visgroup of new sky tiles.
pub const VISGROUP: &str = "Sky alignment";
/// Objects a problem row selects.
const MAX_OBJECTS: usize = 256;

fn code(k: FindingKind) -> &'static str {
    match k {
        FindingKind::WrongScaleOrCamera => "sky_align_wrong_scale_or_camera",
        FindingKind::Gap => "sky_align_gap",
        FindingKind::HoleInSky => "sky_align_hole_in_sky",
        FindingKind::StepUp => "sky_align_step_up",
        FindingKind::StepDown => "sky_align_step_down",
        FindingKind::SkyCliff => "sky_align_sky_cliff",
        FindingKind::SkyAboveWorld => "sky_align_sky_above_world",
        FindingKind::UnsewnSkySeam => "sky_align_unsewn_sky_seam",
        FindingKind::FloatingSkyProp => "sky_align_floating_sky_prop",
        FindingKind::SunkSkyProp => "sky_align_sunk_sky_prop",
        FindingKind::MisplacedSkyProp => "sky_align_misplaced_sky_prop",
        FindingKind::SkyPropInsideMap => "sky_align_sky_prop_inside_map",
        FindingKind::WaterBreak => "sky_align_water_break",
        FindingKind::SkyBelowHorizon => "sky_align_sky_below_horizon",
        FindingKind::SkyInFrontOfMap => "sky_align_sky_in_front_of_map",
        FindingKind::OutsideRoom => "sky_align_outside_room",
    }
}

/// The report as problem rows: one per kind, with the number of places and the worst of them. Kinds with only
/// low findings (hardly ever seen by a player) are left to the report itself.
pub fn problems(r: &SkyAlignReport) -> Vec<Problem> {
    let mut out = Vec::new();
    for k in FindingKind::ALL {
        let list: Vec<_> = r.findings.iter().filter(|f| f.kind == k && f.severity > FindingSeverity::Low).collect();
        let Some(worst) = list.first() else { continue };
        let severity = if worst.severity == FindingSeverity::High { Severity::Warning } else { Severity::Info };
        let mut objects = Vec::new();
        for o in list.iter().flat_map(|f| f.objects.iter()) {
            if objects.len() < MAX_OBJECTS && !objects.contains(o) {
                objects.push(*o);
            }
        }
        let value = format!("{:.0}", worst.value);
        let p = worst.world_pos;
        let at = format!("{:.0} {:.0} {:.0}", p.x, p.y, p.z);
        let message = format!(
            "3D skybox alignment: {} ({} places, worst {value} at {at})",
            k.name().replace('_', " "),
            list.len()
        );
        out.push(Problem::new(severity, code(k), message, objects, false).with_args(vec![
            list.len().to_string(),
            value,
            at,
        ]));
    }
    out
}

/// Runs the check now, on this thread (MCP `get_problems`).
pub fn check_now(state: &mut AppState) {
    let serial = state.doc.content_serial();
    if !crate::automation::layers(state).check(CHECK_ID).enabled {
        state.runtime.health.set_sky_align(Vec::new(), None);
        return;
    }
    let found = SkyAlignJob::new(state, &SkyAlignOptions::default())
        .and_then(|j| j.run(&AtomicBool::new(false)))
        .map(|r| problems(&r))
        .unwrap_or_default();
    state.runtime.health.set_sky_align(found, Some(serial));
}
