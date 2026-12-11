//! CSEET compile workers in a batch compile: the pool of slots on other PCs of the network, and the
//! remote half of one map's compile (what is sent, how the plan's paths are rewritten, what comes back).
//!
//! A map is prepared on this PC exactly as for a local compile (content staging, the compile plan). The built-in
//! compiler's geometry, visibility and lighting steps run on the worker with the VMF, the instance files and every
//! material, texture and model the map uses; the BSP comes back and the rest of the plan (packing, copying into the
//! game folder, cubemaps) runs here, one map at a time where the plan says so.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use hp_app::settings::{Settings, WorkerSettings};
use hp_compile::{CompilePlan, Step, StepAction, StepKind};
use hp_workers::client::{Payload, RemoteError, RemoteEvent, RemoteOutcome};
use hp_workers::job::{JOB_DIR, JobFile, RemoteJob, SELF_EXE};
use hp_workers::{auth, status};

/// One slot on another machine.
#[derive(Clone, Debug)]
pub struct PoolSlot {
    pub label: String,
    pub address: String,
    pub password: String,
    pub strength: u64,
    /// lan.
    pub kind: &'static str,
}

/// The machines of a batch besides this PC.
#[derive(Default)]
pub struct Pool {
    pub slots: Vec<PoolSlot>,
    dead: Vec<AtomicBool>,
    pub notes: Vec<String>,
}

impl Pool {
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn usable(&self, i: usize) -> bool {
        self.dead.get(i).is_some_and(|d| !d.load(Ordering::Relaxed))
    }

    pub fn mark_dead(&self, i: usize, why: &str) {
        if let Some(d) = self.dead.get(i) {
            d.store(true, Ordering::Relaxed);
        }
        if let Some(s) = self.slots.get(i) {
            log::warn!("workers: {} drops out: {why}", s.label);
            status::update(&s.address, s.kind, |w| {
                w.state = status::State::Offline;
                w.last_error = Some(why.to_owned());
                w.current = None;
            });
        }
    }

    fn push(&mut self, slot: PoolSlot) {
        self.slots.push(slot);
        self.dead.push(AtomicBool::new(false));
    }
}

pub fn password(s: &WorkerSettings) -> Result<String, String> {
    auth::ensure_password_file(&s.password_path())
}

/// The LAN workers that answer, one slot per worker slot.
pub fn lan_pool(s: &WorkerSettings) -> Pool {
    let mut pool = Pool::default();
    if !s.lan_enabled {
        return pool;
    }
    let pw = match password(s) {
        Ok(p) => p,
        Err(e) => {
            pool.notes.push(format!("workers: {e}"));
            return pool;
        }
    };
    let addrs: Vec<String> = s.lan.iter().filter(|w| w.enabled && !w.address.trim().is_empty()).map(|w| w.address.clone()).collect();
    for st in status::probe_all(&addrs, &pw) {
        match (&st.info, st.state) {
            (Some(info), status::State::Online | status::State::Busy) => {
                let free = info.slots.saturating_sub(st.busy).max(1);
                for k in 0..free {
                    pool.push(PoolSlot {
                        label: if free > 1 { format!("{} #{}", info.name, k + 1) } else { info.name.clone() },
                        address: st.address.clone(),
                        password: pw.clone(),
                        strength: info.strength(),
                        kind: "lan",
                    });
                }
                pool.notes.push(format!("worker {} ({}): {} cores, {} slot(s)", info.name, st.address, info.cores, free));
            }
            _ => pool.notes.push(format!(
                "worker {}: not used ({:?}{})",
                st.address,
                st.state,
                st.last_error.as_deref().map(|e| format!(": {e}")).unwrap_or_default()
            )),
        }
    }
    pool
}

/// The remote half of a prepared compile.
pub struct Built {
    pub job: RemoteJob,
    pub payloads: Vec<Payload>,
    /// Steps of the plan the worker runs (disabled here once the BSP is back).
    pub remote_steps: Vec<usize>,
    /// The cubemap step to run here after the BSP is back (the worker does not build cubemaps).
    pub local_cubemaps: Option<Vec<String>>,
    pub bytes: u64,
}

const PARTIAL_FLAGS: [&str; 3] = ["-onlyents", "-onlyprops", "-embed"];

fn same_file(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    n(a) == n(b)
}

/// Builds the job for the plan's geometry, visibility and lighting steps. Err: this map must compile on this PC
/// (another compiler, partial modes, files the worker cannot get).
pub fn build_job(
    plan: &CompilePlan,
    map: &hp_vmf::Map,
    fs: Option<&hp_fs::GameFs>,
    source_vmf: Option<&Path>,
    materials: &[String],
    models: &[String],
) -> Result<Built, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let remote_steps: Vec<usize> = plan
        .steps
        .iter()
        .enumerate()
        .filter(|(_, s)| s.enabled && matches!(s.action, StepAction::Run) && matches!(s.kind, StepKind::Bsp | StepKind::Vis | StepKind::Rad))
        .map(|(i, _)| i)
        .collect();
    let (Some(&first), Some(&last)) = (remote_steps.first(), remote_steps.last()) else {
        return Err("no compile step to send".into());
    };
    if plan.steps[..first].iter().any(|s| s.enabled) || plan.steps[first..=last].iter().enumerate().any(|(k, s)| s.enabled && !remote_steps.contains(&(first + k))) {
        return Err("the plan has other steps around the compile steps".into());
    }
    let vmf = &plan.vmf_path;
    let name = vmf.file_stem().map(|n| n.to_string_lossy().into_owned()).ok_or("no map name")?;
    let map_arg = vmf.with_extension("").to_string_lossy().into_owned();
    let mut files: Vec<(String, Payload)> = Vec::new();
    let mut steps = Vec::new();
    let mut game_dir: Option<PathBuf> = None;
    let mut local_cubemaps = None;
    for &i in &remote_steps {
        let s = &plan.steps[i];
        if !same_file(&s.exe, &me) {
            return Err("another compiler is set for this game; it runs on this PC".into());
        }
        if !s.args.first().is_some_and(|a| hp_workers::job::ALLOWED_MODES.contains(&a.as_str())) {
            return Err("unknown compiler mode".into());
        }
        let mut args = Vec::new();
        let mut it = s.args.iter().peekable();
        while let Some(a) = it.next() {
            let low = a.to_ascii_lowercase();
            match low.as_str() {
                "-game" | "-vproject" => {
                    let g = it.next().ok_or("-game without a folder")?;
                    game_dir.get_or_insert_with(|| PathBuf::from(g));
                    args.push("-game".to_owned());
                    args.push(format!("{JOB_DIR}/game"));
                }
                "-insert_search_path" | "-gmod" | "-viscache" => {
                    it.next();
                }
                "-wsaddons" | "-serveraddons" => {}
                "-threads" => {
                    it.next();
                }
                "-lights" => {
                    let f = PathBuf::from(it.next().ok_or("-lights without a file")?);
                    let f = if f.is_absolute() { f } else { source_vmf.and_then(Path::parent).unwrap_or(Path::new(".")).join(f) };
                    let fname = f.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or("bad -lights file")?;
                    files.push((format!("work/{fname}"), Payload::File(f)));
                    args.push(a.clone());
                    args.push(format!("{JOB_DIR}/work/{fname}"));
                }
                f if PARTIAL_FLAGS.contains(&f) => return Err(format!("{a} runs on this PC")),
                f if s.kind == StepKind::Rad && (f == hp_compile::BUILD_CUBEMAPS_FLAG || f == "-rtreflections") => {
                    local_cubemaps = plan.cubemap_args.clone();
                    if local_cubemaps.is_none() {
                        return Err("cubemaps are built by the lighting step; this map compiles on this PC".into());
                    }
                }
                _ if *a == map_arg => args.push(format!("{JOB_DIR}/work/{name}")),
                _ if Path::new(a).is_absolute() && a.len() > 3 => return Err(format!("{a} is a file of this PC")),
                _ => args.push(a.clone()),
            }
        }
        if s.kind == StepKind::Rad && local_cubemaps.is_some() && !args.iter().any(|x| x == hp_compile::NO_BUILD_CUBEMAPS_FLAG) {
            let at = args.len().saturating_sub(1);
            args.insert(at, hp_compile::NO_BUILD_CUBEMAPS_FLAG.to_owned());
        }
        let mut st = Step::new(s.kind, SELF_EXE, args);
        st.continue_on_error = s.continue_on_error;
        st.workdir = Some(PathBuf::from(format!("{JOB_DIR}/work")));
        steps.push(st);
    }
    // The VMF (the prepared copy), its .rad file, its instance files.
    files.push((format!("work/{name}.vmf"), Payload::File(vmf.clone())));
    for dir in [vmf.parent(), source_vmf.and_then(Path::parent)].into_iter().flatten() {
        let rad = dir.join(format!("{name}.rad"));
        if rad.is_file() && !files.iter().any(|f| f.0 == format!("work/{name}.rad")) {
            files.push((format!("work/{name}.rad"), Payload::File(rad)));
        }
    }
    collect_instances(map, vmf, source_vmf, &mut files, 0)?;
    // The game folder: a generated gameinfo, the files of the staged folder, every asset the compiler reads.
    files.push(("game/gameinfo.txt".into(), Payload::Bytes(worker_gameinfo(game_dir.as_deref()).into_bytes())));
    if let Some(g) = &game_dir
        && let Ok(rd) = std::fs::read_dir(g)
    {
        for e in rd.flatten() {
            let p = e.path();
            let n = e.file_name().to_string_lossy().to_ascii_lowercase();
            if p.is_file() && n != "gameinfo.txt" && e.metadata().is_ok_and(|m| m.len() < 16 * 1024 * 1024) {
                files.push((format!("game/{n}"), Payload::File(p)));
            }
        }
    }
    if let Some(fs) = fs {
        collect_content(fs, map, &name, materials, models, &mut files);
    }
    // Hash everything; drop duplicates (first wins).
    let mut seen = std::collections::HashSet::new();
    let mut job_files = Vec::new();
    let mut payloads = Vec::new();
    let mut bytes = 0u64;
    for (path, payload) in files {
        if !hp_workers::job::safe_rel(&path) || !seen.insert(path.to_ascii_lowercase()) {
            continue;
        }
        let data = match &payload {
            Payload::File(p) => match std::fs::read(p) {
                Ok(d) => d,
                Err(e) if path.starts_with("work/") => return Err(format!("{}: {e}", p.display())),
                Err(_) => continue,
            },
            Payload::Bytes(b) => b.clone(),
        };
        bytes += data.len() as u64;
        job_files.push(JobFile { path, size: data.len() as u64, sha256: auth::hex(&auth::sha256(&data)) });
        payloads.push(Payload::Bytes(data));
    }
    let mut remote_plan = CompilePlan::new(format!("{JOB_DIR}/work/{name}.vmf"));
    remote_plan.steps = steps;
    remote_plan.stop_on_leak = plan.stop_on_leak;
    remote_plan.modes = plan.modes;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let safe: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').take(40).collect();
    let job = RemoteJob {
        id: format!("{safe}-{stamp}"),
        name: name.clone(),
        plan: remote_plan,
        files: job_files,
        outputs: ["bsp", "lin", "prt", "log"].iter().map(|e| format!("work/{name}.{e}")).collect(),
        auto_lighting: plan.auto_lighting,
    };
    job.validate()?;
    Ok(Built { job, payloads, remote_steps, local_cubemaps, bytes })
}

/// A gameinfo for the worker's game folder: only its own folder is searched (the content comes with the job).
/// The Hammer Pro mark keeps the compiler from taking it for an installed game.
fn worker_gameinfo(local: Option<&Path>) -> String {
    let original = local.and_then(|g| std::fs::read_to_string(g.join("gameinfo.txt")).ok()).unwrap_or_default();
    let app = original
        .lines()
        .find_map(|l| {
            let words: Vec<&str> = l.split_whitespace().map(|w| w.trim_matches('"')).collect();
            let at = words.iter().position(|w| w.eq_ignore_ascii_case("SteamAppId"))?;
            words.get(at + 1).filter(|v| v.chars().all(|c| c.is_ascii_digit()) && !v.is_empty()).map(|v| (*v).to_owned())
        })
        .unwrap_or_else(|| "243730".to_owned());
    format!(
        "\"GameInfo\"\n{{\n\tgame \"Hammer Pro worker\"\n\tFileSystem\n\t{{\n\t\tSteamAppId {app}\n\t\tSearchPaths\n\t\t{{\n\t\t\t// Added by Hammer Pro: the content sent with the job\n\t\t\tgame |gameinfo_path|.\n\t\t}}\n\t}}\n}}\n"
    )
}

fn collect_instances(map: &hp_vmf::Map, vmf: &Path, source: Option<&Path>, files: &mut Vec<(String, Payload)>, depth: u32) -> Result<(), String> {
    if depth > 8 {
        return Err("instances nest too deep".into());
    }
    for e in map.entities.iter().filter(|e| e.classname.eq_ignore_ascii_case("func_instance")) {
        let Some(file) = e.get("file").map(|f| f.trim().replace('\\', "/")).filter(|f| !f.is_empty()) else { continue };
        if file.starts_with('/') || file.contains(':') {
            return Err(format!("instance {file}: absolute paths run on this PC"));
        }
        let dirs = [source.and_then(Path::parent), vmf.parent()];
        let found = dirs.into_iter().flatten().map(|d| d.join(&file)).find(|p| p.is_file());
        let Some(p) = found else { return Err(format!("instance {file} not found next to the map; this map compiles on this PC")) };
        let rel = format!("work/{file}");
        if files.iter().any(|f| f.0.eq_ignore_ascii_case(&rel)) {
            continue;
        }
        files.push((rel, Payload::File(p.clone())));
        if let Ok(inner) = hp_vmf::load(&p) {
            collect_instances(&inner, &p, Some(&p), files, depth + 1)?;
        }
    }
    Ok(())
}

/// Every material (and its textures), model (and its parts), skybox, detail sprite file and lights.rad the
/// compiler reads, from wherever this PC mounts them (VPKs included).
fn collect_content(fs: &hp_fs::GameFs, map: &hp_vmf::Map, name: &str, materials: &[String], models: &[String], files: &mut Vec<(String, Payload)>) {
    use hp_fs::deps::{DepKind, DepRoot, DepsCache, ResolveOptions, RootKind};
    let root = |kind, n: &str| DepRoot { kind, name: n.to_owned(), why: String::new() };
    let mut roots: Vec<DepRoot> =
        materials.iter().map(|m| root(RootKind::Material, m)).chain(models.iter().map(|m| root(RootKind::Model, m))).collect();
    let world = |k: &str| map.world.get(k).map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
    if let Some(sky) = world("skyname") {
        roots.push(root(RootKind::Skybox, &sky));
    }
    roots.push(root(RootKind::Material, &world("detailmaterial").unwrap_or_else(|| "detail/detailsprites".into())));
    let opts = ResolveOptions { map_name: name, ..ResolveOptions::default() };
    let graph = fs.resolve_dependencies(&roots, &opts, &DepsCache::new());
    let cache = Settings::cache_dir().join("worker_content");
    for node in &graph.nodes {
        if !matches!(node.kind, DepKind::Material | DepKind::Texture | DepKind::Model | DepKind::ModelPart) {
            continue;
        }
        match &node.generated {
            Some(bytes) => files.push((format!("game/{}", node.vpath), Payload::Bytes(bytes.to_vec()))),
            None => match fs.materialize_dependency(node, &cache) {
                Ok(p) => files.push((format!("game/{}", node.vpath), Payload::File(p))),
                Err(e) => log::info!("workers: {} not sent ({e})", node.vpath),
            },
        }
    }
    let detail = world("detailvbsp").unwrap_or_else(|| "detail.vbsp".into()).replace('\\', "/");
    for f in [detail.as_str(), "lights.rad"] {
        if let Some(b) = fs.read(f) {
            files.push((format!("game/{}", f.to_ascii_lowercase()), Payload::Bytes(b)));
        }
    }
}

/// Runs the job on a slot. Ok: the worker ran it to the end (success or not). Err(Lost/Refused): compile here.
pub fn run_on(slot: &PoolSlot, built: &Built, out_dir: &Path, cancel: &AtomicBool, on_event: &mut dyn FnMut(RemoteEvent)) -> Result<RemoteOutcome, RemoteError> {
    let client = hp_workers::client::connect(&slot.address, &slot.password, Duration::from_secs(15))?;
    status::update(&slot.address, slot.kind, |w| {
        w.current = Some(built.job.name.clone());
        w.state = status::State::Busy;
    });
    let r = client.run_job(&built.job, &built.payloads, out_dir, cancel, on_event);
    status::update(&slot.address, slot.kind, |w| {
        w.current = None;
        w.state = status::State::Online;
        match &r {
            Ok(o) if o.success => w.jobs_done += 1,
            _ => w.jobs_failed += 1,
        }
    });
    r
}

/// After a remote run: the BSP and its companions go where the local plan expects them; the remote steps are
/// turned off and the cubemap step (when wanted) is put before packing.
pub fn apply_outcome(plan: &mut CompilePlan, built: &Built, outcome: &RemoteOutcome) -> Result<(), String> {
    let bsp = plan.vmf_path.with_extension("bsp");
    for (rel, local) in &outcome.outputs {
        let ext = Path::new(rel).extension().and_then(|e| e.to_str()).unwrap_or("");
        if ["bsp", "lin", "prt"].contains(&ext) {
            let to = bsp.with_extension(ext);
            std::fs::copy(local, &to).map_err(|e| format!("{}: {e}", to.display()))?;
        }
    }
    for &i in &built.remote_steps {
        plan.steps[i].enabled = false;
    }
    if let Some(args) = &built.local_cubemaps {
        let exe = plan.steps[built.remote_steps[0]].exe.clone();
        let at = plan.steps.iter().position(|s| s.enabled).unwrap_or(plan.steps.len());
        let mut st = Step::new(StepKind::Custom, exe, args.clone());
        // One map at a time, like the copies into the game folder.
        st.resource = hp_compile::parallel::StepResource::Serial;
        plan.steps.insert(at, st);
    }
    plan.cache = None;
    Ok(())
}

/// A shared handle for the batch threads.
pub type SharedPool = Arc<Pool>;

/// The game folder and mounted content a batch compiles with (as File > Run > Batch compile uses them).
pub fn batch_game(state: &hp_app::AppState) -> (Option<PathBuf>, Option<hp_fs::GameFs>) {
    (super::game_root(state), state.assets.fs().cloned())
}

/// The whole batch on this PC and the LAN workers: probes the workers, then compiles.
#[allow(clippy::too_many_arguments)]
pub fn run_batch_on_workers(
    jobs: &[super::batch::BatchJob],
    settings: &hp_app::settings::CompileSettings,
    root: Option<PathBuf>,
    fs: Option<hp_fs::GameFs>,
    cancel: &AtomicBool,
    tx: &std::sync::mpsc::Sender<super::batch::BatchEvent>,
    repaint: Option<&egui::Context>,
    say: &(dyn Fn(String) + Sync),
) -> super::batch::BatchReport {
    let w = &settings.workers;
    let pool = lan_pool(w);
    for n in &pool.notes {
        say(n.clone());
    }
    super::batch::run_batch_with(jobs, settings, root, fs, cancel, tx, repaint, &pool)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_worker_gameinfo_is_marked_and_keeps_the_app_id() {
        let dir = std::env::temp_dir().join(format!("hp-ui-workers-gi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("gameinfo.txt"), "\"GameInfo\" { FileSystem { SteamAppId 220\n SearchPaths { game |all_source_engine_paths|hl2 } } }").unwrap();
        let g = worker_gameinfo(Some(&dir));
        assert!(g.contains("Added by Hammer Pro"), "not taken for an installed game");
        assert!(g.contains("SteamAppId 220"));
        assert!(g.contains("game |gameinfo_path|.") && !g.contains("all_source_engine_paths"));
        assert!(worker_gameinfo(None).contains("SteamAppId 243730"));
    }

    fn plan_with(args: Vec<String>, exe: PathBuf) -> CompilePlan {
        let dir = std::env::temp_dir().join(format!("hp-ui-workers-plan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let vmf = dir.join("m.vmf");
        std::fs::write(&vmf, "world { }").unwrap();
        let mut p = CompilePlan::new(&vmf);
        let mut a = args;
        a.push(vmf.with_extension("").to_string_lossy().into_owned());
        p.steps.push(Step::new(StepKind::Bsp, exe, a));
        p
    }

    #[test]
    fn local_paths_are_rewritten_and_others_refused() {
        let me = std::env::current_exe().unwrap();
        let map = hp_vmf::Map::default();
        let game = std::env::temp_dir().join("hp-ui-workers-game");
        let p = plan_with(
            vec!["--bspc".into(), "-threads".into(), "8".into(), "-insert_search_path".into(), "C:/x".into(), "-target".into(), "sdk2013sp".into(), "-game".into(), game.to_string_lossy().into_owned()],
            me.clone(),
        );
        let b = build_job(&p, &map, None, None, &[], &[]).expect("sendable");
        let args = &b.job.plan.steps[0].args;
        assert_eq!(args, &vec!["--bspc".to_owned(), "-target".into(), "sdk2013sp".into(), "-game".into(), "{JOB}/game".into(), "{JOB}/work/m".into()]);
        assert!(b.job.files.iter().any(|f| f.path == "work/m.vmf"));
        assert!(b.job.files.iter().any(|f| f.path == "game/gameinfo.txt"));
        assert!(b.job.validate().is_ok());
        // Another compiler, or a partial mode: this PC.
        assert!(build_job(&plan_with(vec!["--bspc".into()], PathBuf::from("C:/tools/vbsp.exe")), &map, None, None, &[], &[]).is_err());
        assert!(build_job(&plan_with(vec!["--bspc".into(), "-onlyents".into()], me.clone()), &map, None, None, &[], &[]).is_err());
        assert!(build_job(&plan_with(vec!["--bspc".into(), "-embed".into(), "D:/stuff".into()], me), &map, None, None, &[], &[]).is_err());
    }

    #[test]
    fn the_bsp_comes_back_and_the_remote_steps_are_off() {
        let me = std::env::current_exe().unwrap();
        let mut p = plan_with(vec!["--bspc".into()], me);
        p.steps.push(Step::copy(StepKind::CopyToMaps, p.vmf_path.with_extension("bsp"), PathBuf::from("maps/m.bsp")));
        let mut b = build_job(&p, &hp_vmf::Map::default(), None, None, &[], &[]).unwrap();
        b.local_cubemaps = Some(vec!["--cubemaps".into()]);
        let out = p.vmf_path.with_file_name("returned.bsp");
        std::fs::write(&out, b"VBSP").unwrap();
        let o = RemoteOutcome { success: true, cancelled: false, leaked: false, total_ms: 1, outputs: vec![("work/m.bsp".into(), out)] };
        apply_outcome(&mut p, &b, &o).unwrap();
        assert_eq!(std::fs::read(p.vmf_path.with_extension("bsp")).unwrap(), b"VBSP");
        assert!(!p.steps[0].enabled);
        assert_eq!(p.steps[1].kind, StepKind::Custom, "cubemaps here, before the copy");
        assert_eq!(p.steps[2].kind, StepKind::CopyToMaps);
    }
}
