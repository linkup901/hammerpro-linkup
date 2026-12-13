//! CSEET mod profiles: the mod health page. Per profile: gameinfo.txt, FGDs (missing files, missing @include,
//! class clashes, main FGD), missing content (VPKs, folders, extra folders, AppID mounts), compilers found,
//! static prop lump version, game exe and map folders. Every problem has a fix ([`fix`]).

use std::path::{Path, PathBuf};

use serde::Serialize;

use super::fgdset::{self, FgdSet, SetInput};
use super::gameinfo::{self, GameInfoReport};
use super::{ModProfile, discover, hammer, path_key};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Info,
    Warning,
    Error,
}

/// What a fix button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FixKind {
    /// Choose the game folder again (needs a path).
    PickGameDir,
    /// Build the FGD set again from the mod and its base game.
    RebuildFgds,
    /// Generate the include-only main FGD (a new file).
    GenerateMainFgd,
    /// Use the stock compilers of the base game.
    UseStockCompilers,
    /// Use the base game's exe.
    UseBaseExe,
    /// Take the missing folders / AppIDs out of the profile's mounts.
    RemoveMissingMounts,
    /// Take the missing map folders out of the profile.
    RemoveMissingMapDirs,
    /// Open gameinfo.txt in the text editor (it is never changed by CSEET).
    OpenGameinfo,
}

impl FixKind {
    pub fn id(self) -> &'static str {
        match self {
            FixKind::PickGameDir => "pick_game_dir",
            FixKind::RebuildFgds => "rebuild_fgds",
            FixKind::GenerateMainFgd => "generate_main_fgd",
            FixKind::UseStockCompilers => "use_stock_compilers",
            FixKind::UseBaseExe => "use_base_exe",
            FixKind::RemoveMissingMounts => "remove_missing_mounts",
            FixKind::RemoveMissingMapDirs => "remove_missing_map_dirs",
            FixKind::OpenGameinfo => "open_gameinfo",
        }
    }

    pub const ALL: [FixKind; 8] = [
        FixKind::PickGameDir,
        FixKind::RebuildFgds,
        FixKind::GenerateMainFgd,
        FixKind::UseStockCompilers,
        FixKind::UseBaseExe,
        FixKind::RemoveMissingMounts,
        FixKind::RemoveMissingMapDirs,
        FixKind::OpenGameinfo,
    ];

    pub fn from_id(id: &str) -> Option<FixKind> {
        Self::ALL.into_iter().find(|f| f.id().eq_ignore_ascii_case(id.trim()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Problem {
    /// Stable id (gameinfo_missing, vpk_missing, fgd_missing, ...).
    pub id: &'static str,
    pub level: Level,
    pub text: String,
    pub fix: FixKind,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct HealthReport {
    pub profile: String,
    pub name: String,
    pub gameinfo_ok: bool,
    pub gameinfo: GameInfoReport,
    pub fgds: Vec<PathBuf>,
    pub main_fgd: Option<PathBuf>,
    pub fgd_set: FgdSet,
    pub compilers: Vec<(String, bool)>,
    pub static_props: Option<String>,
    pub expected_static_props: Option<String>,
    pub problems: Vec<Problem>,
}

impl HealthReport {
    pub fn worst(&self) -> Option<Level> {
        self.problems.iter().map(|p| p.level).max()
    }
}

/// The static prop lump the stock engine of a base game reads (v6 for Source SDK Base 2013 SP).
fn expected_sprp(app_id: u32, mapbase: bool) -> Option<&'static str> {
    (!mapbase && app_id == 243_730).then_some("v6")
}

/// Check one profile (reads its files, writes nothing).
pub fn check(p: &ModProfile, libraries: &[PathBuf]) -> HealthReport {
    let mut r = HealthReport { profile: p.id.clone(), name: p.name.clone(), main_fgd: p.main_fgd.clone(), fgds: p.fgds.clone(), ..Default::default() };
    let add = |id: &'static str, level: Level, text: String, fix: FixKind, r: &mut HealthReport| {
        r.problems.push(Problem { id, level, text, fix });
    };
    // gameinfo.txt
    if p.game_dir.join("gameinfo.txt").is_file() {
        r.gameinfo = gameinfo::read(&p.game_dir, libraries);
        r.gameinfo_ok = r.gameinfo.found && r.gameinfo.warnings.iter().all(|w| !w.starts_with("gameinfo.txt"));
        for v in r.gameinfo.missing_vpks.clone() {
            add("vpk_missing", Level::Warning, format!("VPK not found: {}", v.display()), FixKind::OpenGameinfo, &mut r);
        }
        for d in r.gameinfo.missing_folders.clone() {
            add("search_path_missing", Level::Warning, format!("Search path folder not found: {}", d.display()), FixKind::OpenGameinfo, &mut r);
        }
        if r.gameinfo.app_id == 0 {
            add("no_steam_app_id", Level::Warning, "gameinfo.txt has no SteamAppId: the base game is unknown".into(), FixKind::OpenGameinfo, &mut r);
        }
        if !r.gameinfo_ok {
            add("gameinfo_unreadable", Level::Error, r.gameinfo.warnings.join("; "), FixKind::OpenGameinfo, &mut r);
        }
    } else {
        add("gameinfo_missing", Level::Error, format!("No gameinfo.txt in {}", p.game_dir.display()), FixKind::PickGameDir, &mut r);
    }
    // FGDs
    let configs: Vec<PathBuf> = p.fgds.clone();
    r.fgd_set = fgdset::build(&SetInput {
        game_dir: p.game_dir.clone(),
        base_root: r.gameinfo.base_root.clone().or_else(|| p.base_root.clone()),
        base_game_id: r.gameinfo.base_game_id.clone(),
        game_data: r.gameinfo.game_data.clone(),
        config_fgds: configs,
        skip: p.main_fgd.iter().cloned().collect(),
    });
    for f in &p.fgds {
        if !f.is_file() {
            add("fgd_missing", Level::Error, format!("FGD not found: {}", f.display()), FixKind::RebuildFgds, &mut r);
        }
    }
    match &p.main_fgd {
        Some(m) if !m.is_file() => {
            add("main_fgd_missing", Level::Error, format!("Main FGD not found: {}", m.display()), FixKind::GenerateMainFgd, &mut r)
        }
        Some(m) => {
            let text = std::fs::read(m).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            let dir = m.parent().map(Path::to_path_buf).unwrap_or_default();
            for inc in fgdset::include_names(&text) {
                if !dir.join(inc.replace('\\', "/")).is_file() {
                    add("main_fgd_include_missing", Level::Error, format!("{}: @include \"{inc}\" not found", m.display()), FixKind::GenerateMainFgd, &mut r);
                }
            }
        }
        None if p.fgds.is_empty() => {
            add("no_fgd", Level::Error, "No FGD: entities have no definitions".into(), FixKind::RebuildFgds, &mut r)
        }
        None => add("no_main_fgd", Level::Info, "No main FGD (the FGD list is loaded in order)".into(), FixKind::GenerateMainFgd, &mut r),
    }
    for m in r.fgd_set.missing_includes.clone() {
        add("fgd_include_missing", Level::Warning, format!("{}: @include \"{}\" not found", m.file.display(), m.include), FixKind::RebuildFgds, &mut r);
    }
    let order: Vec<String> = p.fgds.iter().map(|f| path_key(f)).collect();
    let mut clashes: Vec<String> = Vec::new();
    for c in &r.fgd_set.clashes {
        let in_profile: Vec<&PathBuf> = c.files.iter().filter(|f| order.contains(&path_key(f))).collect();
        if in_profile.len() < 2 {
            continue;
        }
        let w = in_profile
            .iter()
            .max_by_key(|f| order.iter().position(|o| *o == path_key(f)))
            .and_then(|f| f.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        clashes.push(format!("{} ({w})", c.class));
    }
    if !clashes.is_empty() {
        let text = format!("{} classes are defined in more than one FGD, the last wins: {}", clashes.len(), clashes.join(", "));
        add("fgd_class_clash", Level::Info, text, FixKind::RebuildFgds, &mut r);
    }
    // Content mounts.
    if p.extra_game_dirs.iter().any(|d| !d.is_dir()) {
        let list: Vec<String> = p.extra_game_dirs.iter().filter(|d| !d.is_dir()).map(|d| d.display().to_string()).collect();
        add("extra_folder_missing", Level::Warning, format!("Content folders not found: {}", list.join(", ")), FixKind::RemoveMissingMounts, &mut r);
    }
    let missing_apps: Vec<u32> = p.mount_app_ids.iter().copied().filter(|id| hp_fs::find_steam_app_in(*id, libraries).is_none()).collect();
    if !missing_apps.is_empty() {
        add("app_not_installed", Level::Warning, format!("Steam games not installed: {missing_apps:?}"), FixKind::RemoveMissingMounts, &mut r);
    }
    // Compilers.
    let chosen = p.compilers.iter().find(|c| c.id.eq_ignore_ascii_case(&p.compiler));
    for c in &p.compilers {
        let ok = c.steps.iter().filter(|s| s.kind.is_compile()).all(|s| Path::new(&s.exe).is_file());
        r.compilers.push((c.name.clone(), ok));
    }
    match chosen {
        Some(c) => {
            for s in c.steps.iter().filter(|s| s.kind.is_compile() && s.enabled) {
                if !Path::new(&s.exe).is_file() {
                    add("compiler_missing", Level::Error, format!("{}: {} not found", c.name, s.exe), FixKind::UseStockCompilers, &mut r);
                }
            }
        }
        None if !p.compiler.trim().is_empty() && !crate::settings::compilers::is_builtin_id(&p.compiler) && !p.compiler.starts_with(crate::settings::compilers::DETECTED_PREFIX) => {
            add("compiler_unknown", Level::Warning, format!("Compiler {} is not in the profile", p.compiler), FixKind::UseStockCompilers, &mut r)
        }
        None => {}
    }
    // Static prop lump.
    r.static_props = r.gameinfo.static_props.clone();
    r.expected_static_props = expected_sprp(r.gameinfo.app_id, r.gameinfo.mapbase).map(str::to_owned);
    if let (Some(have), Some(want)) = (&r.static_props, &r.expected_static_props)
        && have != want
    {
        add("sprp_version", Level::Error, format!("Static prop lump {have}, the base game reads {want}"), FixKind::OpenGameinfo, &mut r);
    }
    // Exe and folders.
    match &p.game_exe {
        Some(e) if !e.is_file() => add("exe_missing", Level::Error, format!("Game exe not found: {}", e.display()), FixKind::UseBaseExe, &mut r),
        None => add("exe_missing", Level::Warning, "No game exe".into(), FixKind::UseBaseExe, &mut r),
        _ => {}
    }
    if p.map_dirs.iter().any(|d| !d.is_dir()) {
        add("map_folder_missing", Level::Warning, "A map folder does not exist".into(), FixKind::RemoveMissingMapDirs, &mut r);
    }
    r.problems.sort_by(|a, b| b.level.cmp(&a.level));
    r
}

/// Apply a fix to a profile (the FGD fixes may write a new main FGD in `profiles_dir`; nothing else is
/// written). Returns what was done.
pub fn fix(p: &mut ModProfile, kind: FixKind, arg: Option<&Path>, libraries: &[PathBuf], profiles_dir: &Path) -> Result<String, String> {
    match kind {
        FixKind::PickGameDir => {
            let path = arg.ok_or("give the game folder (path)")?;
            let dir = gameinfo::game_dir_of(path).ok_or_else(|| format!("no gameinfo.txt in {}", path.display()))?;
            p.game_dir = dir.clone();
            p.game_id = super::game_id_for(p);
            Ok(format!("game folder: {}", dir.display()))
        }
        FixKind::RebuildFgds | FixKind::GenerateMainFgd => {
            let gi = gameinfo::read(&p.game_dir, libraries);
            let configs = hammer::read_all(&hammer::engine_roots(libraries));
            let config_fgds = configs
                .iter()
                .find(|c| path_key(&c.game_dir) == path_key(&p.game_dir))
                .map(|c| c.fgds.clone())
                .unwrap_or_default();
            let mut input = SetInput::from_gameinfo(&gi, config_fgds);
            input.skip = p.main_fgd.iter().cloned().collect();
            let set = fgdset::build(&input);
            if set.files.is_empty() {
                return Err("no FGD found for this mod".to_owned());
            }
            p.fgds = set.paths();
            if kind == FixKind::GenerateMainFgd || p.main_fgd.is_some() {
                let (path, written) = discover::generate_main_fgd(p, &set, profiles_dir)?;
                return Ok(format!("{} FGDs; main FGD {} {}", set.files.len(), path.display(), if written { "written" } else { "reused" }));
            }
            Ok(format!("{} FGDs in order", set.files.len()))
        }
        FixKind::UseStockCompilers => {
            let root = gameinfo::read(&p.game_dir, libraries).base_root.or_else(|| p.base_root.clone()).ok_or("the base game install folder is unknown")?;
            let c = discover::stock_compiler(&root, &p.name).ok_or_else(|| format!("no vbsp/vvis/vrad in {}", root.join("bin").display()))?;
            p.compilers.retain(|x| x.id != c.id);
            p.compiler = c.id.clone();
            p.compilers.push(c);
            Ok(format!("compilers: {}", root.join("bin").display()))
        }
        FixKind::UseBaseExe => {
            let exe = gameinfo::read(&p.game_dir, libraries).exe.ok_or("the base game exe was not found")?;
            p.game_exe = Some(exe.clone());
            Ok(format!("game exe: {}", exe.display()))
        }
        FixKind::RemoveMissingMounts => {
            let before = p.extra_game_dirs.len() + p.mount_app_ids.len();
            p.extra_game_dirs.retain(|d| d.is_dir());
            p.mount_app_ids.retain(|id| hp_fs::find_steam_app_in(*id, libraries).is_some());
            Ok(format!("{} mounts removed", before - p.extra_game_dirs.len() - p.mount_app_ids.len()))
        }
        FixKind::RemoveMissingMapDirs => {
            let before = p.map_dirs.len();
            p.map_dirs.retain(|d| d.is_dir());
            Ok(format!("{} map folders removed", before - p.map_dirs.len()))
        }
        FixKind::OpenGameinfo => {
            let file = p.game_dir.join("gameinfo.txt");
            if !file.is_file() {
                return Err(format!("{} not found", file.display()));
            }
            crate::os::reveal(&file).map_err(|e| e.to_string())?;
            Ok(format!("shown {}", file.display()))
        }
    }
}
