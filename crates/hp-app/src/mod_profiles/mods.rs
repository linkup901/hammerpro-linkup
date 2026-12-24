//! CSEET: how mods are found (`[mods]` of the settings file) and which game folders are test copies.
//!
//! Mods are added by the user (File > Add mod, a drop, MCP, "Find mods on this PC"). Nothing is looked for at
//! start-up unless `mods.auto_find_at_startup` is on (off by default, also for a settings file without the key).
//! A game folder is never offered when it is a test copy of a mod that already has a profile ([`Classifier`]):
//! same game name and SteamAppId with search paths pointing into the profile's folder, the same gameinfo.txt
//! content, or a folder under one of the `mods.ignore_paths` patterns.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{ModProfile, gameinfo, is_inside, path_key};
use crate::settings::Settings;

/// The folders never offered as mods (glob patterns, `*` and `?`, no case, either slash).
pub fn default_ignore_paths() -> Vec<String> {
    [r"*\testgame\*", r"*-staging\*", r"*\review*\*", r"*\compile-*\*", r"*\AppData\Local\Temp\*", r"*\Temp\*", r"*\tmp\*"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect()
}

/// The maps the new maps indicator leaves out (a pattern ending with a slash names folders only). The
/// transition sync suggestions use the same list to tell working copies (`transition_sync::SuggestFilter`).
pub fn default_new_maps_ignore() -> Vec<String> {
    ["*_review*", "*_ws_review*", r"compile-*\", "autosave*", "*.before-*", "*.bak*", "*_backup*", "*-review*"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect()
}

/// `[mods]`: finding mods and the new maps indicator.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModsSettings {
    /// Look for mods without a profile at start-up and offer them ("New mod found"). Off by default.
    pub auto_find_at_startup: bool,
    /// Opening a map that lies in a game folder without a profile asks once to set the mod up.
    pub ask_on_map_open: bool,
    /// Test copies of mods that have a profile are not offered.
    pub hide_test_copies: bool,
    /// Folders never offered as mods (glob patterns).
    pub ignore_paths: Vec<String>,
    /// Count the VMFs not seen before in the map folders of each profile (a quiet badge, no dialog).
    pub new_maps: bool,
    /// Also show a notification when new maps appear. Off by default.
    pub new_maps_toast: bool,
    /// The maps the indicator leaves out (a profile can have its own list).
    pub new_maps_ignore: Vec<String>,
}

impl Default for ModsSettings {
    fn default() -> Self {
        ModsSettings {
            auto_find_at_startup: false,
            ask_on_map_open: true,
            hide_test_copies: true,
            ignore_paths: default_ignore_paths(),
            new_maps: true,
            new_maps_toast: false,
            new_maps_ignore: default_new_maps_ignore(),
        }
    }
}

impl ModsSettings {
    pub fn is_default(&self) -> bool {
        *self == ModsSettings::default()
    }
}

fn norm(s: &str) -> Vec<char> {
    s.trim().chars().map(|c| if c == '\\' { '/' } else { c.to_ascii_lowercase() }).collect()
}

/// `*` (any run, slashes included) and `?` (one character); no case, either slash.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let (p, t) = (norm(pattern), norm(text));
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// The first pattern a folder falls under (the folder itself or anything inside a folder the pattern names).
pub fn ignored_by(patterns: &[String], dir: &Path) -> Option<String> {
    let text = format!("{}/", path_key(dir));
    patterns
        .iter()
        .filter(|p| !p.trim().is_empty())
        .find(|p| {
            let bare = p.trim().trim_end_matches(['\\', '/']);
            glob_match(p, &text) || (!p.trim().ends_with('*') && glob_match(&format!("{bare}/*"), &text))
        })
        .cloned()
}

/// Why a game folder is not offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HiddenReason {
    /// Same game name and SteamAppId as a profile, and its search paths point into that profile's folder.
    DerivedCopy,
    /// Its gameinfo.txt has the same content as a profile's.
    IdenticalGameinfo,
    /// Under one of the `mods.ignore_paths` patterns.
    IgnoredPath,
}

impl HiddenReason {
    pub fn id(self) -> &'static str {
        match self {
            HiddenReason::DerivedCopy => "derived_copy",
            HiddenReason::IdenticalGameinfo => "identical_gameinfo",
            HiddenReason::IgnoredPath => "ignored_path",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Hidden {
    pub reason: HiddenReason,
    /// The id of the profile it copies, or the pattern.
    pub of: String,
}

fn fnv1a(bytes: impl Iterator<Item = u8>) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// The content of a gameinfo.txt without line ending differences.
pub fn content_hash(text: &str) -> u64 {
    fnv1a(text.trim().bytes().filter(|b| *b != b'\r'))
}

fn game_name(r: &gameinfo::GameInfoReport) -> String {
    r.game.clone().or_else(|| r.title.clone()).unwrap_or_default().trim().to_ascii_lowercase()
}

/// What is compared of a profile's gameinfo.txt.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileSig {
    pub id: String,
    pub game_dir: PathBuf,
    pub game: String,
    pub app_id: u32,
    /// None: the profile's gameinfo.txt was not read.
    pub hash: Option<u64>,
}

impl ProfileSig {
    pub fn from_text(id: &str, game_dir: &Path, text: &str) -> ProfileSig {
        let r = gameinfo::parse(text, game_dir, None);
        ProfileSig {
            id: id.to_owned(),
            game_dir: game_dir.to_path_buf(),
            game: game_name(&r),
            app_id: r.app_id,
            hash: Some(content_hash(text)),
        }
    }

    /// Reads the profile's gameinfo.txt.
    pub fn read(p: &ModProfile) -> Option<ProfileSig> {
        if p.game_dir.as_os_str().is_empty() {
            return None;
        }
        let text = read_gameinfo(&p.game_dir)?;
        Some(ProfileSig::from_text(&p.id, &p.game_dir, &text))
    }
}

/// The text of a folder's gameinfo.txt (at most 4 MB).
pub fn read_gameinfo(dir: &Path) -> Option<String> {
    let file = dir.join("gameinfo.txt");
    let meta = std::fs::metadata(&file).ok()?;
    if !meta.is_file() || meta.len() > 4 * 1024 * 1024 {
        return None;
    }
    std::fs::read(&file).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// `text` names the folder `dir` (or something inside it) as a path.
fn text_names_dir(text: &str, dir: &Path) -> bool {
    let key = path_key(dir);
    if key.is_empty() {
        return false;
    }
    let mut hay = text.replace('\\', "/").to_ascii_lowercase();
    while hay.contains("//") {
        hay = hay.replace("//", "/");
    }
    let mut from = 0;
    while let Some(i) = hay[from..].find(&key) {
        let end = from + i + key.len();
        match hay[end..].chars().next() {
            None | Some('/' | '"' | '\'' | ' ' | '\t' | '\r' | '\n') => return true,
            _ => from = end,
        }
    }
    false
}

/// Tells test copies from real mods.
#[derive(Clone, Debug, Default)]
pub struct Classifier {
    pub sigs: Vec<ProfileSig>,
    pub patterns: Vec<String>,
    /// Off: nothing is a copy (the ignore patterns still apply).
    pub copies: bool,
}

impl Classifier {
    /// Reads the gameinfo.txt of every profile: not for the UI thread's every frame.
    pub fn from_settings(s: &Settings) -> Classifier {
        Classifier {
            sigs: s.mod_profiles.profiles.iter().filter_map(ProfileSig::read).collect(),
            patterns: s.mods.ignore_paths.clone(),
            copies: s.mods.hide_test_copies,
        }
    }

    /// Why the game folder `dir` (with this gameinfo.txt text) is not offered; None for a real mod.
    pub fn classify(&self, dir: &Path, text: &str) -> Option<Hidden> {
        if let Some(pattern) = ignored_by(&self.patterns, dir) {
            return Some(Hidden { reason: HiddenReason::IgnoredPath, of: pattern });
        }
        if !self.copies {
            return None;
        }
        let key = path_key(dir);
        let others = || self.sigs.iter().filter(|s| path_key(&s.game_dir) != key);
        let hash = content_hash(text);
        if let Some(s) = others().find(|s| s.hash == Some(hash)) {
            return Some(Hidden { reason: HiddenReason::IdenticalGameinfo, of: s.id.clone() });
        }
        let r = gameinfo::parse(text, dir, None);
        let name = game_name(&r);
        others()
            .find(|s| {
                s.app_id == r.app_id
                    && s.game == name
                    && !is_inside(&s.game_dir, dir)
                    && (r.search_paths.iter().any(|p| is_inside(&p.resolved, &s.game_dir)) || text_names_dir(text, &s.game_dir))
            })
            .map(|s| Hidden { reason: HiddenReason::DerivedCopy, of: s.id.clone() })
    }

    /// The same for a folder (reads its gameinfo.txt).
    pub fn classify_dir(&self, dir: &Path) -> Option<Hidden> {
        self.classify(dir, &read_gameinfo(dir).unwrap_or_default())
    }

    /// A file (an FGD...) lies in a test copy or an ignored folder: the nearest game folder above it decides.
    pub fn file_hidden(&self, file: &Path) -> Option<Hidden> {
        if self.patterns.is_empty() && !self.copies {
            return None;
        }
        if let Some(pattern) = file.parent().and_then(|d| ignored_by(&self.patterns, d)) {
            return Some(Hidden { reason: HiddenReason::IgnoredPath, of: pattern });
        }
        let dir = game_dir_above(file)?;
        self.classify_dir(&dir)
    }
}

/// The game folder a file lies in: the first folder with gameinfo.txt walking up (at most 8 levels).
pub fn game_dir_above(file: &Path) -> Option<PathBuf> {
    file.ancestors().skip(1).take(8).find(|d| d.join("gameinfo.txt").is_file()).map(Path::to_path_buf)
}
