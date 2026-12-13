//! CSEET mod profiles: import from Hammer++ and Hammer. Reads bin\hammerplusplus\hammerplusplus_gameconfig.txt
//! and bin\GameConfig.txt (also under bin\win64) of every installed Source game and turns each configuration
//! into a profile: game folder, GameData FGDs in order, compilers (BSP / Vis / Light), map and BSP folders,
//! game exe. The files are only read, never written.

use std::path::{Path, PathBuf};

use serde::Serialize;

use super::{ModProfile, ProfileSource, path_key};
use crate::settings::{CompilerProfile, CompilerStep, CompilerStepKind};

/// Which editor a configuration file belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigKind {
    HammerPlusPlus,
    Hammer,
}

/// One game configuration of a Hammer config file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct HammerConfig {
    pub name: String,
    pub file: PathBuf,
    pub plusplus: bool,
    pub game_dir: PathBuf,
    pub fgds: Vec<PathBuf>,
    pub game_exe: Option<PathBuf>,
    pub game_exe_dir: Option<PathBuf>,
    pub bsp: Option<PathBuf>,
    pub vis: Option<PathBuf>,
    pub light: Option<PathBuf>,
    pub map_dir: Option<PathBuf>,
    pub bsp_dir: Option<PathBuf>,
}

fn path_of(v: Option<&str>) -> Option<PathBuf> {
    v.map(str::trim).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Parse the text of a Hammer or Hammer++ game configuration file.
pub fn parse(text: &str, file: &Path, plusplus: bool) -> Vec<HammerConfig> {
    let Ok(root) = hp_kv::parse(text) else { return Vec::new() };
    let configs = root.child("Configs").unwrap_or(&root);
    let Some(games) = configs.child("Games") else { return Vec::new() };
    let mut out = Vec::new();
    for g in &games.children {
        let Some(dir) = path_of(g.get("GameDir")) else { continue };
        let mut c = HammerConfig {
            name: g.name.trim().to_owned(),
            file: file.to_path_buf(),
            plusplus,
            game_dir: dir,
            ..Default::default()
        };
        if let Some(h) = g.child("Hammer") {
            let mut data: Vec<(u32, PathBuf)> = h
                .props
                .iter()
                .filter_map(|(k, v)| {
                    let n = k.to_ascii_lowercase().strip_prefix("gamedata")?.trim().parse::<u32>().ok()?;
                    path_of(Some(v)).map(|p| (n, p))
                })
                .collect();
            data.sort_by_key(|d| d.0);
            for (_, p) in data {
                if !c.fgds.iter().any(|f| path_key(f) == path_key(&p)) {
                    c.fgds.push(p);
                }
            }
            c.game_exe = path_of(h.get("GameExe"));
            c.game_exe_dir = path_of(h.get("GameExeDir"));
            c.bsp = path_of(h.get("BSP"));
            c.vis = path_of(h.get("Vis"));
            c.light = path_of(h.get("Light"));
            c.map_dir = path_of(h.get("MapDir"));
            c.bsp_dir = path_of(h.get("BSPDir"));
        }
        out.push(c);
    }
    out
}

/// The config files of one engine install folder that exist (Hammer++ first).
pub fn config_files(root: &Path) -> Vec<(PathBuf, bool)> {
    let bin = root.join("bin");
    [
        (bin.join("hammerplusplus").join("hammerplusplus_gameconfig.txt"), true),
        (bin.join("win64").join("hammerplusplus").join("hammerplusplus_gameconfig.txt"), true),
        (bin.join("GameConfig.txt"), false),
        (bin.join("win64").join("GameConfig.txt"), false),
    ]
    .into_iter()
    .filter(|(p, _)| p.is_file())
    .collect()
}

/// Read one config file (at most 4 MB).
pub fn read_file(file: &Path, plusplus: bool) -> Vec<HammerConfig> {
    match std::fs::metadata(file) {
        Ok(m) if m.is_file() && m.len() <= 4 * 1024 * 1024 => {}
        _ => return Vec::new(),
    }
    let Ok(bytes) = std::fs::read(file) else { return Vec::new() };
    parse(&String::from_utf8_lossy(&bytes), file, plusplus)
}

/// The engine install folders of the installed Source games (their bin folder may hold Hammer configs).
pub fn engine_roots(libraries: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for lib in libraries {
        let common = lib.join("steamapps").join("common");
        let Ok(read) = std::fs::read_dir(&common) else { continue };
        let mut dirs: Vec<PathBuf> = read.flatten().map(|e| e.path()).filter(|p| p.join("bin").is_dir()).collect();
        dirs.sort();
        for d in dirs {
            if !out.iter().any(|o| path_key(o) == path_key(&d)) {
                out.push(d);
            }
        }
    }
    out
}

/// Every Hammer++ and Hammer configuration of the installed games. A game folder configured in both keeps
/// the Hammer++ one.
pub fn read_all(roots: &[PathBuf]) -> Vec<HammerConfig> {
    let mut out: Vec<HammerConfig> = Vec::new();
    for root in roots {
        for (file, plusplus) in config_files(root) {
            for c in read_file(&file, plusplus) {
                if !out.iter().any(|o| path_key(&o.game_dir) == path_key(&c.game_dir)) {
                    out.push(c);
                }
            }
        }
    }
    out
}

/// The compilers of a configuration as a CSEET compiler profile (BSP, Vis, Light).
pub fn compiler_of(c: &HammerConfig) -> Option<CompilerProfile> {
    let steps: Vec<CompilerStep> = [(CompilerStepKind::Bsp, &c.bsp), (CompilerStepKind::Vis, &c.vis), (CompilerStepKind::Rad, &c.light)]
        .into_iter()
        .filter_map(|(k, exe)| exe.as_ref().map(|e| CompilerStep::new(k, e.display().to_string(), k.default_args())))
        .collect();
    if steps.is_empty() {
        return None;
    }
    let editor = if c.plusplus { "Hammer++" } else { "Hammer" };
    Some(CompilerProfile {
        id: format!("{}{}", crate::settings::compilers::USER_PREFIX, super::slug(&format!("{editor} {}", c.name))),
        name: format!("{} ({editor})", c.name),
        steps,
        ..CompilerProfile::default()
    })
}

/// A profile made from a configuration (no file read).
pub fn profile_of(c: &HammerConfig) -> ModProfile {
    let mut p = ModProfile::for_game_dir(&c.name, &c.game_dir);
    p.source = if c.plusplus { ProfileSource::HammerPlusPlus } else { ProfileSource::Hammer };
    p.hammer_config = c.name.clone();
    p.fgds = c.fgds.clone();
    if let Some(comp) = compiler_of(c) {
        p.compiler = comp.id.clone();
        p.compilers.push(comp);
    }
    p.map_dirs = c.map_dir.iter().cloned().collect();
    p.bsp_dir = c.bsp_dir.clone().filter(|b| path_key(b) != path_key(&c.game_dir.join("maps")));
    p.game_exe = c.game_exe.clone();
    p.base_root = c.game_exe_dir.clone();
    p.game_id = super::game_id_for(&p);
    p
}
