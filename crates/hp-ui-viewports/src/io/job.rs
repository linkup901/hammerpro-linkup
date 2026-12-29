//! CSEET Sequence Preview: simulates a scene beside the editor. The map is copied, and what the simulation asks the
//! content system (collision models, see-through materials) is collected first, as that part of the editor stays on its
//! own thread.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use glam::DVec3;
use hp_app::AppState;
use hp_app::settings::Settings;
use hp_app::state::{
    AssetStatus, AssetsApi, CollisionTriangles, Gfx, ImportOptions, MaterialInfo, ModelState, PreviewCamera,
    SceneOptions, ThumbState,
};
use hp_seq::actor::AnimSource;
use hp_seq::script::is_npc;
use hp_vmf::{Entity, Id};

use super::run::{SceneRunOptions, run_scene_watched};
use super::surroundings::Surroundings;
use super::timeline::{Timeline, build};
use crate::player;

/// Props this near to a place of the scene can be in the way.
const REACH: f64 = 3072.0;
/// Models that are not there by then are left out.
const PATIENCE: Duration = Duration::from_secs(20);

/// The answers of the content system that a simulation needs.
struct Snapshot {
    anim: Option<Arc<dyn AnimSource + Send + Sync>>,
    collision: HashMap<String, Option<CollisionTriangles>>,
    bounds: HashMap<Id, hp_geom::Aabb>,
    fs: Option<hp_fs::GameFs>,
    none: Arc<Vec<hp_fs::AssetEntry>>,
}

impl AssetsApi for Snapshot {
    fn status(&self) -> AssetStatus {
        AssetStatus::Ready
    }
    fn fs(&self) -> Option<&hp_fs::GameFs> {
        self.fs.as_ref()
    }
    fn fgd(&self) -> Option<&hp_fgd::ResolvedFgd> {
        None
    }
    fn generation(&self) -> u64 {
        1
    }
    fn remount(&mut self, _settings: &Settings) {}
    fn reload_fgd(&mut self, _settings: &Settings) {}
    fn materials(&self) -> Arc<Vec<hp_fs::AssetEntry>> {
        self.none.clone()
    }
    fn models(&self) -> Arc<Vec<hp_fs::AssetEntry>> {
        self.none.clone()
    }
    fn sounds(&self) -> Arc<Vec<hp_fs::AssetEntry>> {
        self.none.clone()
    }
    fn source_label(&self, _source: u32) -> String {
        String::new()
    }
    fn material_info(&mut self, _name: &str) -> Option<Arc<MaterialInfo>> {
        None
    }
    fn thumbnail(&mut self, _ctx: &egui::Context, _name: &str) -> ThumbState {
        ThumbState::Missing
    }
    fn model_info(&mut self, _path: &str) -> ModelState {
        ModelState::Loading
    }
    fn anim_source(&self) -> Option<Arc<dyn AnimSource + Send + Sync>> {
        self.anim.clone()
    }
    fn collision_triangles(&mut self, path: &str) -> Option<Option<CollisionTriangles>> {
        Some(self.collision.get(path).cloned().flatten())
    }
    fn model_preview(
        &mut self,
        _gfx: &mut Gfx,
        _path: &str,
        _camera: &PreviewCamera,
        _size_px: [u32; 2],
    ) -> Option<egui::TextureId> {
        None
    }
    fn entity_bounds(&self, entity: &Entity) -> Option<hp_geom::Aabb> {
        self.bounds.get(&entity.id).copied()
    }
    fn invalidate_material(&mut self, _name: &str) {}
    fn import_images(&mut self, _files: &[PathBuf], _opts: &ImportOptions) -> Vec<Result<String, String>> {
        Vec::new()
    }
    fn begin_frame(&mut self, _ctx: &egui::Context, _gfx: Option<&mut Gfx>) {}
    fn sync_scene(&mut self, _doc: &mut hp_editor::Document, _gfx: &mut Gfx, _opts: &SceneOptions) {}
    fn render_material_id(&mut self, _name: &str) -> hp_render::MaterialId {
        Default::default()
    }
    fn status_line(&self) -> Option<String> {
        None
    }
}

/// Collects what the simulation needs, over as many frames as the content system takes.
pub struct Preparation {
    options: SceneRunOptions,
    around: Surroundings,
    models: Vec<String>,
    since: Instant,
}

impl Preparation {
    pub fn new(state: &AppState, options: SceneRunOptions) -> Preparation {
        let entities = state.doc.scene().entities();
        let acts = |e: &Entity| {
            is_npc(&e.classname)
                || matches!(e.classname.to_ascii_lowercase().as_str(), "scripted_sequence" | "env_entity_maker")
        };
        let mut places: Vec<DVec3> = options.player.iter().map(|p| p.feet).collect();
        places.extend(entities.values().map(|n| &n.entity).filter(|e| acts(e)).filter_map(Entity::origin));
        let models: HashSet<String> = player::solid_prop_models(state)
            .into_iter()
            .filter(|(at, _)| places.iter().any(|p| p.distance(*at) < REACH))
            .map(|(_, model)| model)
            .collect();
        Preparation {
            options,
            around: Surroundings::default(),
            models: models.into_iter().collect(),
            since: Instant::now(),
        }
    }

    /// True when everything is there, or nothing more is worth waiting for. Call it every frame until then.
    pub fn poll(&mut self, state: &mut AppState) -> bool {
        self.around.collect(state);
        (self.models_ready(state) && self.around.complete(state)) || self.since.elapsed() > PATIENCE
    }

    fn models_ready(&self, state: &mut AppState) -> bool {
        let mut missing = 0;
        for m in &self.models {
            missing += usize::from(state.assets.collision_triangles(m).is_none());
        }
        missing == 0
    }

    /// Waits for the models on this thread. New materials only come with the next frame, so those are not waited for.
    pub fn wait(&mut self, state: &mut AppState) {
        while !self.models_ready(state) && self.since.elapsed() < PATIENCE {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.around.collect(state);
    }

    pub fn into_surroundings(self) -> Surroundings {
        self.around
    }

    pub fn start(mut self, state: &mut AppState, wake: impl Fn() + Send + 'static) -> SceneJob {
        let collision =
            self.models.iter().map(|m| (m.clone(), state.assets.collision_triangles(m).flatten())).collect();
        let entities = state.doc.scene().entities().values().map(|n| &n.entity);
        let bounds = entities.filter(|e| e.get("model").is_some_and(|m| !m.trim().is_empty()));
        let bounds = bounds.filter_map(|e| Some((e.id, state.entity_bounds(e)?))).collect();
        let assets = Snapshot {
            anim: state.assets.anim_source(),
            collision,
            bounds,
            fs: state.assets.fs().cloned(),
            none: Arc::default(),
        };
        self.around.freeze();
        let map = state.doc.to_map();
        let settings = state.settings.clone();
        let (options, around) = (self.options, self.around);
        let (send, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicU32::new(0));
        let (stop, shown) = (Arc::clone(&cancel), Arc::clone(&progress));
        let work = move || {
            let mut state = AppState::new(settings, Box::new(assets));
            state.doc = hp_editor::Document::from_map(map);
            let length = options.seconds.max(0.05);
            let run = run_scene_watched(&mut state, &options, around, &mut |time| {
                shown.store(((time / length) * 1000.0) as u32, Ordering::Relaxed);
                !stop.load(Ordering::Relaxed)
            });
            let _ = send.send(run.map(|run| build(&state, &options, run)));
            wake();
        };
        let spawned = std::thread::Builder::new().name("scene timeline".into()).stack_size(16 << 20).spawn(work);
        SceneJob { rx, cancel, progress, failed: spawned.err().map(|e| e.to_string()) }
    }
}

/// A simulation that runs. Dropping it stops it.
pub struct SceneJob {
    rx: Receiver<Result<Timeline, String>>,
    cancel: Arc<AtomicBool>,
    progress: Arc<AtomicU32>,
    failed: Option<String>,
}

impl SceneJob {
    /// The result, once.
    pub fn poll(&mut self) -> Option<Result<Timeline, String>> {
        if let Some(e) = self.failed.take() {
            return Some(Err(e));
        }
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("the simulation stopped".into())),
        }
    }

    /// From 0 to 1.
    pub fn progress(&self) -> f32 {
        self.progress.load(Ordering::Relaxed) as f32 / 1000.0
    }
}

impl Drop for SceneJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Simulates and waits for the result. For the MCP tools and tests.
pub fn simulate_now(state: &mut AppState, options: &SceneRunOptions) -> Result<Timeline, String> {
    let mut prep = Preparation::new(state, options.clone());
    prep.wait(state);
    let job = prep.start(state, || {});
    if let Some(e) = &job.failed {
        return Err(e.clone());
    }
    job.rx.recv().unwrap_or_else(|e| Err(e.to_string()))
}
