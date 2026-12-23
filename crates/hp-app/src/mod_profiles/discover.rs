//! CSEET mod profiles: find mods and build a profile from a folder.
//!
//! Mods are added by the user. "Find mods on this PC" (the mod switcher, Settings > Game, MCP find_mods) starts
//! a background thread (below normal priority, never the UI thread) that looks for gameinfo.txt in
//! steamapps\sourcemods and the game folders of every Steam library, the folders used before (Settings > Game
//! folders, Hammer / Hammer++ configurations, the profiles' recent maps) and lists each mod that has no
//! profile. Test copies of mods that have a profile and folders under `mods.ignore_paths` are hidden
//! ([`super::mods::Classifier`]). The same scan runs at start-up and prompts ("New mod found") only when
//! `mods.auto_find_at_startup` is on (off by default) and the Checks and automation task `mod_scan` is not off.
//! Opening a map that lies in a game folder without a profile asks once ([`offer_for_map`]).
//!
//! [`analyse`] (dropping a folder or gameinfo.txt, File > Add mod, Set up, MCP) reads the gameinfo.txt fully,
//! builds the FGD set and fills a profile, shown on a one-screen confirmation before it is added.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::fgdset::{self, FgdSet, SetInput};
use super::gameinfo::{self, GameInfoReport};
use super::mods::{Classifier, HiddenReason};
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

/// A game folder the scan does not offer: a test copy or an ignored folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HiddenMod {
    pub name: String,
    pub game_dir: PathBuf,
    pub found_in: &'static str,
    pub reason: HiddenReason,
    /// The id of the profile it copies, or the ignore pattern.
    pub of: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ScanResult {
    pub found: Vec<FoundMod>,
    /// Test copies and ignored folders (not offered).
    pub hidden: Vec<HiddenMod>,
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
    /// Tells test copies and ignored folders (default: nothing is hidden).
    pub classifier: Classifier,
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
            classifier: Classifier::from_settings(s),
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

fn mod_name(dir: &Path, text: &str) -> String {
    gameinfo::parse(text, dir, None).name()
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
        let text = super::mods::read_gameinfo(&dir).unwrap_or_default();
        let name = mod_name(&dir, &text);
        match input.classifier.classify(&dir, &text) {
            Some(h) => out.hidden.push(HiddenMod { name, game_dir: dir, found_in, reason: h.reason, of: h.of }),
            None => out.found.push(FoundMod { name, game_dir: dir, found_in }),
        }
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
    /// The next scan was asked for by the user ("Find mods on this PC", MCP): it lists, it does not prompt.
    pub manual: bool,
    /// The scan running (or the last one) was asked for by the user.
    manual_running: bool,
    /// The "Find mods on this PC" window is open.
    pub find_open: bool,
    /// The window also lists the test copies and ignored folders.
    pub show_hidden: bool,
    /// The map just opened lies in this mod, which has no profile: "This map is in mod <name>. Set it up?".
    pub map_offer: Option<FoundMod>,
    /// The quiet new maps indicator.
    pub new_maps: super::new_maps::NewMapsRuntime,
}

impl ModRuntime {
    pub fn scanning(&self) -> bool {
        self.job.is_some()
    }
}

/// The start-up scan and its prompt are on: `mods.auto_find_at_startup` (off by default) and the Checks and
/// automation task `mod_scan`.
pub fn enabled(state: &AppState) -> bool {
    state.settings.mods.auto_find_at_startup
        && crate::automation::layers(state).task(super::TASK_ID) != crate::automation::Interval::Off
}

/// "Find mods on this PC": scan in the background and list what is found (no prompt).
pub fn find_now(state: &mut AppState) {
    let rt = &mut state.runtime.mod_profiles;
    rt.rescan = true;
    rt.manual = true;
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
    rt.manual_running = std::mem::take(&mut rt.manual);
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
    super::new_maps::tick(state);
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
    // A scan the user asked for only lists (find_mods, the Find mods window): the prompt is for start-up.
    if !std::mem::take(&mut rt.manual_running) {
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
    }
    log::info!(
        "mod scan: {} mods without a profile, {} test copies or ignored folders hidden, {} folders, {} ms",
        r.found.len(),
        r.hidden.len(),
        r.folders,
        r.millis
    );
    rt.last = Some(r);
}

/// The mods the last scan found that can still be added (no profile yet, not ignored), and the hidden ones.
pub fn listed(state: &AppState) -> (Vec<FoundMod>, Vec<HiddenMod>) {
    let ps = &state.settings.mod_profiles;
    let open = |d: &Path| {
        let k = path_key(d);
        ps.by_game_dir(d).is_none() && !ps.ignored.iter().any(|l| path_key(l) == k)
    };
    match &state.runtime.mod_profiles.last {
        Some(l) => (
            l.found.iter().filter(|f| open(&f.game_dir)).cloned().collect(),
            l.hidden.iter().filter(|h| open(&h.game_dir)).cloned().collect(),
        ),
        None => (Vec::new(), Vec::new()),
    }
}

/// The mod a map lies in, when it should be asked about: the first folder with gameinfo.txt walking up from the
/// map, without a profile, not ignored ("Never for this folder"), not asked this session and not a test copy.
/// Reads gameinfo.txt files only when such a folder exists.
pub fn map_offer(s: &Settings, asked: &[PathBuf], map: &Path) -> Option<FoundMod> {
    if !s.mods.ask_on_map_open {
        return None;
    }
    let dir = super::mods::game_dir_above(map)?;
    let k = path_key(&dir);
    if s.mod_profiles.by_game_dir(&dir).is_some()
        || s.mod_profiles.ignored.iter().chain(asked.iter()).any(|l| path_key(l) == k)
    {
        return None;
    }
    let text = super::mods::read_gameinfo(&dir).unwrap_or_default();
    if Classifier::from_settings(s).classify(&dir, &text).is_some() {
        return None;
    }
    Some(FoundMod { name: mod_name(&dir, &text), game_dir: dir, found_in: "map" })
}

/// A map without a profile was opened: ask once per session whether to set its mod up (non-blocking).
pub fn offer_for_map(state: &mut AppState, map: &Path) {
    let offer = map_offer(&state.settings, &state.runtime.mod_profiles.later, map);
    if let Some(f) = &offer {
        // Asked once: closing the prompt or opening another map does not ask again this session.
        state.runtime.mod_profiles.later.push(f.game_dir.clone());
    }
    state.runtime.mod_profiles.map_offer = offer;
}

fn take_offer(state: &mut AppState, dir: &Path) -> Result<FoundMod, String> {
    let rt = &mut state.runtime.mod_profiles;
    let k = path_key(dir);
    if let Some(i) = rt.offer.iter().position(|f| path_key(&f.game_dir) == k) {
        return Ok(rt.offer.remove(i));
    }
    if rt.map_offer.as_ref().is_some_and(|f| path_key(&f.game_dir) == k) {
        return rt.map_offer.take().ok_or_else(String::new);
    }
    // Found by a scan the user asked for (hidden test copies too: the user may still set one up).
    let listed = rt.last.as_ref().and_then(|l| {
        let hidden = l.hidden.iter().map(|h| FoundMod { name: h.name.clone(), game_dir: h.game_dir.clone(), found_in: h.found_in });
        l.found.iter().cloned().chain(hidden).find(|f| path_key(&f.game_dir) == k)
    });
    listed.ok_or_else(|| format!("{} is not offered (find_mods lists the mods)", dir.display()))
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
    // The prompt of the map just opened ("This map is in mod <name>").
    let map = rt.map_offer.take_if(|f| dir.is_none_or(|d| path_key(d) == path_key(&f.game_dir)));
    taken.len() + usize::from(map.is_some())
}

/// Ignore: never offered again (kept in the settings).
pub fn ignore(state: &mut AppState, dir: &Path) -> Result<(), String> {
    let f = take_offer(state, dir).or_else(|_| {
        gameinfo::game_dir_of(dir).map(|d| FoundMod { name: String::new(), game_dir: d, found_in: "" }).ok_or("not a mod folder")
    })?;
    let _ = state.runtime.mod_profiles.map_offer.take_if(|m| path_key(&m.game_dir) == path_key(&f.game_dir));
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
