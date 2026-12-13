//! CSEET mod profiles: automatic FGD setup. Finds the base game's FGDs (its bin folder, the names hp-fs knows
//! for it or gameinfo's GameData), the FGDs a Hammer / Hammer++ configuration lists for the mod and the mod's
//! own FGDs (the mod folder, fgd\ and bin\). Puts them in order: base game first, then the mod's additions,
//! then the mod files that redefine base game classes (overrides last, so they win; the broadest override is the
//! very last). Mod files loaded through an
//! @include of another file of the set are not listed again; two files of the same name keep the mod's copy.
//! Reports class clashes (which file wins) and missing @include files.
//!
//! The generated main FGD only has @include lines (absolute paths), like a hand-made one such as
//! Blackstasis2.fgd. It is written in the profile's own folder (settings folder\mod_profiles\<id>) and never
//! overwrites a file: an identical file is reused, a different one gets a new name. FGD files themselves are
//! only read.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::gameinfo::GameInfoReport;
use super::path_key;

/// Largest FGD read.
pub const MAX_FGD_BYTES: u64 = 32 * 1024 * 1024;

/// Why a file is in the set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FgdRole {
    /// The base game's FGD.
    Base,
    /// A mod FGD that adds classes.
    Addition,
    /// A mod FGD that redefines base game classes.
    Override,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FgdOrigin {
    BaseGame,
    HammerConfig,
    ModFolder,
    GameData,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SetFile {
    pub path: PathBuf,
    pub role: FgdRole,
    pub origin: FgdOrigin,
    pub classes: Vec<String>,
    pub includes: Vec<String>,
    /// Base game classes this file redefines.
    pub overrides: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Clash {
    pub class: String,
    pub files: Vec<PathBuf>,
    pub winner: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Duplicate {
    pub name: String,
    pub kept: PathBuf,
    pub dropped: PathBuf,
    pub differs: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MissingInclude {
    pub file: PathBuf,
    pub include: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct FgdSet {
    /// Load order.
    pub files: Vec<SetFile>,
    /// Files left out because another file of the set includes them.
    pub included_elsewhere: Vec<PathBuf>,
    pub duplicates: Vec<Duplicate>,
    pub clashes: Vec<Clash>,
    pub missing_includes: Vec<MissingInclude>,
    /// FGDs named (config, GameData) that do not exist.
    pub missing_files: Vec<PathBuf>,
}

impl FgdSet {
    pub fn paths(&self) -> Vec<PathBuf> {
        self.files.iter().map(|f| f.path.clone()).collect()
    }
}

/// Names of the @include lines of an FGD (same rule as the new FGD detection, cseet-fgdscan).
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

/// The entity classes an FGD defines itself (not through @include): (name, is a BaseClass).
pub fn class_names(text: &str) -> Vec<(String, bool)> {
    let cleaned: String = text.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n");
    let bytes = cleaned.as_bytes();
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'@' {
            i += 1;
            continue;
        }
        let start = i + 1;
        let mut j = start;
        while j < bytes.len() && (bytes[j] as char).is_ascii_alphanumeric() {
            j += 1;
        }
        let directive = cleaned[start..j].to_ascii_lowercase();
        i = j;
        if !directive.ends_with("class") {
            continue;
        }
        // The header ends at '[' (the body); the name follows the '='.
        let rest = &cleaned[j..];
        let end = rest.find('[').unwrap_or(rest.len());
        let header = &rest[..end];
        let Some(eq) = header.rfind('=') else { continue };
        let name: String = header[eq + 1..]
            .trim_start()
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != ':' && *c != '[')
            .collect();
        if !name.is_empty() {
            out.push((name.to_ascii_lowercase(), directive == "baseclass"));
        }
    }
    out
}

fn read_text(p: &Path) -> Option<String> {
    let m = std::fs::metadata(p).ok()?;
    if !m.is_file() || m.len() > MAX_FGD_BYTES {
        return None;
    }
    std::fs::read(p).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

fn fgds_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<PathBuf> = read
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("fgd")))
        .collect();
    v.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()));
    v
}

fn file_key(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

/// What the set is built from.
#[derive(Clone, Debug, Default)]
pub struct SetInput {
    pub game_dir: PathBuf,
    pub base_root: Option<PathBuf>,
    pub base_game_id: Option<String>,
    pub game_data: Option<String>,
    /// FGDs listed by Hammer / Hammer++ for this game folder, in order.
    pub config_fgds: Vec<PathBuf>,
    /// Main FGDs (include-only files) to leave out of the set: they would load everything twice.
    pub skip: Vec<PathBuf>,
}

impl SetInput {
    pub fn from_gameinfo(gi: &GameInfoReport, config_fgds: Vec<PathBuf>) -> SetInput {
        SetInput {
            game_dir: gi.game_dir.clone(),
            base_root: gi.base_root.clone(),
            base_game_id: gi.base_game_id.clone(),
            game_data: gi.game_data.clone(),
            config_fgds,
            skip: Vec::new(),
        }
    }
}

/// An include-only FGD (no class of its own): a main FGD such as Blackstasis2.fgd.
pub fn is_include_only(text: &str) -> bool {
    !include_names(text).is_empty() && class_names(text).is_empty()
}

/// Build the FGD set of a mod (reads the FGD files, writes nothing).
pub fn build(input: &SetInput) -> FgdSet {
    let mut set = FgdSet::default();
    let mut candidates: Vec<(PathBuf, FgdOrigin, bool)> = Vec::new();
    let base_bins: Vec<PathBuf> = input
        .base_root
        .iter()
        .flat_map(|r| [r.join("bin"), r.join("bin").join("win64")])
        .filter(|d| d.is_dir())
        .collect();
    let mut base_names: Vec<String> = Vec::new();
    if let Some(k) = input.base_game_id.as_deref().and_then(hp_fs::known_game) {
        base_names.extend(k.fgds.iter().map(|s| (*s).to_owned()));
    }
    if base_names.is_empty() && !base_bins.is_empty() {
        base_names.push("halflife2.fgd".to_owned());
    }
    for name in &base_names {
        if let Some(p) = base_bins.iter().map(|d| d.join(name)).find(|p| p.is_file()) {
            candidates.push((p, FgdOrigin::BaseGame, true));
        }
    }
    if let Some(gd) = &input.game_data {
        let dirs = [input.game_dir.join("bin"), input.game_dir.clone()];
        match dirs.iter().chain(base_bins.iter()).map(|d| d.join(gd)).find(|p| p.is_file()) {
            Some(p) => {
                let base = base_bins.iter().any(|b| p.parent().is_some_and(|pp| path_key(pp) == path_key(b)));
                candidates.push((p, FgdOrigin::GameData, base));
            }
            None => set.missing_files.push(PathBuf::from(gd)),
        }
    }
    for p in &input.config_fgds {
        if p.is_file() {
            let base = base_names.iter().any(|n| n.eq_ignore_ascii_case(&file_key(p)));
            candidates.push((p.clone(), FgdOrigin::HammerConfig, base));
        } else {
            set.missing_files.push(p.clone());
        }
    }
    for dir in [input.game_dir.clone(), input.game_dir.join("fgd"), input.game_dir.join("bin")] {
        for p in fgds_in(&dir) {
            candidates.push((p, FgdOrigin::ModFolder, false));
        }
    }
    // Read every candidate once.
    let mut texts: BTreeMap<String, String> = BTreeMap::new();
    candidates.retain(|(p, _, _)| {
        if input.skip.iter().any(|s| path_key(s) == path_key(p)) {
            return false;
        }
        match read_text(p) {
            Some(t) if !is_include_only(&t) => {
                texts.insert(path_key(p), t);
                true
            }
            _ => false,
        }
    });
    // Same file twice (same path): keep the first. Same name: keep the mod's copy, else the first.
    let mut kept: Vec<(PathBuf, FgdOrigin, bool)> = Vec::new();
    for c in candidates {
        if kept.iter().any(|k| path_key(&k.0) == path_key(&c.0)) {
            continue;
        }
        if let Some(i) = kept.iter().position(|k| file_key(&k.0) == file_key(&c.0)) {
            let differs = texts.get(&path_key(&kept[i].0)) != texts.get(&path_key(&c.0));
            let prefer_new = c.1 == FgdOrigin::ModFolder && kept[i].1 != FgdOrigin::ModFolder && !kept[i].2;
            let (keep, drop) = if prefer_new { (c.clone(), kept[i].clone()) } else { (kept[i].clone(), c.clone()) };
            set.duplicates.push(Duplicate { name: file_key(&c.0), kept: keep.0.clone(), dropped: drop.0, differs });
            if prefer_new {
                kept[i] = c;
            }
            continue;
        }
        kept.push(c);
    }
    // Leave out files another file of the set includes.
    let included: Vec<String> = kept
        .iter()
        .flat_map(|k| texts.get(&path_key(&k.0)).map(|t| include_names(t)).unwrap_or_default())
        .map(|n| file_key(Path::new(&n.replace('\\', "/"))))
        .collect();
    let mut rest = Vec::new();
    for k in kept {
        // A base game FGD stays even when a mod file includes it too (hp-fgd and Hammer load a file once).
        if !k.2 && included.contains(&file_key(&k.0)) {
            set.included_elsewhere.push(k.0);
        } else {
            rest.push(k);
        }
    }
    // Classes, base classes, roles.
    let mut files: Vec<SetFile> = rest
        .iter()
        .map(|(p, origin, base)| {
            let text = texts.get(&path_key(p)).cloned().unwrap_or_default();
            let classes = class_names(&text).into_iter().filter(|c| !c.1).map(|c| c.0).collect();
            SetFile {
                path: p.clone(),
                role: if *base { FgdRole::Base } else { FgdRole::Addition },
                origin: *origin,
                classes,
                includes: include_names(&text),
                overrides: Vec::new(),
            }
        })
        .collect();
    let mut base_classes: Vec<String> = Vec::new();
    for f in files.iter().filter(|f| f.role == FgdRole::Base) {
        base_classes.extend(f.classes.iter().cloned());
        base_classes.extend(included_classes(&f.path, &f.includes));
    }
    for f in files.iter_mut().filter(|f| f.role != FgdRole::Base) {
        f.overrides = f.classes.iter().filter(|c| base_classes.contains(c)).cloned().collect();
        if !f.overrides.is_empty() {
            f.role = FgdRole::Override;
        }
    }
    let rank = |r: FgdRole| match r {
        FgdRole::Base => 0,
        FgdRole::Addition => 1,
        FgdRole::Override => 2,
    };
    // Overrides: the file that redefines the most base classes goes last (it wins), ties keep their order.
    files.sort_by_key(|f| (rank(f.role), if f.role == FgdRole::Override { f.overrides.len() } else { 0 }));
    // Clashes (base game classes included through @include count as the first definition).
    let mut defs: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for f in &files {
        if f.role == FgdRole::Base {
            for c in included_classes(&f.path, &f.includes) {
                defs.entry(c).or_default().push(f.path.clone());
            }
        }
        for c in &f.classes {
            let e = defs.entry(c.clone()).or_default();
            if !e.contains(&f.path) {
                e.push(f.path.clone());
            }
        }
    }
    for (class, list) in defs {
        if list.len() > 1 {
            let winner = list.last().cloned().unwrap_or_default();
            set.clashes.push(Clash { class, files: list, winner });
        }
    }
    // Missing includes.
    let mut dirs: Vec<PathBuf> = files.iter().filter_map(|f| f.path.parent().map(Path::to_path_buf)).collect();
    dirs.extend(base_bins.iter().cloned());
    for f in &files {
        for inc in &f.includes {
            let found = dirs.iter().any(|d| d.join(inc.replace('\\', "/")).is_file());
            if !found {
                set.missing_includes.push(MissingInclude { file: f.path.clone(), include: inc.clone() });
            }
        }
    }
    set.files = files;
    set
}

/// The classes of the files an FGD includes (one level and their own includes, depth 4).
fn included_classes(file: &Path, includes: &[String]) -> Vec<String> {
    fn walk(dir: &Path, includes: &[String], depth: usize, out: &mut Vec<String>, seen: &mut Vec<String>) {
        if depth == 0 {
            return;
        }
        for inc in includes {
            let p = dir.join(inc.replace('\\', "/"));
            let key = path_key(&p);
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            if let Some(t) = read_text(&p) {
                out.extend(class_names(&t).into_iter().filter(|c| !c.1).map(|c| c.0));
                walk(p.parent().unwrap_or(dir), &include_names(&t), depth - 1, out, seen);
            }
        }
    }
    let mut out = Vec::new();
    let mut seen = Vec::new();
    if let Some(dir) = file.parent() {
        walk(dir, includes, 4, &mut out, &mut seen);
    }
    out
}

/// The text of the include-only main FGD for a set.
pub fn main_fgd_text(mod_name: &str, set: &FgdSet) -> String {
    let mut s = String::new();
    s.push_str(&format!("// {mod_name} - main FGD generated by CSEET (mod profiles).\n"));
    s.push_str("// Set it as the only FGD (CSEET: Main FGD). Order matters: a later definition of the same class wins.\n");
    s.push_str("// Base game first, the mod's additions next, the mod files that redefine base game classes last.\n");
    for c in set.clashes.iter().take(64) {
        let w = c.winner.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        s.push_str(&format!("// {} is defined {} times: {w} wins.\n", c.class, c.files.len()));
    }
    s.push('\n');
    for f in &set.files {
        s.push_str(&format!("@include \"{}\"\n", f.path.display().to_string().replace('\\', "/")));
    }
    s
}

/// Write the main FGD in `dir` as `<name>.fgd` without overwriting anything: an identical file is reused,
/// a different one makes `<name>-2.fgd`, `<name>-3.fgd`... Returns the path and whether it was written.
pub fn write_main_fgd(dir: &Path, name: &str, text: &str) -> std::io::Result<(PathBuf, bool)> {
    std::fs::create_dir_all(dir)?;
    let stem: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    let stem = if stem.trim_matches('_').is_empty() { "mod".to_owned() } else { stem };
    for n in 1..1000 {
        let file = if n == 1 { dir.join(format!("{stem}.fgd")) } else { dir.join(format!("{stem}-{n}.fgd")) };
        match std::fs::read(&file) {
            Ok(bytes) if bytes == text.as_bytes() => return Ok((file, false)),
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&file)?;
                std::io::Write::write_all(&mut f, text.as_bytes())?;
                return Ok((file, true));
            }
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("no free file name for the main FGD"))
}

/// How a generated set compares with an existing main FGD (by file name, in order).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Comparison {
    pub existing: Vec<String>,
    pub generated: Vec<String>,
    pub only_existing: Vec<String>,
    pub only_generated: Vec<String>,
    pub same_order: bool,
}

pub fn compare(existing_text: &str, set: &FgdSet) -> Comparison {
    let existing: Vec<String> =
        include_names(existing_text).iter().map(|n| file_key(Path::new(&n.replace('\\', "/")))).collect();
    let generated: Vec<String> = set.files.iter().map(|f| file_key(&f.path)).collect();
    let only_existing: Vec<String> = existing.iter().filter(|e| !generated.contains(e)).cloned().collect();
    let only_generated: Vec<String> = generated.iter().filter(|g| !existing.contains(g)).cloned().collect();
    let common_e: Vec<&String> = existing.iter().filter(|e| generated.contains(e)).collect();
    let common_g: Vec<&String> = generated.iter().filter(|g| existing.contains(g)).collect();
    Comparison { same_order: common_e == common_g, existing, generated, only_existing, only_generated }
}
