//! CSEET Deform mode: the document side (the deform block stored on a prop), the background bake
//! (cancelled and restarted when the prop's deform changes, progress in the Deform panel and the
//! status bar, the prop swapped to the baked model in one undo step) and the Deform panel.
//!
//! Storage (non-destructive): `cseet_deform` holds the parameters (hp_deform::DeformParams::to_kv),
//! `cseet_deform_model` the original model, `cseet_deform_baked` the hash of the baked model the
//! prop uses. Editing the deform puts the original model back (the editor previews the deform on it)
//! and queues a new bake; clearing it restores the original model and removes the keys.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crossbeam_channel::Receiver;
use glam::DVec3;
use hp_app::runtime::{DeformBakeRequest, DeformBakeStatus};
use hp_app::{AppState, Severity};
use hp_deform::DeformParams;
use hp_deform::params::KEY_BAKED;
use hp_editor::Id;
use hp_ui_mapping::propper::PreparedProp;
use hp_ui_mapping::propper::deform_bake::{self, BakePlan};

use crate::app::HammerProApp;

/// `$maxconvexpieces` used by bakes.
pub(crate) const MAX_PIECES: usize = hp_deform::limits::DEFAULT_MAX_CONVEX_PIECES;
/// A bake that takes longer is stopped.
const BAKE_TIMEOUT_S: u64 = 600;

pub(crate) const UNDO_SWAP: &str = "Use baked deform model";

pub(crate) use hp_app::deform::{clear_deform, prop, request_bake, set_deform, stored};

/// The original model of a prop (`models/....mdl`).
pub(crate) fn original(e: &hp_vmf::Entity) -> String {
    deform_bake::original_model(e)
}

/// True when the prop uses its baked model (and that bake matches the stored deform).
pub(crate) fn is_baked(e: &hp_vmf::Entity) -> bool {
    let Some(p) = stored(e) else { return false };
    let model = deform_bake::mdl_path(e.get("model").unwrap_or_default());
    model != original(e) && e.get(KEY_BAKED).is_some_and(|h| h == format!("{:016x}", p.bake_hash(&original(e))))
}

/// Local bounds of a prop's original model (read from the game content).
pub(crate) fn model_bounds(state: &AppState, e: &hp_vmf::Entity) -> Result<(DVec3, DVec3), String> {
    let fs = state.assets.fs().ok_or("the game content is not loaded")?;
    let src = deform_bake::load_source(fs, &original(e), e)?;
    Ok(src.bounds())
}

pub(crate) fn status_of(state: &AppState, id: Id) -> Option<&DeformBakeStatus> {
    state.runtime.lab.deform.status.iter().find(|s| s.prop == id)
}

fn set_status(state: &mut AppState, s: DeformBakeStatus) {
    let list = &mut state.runtime.lab.deform.status;
    list.retain(|x| x.prop != s.prop);
    list.push(s);
    if list.len() > 64 {
        list.remove(0);
    }
}

type Built = Result<(BakePlan, PreparedProp), String>;

struct Running {
    prop: Id,
    hash: u64,
    params: DeformParams,
    cancel: Arc<AtomicBool>,
    progress: Arc<Mutex<(f32, String)>>,
    rx: Receiver<(Vec<(Severity, String)>, Built)>,
    started: Instant,
    swap: bool,
    destination: PathBuf,
}

#[derive(Default)]
pub(crate) struct DeformJobs {
    running: Option<Running>,
    pending: Vec<DeformBakeRequest>,
    panel: super::deform_panel::DeformPanel,
}

fn severity(s: hp_compile::Severity) -> Severity {
    match s {
        hp_compile::Severity::Info => Severity::Info,
        hp_compile::Severity::Success => Severity::Success,
        hp_compile::Severity::Warning => Severity::Warning,
        hp_compile::Severity::Error => Severity::Error,
    }
}

/// The model compiler for bakes: the configured one (Settings > Compile > Model compiler), else the
/// studiomdl of the engine the active mod profile runs on (its engine root's bin, e.g. Source SDK
/// Base 2013 Singleplayer\bin for a mod outside sourcemods), else the game folder's parent bin.
pub(crate) fn model_compiler(state: &AppState) -> Result<PathBuf, String> {
    let first = hp_app::model_compiler::resolve(&state.settings);
    if first.is_ok() || hp_app::model_compiler::custom(&state.settings).is_some() {
        return first;
    }
    let fs = state.assets.fs();
    let roots = [fs.and_then(|f| f.root()), fs.and_then(|f| f.game_dir()).and_then(std::path::Path::parent)];
    roots
        .into_iter()
        .flatten()
        .find_map(hp_app::model_compiler::studiomdl_exe)
        .ok_or_else(|| first.err().unwrap_or_default())
}

/// Where bakes go when no destination is given: the game (mod) folder.
pub(crate) fn default_destination(state: &AppState) -> Option<PathBuf> {
    state.assets.fs().and_then(|fs| fs.game_dir()).map(PathBuf::from)
}

/// Runs a bake on this thread (MCP gate and tests). `params` None = undeformed round trip.
pub(crate) fn bake_blocking(
    fs: &hp_fs::GameFs,
    entity: &hp_vmf::Entity,
    params: Option<&DeformParams>,
    destination: PathBuf,
    model_name: Option<String>,
    exe: &std::path::Path,
    args: &str,
    cancel: Option<&AtomicBool>,
    progress: Option<&Mutex<(f32, String)>>,
) -> (Vec<(Severity, String)>, Built) {
    let mut lines = Vec::new();
    let note = |f: f32, s: &str| {
        if let Some(p) = progress
            && let Ok(mut g) = p.lock()
        {
            *g = (f, s.to_owned());
        }
    };
    note(0.05, "reading the model");
    let plan = match deform_bake::plan_bake(fs, entity, params, destination, MAX_PIECES, model_name) {
        Ok(p) => p,
        Err(e) => return (lines, Err(e)),
    };
    note(0.3, "compiling (studiomdl)");
    let mut count = 0usize;
    let limits = hp_ui_mapping::propper::combine::BuildLimits {
        timeout: Some(std::time::Duration::from_secs(BAKE_TIMEOUT_S)),
        cancel,
        finish: None,
    };
    let built = hp_ui_mapping::propper::combine::build_limited(fs, plan.creation.clone(), exe, args, &limits, &mut |s, line| {
        count += 1;
        let f = 0.3 + 0.65 * (1.0 - (-(count as f32) / 80.0).exp());
        note(f, "compiling (studiomdl)");
        lines.push((severity(s), line));
    });
    note(1.0, "done");
    (lines, built.map(|prepared| (plan, prepared)))
}

/// Mounts a destination folder so the baked model is found (extra game folder when it is not the game).
pub(crate) fn mount_destination(state: &mut AppState, dest: &std::path::Path) {
    let game = state.assets.fs().and_then(|fs| fs.game_dir()).map(PathBuf::from);
    if game.as_deref() != Some(dest) && !state.settings.game.extra_game_dirs.iter().any(|d| d == dest) {
        state.settings.game.extra_game_dirs.push(dest.to_path_buf());
        state.settings_dirty = true;
    }
    state.assets.remount(&state.settings);
}

/// Swaps prop `id` to baked `model` (one undo step) when its deform still has `hash`.
pub(crate) fn swap_to_baked(state: &mut AppState, id: Id, model: &str, hash: u64) -> Result<bool, String> {
    let e = prop(state, id)?;
    let Some(p) = stored(&e) else { return Ok(false) };
    if p.bake_hash(&original(&e)) != hash {
        return Ok(false);
    }
    let path = format!("models/{}.mdl", model.trim_start_matches("models/").trim_end_matches(".mdl"));
    state
        .doc
        .transaction(UNDO_SWAP, |doc| {
            doc.edit_entity(id, |e| {
                e.set("model", path.clone());
                e.set(KEY_BAKED, format!("{hash:016x}"));
            })
        })
        .map_err(|e| e.to_string())?;
    Ok(true)
}

fn start(app: &mut HammerProApp, ctx: &egui::Context, jobs: &mut DeformJobs) {
    if jobs.running.is_some() || jobs.pending.is_empty() {
        return;
    }
    let r = jobs.pending.remove(0);
    let state = &mut app.state;
    let entity = match prop(state, r.prop) {
        Ok(e) => e,
        Err(e) => {
            set_status(state, DeformBakeStatus { prop: r.prop, error: Some(e), ..Default::default() });
            return;
        }
    };
    let Some(params) = stored(&entity) else { return };
    if is_baked(&entity) {
        return;
    }
    if hp_compile::sandbox::is_sandboxed() {
        set_status(state, DeformBakeStatus { prop: r.prop, error: Some("automated runs do not compile models".into()), ..Default::default() });
        return;
    }
    let exe = match model_compiler(state) {
        Ok(exe) => exe,
        Err(e) => {
            set_status(state, DeformBakeStatus { prop: r.prop, error: Some(e), ..Default::default() });
            return;
        }
    };
    let Some(fs) = state.assets.fs().cloned() else { return };
    let Some(destination) = r.destination.clone().or_else(|| default_destination(state)) else { return };
    let args = state.settings.compile.model_compiler_args.clone();
    let hash = params.bake_hash(&original(&entity));
    let model = format!("models/{}.mdl", params.baked_model(&original(&entity)));
    let cancel = Arc::new(AtomicBool::new(false));
    let progress = Arc::new(Mutex::new((0.0f32, "starting".to_owned())));
    let (tx, rx) = crossbeam_channel::bounded(1);
    let repaint = ctx.clone();
    let (c2, p2, d2) = (cancel.clone(), progress.clone(), destination.clone());
    let spawned = std::thread::Builder::new().name("hp-deform-bake".into()).spawn(move || {
        let out = bake_blocking(&fs, &entity, Some(&params), d2, None, &exe, &args, Some(&c2), Some(&p2));
        let _ = tx.send(out);
        repaint.request_repaint();
    });
    if let Err(e) = spawned {
        state.notify(Severity::Error, e.to_string());
        return;
    }
    set_status(
        state,
        DeformBakeStatus {
            prop: r.prop,
            model,
            hash,
            stage: "starting".into(),
            running: true,
            destination: Some(destination.clone()),
            ..Default::default()
        },
    );
    jobs.running = Some(Running {
        prop: r.prop,
        hash,
        params,
        cancel,
        progress,
        rx,
        started: Instant::now(),
        swap: r.swap,
        destination,
    });
}

fn poll(app: &mut HammerProApp, jobs: &mut DeformJobs) {
    let Some(run) = jobs.running.as_ref() else { return };
    let state = &mut app.state;
    // A newer edit of the same prop (or the prop gone): cancel, the new request restarts it.
    let current = prop(state, run.prop).ok().and_then(|e| stored(&e).map(|p| p.bake_hash(&original(&e))));
    if current != Some(run.hash) {
        run.cancel.store(true, Ordering::Relaxed);
    }
    let (f, stage) = run.progress.lock().map(|g| g.clone()).unwrap_or_default();
    if let Some(s) = state.runtime.lab.deform.status.iter_mut().find(|s| s.prop == run.prop && s.running) {
        s.fraction = f;
        s.stage = stage;
        s.seconds = run.started.elapsed().as_secs_f32();
    }
    let (lines, built) = match run.rx.try_recv() {
        Ok(v) => v,
        Err(crossbeam_channel::TryRecvError::Empty) => return,
        Err(crossbeam_channel::TryRecvError::Disconnected) => (Vec::new(), Err("the bake stopped".to_owned())),
    };
    let Some(run) = jobs.running.take() else { return };
    for (s, line) in lines {
        state.console.push(s, line);
    }
    let mut status = DeformBakeStatus {
        prop: run.prop,
        hash: run.hash,
        seconds: run.started.elapsed().as_secs_f32(),
        destination: Some(run.destination.clone()),
        fraction: 1.0,
        ..Default::default()
    };
    let _ = run.params;
    match built {
        Ok((plan, _prepared)) => {
            status.model = format!("models/{}.mdl", plan.model);
            status.triangles_before = plan.triangles_before;
            status.triangles_after = plan.triangles_after;
            status.pieces_before = plan.pieces_before;
            status.pieces_after = plan.pieces_after;
            status.collision = plan.collision.name().to_owned();
            status.warnings = plan.warnings.clone();
            status.stage = "baked".into();
            if run.cancel.load(Ordering::Relaxed) {
                status.stage = "outdated (the deform changed)".into();
            } else if run.swap {
                mount_destination(state, &run.destination);
                match swap_to_baked(state, run.prop, &plan.model, run.hash) {
                    Ok(true) => {
                        status.swapped = true;
                        status.stage = "baked and swapped".into();
                        state.log(Severity::Success, format!("Deform: prop {} now uses {}", run.prop, status.model));
                    }
                    Ok(false) => status.stage = "outdated (the deform changed)".into(),
                    Err(e) => status.error = Some(e),
                }
            }
        }
        Err(e) => {
            status.stage = if run.cancel.load(Ordering::Relaxed) { "cancelled".into() } else { "failed".into() };
            if !run.cancel.load(Ordering::Relaxed) {
                state.notify(Severity::Warning, format!("Deform bake failed: {e}"));
                status.error = Some(e);
            }
        }
    }
    set_status(state, status);
}

/// Every frame: new requests (cancelling a running bake of the same prop), the running bake, the panel.
pub(crate) fn tick(app: &mut HammerProApp, ctx: &egui::Context, jobs: &mut DeformJobs) {
    let requests = std::mem::take(&mut app.state.runtime.lab.deform.bake_requests);
    for r in requests {
        if let Some(run) = &jobs.running
            && run.prop == r.prop
        {
            run.cancel.store(true, Ordering::Relaxed);
        }
        jobs.pending.retain(|x| x.prop != r.prop);
        jobs.pending.push(r);
    }
    poll(app, jobs);
    start(app, ctx, jobs);
    if jobs.running.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(150));
    }
    jobs.panel.show(app, ctx);
}

