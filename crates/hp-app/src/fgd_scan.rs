//! CSEET: new FGD detection. At start-up a background thread (hp-sched, below normal priority, never the UI
//! thread) looks for *.fgd files around the target game: its bin folders (with bin/hammerplusplus), the Game
//! folder (mod) and the folders its gameinfo.txt SearchPaths mount, the extra game folders, the Steam AppID
//! mounts and the folders of the FGDs listed in Hammer's GameConfig.txt and Hammer++'s
//! hammerplusplus_gameconfig.txt for the same game (those files are only read, never written).
//!
//! Each file found is compared with a record of the FGDs already seen (path, size, modification time, hash)
//! kept in the settings (`[game.fgd_scan]`). A file never seen, or changed since it was seen, is offered in a
//! non-blocking prompt: Use (adds it to the game's FGD list, bases and includes first, and reloads the entity
//! definitions live), Not now (asked again at the next start) or Ignore this file. FGDs already in use that
//! changed are offered as "updated": Use reloads them. Nothing here depends on a game or a mod.
//!
//! Registered in Checks and automation as the start-up task `fgd_scan` (on unless its interval is off).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::i18n::TrTable;
use crate::settings::GameSettings;
use crate::state::AppState;

/// The id of the start-up task in Checks and automation.
pub const TASK_ID: &str = "fgd_scan";
/// FGD files larger than this are not read (no real FGD comes close).
pub const MAX_FGD_BYTES: u64 = 32 * 1024 * 1024;
/// Files looked at per folder.
const MAX_FILES_PER_DIR: usize = 512;
/// Entries kept in the record.
pub const MAX_KNOWN: usize = 4096;

/// Where a detected FGD was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FgdSource {
    /// The configured Game folder (mod) or its bin folder.
    Mod,
    /// A folder mounted by the mod's gameinfo.txt SearchPaths.
    SearchPath,
    /// The game's bin folders (bin, bin/win64, bin/x64).
    GameBin,
    /// bin/hammerplusplus.
    HammerPlusPlus,
    /// Listed in (or next to one listed in) Hammer's GameConfig.txt for this game.
    HammerConfig,
    /// Listed in (or next to one listed in) Hammer++'s hammerplusplus_gameconfig.txt for this game.
    HammerPlusPlusConfig,
    /// An extra game folder of Settings > Game.
    ExtraGameDir,
    /// A Steam AppID mount.
    SteamApp,
    /// Already in the FGD list of the game.
    InUse,
}

impl FgdSource {
    pub const ALL: [FgdSource; 9] = [
        FgdSource::Mod,
        FgdSource::SearchPath,
        FgdSource::GameBin,
        FgdSource::HammerPlusPlus,
        FgdSource::HammerConfig,
        FgdSource::HammerPlusPlusConfig,
        FgdSource::ExtraGameDir,
        FgdSource::SteamApp,
        FgdSource::InUse,
    ];

    pub fn id(self) -> &'static str {
        match self {
            FgdSource::Mod => "mod",
            FgdSource::SearchPath => "search_path",
            FgdSource::GameBin => "game_bin",
            FgdSource::HammerPlusPlus => "hammerplusplus",
            FgdSource::HammerConfig => "hammer_config",
            FgdSource::HammerPlusPlusConfig => "hammerplusplus_config",
            FgdSource::ExtraGameDir => "extra_game_dir",
            FgdSource::SteamApp => "steam_app",
            FgdSource::InUse => "in_use",
        }
    }

    pub fn label_key(self) -> String {
        format!("fgdscan.source.{}", self.id())
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// One FGD seen before, for one game.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct KnownFgd {
    pub game: String,
    pub path: PathBuf,
    pub size: u64,
    pub mtime: u64,
    pub hash: String,
    #[serde(skip_serializing_if = "is_false")]
    pub ignored: bool,
}

/// The record of FGDs seen (`[game.fgd_scan]` in the settings).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct FgdScanRecord {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub known: Vec<KnownFgd>,
}

impl FgdScanRecord {
    pub fn is_empty(&self) -> bool {
        self.known.is_empty()
    }

    pub fn find(&self, game: &str, path: &Path) -> Option<&KnownFgd> {
        let key = path_key(path);
        self.known.iter().find(|k| k.game.eq_ignore_ascii_case(game) && path_key(&k.path) == key)
    }

    /// Add or replace the entry of one file. Returns whether the record changed.
    pub fn remember(&mut self, game: &str, path: &Path, fp: &Fingerprint, ignored: bool) -> bool {
        let entry = KnownFgd {
            game: game.to_owned(),
            path: path.to_path_buf(),
            size: fp.size,
            mtime: fp.mtime,
            hash: fp.hash.clone(),
            ignored,
        };
        let key = path_key(path);
        if let Some(k) = self.known.iter_mut().find(|k| k.game.eq_ignore_ascii_case(game) && path_key(&k.path) == key) {
            if *k == entry {
                return false;
            }
            *k = entry;
            return true;
        }
        if self.known.len() >= MAX_KNOWN {
            self.known.remove(0);
        }
        self.known.push(entry);
        true
    }

    /// Forget the ignored files of a game (or every game when `game` is empty). Returns how many.
    pub fn unignore_all(&mut self, game: &str) -> usize {
        let before = self.known.len();
        self.known.retain(|k| !(k.ignored && (game.is_empty() || k.game.eq_ignore_ascii_case(game))));
        before - self.known.len()
    }
}
/// Size, modification time and content hash of a file.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Fingerprint {
    pub size: u64,
    pub mtime: u64,
    pub hash: String,
}

impl Fingerprint {
    pub fn of(path: &Path) -> Option<Fingerprint> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() || meta.len() > MAX_FGD_BYTES {
            return None;
        }
        let mtime = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        let bytes = std::fs::read(path).ok()?;
        Some(Fingerprint { size: bytes.len() as u64, mtime, hash: format!("{:016x}", fnv1a(&bytes)) })
    }

    pub fn matches(&self, k: &KnownFgd) -> bool {
        self.size == k.size && self.hash == k.hash
    }
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// A comparable form of a path (separators and case of Windows ignored).
pub fn path_key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.trim_end_matches('/');
    if cfg!(windows) { s.to_lowercase() } else { s.to_owned() }
}

/// Whether an FGD is new to the user or an updated one already in use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FgdStatus {
    New,
    Updated,
}

/// One FGD offered to the user.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DetectedFgd {
    pub path: PathBuf,
    pub sources: Vec<FgdSource>,
    pub status: FgdStatus,
    pub size: u64,
    pub mtime: u64,
    pub hash: String,
    /// Entity classes (point and brush, not @BaseClass) that are not defined by the FGDs in use.
    pub classes_added: usize,
    /// Entity classes that the FGDs in use already define (this file overrides them).
    pub classes_overridden: usize,
    pub point_classes: usize,
    pub brush_classes: usize,
    /// The @include lines of the file.
    pub includes: Vec<String>,
    /// @include files found nowhere.
    pub missing_includes: Vec<String>,
    /// base(...) classes defined nowhere (neither in the file, its includes nor the FGDs in use).
    pub missing_bases: Vec<String>,
    /// @include files that are found only in another detected folder: Use adds them first.
    pub include_files: Vec<PathBuf>,
    /// base(...) classes only another detected FGD defines (Use with it adds that file first).
    pub bases_in_other_files: Vec<String>,
    /// Problems the parser found.
    pub notes: usize,
    #[serde(skip)]
    defines: Vec<String>,
    #[serde(skip)]
    base_refs: Vec<String>,
}

impl DetectedFgd {
    pub fn fingerprint(&self) -> Fingerprint {
        Fingerprint { size: self.size, mtime: self.mtime, hash: self.hash.clone() }
    }

    pub fn file_name(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    pub fn has_missing(&self) -> bool {
        !self.missing_includes.is_empty() || !self.missing_bases.is_empty()
    }
}

/// What a scan looks at; [`ScanInput::from_game`] fills it from the settings (it reads the disk: call it
/// off the UI thread).
#[derive(Clone, Debug, Default)]
pub struct ScanInput {
    /// The game id the record is kept under.
    pub game: String,
    /// The install folder of the engine (the one with bin).
    pub root: Option<PathBuf>,
    /// The Game folder (mod).
    pub game_dir: Option<PathBuf>,
    pub extra_game_dirs: Vec<PathBuf>,
    /// Steam AppID mounts: install folder and game folders.
    pub apps: Vec<(PathBuf, Vec<PathBuf>)>,
    /// The FGD files the editor loads for this game (game FGDs, Hammer++, override, extras).
    pub active: Vec<PathBuf>,
    /// Folders @include files are looked up in.
    pub include_dirs: Vec<PathBuf>,
    pub record: FgdScanRecord,
    /// Tells test copies of mods and ignored folders (`mods.ignore_paths`): their FGDs are never offered.
    pub copies: crate::mod_profiles::mods::Classifier,
}

fn hammerpp_fgds(root: &Path) -> Vec<PathBuf> {
    [root.join("bin").join("hammerplusplus"), root.join("bin").join("win64").join("hammerplusplus")]
        .into_iter()
        .map(|d| d.join("hammerplusplus_fgd.fgd"))
        .filter(|f| f.is_file())
        .collect()
}

impl ScanInput {
    pub fn from_game(g: &GameSettings) -> ScanInput {
        let game = g.active_game().to_owned();
        let dir = g.game_dirs.get(&game).cloned();
        let profile = hp_fs::resolve_game(&game, dir.as_deref()).filter(|p| p.installed);
        let mut input = ScanInput {
            game,
            extra_game_dirs: g.extra_game_dirs.clone(),
            record: g.fgd_scan.clone(),
            ..ScanInput::default()
        };
        let override_fgd = g.fgd_override.clone().filter(|p| !p.as_os_str().is_empty());
        match &profile {
            Some(p) => {
                input.root = Some(p.root.clone()).filter(|r| !r.as_os_str().is_empty());
                input.game_dir = Some(p.game_dir.clone());
                input.include_dirs = p.fgd_dirs.clone();
                match &override_fgd {
                    Some(o) => input.active.push(o.clone()),
                    None => input.active.extend(p.fgds.iter().cloned()),
                }
            }
            None => {
                let root = g.gmod_root.clone().filter(|p| !p.as_os_str().is_empty()).or_else(hp_fs::detect_gmod_root);
                if let Some(r) = &root {
                    input.include_dirs.push(r.join("bin"));
                    match &override_fgd {
                        Some(o) => input.active.push(o.clone()),
                        None => input.active.push(r.join("bin").join("garrysmod.fgd")),
                    }
                    input.game_dir = Some(r.join("garrysmod"));
                }
                input.root = root;
            }
        }
        // A mod folder outside sourcemods gets its parent as root: use the Steam install of its AppID then.
        if let Some(p) = &profile
            && !input.root.as_ref().is_some_and(|r| r.join("bin").is_dir())
            && let Some(app) = hp_fs::find_steam_app(p.app_id)
        {
            input.include_dirs.push(app.root.join("bin"));
            input.root = Some(app.root);
        }
        if let Some(r) = input.root.clone() {
            input.active.extend(hammerpp_fgds(&r));
        }
        input.active.extend(g.extra_fgds.iter().filter(|p| !p.as_os_str().is_empty()).cloned());
        input.active.retain(|p| p.is_file());
        for id in &g.mount_app_ids {
            if let Some(app) = hp_fs::find_steam_app(*id) {
                input.apps.push((app.root.clone(), app.game_dirs.clone()));
            }
        }
        input
    }

    pub fn is_active(&self, path: &Path) -> bool {
        let key = path_key(path);
        self.active.iter().any(|a| path_key(a) == key)
    }
}

/// The result of one scan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanResult {
    pub game: String,
    /// New and updated FGDs, in the order found.
    pub offered: Vec<DetectedFgd>,
    /// FGDs in use seen for the first time: recorded without asking.
    pub baseline: Vec<(PathBuf, Fingerprint)>,
    /// Ignored files that were found again.
    pub ignored: Vec<PathBuf>,
    /// Every FGD found, with its sources.
    pub found: Vec<(PathBuf, Vec<FgdSource>)>,
    /// New FGDs not offered because they lie in a test copy of a mod or an ignored folder.
    pub in_test_copies: Vec<PathBuf>,
    pub folders: usize,
    pub millis: u64,
}
struct Finder {
    found: Vec<(PathBuf, Vec<FgdSource>)>,
    index: HashMap<String, usize>,
    dirs: HashSet<String>,
}

impl Finder {
    fn add(&mut self, path: PathBuf, source: FgdSource) {
        let key = path_key(&path);
        match self.index.get(&key) {
            Some(&i) => {
                if !self.found[i].1.contains(&source) {
                    self.found[i].1.push(source);
                }
            }
            None => {
                self.index.insert(key, self.found.len());
                self.found.push((path, vec![source]));
            }
        }
    }

    fn dir(&mut self, dir: &Path, source: FgdSource) {
        // A folder is listed once, under the first (most specific) source that reaches it.
        if dir.as_os_str().is_empty() || !self.dirs.insert(path_key(dir)) {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("fgd")))
            .take(MAX_FILES_PER_DIR)
            .collect();
        files.sort();
        for f in files {
            self.add(f, source);
        }
    }
}

/// The FGD files a Hammer or Hammer++ game configuration lists for the game in `game_dir` (read only).
pub fn config_fgds(config: &Path, game_dir: &Path) -> Vec<PathBuf> {
    let Ok(meta) = std::fs::metadata(config) else { return Vec::new() };
    if !meta.is_file() || meta.len() > 4 * 1024 * 1024 {
        return Vec::new();
    }
    let Ok(bytes) = std::fs::read(config) else { return Vec::new() };
    let Ok(root) = hp_kv::parse(&String::from_utf8_lossy(&bytes)) else { return Vec::new() };
    let configs = root.child("Configs").unwrap_or(&root);
    let Some(games) = configs.child("Games") else { return Vec::new() };
    let want = path_key(game_dir);
    let mut out = Vec::new();
    for g in &games.children {
        let Some(dir) = g.get("GameDir") else { continue };
        if path_key(Path::new(dir.trim())) != want {
            continue;
        }
        let Some(h) = g.child("Hammer") else { continue };
        for (k, v) in &h.props {
            if k.to_ascii_lowercase().starts_with("gamedata") {
                let p = PathBuf::from(v.trim());
                if p.is_absolute() && !out.contains(&p) {
                    out.push(p);
                }
            }
        }
    }
    out
}

/// The folders the "game" search paths of a gameinfo.txt mount (VPKs and wildcards are skipped).
pub fn search_path_dirs(gameinfo: &str, root: Option<&Path>, game_dir: &Path) -> Vec<PathBuf> {
    let Ok(kv) = hp_kv::parse(gameinfo) else { return Vec::new() };
    let Some(paths) = kv.child("GameInfo").and_then(|g| g.child("FileSystem")).and_then(|f| f.child("SearchPaths"))
    else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = Vec::new();
    for (key, value) in &paths.props {
        if !key.split('+').any(|t| t.trim().eq_ignore_ascii_case("game")) {
            continue;
        }
        let v = value.trim();
        let lower = v.to_ascii_lowercase();
        if v.is_empty() || lower.ends_with(".vpk") || v.ends_with('*') {
            continue;
        }
        let (base, rest) = if let Some(r) = lower.strip_prefix("|gameinfo_path|") {
            (Some(game_dir.to_path_buf()), &v[v.len() - r.len()..])
        } else if let Some(r) = lower.strip_prefix("|all_source_engine_paths|") {
            (root.map(Path::to_path_buf), &v[v.len() - r.len()..])
        } else if Path::new(v).is_absolute() {
            (Some(PathBuf::new()), v)
        } else {
            (root.map(Path::to_path_buf), v)
        };
        let Some(base) = base else { continue };
        let rest = rest.trim_matches(['/', '\\']);
        let dir = if rest.is_empty() || rest == "." {
            base
        } else if base.as_os_str().is_empty() {
            PathBuf::from(rest)
        } else {
            base.join(rest)
        };
        if !out.iter().any(|o| path_key(o) == path_key(&dir)) {
            out.push(dir);
        }
    }
    out
}

/// Every FGD around the game, with where it was found, and how many folders were looked at.
pub fn find_fgds(input: &ScanInput) -> (Vec<(PathBuf, Vec<FgdSource>)>, usize) {
    let mut f = Finder { found: Vec::new(), index: HashMap::new(), dirs: HashSet::new() };
    if let Some(gd) = &input.game_dir {
        f.dir(gd, FgdSource::Mod);
        f.dir(&gd.join("bin"), FgdSource::Mod);
        f.dir(&gd.join("fgd"), FgdSource::Mod);
    }
    if let Some(root) = &input.root {
        let bin = root.join("bin");
        f.dir(&bin, FgdSource::GameBin);
        f.dir(&bin.join("win64"), FgdSource::GameBin);
        f.dir(&bin.join("x64"), FgdSource::GameBin);
        f.dir(&bin.join("hammerplusplus"), FgdSource::HammerPlusPlus);
        f.dir(&bin.join("win64").join("hammerplusplus"), FgdSource::HammerPlusPlus);
        if let Some(gd) = &input.game_dir {
            let configs = [
                (bin.join("GameConfig.txt"), FgdSource::HammerConfig),
                (bin.join("win64").join("GameConfig.txt"), FgdSource::HammerConfig),
                (bin.join("hammerplusplus").join("hammerplusplus_gameconfig.txt"), FgdSource::HammerPlusPlusConfig),
                (
                    bin.join("win64").join("hammerplusplus").join("hammerplusplus_gameconfig.txt"),
                    FgdSource::HammerPlusPlusConfig,
                ),
            ];
            for (cfg, source) in configs {
                for fgd in config_fgds(&cfg, gd) {
                    if fgd.is_file() {
                        f.add(fgd.clone(), source);
                    }
                    if let Some(parent) = fgd.parent() {
                        f.dir(parent, source);
                    }
                }
            }
        }
    }
    if let Some(gd) = &input.game_dir
        && let Ok(bytes) = std::fs::read(gd.join("gameinfo.txt"))
    {
        for dir in search_path_dirs(&String::from_utf8_lossy(&bytes), input.root.as_deref(), gd) {
            f.dir(&dir, FgdSource::SearchPath);
            f.dir(&dir.join("bin"), FgdSource::SearchPath);
        }
    }
    for d in &input.extra_game_dirs {
        f.dir(d, FgdSource::ExtraGameDir);
        f.dir(&d.join("bin"), FgdSource::ExtraGameDir);
    }
    for (root, dirs) in &input.apps {
        f.dir(&root.join("bin"), FgdSource::SteamApp);
        for d in dirs {
            f.dir(d, FgdSource::SteamApp);
            f.dir(&d.join("bin"), FgdSource::SteamApp);
        }
    }
    for a in &input.active {
        f.add(a.clone(), FgdSource::InUse);
    }
    let n = f.dirs.len();
    (f.found, n)
}

/// The names of the @include lines of an FGD.
pub fn include_names(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.split("//").next().unwrap_or("").trim();
        if !line.get(..8).is_some_and(|h| h.eq_ignore_ascii_case("@include")) {
            continue;
        }
        let rest = line[8..].trim();
        let name = rest.strip_prefix('"').and_then(|r| r.split('"').next()).unwrap_or(rest).trim();
        if !name.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(name)) {
            out.push(name.to_owned());
        }
    }
    out
}

fn strip_includes(text: &str) -> String {
    text.lines()
        .filter(|l| !l.trim_start().get(..8).is_some_and(|h| h.eq_ignore_ascii_case("@include")))
        .collect::<Vec<_>>()
        .join("\n")
}

fn class_names(paths: &[PathBuf], include_dirs: &[PathBuf]) -> HashSet<String> {
    if paths.is_empty() {
        return HashSet::new();
    }
    match hp_fgd::Fgd::load_with_include_dirs(paths, include_dirs) {
        Ok(f) => f.classes.iter().map(|c| c.name.to_ascii_lowercase()).collect(),
        Err(_) => HashSet::new(),
    }
}
struct Pending {
    path: PathBuf,
    sources: Vec<FgdSource>,
    status: FgdStatus,
    fp: Fingerprint,
}

fn analyse(p: Pending, input: &ScanInput, active_classes: &HashSet<String>, found_dirs: &[PathBuf]) -> DetectedFgd {
    let path = p.path.as_path();
    let text = std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let includes = include_names(&text);
    let parent = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut dirs = vec![parent];
    dirs.extend(input.include_dirs.iter().cloned());
    let mut missing_includes = Vec::new();
    let mut include_files = Vec::new();
    for inc in &includes {
        if dirs.iter().any(|d| d.join(inc).is_file()) {
            continue;
        }
        match found_dirs.iter().map(|d| d.join(inc)).find(|f| f.is_file()) {
            Some(f) => {
                if !input.is_active(&f) {
                    include_files.push(f.clone());
                }
                dirs.push(f.parent().map(Path::to_path_buf).unwrap_or_default());
            }
            None => missing_includes.push(inc.clone()),
        }
    }
    let mut d = DetectedFgd {
        path: p.path.clone(),
        sources: p.sources,
        status: p.status,
        size: p.fp.size,
        mtime: p.fp.mtime,
        hash: p.fp.hash,
        classes_added: 0,
        classes_overridden: 0,
        point_classes: 0,
        brush_classes: 0,
        includes,
        missing_includes,
        missing_bases: Vec::new(),
        include_files,
        bases_in_other_files: Vec::new(),
        notes: 0,
        defines: Vec::new(),
        base_refs: Vec::new(),
    };
    // With its includes for what it can resolve, alone for what the file itself defines.
    let Ok(fgd) = hp_fgd::Fgd::load_with_include_dirs([path], &dirs) else { return d };
    d.notes = fgd.warnings.len();
    let defined: HashSet<String> = fgd.classes.iter().map(|c| c.name.to_ascii_lowercase()).collect();
    let own = hp_fgd::Fgd::parse(&strip_includes(&text), None);
    let mut missing: Vec<String> = Vec::new();
    for c in &own.classes {
        let lower = c.name.to_ascii_lowercase();
        d.defines.push(lower.clone());
        for b in c.bases() {
            let bl = b.to_ascii_lowercase();
            if !d.base_refs.contains(&bl) {
                d.base_refs.push(bl.clone());
            }
            if !defined.contains(&bl) && !active_classes.contains(&bl) && !missing.iter().any(|m| m.eq_ignore_ascii_case(b))
            {
                missing.push(b.to_owned());
            }
        }
        if c.kind.is_base() {
            continue;
        }
        if c.kind.is_solid() {
            d.brush_classes += 1;
        } else if c.kind.is_point() {
            d.point_classes += 1;
        }
        if active_classes.contains(&lower) {
            d.classes_overridden += 1;
        } else {
            d.classes_added += 1;
        }
    }
    d.missing_bases = missing;
    d
}

/// Scan for new and changed FGDs (reads the disk: call it off the UI thread).
pub fn scan(input: &ScanInput) -> ScanResult {
    let start = Instant::now();
    let (found, folders) = find_fgds(input);
    let mut out = ScanResult { game: input.game.clone(), folders, ..ScanResult::default() };
    let mut pending: Vec<Pending> = Vec::new();
    for (path, sources) in &found {
        let Some(fp) = Fingerprint::of(path) else { continue };
        let active = input.is_active(path);
        // CSEET: an FGD of a test game folder (a copy of a mod that has a profile) or of an ignored folder is
        // never offered. The mod's own folder and the FGDs in use are not concerned.
        let own = input.game_dir.as_deref().is_some_and(|g| crate::mod_profiles::is_inside(path, g));
        if !active && !own && input.copies.file_hidden(path).is_some() {
            out.in_test_copies.push(path.clone());
            continue;
        }
        // "in use" is only shown when it is the only place the file was found.
        let mut sources = sources.clone();
        if sources.len() > 1 {
            sources.retain(|s| *s != FgdSource::InUse);
        }
        match input.record.find(&input.game, path) {
            Some(k) if k.ignored => out.ignored.push(path.clone()),
            Some(k) if fp.matches(k) => {}
            Some(_) => {
                let status = if active { FgdStatus::Updated } else { FgdStatus::New };
                pending.push(Pending { path: path.clone(), sources, status, fp });
            }
            None if active => out.baseline.push((path.clone(), fp)),
            None => pending.push(Pending { path: path.clone(), sources, status: FgdStatus::New, fp }),
        }
    }
    if !pending.is_empty() {
        let active_classes = class_names(&input.active, &input.include_dirs);
        let mut found_dirs: Vec<PathBuf> = Vec::new();
        for (p, _) in &found {
            if let Some(d) = p.parent()
                && !found_dirs.iter().any(|f| f == d)
            {
                found_dirs.push(d.to_path_buf());
            }
        }
        for p in pending {
            out.offered.push(analyse(p, input, &active_classes, &found_dirs));
        }
        // A base class another offered file defines is not missing: Use orders that file first.
        let defined: Vec<(usize, Vec<String>)> = out.offered.iter().enumerate().map(|(i, d)| (i, d.defines.clone())).collect();
        for (i, d) in out.offered.iter_mut().enumerate() {
            let mut moved = Vec::new();
            d.missing_bases.retain(|b| {
                let bl = b.to_ascii_lowercase();
                let other = defined.iter().any(|(j, defs)| *j != i && defs.contains(&bl));
                if other {
                    moved.push(b.clone());
                }
                !other
            });
            d.bases_in_other_files = moved;
        }
    }
    out.found = found;
    out.millis = start.elapsed().as_millis() as u64;
    out
}

/// The order Use adds files in: @include files found elsewhere first, then each file after the files it
/// includes and the files that define its base classes (stable otherwise).
pub fn use_order(chosen: &[DetectedFgd]) -> Vec<PathBuf> {
    let n = chosen.len();
    let mut before: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (b, fb) in chosen.iter().enumerate() {
        for (a, fa) in chosen.iter().enumerate() {
            if a == b {
                continue;
            }
            let name = fa.file_name();
            let included = fb.includes.iter().any(|i| {
                Path::new(&i.replace('\\', "/"))
                    .file_name()
                    .is_some_and(|f| f.to_string_lossy().eq_ignore_ascii_case(&name))
            });
            let base = fb.base_refs.iter().any(|r| fa.defines.contains(r) && !fb.defines.contains(r));
            if included || base {
                before[b].push(a);
            }
        }
    }
    let mut out: Vec<PathBuf> = Vec::new();
    let push = |p: &Path, out: &mut Vec<PathBuf>| {
        if !out.iter().any(|o| path_key(o) == path_key(p)) {
            out.push(p.to_path_buf());
        }
    };
    let mut done = vec![false; n];
    loop {
        let Some(i) = (0..n).find(|&i| !done[i] && before[i].iter().all(|&a| done[a])) else { break };
        for f in &chosen[i].include_files {
            push(f, &mut out);
        }
        push(&chosen[i].path, &mut out);
        done[i] = true;
    }
    for i in (0..n).filter(|&i| !done[i]) {
        for f in &chosen[i].include_files {
            push(f, &mut out);
        }
        push(&chosen[i].path, &mut out);
    }
    out
}

/// What Use did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct UseReport {
    /// Files added to the extra FGDs of the game, in order.
    pub added: Vec<PathBuf>,
    /// Files in use that changed and are reloaded.
    pub reloaded: Vec<PathBuf>,
}

/// The state of the scan in the running editor.
#[derive(Debug, Default)]
pub struct FgdScanRuntime {
    started: bool,
    job: Option<Receiver<ScanResult>>,
    /// The last scan.
    pub last: Option<ScanResult>,
    /// The FGDs the prompt offers (Use, Not now and Ignore take them out).
    pub offer: Vec<DetectedFgd>,
    /// The prompt is shown.
    pub prompt_open: bool,
    /// Settings > Game or MCP asked for a scan.
    pub rescan: bool,
    /// When the last scan was started.
    pub started_at: Option<Instant>,
}

impl FgdScanRuntime {
    pub fn scanning(&self) -> bool {
        self.job.is_some()
    }
}

/// Whether the start-up task is on (Checks and automation: any interval but off).
pub fn enabled(state: &AppState) -> bool {
    crate::automation::layers(state).task(TASK_ID) != crate::automation::Interval::Off
}

/// Start a scan on a background thread with the current settings. Returns at once.
pub fn start(state: &mut AppState) {
    let settings = state.settings.clone();
    start_with(state, move || {
        let mut input = ScanInput::from_game(&settings.game);
        input.copies = crate::mod_profiles::mods::Classifier::from_settings(&settings);
        scan(&input)
    });
}

/// Start a scan made by `work` on a background thread (tests give their own input). Returns at once.
pub fn start_with(state: &mut AppState, work: impl FnOnce() -> ScanResult + Send + 'static) {
    let (tx, rx) = channel();
    let spawned = std::thread::Builder::new().name("hp-fgdscan".into()).spawn(move || {
        hp_sched::lower_current_thread(hp_sched::Level::BelowNormal);
        let _ = tx.send(work());
    });
    let rt = &mut state.runtime.fgd_scan;
    rt.started = true;
    rt.rescan = false;
    match spawned {
        Ok(_) => {
            rt.job = Some(rx);
            rt.started_at = Some(Instant::now());
        }
        Err(e) => log::warn!("FGD scan: cannot start the background thread: {e}"),
    }
}
/// At start-up: ask for the first scan when the task is on (the next [`tick`] starts it).
pub fn request_startup(state: &mut AppState) {
    if !state.runtime.fgd_scan.started && enabled(state) {
        state.runtime.fgd_scan.rescan = true;
    }
    state.runtime.fgd_scan.started = true;
}

/// Once per frame: starts a requested scan, picks up a finished one and opens the prompt. Never waits.
pub fn tick(state: &mut AppState) {
    if state.runtime.fgd_scan.rescan && state.runtime.fgd_scan.job.is_none() {
        start(state);
    }
    let Some(rx) = state.runtime.fgd_scan.job.as_ref() else { return };
    match rx.try_recv() {
        Ok(result) => {
            state.runtime.fgd_scan.job = None;
            finish(state, result);
        }
        Err(TryRecvError::Empty) => {}
        Err(TryRecvError::Disconnected) => state.runtime.fgd_scan.job = None,
    }
}

/// Wait for the running scan, at most `timeout` (MCP `wait` and tests). True when no scan is running.
pub fn wait(state: &mut AppState, timeout: Duration) -> bool {
    if state.runtime.fgd_scan.rescan && state.runtime.fgd_scan.job.is_none() {
        start(state);
    }
    let Some(rx) = state.runtime.fgd_scan.job.take() else { return true };
    match rx.recv_timeout(timeout) {
        Ok(result) => {
            finish(state, result);
            true
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            state.runtime.fgd_scan.job = Some(rx);
            false
        }
        Err(_) => true,
    }
}

fn finish(state: &mut AppState, result: ScanResult) {
    let mut changed = false;
    for (path, fp) in &result.baseline {
        changed |= state.settings.game.fgd_scan.remember(&result.game, path, fp, false);
    }
    if changed {
        state.settings_dirty = true;
    }
    log::info!(
        "FGD scan of {}: {} FGDs found in {} folders, {} offered, {} ignored, {} ms",
        result.game,
        result.found.len(),
        result.folders,
        result.offered.len(),
        result.ignored.len(),
        result.millis
    );
    let rt = &mut state.runtime.fgd_scan;
    rt.offer = result.offered.clone();
    rt.prompt_open = !rt.offer.is_empty();
    rt.last = Some(result);
}

fn take_offered(state: &mut AppState, paths: &[PathBuf]) -> Result<Vec<DetectedFgd>, String> {
    let rt = &mut state.runtime.fgd_scan;
    let mut pool: Vec<DetectedFgd> = rt.offer.clone();
    if let Some(l) = &rt.last {
        for d in &l.offered {
            if !pool.iter().any(|p| path_key(&p.path) == path_key(&d.path)) {
                pool.push(d.clone());
            }
        }
    }
    let mut out: Vec<DetectedFgd> = Vec::new();
    for p in paths {
        let key = path_key(p);
        match pool.iter().find(|d| path_key(&d.path) == key) {
            Some(d) => {
                if !out.iter().any(|o| path_key(&o.path) == key) {
                    out.push(d.clone());
                }
            }
            None => return Err(format!("{} is not a detected FGD (list_detected_fgds lists them)", p.display())),
        }
    }
    let keys: Vec<String> = out.iter().map(|d| path_key(&d.path)).collect();
    rt.offer.retain(|d| !keys.contains(&path_key(&d.path)));
    if let Some(l) = rt.last.as_mut() {
        l.offered.retain(|d| !keys.contains(&path_key(&d.path)));
    }
    if rt.offer.is_empty() {
        rt.prompt_open = false;
    }
    Ok(out)
}

fn game_of(state: &AppState) -> String {
    state.runtime.fgd_scan.last.as_ref().map_or_else(|| state.settings.game.active_game().to_owned(), |l| l.game.clone())
}

/// Use: add the files to the game's FGD list (includes and bases first) and reload the entity definitions.
pub fn use_fgds(state: &mut AppState, paths: &[PathBuf]) -> Result<UseReport, String> {
    let chosen = take_offered(state, paths)?;
    let game = game_of(state);
    let mut report = UseReport::default();
    let g = &mut state.settings.game;
    for p in use_order(&chosen) {
        let key = path_key(&p);
        let updated = chosen.iter().any(|d| path_key(&d.path) == key && d.status == FgdStatus::Updated);
        let is_override = g.fgd_override.as_ref().is_some_and(|o| path_key(o) == key);
        if updated || is_override || g.extra_fgds.iter().any(|q| path_key(q) == key) {
            report.reloaded.push(p.clone());
        } else {
            g.extra_fgds.push(p.clone());
            report.added.push(p.clone());
        }
        let fp =
            chosen.iter().find(|d| path_key(&d.path) == key).map(DetectedFgd::fingerprint).or_else(|| Fingerprint::of(&p));
        if let Some(fp) = fp {
            g.fgd_scan.remember(&game, &p, &fp, false);
        }
    }
    state.settings_dirty = true;
    state.assets.reload_fgd(&state.settings);
    Ok(report)
}

/// Ignore this file: never offered again (until Forget ignored files).
pub fn ignore_fgds(state: &mut AppState, paths: &[PathBuf]) -> Result<usize, String> {
    let chosen = take_offered(state, paths)?;
    let game = game_of(state);
    for d in &chosen {
        state.settings.game.fgd_scan.remember(&game, &d.path, &d.fingerprint(), true);
    }
    state.settings_dirty = true;
    Ok(chosen.len())
}

/// Not now: close the prompt (or take some files out of it); they are offered again at the next start or scan.
pub fn not_now(state: &mut AppState, paths: &[PathBuf]) -> Result<usize, String> {
    if paths.is_empty() {
        let rt = &mut state.runtime.fgd_scan;
        let n = rt.offer.len();
        rt.offer.clear();
        rt.prompt_open = false;
        return Ok(n);
    }
    let keys: Vec<String> = paths.iter().map(|p| path_key(p)).collect();
    let rt = &mut state.runtime.fgd_scan;
    let before = rt.offer.len();
    rt.offer.retain(|d| !keys.contains(&path_key(&d.path)));
    if rt.offer.is_empty() {
        rt.prompt_open = false;
    }
    Ok(before - rt.offer.len())
}

/// Forget the ignored files of the current game.
pub fn unignore(state: &mut AppState) -> usize {
    let game = state.settings.game.active_game().to_owned();
    let n = state.settings.game.fgd_scan.unignore_all(&game);
    if n > 0 {
        state.settings_dirty = true;
    }
    n
}
pub const TR: TrTable = &[
    ("fgdscan.title", "New entity definitions found", "Nouvelles d\u{e9}finitions d'entit\u{e9}s trouv\u{e9}es"),
    (
        "fgdscan.intro",
        "These FGD files are new or changed since they were last seen. Use them for this game?",
        "Ces fichiers FGD sont nouveaux ou ont chang\u{e9} depuis la derni\u{e8}re fois. Les utiliser pour ce jeu ?",
    ),
    ("fgdscan.status.new", "new", "nouveau"),
    ("fgdscan.status.updated", "updated", "mis \u{e0} jour"),
    ("fgdscan.classes", "{0} classes added, {1} overridden", "{0} classes ajout\u{e9}es, {1} remplac\u{e9}es"),
    ("fgdscan.missing_includes", "Missing @include: {0}", "@include manquant : {0}"),
    ("fgdscan.missing_bases", "Missing base classes: {0}", "Classes de base manquantes : {0}"),
    ("fgdscan.use", "Use", "Utiliser"),
    (
        "fgdscan.use_tip",
        "Add it to the game's FGD list (includes and bases first) and reload the entity definitions now",
        "L'ajouter \u{e0} la liste FGD du jeu (includes et bases d'abord) et recharger les d\u{e9}finitions maintenant",
    ),
    ("fgdscan.not_now", "Not now", "Pas maintenant"),
    ("fgdscan.not_now_tip", "Ask again at the next start", "Redemander au prochain d\u{e9}marrage"),
    ("fgdscan.ignore", "Ignore this file", "Ignorer ce fichier"),
    ("fgdscan.ignore_tip", "Never offer this file again", "Ne plus proposer ce fichier"),
    ("fgdscan.use_all", "Use all", "Tout utiliser"),
    ("fgdscan.not_now_all", "Not now for all", "Pas maintenant pour tous"),
    ("fgdscan.source.mod", "mod", "mod"),
    ("fgdscan.source.search_path", "gameinfo search path", "chemin de gameinfo"),
    ("fgdscan.source.game_bin", "game bin", "bin du jeu"),
    ("fgdscan.source.hammerplusplus", "Hammer++ folder", "dossier Hammer++"),
    ("fgdscan.source.hammer_config", "Hammer config", "config de Hammer"),
    ("fgdscan.source.hammerplusplus_config", "Hammer++ config", "config de Hammer++"),
    ("fgdscan.source.extra_game_dir", "extra game folder", "dossier de jeu en plus"),
    ("fgdscan.source.steam_app", "Steam AppID mount", "AppID Steam mont\u{e9}"),
    ("fgdscan.source.in_use", "in use", "utilis\u{e9}"),
    ("fgdscan.rescan", "Look for new FGDs", "Chercher de nouveaux FGD"),
    (
        "fgdscan.rescan_tip",
        "Look for new or changed FGD files in the game, the mod and its search paths, the extra folders, the AppID mounts and the Hammer / Hammer++ configs (in the background)",
        "Chercher des FGD nouveaux ou modifi\u{e9}s dans le jeu, le mod et ses chemins, les dossiers en plus, les AppID mont\u{e9}s et les configs Hammer / Hammer++ (en arri\u{e8}re-plan)",
    ),
    ("fgdscan.scanning", "Looking for new FGDs...", "Recherche de nouveaux FGD..."),
    (
        "fgdscan.result",
        "Last scan: {0} FGDs found, {1} new or updated, {2} ignored",
        "Derni\u{e8}re recherche : {0} FGD trouv\u{e9}s, {1} nouveaux ou mis \u{e0} jour, {2} ignor\u{e9}s",
    ),
    ("fgdscan.show", "Show the prompt", "Afficher la question"),
    ("fgdscan.unignore", "Forget ignored files", "Oublier les fichiers ignor\u{e9}s"),
];

#[cfg(test)]
#[path = "fgd_scan_tests.rs"]
mod tests;