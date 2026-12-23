//! CSEET: mod profiles. Each Source mod (or game) gets one profile that holds everything that changes with the
//! mod: the game folder (gameinfo.txt) and its base game, the FGDs (and a generated include-only main FGD), the
//! extra content folders and Steam AppID mounts, the compilers, the named compile presets (with the lighting
//! compiler Auto order), the per-mod Checks and automation overrides, the map folders, the game exe and launch
//! arguments and the recent maps.
//!
//! The live settings (`Settings::game`, `Settings::compile`, `Settings::automation`) always hold the active
//! profile: switching captures them into the profile left and applies the profile chosen, then reloads the
//! content and the FGDs live ([`switch`]). The first time a settings file without profiles is loaded, the single
//! Settings > Game configuration becomes the first profile ([`migrate`]); the first `Settings::save` of the
//! converted settings backs the old file up first ([`backup_before_migration`]); loading alone writes nothing.
//!
//! Nothing here writes Hammer / Hammer++ configuration files, gameinfo.txt or FGD files: they are only read.
//! The generated main FGD is a new file in the profile's own folder (never overwrites a file).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::automation::AutomationSettings;
use crate::settings::{CompilerProfile, NamedPreset, Settings};
use crate::state::AppState;
use crate::{Severity, tf};

pub mod discover;
pub mod fgdset;
pub mod gameinfo;
pub mod hammer;
pub mod health;
pub mod mods;
pub mod new_maps;
pub mod portable;
mod tr;
#[cfg(test)]
mod mods_tests;
#[cfg(test)]
mod tests;

pub use tr::TR;

/// The id of the start-up task (Checks and automation) that looks for new mods.
pub const TASK_ID: &str = "mod_scan";
/// Profiles kept.
pub const MAX_PROFILES: usize = 128;
/// Recent maps kept per profile.
pub const MAX_RECENT: usize = 16;
/// Longest profile name.
pub const MAX_NAME: usize = 96;

/// Where a profile came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileSource {
    /// Made from the old single Settings > Game configuration.
    Migrated,
    /// Imported from Hammer++ (hammerplusplus_gameconfig.txt).
    HammerPlusPlus,
    /// Imported from Hammer (GameConfig.txt).
    Hammer,
    /// Found at start-up and set up from the prompt.
    Detected,
    /// Dropped on the window or File > Add mod.
    Added,
    /// Imported from a profile file.
    Imported,
    /// Made by hand or through MCP.
    #[default]
    Manual,
}

impl ProfileSource {
    pub fn id(self) -> &'static str {
        match self {
            ProfileSource::Migrated => "migrated",
            ProfileSource::HammerPlusPlus => "hammerplusplus",
            ProfileSource::Hammer => "hammer",
            ProfileSource::Detected => "detected",
            ProfileSource::Added => "added",
            ProfileSource::Imported => "imported",
            ProfileSource::Manual => "manual",
        }
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// One mod (or game) and everything that goes with it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModProfile {
    /// Stable id (lower case, made from the name).
    pub id: String,
    pub name: String,
    pub source: ProfileSource,
    /// The folder with gameinfo.txt.
    pub game_dir: PathBuf,
    /// Hammer Pro's game id for it (hl2, ep2, mod:<folder>, dir:<path>...).
    pub game_id: String,
    /// SteamAppId of gameinfo.txt (the base game) and its name.
    pub base_app_id: u32,
    pub base_game: String,
    /// The engine install folder of the base game (bin, the exe).
    pub base_root: Option<PathBuf>,
    /// The FGDs in load order (base game first, mod overrides last).
    pub fgds: Vec<PathBuf>,
    /// The include-only main FGD (loaded alone when set).
    pub main_fgd: Option<PathBuf>,
    pub extra_game_dirs: Vec<PathBuf>,
    pub mount_app_ids: Vec<u32>,
    pub compilers: Vec<CompilerProfile>,
    /// The compiler chosen for this mod (an id of compilers or a detected / built-in one).
    pub compiler: String,
    pub named_presets: Vec<NamedPreset>,
    pub named_preset: String,
    pub lighting_auto_order: Vec<crate::settings::lighting_auto::AutoOption>,
    /// Per-mod Checks and automation overrides.
    pub automation: AutomationSettings,
    /// Map source folders (the first is the default folder of Open / Save).
    pub map_dirs: Vec<PathBuf>,
    /// Where compiled maps go (empty: <game_dir>/maps).
    pub bsp_dir: Option<PathBuf>,
    pub game_exe: Option<PathBuf>,
    pub launch_args: String,
    pub recent_maps: Vec<PathBuf>,
    /// The name of the Hammer configuration it was imported from.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub hammer_config: String,
    /// The profile was made on another PC and some paths were not found (export / import).
    #[serde(skip_serializing_if = "is_false")]
    pub unresolved: bool,
    /// The maps the new maps indicator leaves out for this mod (None: `mods.new_maps_ignore`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_maps_ignore: Option<Vec<String>>,
}

impl ModProfile {
    /// A profile for a game folder, nothing else filled in.
    pub fn for_game_dir(name: &str, game_dir: &Path) -> ModProfile {
        ModProfile { id: slug(name), name: name.to_owned(), game_dir: game_dir.to_path_buf(), ..ModProfile::default() }
    }

    /// The maps folder compiled maps are copied to.
    pub fn maps_dir(&self) -> PathBuf {
        self.bsp_dir.clone().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| self.game_dir.join("maps"))
    }

    /// The folders a map can be in to belong to this profile (map sources, maps, the game folder).
    pub fn owned_dirs(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = self.map_dirs.clone();
        if !self.game_dir.as_os_str().is_empty() {
            out.push(self.maps_dir());
            out.push(self.game_dir.clone());
            out.push(self.game_dir.join("mapsrc"));
        }
        out.retain(|p| !p.as_os_str().is_empty());
        out
    }

    pub fn add_recent(&mut self, map: &Path) {
        self.recent_maps.retain(|p| path_key(p) != path_key(map));
        self.recent_maps.insert(0, map.to_path_buf());
        self.recent_maps.truncate(MAX_RECENT);
    }
}

/// The profiles of the settings file (`[mod_profiles]`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModProfilesSettings {
    pub profiles: Vec<ModProfile>,
    /// The id of the active profile.
    pub active: String,
    /// Game folders the mod finder never offers again (Ignore).
    pub ignored: Vec<PathBuf>,
    /// The old single configuration was turned into the first profile.
    pub migrated: bool,
    /// Never ask which profile an ambiguous map belongs to (keep the active one).
    #[serde(skip_serializing_if = "is_false")]
    pub never_ask: bool,
    /// The file was loaded before the conversion: Settings::save backs it up first (not saved).
    #[serde(skip)]
    pub backup_pending: bool,
}

impl ModProfilesSettings {
    pub fn is_default(&self) -> bool {
        *self == ModProfilesSettings::default()
    }

    fn index(&self, id: &str) -> Option<usize> {
        let id = id.trim();
        if id.is_empty() {
            return None;
        }
        self.profiles
            .iter()
            .position(|p| p.id.eq_ignore_ascii_case(id))
            .or_else(|| self.profiles.iter().position(|p| p.name.trim().eq_ignore_ascii_case(id)))
    }

    pub fn find(&self, id: &str) -> Option<&ModProfile> {
        self.index(id).map(|i| &self.profiles[i])
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut ModProfile> {
        let i = self.index(id)?;
        self.profiles.get_mut(i)
    }

    pub fn active(&self) -> Option<&ModProfile> {
        self.find(&self.active)
    }

    /// The profile whose game folder is `dir`.
    pub fn by_game_dir(&self, dir: &Path) -> Option<&ModProfile> {
        let key = path_key(dir);
        self.profiles.iter().find(|p| path_key(&p.game_dir) == key)
    }

    /// A free id made from `name`.
    pub fn unique_id(&self, name: &str) -> String {
        let base = slug(name);
        let taken = |id: &str| self.profiles.iter().any(|p| p.id.eq_ignore_ascii_case(id));
        if !taken(&base) {
            return base;
        }
        (2..10_000).map(|n| format!("{base}-{n}")).find(|id| !taken(id)).unwrap_or(base)
    }

    /// Add a profile (its id made unique). Returns the id.
    pub fn add(&mut self, mut p: ModProfile) -> Result<String, String> {
        if self.profiles.len() >= MAX_PROFILES {
            return Err(format!("at most {MAX_PROFILES} profiles"));
        }
        if p.name.trim().is_empty() {
            p.name = folder_name(&p.game_dir);
        }
        p.name = p.name.chars().take(MAX_NAME).collect();
        let wanted = if p.id.trim().is_empty() { p.name.clone() } else { p.id.clone() };
        p.id = self.unique_id(&wanted);
        let id = p.id.clone();
        self.profiles.push(p);
        Ok(id)
    }
}

/// Lower-case id: letters, digits and dashes.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out: String = out.trim_end_matches('-').chars().take(48).collect();
    if out.is_empty() { "mod".to_owned() } else { out }
}

/// A path compared without case or slash differences (Windows).
pub fn path_key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    s.trim_end_matches('/').to_ascii_lowercase()
}

/// `inner` is `outer` or inside it.
pub fn is_inside(inner: &Path, outer: &Path) -> bool {
    let (i, o) = (path_key(inner), path_key(outer));
    !o.is_empty() && (i == o || i.starts_with(&format!("{o}/")))
}

pub fn folder_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

/// Copy the live settings of the active mod into `p`.
pub fn capture(s: &Settings, p: &mut ModProfile) {
    let g = &s.game;
    let c = &s.compile;
    if !g.game.trim().is_empty() {
        p.game_id = g.game.clone();
    }
    if let Some(d) = g.game_dir_of(&g.game) {
        p.game_dir = d.to_path_buf();
    }
    p.main_fgd = g.fgd_override.clone().filter(|f| !f.as_os_str().is_empty());
    p.fgds = g.extra_fgds.clone();
    p.extra_game_dirs = g.extra_game_dirs.clone();
    p.mount_app_ids = g.mount_app_ids.clone();
    p.compilers = c.compilers.clone();
    p.compiler = c.compiler_by_game.get(&g.game).cloned().unwrap_or_default();
    p.named_presets = c.named_presets.clone();
    p.named_preset = c.named_preset.clone();
    p.lighting_auto_order = c.lighting_auto_order.clone();
    p.automation = s.automation.clone();
    if let Some(d) = &g.map_dir {
        p.map_dirs.retain(|m| path_key(m) != path_key(d));
        p.map_dirs.insert(0, d.clone());
    }
    p.bsp_dir = c.maps_dir_override.clone().filter(|d| !d.as_os_str().is_empty());
    p.game_exe = c.game_exe_path.clone().filter(|d| !d.as_os_str().is_empty());
    p.launch_args = c.game_args.clone();
}

/// Make `p` the live settings (game, FGDs, mounts, compilers, presets, automation, folders, exe).
pub fn apply(s: &mut Settings, p: &ModProfile) {
    let id = if p.game_id.trim().is_empty() { game_id_for(p) } else { p.game_id.clone() };
    let g = &mut s.game;
    g.game = id.clone();
    g.map_game = None;
    if !p.game_dir.as_os_str().is_empty() {
        g.game_dirs.insert(id.clone(), p.game_dir.clone());
    }
    g.fgd_override = p.main_fgd.clone();
    g.extra_fgds = p.fgds.clone();
    g.extra_game_dirs = p.extra_game_dirs.clone();
    g.mount_app_ids = p.mount_app_ids.clone();
    g.map_dir = p.map_dirs.first().cloned();
    let c = &mut s.compile;
    c.compilers = p.compilers.clone();
    if p.compiler.trim().is_empty() {
        c.compiler_by_game.remove(&id);
    } else {
        c.compiler_by_game.insert(id.clone(), p.compiler.clone());
    }
    c.named_presets = p.named_presets.clone();
    c.named_preset = p.named_preset.clone();
    if !p.lighting_auto_order.is_empty() {
        c.lighting_auto_order = p.lighting_auto_order.clone();
    }
    c.maps_dir_override = p.bsp_dir.clone();
    c.game_exe_path = p.game_exe.clone();
    c.game_args = p.launch_args.clone();
    s.automation = p.automation.clone();
    s.sync_game();
}

/// The game id Hammer Pro uses for a profile's folder: a known game, a source mod or a folder.
pub fn game_id_for(p: &ModProfile) -> String {
    let dir = &p.game_dir;
    if dir.as_os_str().is_empty() {
        return hp_fs::GMOD_ID.to_owned();
    }
    let folder = folder_name(dir);
    let install = dir.parent().map(folder_name).unwrap_or_default();
    if install.eq_ignore_ascii_case("sourcemods") {
        return format!("mod:{folder}");
    }
    if let Some(g) = hp_fs::KNOWN_GAMES.iter().find(|g| {
        g.game_folder.eq_ignore_ascii_case(&folder) && g.install_dirs.iter().any(|d| d.eq_ignore_ascii_case(&install))
    }) {
        return g.id.to_owned();
    }
    format!("dir:{}", dir.display())
}

/// The settings file still holds the single Settings > Game configuration (no profile yet).
pub fn needs_migration(s: &Settings) -> bool {
    !s.mod_profiles.migrated && s.mod_profiles.profiles.is_empty()
}

/// Turn the single Settings > Game configuration into the first profile (once). Reads no file.
pub fn migrate(s: &mut Settings) -> bool {
    if !needs_migration(s) {
        s.mod_profiles.migrated = true;
        return false;
    }
    let id = s.game.game.trim().to_owned();
    let dir = s.game.game_dir_of(&id).map(Path::to_path_buf);
    let name = match (hp_fs::known_game(&id), &dir) {
        (None, Some(d)) => folder_name(d),
        (Some(k), _) => k.name.to_owned(),
        (None, None) if id.is_empty() => "Garry's Mod".to_owned(),
        (None, None) => id.clone(),
    };
    let mut p = ModProfile { name, source: ProfileSource::Migrated, game_id: id, ..Default::default() };
    if let Some(d) = dir {
        p.game_dir = d;
    }
    capture(s, &mut p);
    p.recent_maps = s.recent_files.iter().take(MAX_RECENT).cloned().collect();
    if let Ok(pid) = s.mod_profiles.add(p) {
        s.mod_profiles.active = pid;
    }
    s.mod_profiles.migrated = true;
    true
}

/// Copy the settings file next to itself before the first conversion (never overwrites a backup).
pub fn backup_before_migration(path: &Path) -> Option<PathBuf> {
    if !path.is_file() {
        return None;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    let name = path.file_name()?.to_string_lossy().into_owned();
    let prefix = format!("{name}.pre-modprofiles-");
    let dir = path.parent().unwrap_or(Path::new("."));
    if std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| e.file_name().to_string_lossy().starts_with(&prefix)) {
        return None;
    }
    let mut backup = path.with_file_name(format!("{name}.pre-modprofiles-{stamp}.bak"));
    let mut n = 2;
    while backup.exists() {
        backup = path.with_file_name(format!("{name}.pre-modprofiles-{stamp}-{n}.bak"));
        n += 1;
    }
    match std::fs::copy(path, &backup) {
        Ok(_) => Some(backup),
        Err(e) => {
            log::warn!("mod profiles: cannot back up {}: {e}", path.display());
            None
        }
    }
}

/// Keep the active profile in step with the live settings.
pub fn sync_active(s: &mut Settings) {
    let id = s.mod_profiles.active.clone();
    let snapshot = s.clone();
    if let Some(p) = s.mod_profiles.find_mut(&id) {
        capture(&snapshot, p);
    }
}

/// Switch the live settings to another profile without a restart (no content reload: see [`switch`]).
pub fn switch_settings(s: &mut Settings, id: &str) -> Result<bool, String> {
    let Some(next) = s.mod_profiles.find(id).cloned() else {
        return Err(format!("no mod profile {id} (list_mod_profiles gives the ids)"));
    };
    if next.id.eq_ignore_ascii_case(&s.mod_profiles.active) {
        return Ok(false);
    }
    sync_active(s);
    apply(s, &next);
    s.mod_profiles.active = next.id.clone();
    Ok(true)
}

/// Switch to another profile: settings, then the content, the FGDs and the compile settings reload live.
pub fn switch(state: &mut AppState, id: &str) -> Result<bool, String> {
    let changed = switch_settings(&mut state.settings, id)?;
    if changed {
        state.settings_dirty = true;
        state.assets.remount(&state.settings);
        state.assets.reload_fgd(&state.settings);
        let name = state.settings.mod_profiles.active().map(|p| p.name.clone()).unwrap_or_default();
        state.notify(Severity::Info, tf!("modprof.switched", name));
    }
    Ok(changed)
}

/// Add a profile and optionally make it active.
pub fn add_profile(state: &mut AppState, p: ModProfile, activate: bool) -> Result<String, String> {
    let id = state.settings.mod_profiles.add(p)?;
    state.settings_dirty = true;
    if activate {
        switch(state, &id)?;
    }
    Ok(id)
}

/// Remove a profile (not the active one).
pub fn remove_profile(s: &mut Settings, id: &str) -> Result<ModProfile, String> {
    let Some(p) = s.mod_profiles.find(id).cloned() else { return Err(format!("no mod profile {id}")) };
    if p.id.eq_ignore_ascii_case(&s.mod_profiles.active) {
        return Err("switch to another profile before removing the active one".to_owned());
    }
    s.mod_profiles.profiles.retain(|q| q.id != p.id);
    Ok(p)
}

/// The profile kept with a map (sidecar section `mod_profile`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MapProfile {
    pub id: String,
}

impl crate::sidecar::SidecarSection for MapProfile {
    const NAME: &'static str = "mod_profile";
}

/// Which profile a map belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MapPick {
    /// No profile matches (keep the active one).
    None,
    /// One profile: its id.
    One(String),
    /// More than one profile matches equally well: ask.
    Ambiguous(Vec<String>),
}

/// The profile for a map: the id kept with the map wins, then the profile whose folders hold it (the deepest
/// folder wins; equal depths are ambiguous).
pub fn pick_for_map(ps: &ModProfilesSettings, map: &Path, stored: Option<&str>) -> MapPick {
    if let Some(id) = stored.map(str::trim).filter(|i| !i.is_empty())
        && let Some(p) = ps.find(id)
    {
        return MapPick::One(p.id.clone());
    }
    let mut best: Vec<(usize, String)> = Vec::new();
    for p in &ps.profiles {
        let depth = p
            .owned_dirs()
            .iter()
            .filter(|d| is_inside(map, d))
            .map(|d| path_key(d).matches('/').count() + 1)
            .max();
        if let Some(d) = depth {
            best.push((d, p.id.clone()));
        }
    }
    let Some(top) = best.iter().map(|b| b.0).max() else { return MapPick::None };
    let mut ids: Vec<String> = best.into_iter().filter(|b| b.0 == top).map(|b| b.1).collect();
    ids.dedup();
    match ids.len() {
        1 => MapPick::One(ids.remove(0)),
        _ => MapPick::Ambiguous(ids),
    }
}

/// A map was opened (or a new map made): pick its profile, switch when it is another one, remember the map
/// in the profile's recent maps. An ambiguous map asks (`ModRuntime::ask_map`, shown by the UI).
pub fn on_map_opened(state: &mut AppState) {
    state.runtime.mod_profiles.map_offer = None;
    let Some(path) = state.doc.path().map(Path::to_path_buf) else { return };
    new_maps::on_map_opened(state, &path);
    if state.settings.mod_profiles.profiles.is_empty() {
        discover::offer_for_map(state, &path);
        return;
    }
    let stored: MapProfile = state.sidecar.get();
    match pick_for_map(&state.settings.mod_profiles, &path, Some(&stored.id)) {
        MapPick::One(id) => {
            if let Err(e) = switch(state, &id) {
                log::warn!("mod profiles: {e}");
            }
        }
        MapPick::Ambiguous(ids) => {
            let active = state.settings.mod_profiles.active.clone();
            if !ids.iter().any(|i| i.eq_ignore_ascii_case(&active)) && !state.settings.mod_profiles.never_ask {
                state.runtime.mod_profiles.ask_map = Some((path.clone(), ids));
            }
        }
        MapPick::None => discover::offer_for_map(state, &path),
    }
    let active = state.settings.mod_profiles.active.clone();
    if let Some(p) = state.settings.mod_profiles.find_mut(&active)
        && p.recent_maps.first().is_none_or(|r| path_key(r) != path_key(&path))
    {
        p.add_recent(&path);
        state.settings_dirty = true;
    }
}

/// Keep the chosen profile with the map (sidecar) and switch to it.
pub fn choose_for_map(state: &mut AppState, id: &str) -> Result<bool, String> {
    let Some(p) = state.settings.mod_profiles.find(id).cloned() else { return Err(format!("no mod profile {id}")) };
    state.sidecar.set(&MapProfile { id: p.id.clone() });
    state.runtime.mod_profiles.ask_map = None;
    switch(state, &p.id)
}
