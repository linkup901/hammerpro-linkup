//! CSEET mod profiles: read a gameinfo.txt fully. SteamAppId and the SearchPaths (|gameinfo_path|,
//! |all_source_engine_paths|, absolute paths, VPKs, wildcards) give the base game, the folders and VPKs mounted,
//! the BSP format (version, static prop lump, limits) and the game exe. Missing VPKs and folders are reported.
//! The base game and its install folder come from hp-fs game detection (`GameProfile::from_game_dir`).

use std::path::{Path, PathBuf};

use serde::Serialize;

use super::path_key;

/// What a search path entry points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Folder,
    Vpk,
    /// A folder of folders (`custom/*`).
    Wildcard,
}

/// One line of SearchPaths.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SearchPath {
    /// The keys (Game, Mod, GameBin, Platform...).
    pub keys: Vec<String>,
    pub raw: String,
    pub resolved: PathBuf,
    pub kind: EntryKind,
    pub exists: bool,
}

impl SearchPath {
    pub fn has_key(&self, key: &str) -> bool {
        self.keys.iter().any(|k| k.eq_ignore_ascii_case(key))
    }
}

/// Everything read from a gameinfo.txt.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct GameInfoReport {
    pub game_dir: PathBuf,
    pub found: bool,
    pub game: Option<String>,
    pub title: Option<String>,
    pub kind: Option<String>,
    pub app_id: u32,
    pub tools_app_id: u32,
    pub game_data: Option<String>,
    pub mapbase: bool,
    pub base_game: Option<String>,
    pub base_game_id: Option<String>,
    pub base_root: Option<PathBuf>,
    pub search_paths: Vec<SearchPath>,
    /// Folders mounted for content ("game" search paths that exist), in order.
    pub mounts: Vec<PathBuf>,
    pub vpks: Vec<PathBuf>,
    pub missing_vpks: Vec<PathBuf>,
    pub missing_folders: Vec<PathBuf>,
    pub bsp_version: Option<u32>,
    pub static_props: Option<String>,
    pub limits: Option<String>,
    pub exe: Option<PathBuf>,
    pub warnings: Vec<String>,
}

impl GameInfoReport {
    /// The display name of the mod.
    pub fn name(&self) -> String {
        self.game
            .clone()
            .or_else(|| self.title.clone())
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| super::folder_name(&self.game_dir))
    }
}

/// A gameinfo.txt path or a folder holding one, to the game folder.
pub fn game_dir_of(path: &Path) -> Option<PathBuf> {
    if path.is_file() {
        let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
        return (name == "gameinfo.txt").then(|| path.parent().map(Path::to_path_buf)).flatten();
    }
    if path.join("gameinfo.txt").is_file() {
        return Some(path.to_path_buf());
    }
    None
}

/// A VPK named in gameinfo ("x.vpk") exists as x.vpk or as the multi-part x_dir.vpk.
pub fn vpk_exists(p: &Path) -> bool {
    if p.is_file() {
        return true;
    }
    let Some(stem) = p.file_stem().map(|s| s.to_string_lossy().into_owned()) else { return false };
    p.with_file_name(format!("{stem}_dir.vpk")).is_file()
}

/// Resolve one SearchPaths value.
pub fn resolve_value(value: &str, game_dir: &Path, engine_root: Option<&Path>) -> Option<PathBuf> {
    let v = value.trim();
    let lower = v.to_ascii_lowercase();
    let (base, rest): (Option<PathBuf>, &str) = if let Some(r) = lower.strip_prefix("|gameinfo_path|") {
        (Some(game_dir.to_path_buf()), &v[v.len() - r.len()..])
    } else if let Some(r) = lower.strip_prefix("|all_source_engine_paths|") {
        (engine_root.map(Path::to_path_buf), &v[v.len() - r.len()..])
    } else if Path::new(v).is_absolute() || v.get(1..3) == Some(":/") || v.get(1..3) == Some(":\\") {
        (Some(PathBuf::new()), v)
    } else {
        (engine_root.map(Path::to_path_buf), v)
    };
    let base = base?;
    let rest = rest.trim_matches(['/', '\\']);
    Some(if rest.is_empty() || rest == "." {
        base
    } else if base.as_os_str().is_empty() {
        PathBuf::from(rest.replace('/', std::path::MAIN_SEPARATOR_STR))
    } else {
        base.join(rest.replace('/', std::path::MAIN_SEPARATOR_STR))
    })
}

/// Parse the text of a gameinfo.txt (no file access but the existence checks).
pub fn parse(text: &str, game_dir: &Path, engine_root: Option<&Path>) -> GameInfoReport {
    let mut r = GameInfoReport { game_dir: game_dir.to_path_buf(), found: true, ..Default::default() };
    let kv = match hp_kv::parse(text) {
        Ok(k) => k,
        Err(e) => {
            r.warnings.push(format!("gameinfo.txt cannot be read: {e}"));
            return r;
        }
    };
    let Some(gi) = kv.child("GameInfo").or_else(|| kv.children.first()) else {
        r.warnings.push("gameinfo.txt has no GameInfo block".to_owned());
        return r;
    };
    let get = |k: &str| gi.get(k).map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
    r.game = get("game");
    r.title = get("title");
    r.kind = get("type");
    r.game_data = get("GameData");
    r.mapbase = text.to_ascii_lowercase().contains("mapbase");
    let Some(fs) = gi.child("FileSystem") else {
        r.warnings.push("gameinfo.txt has no FileSystem block".to_owned());
        return r;
    };
    r.app_id = fs.get("SteamAppId").and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    r.tools_app_id = fs.get("ToolsAppId").and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    if r.app_id == 0 {
        r.warnings.push("gameinfo.txt has no SteamAppId: the base game is unknown".to_owned());
    }
    let Some(paths) = fs.child("SearchPaths") else {
        r.warnings.push("gameinfo.txt has no SearchPaths".to_owned());
        return r;
    };
    for (key, value) in &paths.props {
        let keys: Vec<String> = key.split('+').map(|k| k.trim().to_owned()).filter(|k| !k.is_empty()).collect();
        let Some(resolved) = resolve_value(value, game_dir, engine_root) else {
            r.warnings.push(format!("{key} \"{value}\": the base game install folder is unknown"));
            continue;
        };
        let lower = value.trim().to_ascii_lowercase();
        let (kind, exists) = if lower.ends_with(".vpk") {
            (EntryKind::Vpk, vpk_exists(&resolved))
        } else if lower.ends_with('*') {
            let parent = resolved.parent().map(Path::to_path_buf).unwrap_or_default();
            (EntryKind::Wildcard, parent.is_dir())
        } else {
            (EntryKind::Folder, resolved.is_dir())
        };
        let content = keys.iter().any(|k| k.eq_ignore_ascii_case("game") || k.eq_ignore_ascii_case("mod"));
        match kind {
            EntryKind::Vpk => {
                r.vpks.push(resolved.clone());
                if !exists {
                    r.missing_vpks.push(resolved.clone());
                }
            }
            EntryKind::Folder => {
                if !exists && content {
                    r.missing_folders.push(resolved.clone());
                } else if exists && content && !r.mounts.iter().any(|m| path_key(m) == path_key(&resolved)) {
                    r.mounts.push(resolved.clone());
                }
            }
            EntryKind::Wildcard => {}
        }
        r.search_paths.push(SearchPath { keys, raw: value.trim().to_owned(), resolved, kind, exists });
    }
    for v in &r.missing_vpks {
        r.warnings.push(format!("VPK not found: {}", v.display()));
    }
    for d in &r.missing_folders {
        r.warnings.push(format!("folder not found: {}", d.display()));
    }
    r
}

/// The engine folder (the one with bin and the exe) a mod's absolute search paths point into: the parent of
/// the first mounted folder that has a bin folder.
fn engine_root_from_paths(text: &str, game_dir: &Path) -> Option<PathBuf> {
    let pre = parse(text, game_dir, None);
    pre.search_paths
        .iter()
        .filter(|s| s.kind == EntryKind::Folder && s.exists && !super::is_inside(&s.resolved, game_dir))
        .filter_map(|s| s.resolved.parent().map(Path::to_path_buf))
        .find(|root| root.join("bin").is_dir())
}

/// Read the gameinfo.txt of a game folder, with the base game found through hp-fs (Steam libraries).
pub fn read(game_dir: &Path, libraries: &[PathBuf]) -> GameInfoReport {
    let file = game_dir.join("gameinfo.txt");
    let text = match std::fs::metadata(&file) {
        Ok(m) if m.len() > 4 * 1024 * 1024 => {
            return GameInfoReport {
                game_dir: game_dir.to_path_buf(),
                warnings: vec!["gameinfo.txt is larger than 4 MB".to_owned()],
                ..Default::default()
            };
        }
        Ok(_) => std::fs::read(&file).map(|b| String::from_utf8_lossy(&b).into_owned()).ok(),
        Err(_) => None,
    };
    let Some(text) = text else {
        return GameInfoReport {
            game_dir: game_dir.to_path_buf(),
            warnings: vec![format!("no gameinfo.txt in {}", game_dir.display())],
            ..Default::default()
        };
    };
    let profile = hp_fs::GameProfile::from_game_dir(game_dir, libraries);
    let root = profile
        .as_ref()
        .map(|p| p.root.clone())
        .filter(|r| !r.as_os_str().is_empty() && r.join("bin").is_dir())
        .or_else(|| engine_root_from_paths(&text, game_dir))
        .or_else(|| game_dir.parent().filter(|p| p.join("bin").is_dir()).map(Path::to_path_buf));
    let mut r = parse(&text, game_dir, root.as_deref());
    r.base_root = root.clone();
    let base = hp_fs::games::known_game_of_app(r.app_id);
    r.base_game = base.map(|b| b.name.to_owned()).or_else(|| hp_fs::steam_app_name(r.app_id));
    r.base_game_id = base.map(|b| b.id.to_owned());
    if let Some(p) = &profile {
        let f = p.format();
        if p.branch.is_some() {
            r.bsp_version = Some(f.version as u32);
            r.static_props = Some(f.static_props.name().to_owned());
            r.limits = Some(if f.limits == hp_bsp_limits_gmod() { "Garry's Mod" } else { "Valve" }.to_owned());
        }
        r.exe = p.exe.clone().filter(|e| root.as_ref().is_some_and(|r| e.starts_with(r)));
    }
    if r.exe.is_none()
        && let Some(root) = &root
    {
        let exes: &[&str] = base.map_or(&["hl2_win64.exe", "hl2.exe"], |b| b.exes);
        r.exe = exes.iter().map(|e| root.join(e)).find(|e| e.is_file());
    }
    if r.exe.is_none() {
        r.warnings.push("the game exe was not found".to_owned());
    }
    r
}

fn hp_bsp_limits_gmod() -> hp_fs::games::LimitSet {
    hp_fs::games::LimitSet::Gmod
}
