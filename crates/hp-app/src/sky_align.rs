//! CSEET: 3D skybox alignment for the open map, shared by the window, the MCP tools and the problem check:
//! `hp_editor::sky_align` with the game's models and the instances of the map.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};

use hp_editor::sky_align::{
    self as core, PlacedInstance, PropShape, SkyAlignError, SkyAlignOptions, SkyAlignReport, SkyFixPlan,
    SkyFixRequest, SkyScene,
};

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
        Ok(Self {
            scene: core::collect(&state.doc, opts, &instances)?,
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
        core::plan_fix(&state.doc, &self.scene, report, req, &|m, b| load_shape(fs, m, b))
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
