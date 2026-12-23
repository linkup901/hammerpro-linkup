//! CSEET: the quiet "new maps" indicator of the mod profiles.
//!
//! Each profile watches its map source folders (its map folders and `<game folder>\mapsrc`) for VMFs not seen
//! before. What was seen is kept per profile in the app data folder (`mod_profiles\<id>\seen_maps.json`), never
//! in the mod folder. The first look at a folder counts everything in it as seen, so an update or a new map
//! folder never floods. A background thread (idle priority) does every read; it sleeps on the folder change
//! notifications (hp_fs::ChangeGate). The result is a count shown as a badge: no dialog, and a notification
//! only when `mods.new_maps_toast` is on.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::mods::glob_match;
use super::{is_inside, path_key};
use crate::settings::Settings;
use crate::state::AppState;

pub const STORE_FILE: &str = "seen_maps.json";
/// VMFs looked at per profile.
pub const MAX_FILES: usize = 20_000;
const MAX_DEPTH: usize = 8;
const SAFETY_CHECK: Duration = Duration::from_secs(600);
const SETTLE: Duration = Duration::from_secs(3);
const CONFIG_CHECK: Duration = Duration::from_secs(2);

static STORE_LOCK: Mutex<()> = Mutex::new(());

/// What a profile has seen (`seen_maps.json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SeenStore {
    pub version: u32,
    /// The folders looked at once: everything found in a folder the first time counts as seen.
    pub roots: BTreeSet<String>,
    pub seen: BTreeSet<String>,
}

impl SeenStore {
    pub fn load(file: &Path) -> SeenStore {
        std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut out = self.clone();
        out.version = 1;
        let text = serde_json::to_vec_pretty(&out).map_err(std::io::Error::other)?;
        let tmp = file.with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, file)
    }

    /// Take the VMFs found in `roots` (folders that exist): the new ones, and whether the store changed.
    pub fn update(&mut self, roots: &[PathBuf], found: &[PathBuf]) -> (Vec<PathBuf>, bool) {
        let mut changed = false;
        for root in roots {
            let key = path_key(root);
            if self.roots.contains(&key) {
                continue;
            }
            for f in found.iter().filter(|f| is_inside(f, root)) {
                self.seen.insert(path_key(f));
            }
            self.roots.insert(key);
            changed = true;
        }
        let new = found.iter().filter(|f| !self.seen.contains(&path_key(f))).cloned().collect();
        (new, changed)
    }

    pub fn mark(&mut self, paths: &[PathBuf]) -> bool {
        let mut changed = false;
        for p in paths {
            changed |= self.seen.insert(path_key(p));
        }
        changed
    }
}

/// A map (its path relative to the watched folder) is left out by the patterns. A pattern ending with a slash
/// names folders only; any other pattern is tried on the file name and on every folder of the path.
pub fn map_ignored(patterns: &[String], rel: &Path) -> bool {
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let Some((file, dirs)) = parts.split_last() else { return false };
    patterns.iter().map(|p| p.trim()).filter(|p| !p.is_empty()).any(|p| {
        let folder_only = p.ends_with(['\\', '/']);
        let bare = p.trim_end_matches(['\\', '/']);
        dirs.iter().any(|d| glob_match(bare, d)) || (!folder_only && glob_match(bare, file))
    })
}

/// The VMFs under `root` the patterns keep (sorted; reads directories only).
pub fn list_vmfs(root: &Path, patterns: &[String]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else { continue };
        for e in read.flatten() {
            let path = e.path();
            let Ok(rel) = path.strip_prefix(root) else { continue };
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() {
                // A folder is tried as if it held a file, so folder patterns stop the walk early.
                if depth < MAX_DEPTH && !map_ignored(patterns, &rel.join("x")) {
                    stack.push((path, depth + 1));
                }
            } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("vmf")) && !map_ignored(patterns, rel) {
                out.push(path);
                if out.len() >= MAX_FILES {
                    out.sort();
                    return out;
                }
            }
        }
    }
    out.sort();
    out
}

/// What is watched for one profile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Watch {
    pub id: String,
    pub name: String,
    pub roots: Vec<PathBuf>,
    pub patterns: Vec<String>,
    /// The profile's seen_maps.json.
    pub store: PathBuf,
    /// Maps that count as seen anyway (the recent maps).
    pub known: Vec<PathBuf>,
}

/// The watches of every profile (reads no file). `base` is the folder of the profiles' own files.
pub fn watches(s: &Settings, base: &Path) -> Vec<Watch> {
    if !s.mods.new_maps {
        return Vec::new();
    }
    s.mod_profiles
        .profiles
        .iter()
        .filter(|p| !p.id.trim().is_empty())
        .map(|p| {
            let mut roots: Vec<PathBuf> = Vec::new();
            let mapsrc = (!p.game_dir.as_os_str().is_empty()).then(|| p.game_dir.join("mapsrc"));
            for d in p.map_dirs.iter().chain(mapsrc.iter()).filter(|d| !d.as_os_str().is_empty()) {
                if !roots.iter().any(|r| is_inside(d, r)) {
                    roots.retain(|r| !is_inside(r, d));
                    roots.push(d.clone());
                }
            }
            let mut known = p.recent_maps.clone();
            known.extend(s.recent_files.iter().cloned());
            Watch {
                id: p.id.clone(),
                name: p.name.clone(),
                roots,
                patterns: p.new_maps_ignore.clone().unwrap_or_else(|| s.mods.new_maps_ignore.clone()),
                store: base.join(&p.id).join(STORE_FILE),
                known,
            }
        })
        .filter(|w| !w.roots.is_empty())
        .collect()
}

fn existing_roots(w: &Watch) -> Vec<PathBuf> {
    w.roots.iter().filter(|r| r.is_dir()).cloned().collect()
}

fn find(w: &Watch, roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = roots.iter().flat_map(|r| list_vmfs(r, &w.patterns)).collect();
    found.truncate(MAX_FILES);
    found
}
/// Look at a profile's folders: the maps not seen before. Writes only the profile's seen_maps.json.
pub fn check(w: &Watch) -> Vec<PathBuf> {
    let roots = existing_roots(w);
    let found = find(w, &roots);
    let _guard = STORE_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut store = SeenStore::load(&w.store);
    let known: Vec<PathBuf> = w.known.iter().filter(|k| roots.iter().any(|r| is_inside(k, r))).cloned().collect();
    let marked = store.mark(&known);
    let (new, changed) = store.update(&roots, &found);
    if (marked || changed)
        && let Err(e) = store.save(&w.store)
    {
        log::warn!("new maps: cannot write {}: {e}", w.store.display());
    }
    new
}

/// Mark maps as seen: the given ones, or (None) every map in the profile's folders now. Returns how many.
pub fn mark_seen(w: &Watch, paths: Option<&[PathBuf]>) -> usize {
    let all;
    let paths = match paths {
        Some(p) => p,
        None => {
            all = find(w, &existing_roots(w));
            &all
        }
    };
    let _guard = STORE_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut store = SeenStore::load(&w.store);
    let before = store.seen.len();
    if store.mark(paths)
        && let Err(e) = store.save(&w.store)
    {
        log::warn!("new maps: cannot write {}: {e}", w.store.display());
    }
    store.seen.len() - before
}

/// The new maps of one profile.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ProfileNew {
    pub id: String,
    pub name: String,
    pub maps: Vec<PathBuf>,
}

fn report(watches: &[Watch]) -> Vec<ProfileNew> {
    watches.iter().map(|w| ProfileNew { id: w.id.clone(), name: w.name.clone(), maps: check(w) }).collect()
}

#[derive(Default)]
struct Inbox {
    watches: Vec<Watch>,
    stop: bool,
}

struct Shared {
    inbox: Mutex<Inbox>,
    wake: Option<hp_fs::WakeEvent>,
    thread: Mutex<Option<std::thread::Thread>>,
}

impl Shared {
    fn wake(&self) {
        if let Some(w) = &self.wake {
            w.set();
        }
        if let Some(t) = self.thread.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref() {
            t.unpark();
        }
    }
}

struct Worker {
    shared: Arc<Shared>,
    rx: Receiver<Vec<ProfileNew>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.shared.inbox.lock().unwrap_or_else(std::sync::PoisonError::into_inner).stop = true;
        self.shared.wake();
    }
}

fn run(shared: &Shared, tx: &Sender<Vec<ProfileNew>>) {
    hp_sched::lower_current_thread(hp_sched::Level::Idle);
    *shared.thread.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(std::thread::current());
    let mut gate: Option<hp_fs::ChangeGate> = None;
    let mut gate_roots: Vec<PathBuf> = Vec::new();
    loop {
        let watches = {
            let inbox = shared.inbox.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if inbox.stop {
                return;
            }
            inbox.watches.clone()
        };
        if tx.send(report(&watches)).is_err() {
            return;
        }
        let roots: Vec<PathBuf> = watches.iter().flat_map(existing_roots).collect();
        if roots != gate_roots || (gate.is_none() && !roots.is_empty()) {
            gate = hp_fs::ChangeGate::watch(&roots);
            gate_roots = roots;
        }
        match (gate.as_mut(), shared.wake.as_ref()) {
            (Some(g), Some(e)) => match g.wait(e, Some(SAFETY_CHECK)) {
                hp_fs::GateWait::Changed => std::thread::sleep(SETTLE),
                hp_fs::GateWait::Failed => {
                    gate = None;
                    std::thread::sleep(SETTLE);
                }
                hp_fs::GateWait::Woken | hp_fs::GateWait::TimedOut => {}
            },
            (None, Some(e)) => {
                let _ = e.wait(Some(Duration::from_secs(60)));
            }
            _ => std::thread::park_timeout(Duration::from_secs(60)),
        }
    }
}

/// The indicator in the running editor.
#[derive(Default)]
pub struct NewMapsRuntime {
    worker: Option<Worker>,
    sent: Vec<Watch>,
    checked: Option<Instant>,
    /// The new maps per profile (profiles with none are left out).
    pub new: Vec<ProfileNew>,
    /// The list window is open on this profile id.
    pub list_open: Option<String>,
    /// Where the profiles' seen_maps.json go (None: the app data folder). Tests set it.
    pub base: Option<PathBuf>,
    /// Reports taken from the background thread.
    pub reports: u64,
}

impl std::fmt::Debug for NewMapsRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewMapsRuntime").field("new", &self.new).field("list_open", &self.list_open).finish_non_exhaustive()
    }
}

impl NewMapsRuntime {
    pub fn total(&self) -> usize {
        self.new.iter().map(|p| p.maps.len()).sum()
    }

    pub fn of(&self, id: &str) -> Option<&ProfileNew> {
        self.new.iter().find(|p| p.id.eq_ignore_ascii_case(id))
    }

    pub fn watching(&self) -> bool {
        self.worker.is_some()
    }
}
fn base(state: &AppState) -> PathBuf {
    state.runtime.mod_profiles.new_maps.base.clone().unwrap_or_else(super::discover::profiles_dir)
}

fn take(state: &mut AppState, mut report: Vec<ProfileNew>, toast: bool) {
    report.retain(|p| !p.maps.is_empty());
    if toast && state.settings.mods.new_maps_toast {
        let grown: Vec<(usize, String)> = report
            .iter()
            .filter(|p| p.maps.len() > state.runtime.mod_profiles.new_maps.of(&p.id).map_or(0, |o| o.maps.len()))
            .map(|p| (p.maps.len(), p.name.clone()))
            .collect();
        for (n, name) in grown {
            state.notify(crate::Severity::Info, crate::i18n::tf("modprof.new_maps", &[&n as &dyn std::fmt::Display, &name]));
        }
    }
    let rt = &mut state.runtime.mod_profiles.new_maps;
    if rt.list_open.as_ref().is_some_and(|id| !report.iter().any(|p| p.id.eq_ignore_ascii_case(id))) {
        rt.list_open = None;
    }
    rt.new = report;
}

/// Once per frame; never reads a file and never waits.
pub fn tick(state: &mut AppState) {
    if !state.settings.mods.new_maps {
        let rt = &mut state.runtime.mod_profiles.new_maps;
        if rt.worker.is_some() || !rt.new.is_empty() {
            rt.worker = None;
            rt.sent.clear();
            rt.new.clear();
            rt.list_open = None;
        }
        return;
    }
    let due = state.runtime.mod_profiles.new_maps.checked.is_none_or(|t| t.elapsed() >= CONFIG_CHECK);
    if due {
        let wanted = watches(&state.settings, &base(state));
        let rt = &mut state.runtime.mod_profiles.new_maps;
        rt.checked = Some(Instant::now());
        if wanted != rt.sent {
            if rt.worker.is_none() && !wanted.is_empty() {
                let shared = Arc::new(Shared {
                    inbox: Mutex::new(Inbox { watches: wanted.clone(), stop: false }),
                    wake: hp_fs::WakeEvent::new(),
                    thread: Mutex::new(None),
                });
                let (tx, rx) = channel();
                let theirs = shared.clone();
                match std::thread::Builder::new().name("hp-newmaps".into()).spawn(move || run(&theirs, &tx)) {
                    Ok(_) => rt.worker = Some(Worker { shared, rx }),
                    Err(e) => log::warn!("new maps: cannot start the background thread: {e}"),
                }
            } else if let Some(w) = &rt.worker {
                w.shared.inbox.lock().unwrap_or_else(std::sync::PoisonError::into_inner).watches = wanted.clone();
                w.shared.wake();
            }
            rt.sent = wanted;
        }
    }
    let mut latest = None;
    if let Some(w) = &state.runtime.mod_profiles.new_maps.worker {
        while let Ok(r) = w.rx.try_recv() {
            latest = Some(r);
        }
    }
    if let Some(r) = latest {
        state.runtime.mod_profiles.new_maps.reports += 1;
        take(state, r, true);
    }
}

/// Look now, on the calling thread (MCP, the list window, tests): the new maps per profile.
pub fn list_now(state: &mut AppState) -> Vec<ProfileNew> {
    let r = report(&watches(&state.settings, &base(state)));
    take(state, r, false);
    state.runtime.mod_profiles.new_maps.new.clone()
}

/// Mark the maps of a profile as seen (None: all of them) and look again. Returns how many were marked.
pub fn mark_now(state: &mut AppState, id: &str, paths: Option<&[PathBuf]>) -> Result<usize, String> {
    let all = watches(&state.settings, &base(state));
    let Some(w) = all.iter().find(|w| w.id.eq_ignore_ascii_case(id)) else {
        return Err(format!("the profile {id} has no map folder to watch (or mods.new_maps is off)"));
    };
    let n = match paths {
        Some(p) => {
            if !p.iter().all(|m| w.roots.iter().any(|r| is_inside(m, r))) {
                return Err("every path must be a map in the profile's map folders".to_owned());
            }
            mark_seen(w, Some(p))
        }
        None => mark_seen(w, None),
    };
    list_now(state);
    Ok(n)
}

/// A map was opened in the editor: it is not new any more (no file is read here; it is a recent map, so the
/// next look saves it as seen).
pub fn on_map_opened(state: &mut AppState, map: &Path) {
    let key = path_key(map);
    let rt = &mut state.runtime.mod_profiles.new_maps;
    for p in &mut rt.new {
        p.maps.retain(|m| path_key(m) != key);
    }
    rt.new.retain(|p| !p.maps.is_empty());
}
