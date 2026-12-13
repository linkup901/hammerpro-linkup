//! CSEET mod profiles: find mods automatically and build a profile from a folder.
//!
//! At start-up a background thread (below normal priority, never the UI thread) looks for gameinfo.txt in
//! steamapps\sourcemods and the game folders of every Steam library, the folders used before (Settings > Game
//! folders, Hammer / Hammer++ configurations, the profiles' recent maps) and offers each mod that has no
//! profile in a non-blocking prompt: "New mod found: <name>. Set it up?" with Set up / Not now / Ignore.
//! Registered in Checks and automation as the start-up task `mod_scan`.
//!
//! [`analyse`] (dropping a folder or gameinfo.txt, File > Add mod, Set up, MCP) reads the gameinfo.txt fully,
//! builds the FGD set and fills a profile, shown on a one-screen confirmation before it is added.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::fgdset::{self, FgdSet, SetInput};
use super::gameinfo::{self, GameInfoReport};
use super::hammer::{self, HammerConfig};
use super::{ModProfile, ProfileSource, path_key};
use crate::settings::{CompilerProfile, CompilerStep, CompilerStepKind, Settings};
use crate::state::AppState;

/// Folders looked at per scan.
const MAX_DIRS: usize = 4096;

/// A mod found by the scan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FoundMod {
    pub name: String,
    pub game_dir: PathBuf,
    /// sourcemods, library, used_before, hammer_config.
    pub found_in: &'static str,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ScanResult {
    pub found: Vec<FoundMod>,
    pub folders: usize,
    pub millis: u64,
}

/// What the scan needs (taken from the settings on the UI thread).
#[derive(Clone, Debug, Default)]
pub struct ScanInput {
    pub libraries: Vec<PathBuf>,
    pub used_before: Vec<PathBuf>,
    pub known: Vec<PathBuf>,
    pub ignored: Vec<PathBuf>,
    pub hammer_roots: Vec<PathBuf>,
}

impl ScanInput {
    pub fn from_settings(s: &Settings) -> ScanInput {
        let libraries = hp_fs::detect_steam_libraries();
        let mut used: Vec<PathBuf> = s.game.game_dirs.values().cloned().collect();
        used.extend(s.game.extra_game_dirs.iter().cloned());
        for p in &s.mod_profiles.profiles {
            for m in p.recent_maps.iter().chain(s.recent_files.iter()) {
                used.extend(m.ancestors().skip(1).take(4).map(Path::to_path_buf));
            }
        }
        for m in &s.recent_files {
            used.extend(m.ancestors().skip(1).take(4).map(Path::to_path_buf));
        }
        ScanInput {
            hammer_roots: hammer::engine_roots(&libraries),
            libraries,
            used_before: used,
            known: s.mod_profiles.profiles.iter().map(|p| p.game_dir.clone()).collect(),
            ignored: s.mod_profiles.ignored.clone(),
        }
    }
}

fn is_stock(dir: &Path) -> bool {
    let folder = super::folder_name(dir);
    let install = dir.parent().map(super::folder_name).unwrap_or_default();
    hp_fs::KNOWN_GAMES.iter().any(|g| {
        g.game_folder.eq_ignore_ascii_case(&folder) && g.install_dirs.iter().any(|d| d.eq_ignore_ascii_case(&install))
    }) || ["hl2", "episodic", "ep2", "lostcoast", "hl1", "portal", "platform", "sourcetest", "hl2mp", "cstrike", "dod", "tf", "garrysmod", "bin"]
        .iter()
        .any(|s| folder.eq_ignore_ascii_case(s))
}

/// A folder of a stock game's own install (Half-Life 2\hl2_complete, SourceSDK\launcher...): not a mod.
fn in_stock_install(dir: &Path) -> bool {
    let install = dir.parent().map(super::folder_name).unwrap_or_default();
    let folder = super::folder_name(dir);
    folder.eq_ignore_ascii_case("launcher")
        || install.eq_ignore_ascii_case("SourceSDK")
        || hp_fs::KNOWN_GAMES.iter().any(|g| g.install_dirs.iter().any(|d| d.eq_ignore_ascii_case(&install)))
}

fn mod_name(dir: &Path) -> String {
    let file = dir.join("gameinfo.txt");
    let text = std::fs::read(&file).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    gameinfo::parse(&text, dir, None).name()
}

/// Look for mods without a profile (reads directories and gameinfo.txt files only).
pub fn scan(input: &ScanInput) -> ScanResult {
    let start = Instant::now();
    let mut out = ScanResult::default();
    let mut seen: Vec<String> = Vec::new();
    let skip = |d: &Path| {
        let k = path_key(d);
        input.known.iter().chain(input.ignored.iter()).any(|x| path_key(x) == k)
    };
    let consider = |dir: PathBuf, found_in: &'static str, out: &mut ScanResult, seen: &mut Vec<String>| {
        if out.folders >= MAX_DIRS {
            return;
        }
        out.folders += 1;
        let k = path_key(&dir);
        if seen.contains(&k) || skip(&dir) || !dir.join("gameinfo.txt").is_file() {
            return;
        }
        seen.push(k);
        if found_in != "sourcemods" && (is_stock(&dir) || (found_in == "library" && in_stock_install(&dir))) {
            return;
        }
        out.found.push(FoundMod { name: mod_name(&dir), game_dir: dir, found_in });
    };
    for lib in &input.libraries {
        let sm = lib.join("steamapps").join("sourcemods");
        if let Ok(read) = std::fs::read_dir(&sm) {
            let mut dirs: Vec<PathBuf> = read.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
            dirs.sort();
            for d in dirs {
                consider(d, "sourcemods", &mut out, &mut seen);
            }
        }
        let common = lib.join("steamapps").join("common");
        if let Ok(read) = std::fs::read_dir(&common) {
            let mut games: Vec<PathBuf> = read.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
            games.sort();
            for g in games {
                if let Ok(sub) = std::fs::read_dir(&g) {
                    let mut dirs: Vec<PathBuf> = sub.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
                    dirs.sort();
                    for d in dirs {
                        consider(d, "library", &mut out, &mut seen);
                    }
                }
            }
        }
    }
    for c in hammer::read_all(&input.hammer_roots) {
        consider(c.game_dir, "hammer_config", &mut out, &mut seen);
    }
    for d in &input.used_before {
        consider(d.clone(), "used_before", &mut out, &mut seen);
    }
    out.millis = start.elapsed().as_millis() as u64;
    out
}

/// A profile built from a folder, with what was read to make it.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Analysis {
    pub profile: ModProfile,
    pub gameinfo: GameInfoReport,
    pub fgds: FgdSet,
    /// The Hammer / Hammer++ configuration of the same folder, if any.
    pub hammer_config: Option<HammerConfig>,
}

/// The stock compilers of an engine folder (bin\vbsp.exe, vvis.exe, vrad.exe) as a compiler profile.
pub fn stock_compiler(root: &Path, name: &str) -> Option<CompilerProfile> {
    let bin = root.join("bin");
    let steps: Vec<CompilerStep> = [(CompilerStepKind::Bsp, "vbsp.exe"), (CompilerStepKind::Vis, "vvis.exe"), (CompilerStepKind::Rad, "vrad.exe")]
        .into_iter()
        .filter_map(|(k, exe)| {
            let p = bin.join(exe);
            p.is_file().then(|| CompilerStep::new(k, p.display().to_string(), k.default_args()))
        })
        .collect();
    if steps.len() < 3 {
        return None;
    }
    Some(CompilerProfile {
        id: format!("{}{}", crate::settings::compilers::USER_PREFIX, super::slug(&format!("{name} stock"))),
        name: format!("{name} (stock compilers)"),
        steps,
        ..CompilerProfile::default()
    })
}

/// Read a mod folder (or its gameinfo.txt) and build its profile: gameinfo (part 3), FGD set (part 4), the
/// Hammer configuration of the same folder (part 1), compilers, folders and exe. Writes nothing.
pub fn analyse(path: &Path, libraries: &[PathBuf], configs: &[HammerConfig]) -> Result<Analysis, String> {
    let dir = gameinfo::game_dir_of(path).ok_or_else(|| format!("no gameinfo.txt in {}", path.display()))?;
    let gi = gameinfo::read(&dir, libraries);
    let config = configs.iter().find(|c| path_key(&c.game_dir) == path_key(&dir)).cloned();
    let mut p = match &config {
        Some(c) => hammer::profile_of(c),
        None => ModProfile::for_game_dir(&gi.name(), &dir),
    };
    p.name = gi.name();
    p.id = super::slug(&p.name);
    p.game_dir = dir.clone();
    p.base_app_id = gi.app_id;
    p.base_game = gi.base_game.clone().unwrap_or_default();
    if gi.base_root.is_some() {
        p.base_root = gi.base_root.clone();
    }
    let set = fgdset::build(&SetInput::from_gameinfo(&gi, config.as_ref().map(|c| c.fgds.clone()).unwrap_or_default()));
    p.fgds = set.paths();
    if p.game_exe.is_none() {
        p.game_exe = gi.exe.clone();
    }
    if p.compilers.is_empty()
        && let Some(root) = &gi.base_root
        && let Some(c) = stock_compiler(root, &p.name)
    {
        p.compiler = c.id.clone();
        p.compilers.push(c);
    }
    if p.map_dirs.is_empty() {
        let mapsrc = dir.join("mapsrc");
        if mapsrc.is_dir() {
            p.map_dirs.push(mapsrc);
        }
    }
    if p.launch_args.is_empty() {
        p.launch_args = crate::settings::compilers::GAME_ARGS.to_owned();
    }
    p.game_id = super::game_id_for(&p);
    Ok(Analysis { profile: p, gameinfo: gi, fgds: set, hammer_config: config })
}

/// Generate the main FGD of a profile in its own folder (settings folder\mod_profiles\<id>) and set it.
pub fn generate_main_fgd(p: &mut ModProfile, set: &FgdSet, dir: &Path) -> Result<(PathBuf, bool), String> {
    if set.files.is_empty() {
        return Err("no FGD found for this mod".to_owned());
    }
    let text = fgdset::main_fgd_text(&p.name, set);
    let (path, written) = fgdset::write_main_fgd(&dir.join(&p.id), &p.name, &text).map_err(|e| e.to_string())?;
    p.main_fgd = Some(path.clone());
    Ok((path, written))
}

/// Where generated files of profiles go.
pub fn profiles_dir() -> PathBuf {
    Settings::config_dir().join("mod_profiles")
}

/// The prompt and background scan in the running editor.
#[derive(Debug, Default)]
pub struct ModRuntime {
    started: bool,
    job: Option<Receiver<ScanResult>>,
    pub last: Option<ScanResult>,
    /// Mods the prompt offers.
    pub offer: Vec<FoundMod>,
    /// Not now this session.
    pub later: Vec<PathBuf>,
    pub rescan: bool,
    /// A profile waiting for the one-screen confirmation (drop, File > Add mod, Set up).
    pub confirm: Option<Box<Analysis>>,
    /// Generate the main FGD when the confirmation adds the profile.
    pub confirm_main_fgd: bool,
    /// A map that belongs to several profiles: (map, profile ids).
    pub ask_map: Option<(PathBuf, Vec<String>)>,
    /// The health page is open on this profile id.
    pub health_open: Option<String>,
    /// File > Add mod asked for a folder picker.
    pub pick_folder: bool,
}

impl ModRuntime {
    pub fn scanning(&self) -> bool {
        self.job.is_some()
    }
}

pub fn enabled(state: &AppState) -> bool {
    crate::automation::layers(state).task(super::TASK_ID) != crate::automation::Interval::Off
}

pub fn start_with(state: &mut AppState, work: impl FnOnce() -> ScanResult + Send + 'static) {
    let (tx, rx) = channel();
    let spawned = std::thread::Builder::new().name("hp-modscan".into()).spawn(move || {
        hp_sched::lower_current_thread(hp_sched::Level::BelowNormal);
        let _ = tx.send(work());
    });
    let rt = &mut state.runtime.mod_profiles;
    rt.started = true;
    rt.rescan = false;
    match spawned {
        Ok(_) => rt.job = Some(rx),
        Err(e) => log::warn!("mod scan: cannot start the background thread: {e}"),
    }
}

pub fn start(state: &mut AppState) {
    let s = state.settings.clone();
    start_with(state, move || scan(&ScanInput::from_settings(&s)));
}

/// At start-up: ask for the first scan when the task is on (the next [`tick`] starts it).
pub fn request_startup(state: &mut AppState) {
    if !state.runtime.mod_profiles.started && enabled(state) {
        state.runtime.mod_profiles.rescan = true;
    }
    state.runtime.mod_profiles.started = true;
}

/// Once per frame; never waits.
pub fn tick(state: &mut AppState) {
    if state.runtime.mod_profiles.rescan && state.runtime.mod_profiles.job.is_none() {
        start(state);
    }
    let Some(rx) = state.runtime.mod_profiles.job.as_ref() else { return };
    match rx.try_recv() {
        Ok(r) => {
            state.runtime.mod_profiles.job = None;
            finish(state, r);
        }
        Err(TryRecvError::Empty) => {}
        Err(TryRecvError::Disconnected) => state.runtime.mod_profiles.job = None,
    }
}

/// Wait for the running scan at most `timeout` (MCP and tests). True when none is running.
pub fn wait(state: &mut AppState, timeout: Duration) -> bool {
    if state.runtime.mod_profiles.rescan && state.runtime.mod_profiles.job.is_none() {
        start(state);
    }
    let Some(rx) = state.runtime.mod_profiles.job.take() else { return true };
    match rx.recv_timeout(timeout) {
        Ok(r) => {
            finish(state, r);
            true
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            state.runtime.mod_profiles.job = Some(rx);
            false
        }
        Err(_) => true,
    }
}

fn finish(state: &mut AppState, r: ScanResult) {
    crate::automation::task_ran(state, super::TASK_ID);
    let rt = &mut state.runtime.mod_profiles;
    let ps = &state.settings.mod_profiles;
    rt.offer = r
        .found
        .iter()
        .filter(|f| {
            let k = path_key(&f.game_dir);
            !rt.later.iter().any(|l| path_key(l) == k)
                && !ps.ignored.iter().any(|l| path_key(l) == k)
                && ps.by_game_dir(&f.game_dir).is_none()
        })
        .cloned()
        .collect();
    rt.last = Some(r);
}

fn take_offer(state: &mut AppState, dir: &Path) -> Result<FoundMod, String> {
    let rt = &mut state.runtime.mod_profiles;
    let i = rt
        .offer
        .iter()
        .position(|f| path_key(&f.game_dir) == path_key(dir))
        .ok_or_else(|| format!("{} is not offered (list_found_mods)", dir.display()))?;
    Ok(rt.offer.remove(i))
}

/// Set up: build the profile and open the confirmation.
pub fn set_up(state: &mut AppState, dir: &Path) -> Result<(), String> {
    let f = take_offer(state, dir)?;
    request_add(state, &f.game_dir, ProfileSource::Detected)
}

/// Not now: offered again at the next start.
pub fn not_now(state: &mut AppState, dir: Option<&Path>) -> usize {
    let rt = &mut state.runtime.mod_profiles;
    let taken: Vec<FoundMod> = match dir {
        Some(d) => {
            let k = path_key(d);
            let (t, keep): (Vec<_>, Vec<_>) = rt.offer.drain(..).partition(|f| path_key(&f.game_dir) == k);
            rt.offer = keep;
            t
        }
        None => rt.offer.drain(..).collect(),
    };
    rt.later.extend(taken.iter().map(|f| f.game_dir.clone()));
    taken.len()
}

/// Ignore: never offered again (kept in the settings).
pub fn ignore(state: &mut AppState, dir: &Path) -> Result<(), String> {
    let f = take_offer(state, dir).or_else(|_| {
        gameinfo::game_dir_of(dir).map(|d| FoundMod { name: String::new(), game_dir: d, found_in: "" }).ok_or("not a mod folder")
    })?;
    let ig = &mut state.settings.mod_profiles.ignored;
    if !ig.iter().any(|i| path_key(i) == path_key(&f.game_dir)) {
        ig.push(f.game_dir);
    }
    state.settings_dirty = true;
    Ok(())
}

/// Build a profile from a folder or gameinfo.txt and open the one-screen confirmation.
pub fn request_add(state: &mut AppState, path: &Path, source: ProfileSource) -> Result<(), String> {
    let libraries = hp_fs::detect_steam_libraries();
    let configs = hammer::read_all(&hammer::engine_roots(&libraries));
    let mut a = analyse(path, &libraries, &configs)?;
    a.profile.source = source;
    let rt = &mut state.runtime.mod_profiles;
    rt.confirm = Some(Box::new(a));
    rt.confirm_main_fgd = true;
    Ok(())
}

/// The confirmation's Add: add the profile (generating its main FGD when asked) and switch to it.
pub fn confirm_add(state: &mut AppState, activate: bool) -> Result<String, String> {
    let Some(mut a) = state.runtime.mod_profiles.confirm.take() else { return Err("nothing to confirm".to_owned()) };
    if let Some(existing) = state.settings.mod_profiles.by_game_dir(&a.profile.game_dir) {
        return Err(format!("{} already has the profile {}", a.profile.game_dir.display(), existing.name));
    }
    if state.runtime.mod_profiles.confirm_main_fgd && !a.fgds.files.is_empty() {
        a.profile.id = state.settings.mod_profiles.unique_id(&a.profile.name);
        generate_main_fgd(&mut a.profile, &a.fgds, &profiles_dir())?;
    }
    super::add_profile(state, a.profile, activate)
}
