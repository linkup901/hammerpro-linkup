//! CSEET mod profiles: export / import a profile as a file (TOML). Paths are stored relative to the mod
//! folder (`$mod`), a Steam library (`$steam`), %APPDATA% (`$appdata`) or the user folder (`$home`) so the file
//! works on another PC; on import each is resolved against the libraries of that PC.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{ModProfile, ProfileSource, is_inside, path_key};

pub const FORMAT: &str = "cseet-mod-profile";
pub const VERSION: u32 = 1;
const MAX_FILE: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileFile {
    pub format: String,
    pub version: u32,
    /// Where the mod folder was (tokenized): used to find it again.
    pub mod_folder_name: String,
    pub profile: ModProfile,
}

/// The roots tokens stand for.
#[derive(Clone, Debug, Default)]
pub struct Roots {
    pub mod_dir: Option<PathBuf>,
    pub libraries: Vec<PathBuf>,
    pub appdata: Option<PathBuf>,
    pub home: Option<PathBuf>,
}

impl Roots {
    pub fn system(mod_dir: Option<PathBuf>) -> Roots {
        Roots { mod_dir, libraries: hp_fs::detect_steam_libraries(), appdata: dirs::config_dir(), home: dirs::home_dir() }
    }
}

fn rel(p: &Path, root: &Path) -> String {
    let full = p.to_string_lossy().replace('\\', "/");
    let base = root.to_string_lossy().replace('\\', "/");
    full[base.trim_end_matches('/').len()..].trim_start_matches('/').to_owned()
}

/// A path as a token path.
pub fn tokenize(p: &Path, roots: &Roots) -> PathBuf {
    if p.as_os_str().is_empty() {
        return p.to_path_buf();
    }
    if let Some(m) = &roots.mod_dir
        && is_inside(p, m)
    {
        return PathBuf::from(format!("$mod/{}", rel(p, m)));
    }
    if let Some(lib) = roots.libraries.iter().filter(|l| is_inside(p, l)).max_by_key(|l| path_key(l).len()) {
        return PathBuf::from(format!("$steam/{}", rel(p, lib)));
    }
    if let Some(a) = &roots.appdata
        && is_inside(p, a)
    {
        return PathBuf::from(format!("$appdata/{}", rel(p, a)));
    }
    if let Some(h) = &roots.home
        && is_inside(p, h)
    {
        return PathBuf::from(format!("$home/{}", rel(p, h)));
    }
    p.to_path_buf()
}

fn join(root: &Path, rest: &str) -> PathBuf {
    let rest = rest.trim_start_matches('/');
    if rest.is_empty() { root.to_path_buf() } else { root.join(rest.replace('/', std::path::MAIN_SEPARATOR_STR)) }
}

/// A token path back to a path on this PC (`None`: the root is unknown here). `$steam` picks the library
/// where the path exists, else the first library.
pub fn resolve(p: &Path, roots: &Roots) -> Option<PathBuf> {
    let s = p.to_string_lossy().replace('\\', "/");
    if let Some(r) = s.strip_prefix("$mod") {
        return roots.mod_dir.as_ref().map(|m| join(m, r));
    }
    if let Some(r) = s.strip_prefix("$steam") {
        let found = roots.libraries.iter().map(|l| join(l, r)).find(|c| c.exists());
        return found.or_else(|| roots.libraries.first().map(|l| join(l, r)));
    }
    if let Some(r) = s.strip_prefix("$appdata") {
        return roots.appdata.as_ref().map(|a| join(a, r));
    }
    if let Some(r) = s.strip_prefix("$home") {
        return roots.home.as_ref().map(|h| join(h, r));
    }
    Some(p.to_path_buf())
}

fn map_paths(p: &mut ModProfile, f: &mut dyn FnMut(&Path) -> Option<PathBuf>) -> bool {
    let mut ok = true;
    let mut one = |x: &mut PathBuf| match f(x) {
        Some(n) => *x = n,
        None => ok = false,
    };
    one(&mut p.game_dir);
    p.fgds.iter_mut().for_each(&mut one);
    p.extra_game_dirs.iter_mut().for_each(&mut one);
    p.map_dirs.iter_mut().for_each(&mut one);
    p.recent_maps.iter_mut().for_each(&mut one);
    for o in [&mut p.main_fgd, &mut p.bsp_dir, &mut p.game_exe, &mut p.base_root] {
        if let Some(x) = o.as_mut() {
            one(x);
        }
    }
    for c in &mut p.compilers {
        for s in &mut c.steps {
            if Path::new(&s.exe).is_absolute() {
                let mut x = PathBuf::from(&s.exe);
                one(&mut x);
                s.exe = x.to_string_lossy().into_owned();
            }
        }
    }
    ok
}

/// The profile as file text. The game folder itself is stored relative to a Steam library or the user folder.
pub fn export(p: &ModProfile, roots: &Roots) -> Result<String, String> {
    let mut q = p.clone();
    let game_dir = p.game_dir.clone();
    let mod_roots = Roots { mod_dir: Some(game_dir.clone()), ..roots.clone() };
    map_paths(&mut q, &mut |x| Some(if path_key(x) == path_key(&game_dir) { x.to_path_buf() } else { tokenize(x, &mod_roots) }));
    q.game_dir = tokenize(&game_dir, &Roots { mod_dir: None, ..roots.clone() });
    q.game_id = if q.game_id.starts_with("dir:") { String::new() } else { q.game_id };
    let file = ProfileFile { format: FORMAT.to_owned(), version: VERSION, mod_folder_name: super::folder_name(&game_dir), profile: q };
    toml::to_string_pretty(&file).map_err(|e| e.to_string())
}

/// Read a profile file and resolve its paths on this PC. `mod_dir` overrides where the mod folder is.
pub fn import(text: &str, roots: &Roots, mod_dir: Option<&Path>) -> Result<(ModProfile, Vec<String>), String> {
    let file: ProfileFile = toml::from_str(text).map_err(|e| format!("not a profile file: {e}"))?;
    if file.format != FORMAT {
        return Err(format!("not a {FORMAT} file"));
    }
    if file.version > VERSION {
        return Err(format!("profile file version {} is newer than this CSEET ({VERSION})", file.version));
    }
    let mut p = file.profile;
    let mut notes = Vec::new();
    let game_dir = match mod_dir {
        Some(d) => Some(d.to_path_buf()),
        None => resolve(&p.game_dir, roots),
    };
    let Some(game_dir) = game_dir else { return Err("the mod folder cannot be found: give mod_dir".to_owned()) };
    if !game_dir.join("gameinfo.txt").is_file() {
        notes.push(format!("no gameinfo.txt in {} (choose the mod folder on the health page)", game_dir.display()));
    }
    p.game_dir = game_dir.clone();
    let r = Roots { mod_dir: Some(game_dir), ..roots.clone() };
    let all = map_paths(&mut p, &mut |x| resolve(x, &r));
    let mut missing = 0;
    map_paths(&mut p.clone(), &mut |x| {
        if !x.as_os_str().is_empty() && !x.exists() {
            missing += 1;
        }
        Some(x.to_path_buf())
    });
    if !all || missing > 0 {
        notes.push(format!("{missing} paths were not found on this PC (see the health page)"));
    }
    p.unresolved = !all || missing > 0;
    p.source = ProfileSource::Imported;
    if p.game_id.trim().is_empty() {
        p.game_id = super::game_id_for(&p);
    }
    Ok((p, notes))
}

pub fn read_file(path: &Path) -> Result<String, String> {
    let m = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if m.len() > MAX_FILE {
        return Err("the profile file is larger than 4 MB".to_owned());
    }
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Write an exported profile; never overwrites unless `overwrite`.
pub fn write_file(path: &Path, text: &str, overwrite: bool) -> Result<(), String> {
    if path.exists() && !overwrite {
        return Err(format!("{} exists (set overwrite)", path.display()));
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, text).map_err(|e| e.to_string())
}
