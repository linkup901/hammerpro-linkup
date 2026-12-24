//! CSEET: transition sync glue between the editor, the settings (mod map order) and the live checks.
//!
//! Transition sync only runs for confirmed pairs (see `settings::transitions`). The live pair checks read
//! the confirmed neighbour maps from the folder of the open map, cached by file modification time.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use hp_editor::Document;
use hp_editor::transition::{MapSummary, Paired, find_map_file, map_key};

use crate::AppState;
use crate::mod_profiles::mods::{Classifier, ProfileSig, default_new_maps_ignore, read_gameinfo};
use crate::mod_profiles::new_maps::map_ignored;
use crate::settings::Settings;
use crate::settings::transitions::{
    MapOrder, PairAnswer, Suggestion, changelevel_links, maps_in_folder, order_from_links, suggestions,
};

/// The Checks and automation task of the "looks like it follows" prompt.
pub const PROMPT_TASK: &str = "transition_sync";

/// Folders above a map that are tried against the working copy patterns (`compile-*\`, `autosave\`...).
const COPY_FOLDER_LEVELS: usize = 3;

/// Tells working copies (review copies, backups, autosaves, compile folders) and maps in a test copy of a
/// mod or an ignored folder from real maps: no pair is ever suggested for those.
///
/// Working copies are told with the new maps ignore patterns (`mods.new_maps_ignore`, or the active mod
/// profile's own list) plus the built-in defaults, so a list saved by an older version still covers the
/// newer patterns. Test copies are told by the mod classifier (`mods.ignore_paths`, `mods.hide_test_copies`).
#[derive(Clone, Debug, Default)]
pub struct SuggestFilter {
    patterns: Vec<String>,
    profiles: Vec<(String, PathBuf)>,
    ignore_paths: Vec<String>,
    hide_test_copies: bool,
}

impl SuggestFilter {
    /// Reads no file.
    pub fn from_settings(s: &Settings) -> SuggestFilter {
        let mut patterns =
            s.mod_profiles.active().and_then(|p| p.new_maps_ignore.clone()).unwrap_or_else(|| s.mods.new_maps_ignore.clone());
        for d in default_new_maps_ignore() {
            if !patterns.iter().any(|p| p.trim().eq_ignore_ascii_case(&d)) {
                patterns.push(d);
            }
        }
        SuggestFilter {
            patterns,
            profiles: s
                .mod_profiles
                .profiles
                .iter()
                .filter(|p| !p.game_dir.as_os_str().is_empty())
                .map(|p| (p.id.clone(), p.game_dir.clone()))
                .collect(),
            ignore_paths: s.mods.ignore_paths.clone(),
            hide_test_copies: s.mods.hide_test_copies,
        }
    }

    /// The map name alone looks like a working copy (`hill01_review`, `hill01.before-fix`, `autosave_3`).
    pub fn working_copy(&self, map: &str) -> bool {
        map_ignored(&self.patterns, Path::new(&format!("{}.vmf", map_key(map))))
    }

    /// The map `map` in `dir` is a working copy by its name or by one of the folders just above it.
    pub fn working_copy_in(&self, dir: &Path, map: &str) -> bool {
        let dirs: Vec<&std::ffi::OsStr> = dir
            .components()
            .filter_map(|c| match c {
                std::path::Component::Normal(n) => Some(n),
                _ => None,
            })
            .collect();
        let mut rel = PathBuf::new();
        for d in &dirs[dirs.len().saturating_sub(COPY_FOLDER_LEVELS)..] {
            rel.push(d);
        }
        rel.push(format!("{}.vmf", map_key(map)));
        map_ignored(&self.patterns, &rel)
    }

    /// `dir` lies in a test copy of a mod that has a profile, or under an ignored folder. Reads the
    /// gameinfo.txt files: not for the UI thread's every frame.
    pub fn test_copy(&self, dir: &Path) -> bool {
        if self.ignore_paths.is_empty() && !self.hide_test_copies {
            return false;
        }
        let sigs = self
            .profiles
            .iter()
            .filter_map(|(id, game_dir)| read_gameinfo(game_dir).map(|text| ProfileSig::from_text(id, game_dir, &text)))
            .collect();
        let classifier = Classifier { sigs, patterns: self.ignore_paths.clone(), copies: self.hide_test_copies };
        classifier.file_hidden(&dir.join("map.vmf")).is_some()
    }

    /// No pair is suggested while this map is open (reads files, see [`Self::test_copy`]).
    pub fn skips_map(&self, dir: &Path, map: &str) -> bool {
        self.working_copy_in(dir, map) || self.test_copy(dir)
    }

    /// Leaves out the pairs with a working copy on either side.
    pub fn keep(&self, mut list: Vec<Suggestion>) -> Vec<Suggestion> {
        list.retain(|s| !self.working_copy(&s.first) && !self.working_copy(&s.second));
        list
    }
}

/// "Don't ask again": no pair is suggested any more, for any map. Settings > Transitions (or
/// `transitions.suggest_pairs`) turns it back on. The settings are saved by the next frame's settings save.
pub fn stop_suggesting(state: &mut AppState) {
    state.settings.transitions.suggest_pairs = false;
    state.settings_dirty = true;
}

/// The prompt may be on screen: suggestions are on, Quiet mode is off and the prompt's task is not Off in
/// Checks and automation (for all maps or for this map).
pub fn prompt_allowed(state: &AppState) -> bool {
    if !state.settings.transitions.suggest_pairs {
        return false;
    }
    let layers = crate::automation::layers(state);
    !layers.quiet() && layers.task(PROMPT_TASK).duration().is_some()
}

/// What the live checks know about the neighbours of the open map.
#[derive(Clone, Debug, Default)]
pub struct TransitionKnowledge {
    pub this_map: String,
    pub maps: HashMap<String, Paired>,
}

impl TransitionKnowledge {
    pub fn lookup(&self, map: &str) -> Paired {
        self.maps.get(&map_key(map)).cloned().unwrap_or(Paired::Unknown)
    }
}

/// The folder and name of the open map, when it has a file.
pub fn current_map(doc: &Document) -> Option<(PathBuf, String)> {
    let p = doc.path().or(doc.opened_from())?;
    let name = map_key(&p.file_name()?.to_string_lossy());
    (!name.is_empty()).then(|| (p.parent().unwrap_or(Path::new(".")).to_path_buf(), name))
}

pub fn order(state: &AppState) -> Option<&MapOrder> {
    state.settings.transitions.order(state.settings.game.active_game())
}

pub fn order_mut(state: &mut AppState) -> &mut MapOrder {
    let game = state.settings.game.active_game().to_owned();
    state.settings_dirty = true;
    state.settings.transitions.order_mut(&game)
}

/// Transition sync may run between the open map and `other`.
pub fn confirmed(state: &AppState, other: &str) -> bool {
    let Some((_, me)) = current_map(&state.doc) else { return false };
    order(state).is_some_and(|o| o.confirmed(&me, other))
}

/// Records the answer for a pair (Yes, No or Never).
pub fn answer(state: &mut AppState, a: &str, b: &str, ans: PairAnswer) {
    order_mut(state).set_answer(a, b, ans);
}

/// Guessed neighbours of the open map not answered yet. None for a working copy or a map in a test copy of
/// a mod, and never a pair with a working copy ([`SuggestFilter`]).
pub fn pending_suggestions(state: &AppState) -> Vec<Suggestion> {
    let Some((dir, me)) = current_map(&state.doc) else { return Vec::new() };
    let filter = SuggestFilter::from_settings(&state.settings);
    if filter.skips_map(&dir, &me) {
        return Vec::new();
    }
    let mut links = changelevel_links(&dir);
    for c in MapSummary::of_document(&state.doc).changelevels {
        if !c.map.is_empty() {
            links.push((me.clone(), map_key(&c.map)));
        }
    }
    filter.keep(suggestions(order(state), &me, &maps_in_folder(&dir), &links))
}

/// Fills the map order of the active game from the changelevel targets of the open map's folder (the maps
/// nothing links to come last, in name order). Returns the number of maps in the order.
pub fn import_from_folder(state: &mut AppState) -> usize {
    let Some((dir, _)) = current_map(&state.doc) else { return 0 };
    let links = changelevel_links(&dir);
    let mut maps = order_from_links(&links);
    for m in maps_in_folder(&dir) {
        if !maps.contains(&m) && links.iter().any(|(a, b)| *a == m || *b == m) {
            maps.push(m);
        }
    }
    let o = order_mut(state);
    o.set_maps(maps);
    o.maps.len()
}

/// Cache of the neighbour summaries for the live checks.
#[derive(Debug, Default)]
pub struct LiveCache {
    key: Option<(u64, PathBuf, u64)>,
    checked_at: Option<Instant>,
    files: HashMap<String, (Option<SystemTime>, Paired)>,
    pub current: Option<Arc<TransitionKnowledge>>,
}

const RECHECK: Duration = Duration::from_secs(3);

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

impl LiveCache {
    /// Updates the knowledge for the open map. Returns true when it changed.
    pub fn refresh(&mut self, state: &AppState) -> bool {
        if !state.settings.transitions.live_pair_checks {
            return self.current.take().is_some();
        }
        let Some((dir, me)) = current_map(&state.doc) else { return self.current.take().is_some() };
        let order_hash = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            format!("{:?}", order(state)).hash(&mut h);
            h.finish()
        };
        let key = (state.doc.scene_revision(), dir.join(&me), order_hash);
        let due = self.checked_at.is_none_or(|t| t.elapsed() >= RECHECK);
        if self.key.as_ref() == Some(&key) && !due {
            return false;
        }
        self.key = Some(key);
        self.checked_at = Some(Instant::now());
        let summary = MapSummary::of_document(&state.doc);
        let mut maps = HashMap::new();
        for c in &summary.changelevels {
            let k = map_key(&c.map);
            if k.is_empty() || maps.contains_key(&k) {
                continue;
            }
            if !order(state).is_some_and(|o| o.confirmed(&me, &k)) {
                continue;
            }
            let paired = match find_map_file(&dir, &k) {
                None => Paired::Missing,
                Some(f) => {
                    let t = mtime(&f);
                    match self.files.get(&k) {
                        Some((old, p)) if *old == t && t.is_some() => p.clone(),
                        _ => {
                            let p = MapSummary::of_file(&f).map_or(Paired::Unknown, |s| Paired::Found(Arc::new(s)));
                            self.files.insert(k.clone(), (t, p.clone()));
                            p
                        }
                    }
                }
            };
            maps.insert(k, paired);
        }
        let next = TransitionKnowledge { this_map: me, maps };
        let same = self.current.as_ref().is_some_and(|c| {
            c.this_map == next.this_map
                && c.maps.len() == next.maps.len()
                && c.maps.iter().all(|(k, v)| next.maps.get(k).is_some_and(|w| same_paired(v, w)))
        });
        if same {
            return false;
        }
        self.current = Some(Arc::new(next));
        true
    }
}

fn same_paired(a: &Paired, b: &Paired) -> bool {
    match (a, b) {
        (Paired::Unknown, Paired::Unknown) | (Paired::Missing, Paired::Missing) => true,
        (Paired::Found(x), Paired::Found(y)) => x == y,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_cache_reads_only_confirmed_neighbours() {
        let dir = std::env::temp_dir().join(format!("hp_trans_app_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let kv = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        let mut state = crate::testing::test_state();
        // The temp folder is one of the default `mods.ignore_paths`: nothing would be suggested there.
        state.settings.mods.ignore_paths.clear();
        state.doc = Document::new_empty();
        state.doc.create_point_entity("info_landmark", glam::DVec3::ZERO, &[kv("targetname", "lm")]).expect("lm");
        state
            .doc
            .create_point_entity("trigger_changelevel", glam::DVec3::ZERO, &[kv("map", "hill02"), kv("landmark", "lm")])
            .expect("cl");
        state.doc.save(&dir.join("hill01.vmf")).expect("save");
        let mut cache = LiveCache::default();
        cache.refresh(&state);
        assert!(cache.current.as_ref().expect("k").maps.is_empty(), "no confirmed pair yet");
        let s = pending_suggestions(&state);
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].first.as_str(), s[0].second.as_str()), ("hill01", "hill02"));
        answer(&mut state, "hill01", "hill02", PairAnswer::Yes);
        assert!(confirmed(&state, "HILL02"));
        assert!(pending_suggestions(&state).is_empty());
        assert!(cache.refresh(&state));
        assert!(matches!(cache.current.as_ref().expect("k").lookup("hill02"), Paired::Missing));
        answer(&mut state, "hill01", "hill02", PairAnswer::Never);
        cache.refresh(&state);
        assert!(cache.current.as_ref().expect("k").maps.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn map_with_changelevel(dir: &Path, name: &str, target: &str) -> Document {
        std::fs::create_dir_all(dir).expect("dir");
        let kv = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        let mut doc = Document::new_empty();
        doc.create_point_entity("info_landmark", glam::DVec3::ZERO, &[kv("targetname", "lm")]).expect("lm");
        doc.create_point_entity("trigger_changelevel", glam::DVec3::ZERO, &[kv("map", target), kv("landmark", "lm")])
            .expect("cl");
        doc.save(&dir.join(format!("{name}.vmf"))).expect("save");
        doc
    }

    #[test]
    fn working_copies_are_told_by_the_new_maps_patterns() {
        let f = SuggestFilter::from_settings(&Settings::default());
        for name in [
            "hill01_review",
            "hill01_ws_review2",
            "hill01-review",
            "hill01.acoustic_probes-review",
            "hill01.before-lights",
            "hill01.bak2",
            "hill01_backup",
            "autosave_hill01",
            "HILL01_REVIEW.vmf",
        ] {
            assert!(f.working_copy(name), "{name} is a working copy");
        }
        for name in ["hill01", "hill02", "town_b2", "preview_room", "reviewer"] {
            assert!(!f.working_copy(name), "{name} is a real map");
        }
        let src = Path::new("C:/mod/mapsrc");
        assert!(!f.working_copy_in(src, "hill01"));
        assert!(f.working_copy_in(&src.join("compile-20260101"), "hill01"));
        assert!(f.working_copy_in(&src.join("autosave"), "hill01"));
        assert!(f.working_copy_in(&src.join("compile-1").join("sub"), "hill01"));
        assert!(
            !f.working_copy_in(Path::new("C:/old_backup/a/b/c/mapsrc"), "hill01"),
            "only the folders just above the map count"
        );
        // A list saved by an older version (or a profile's own list) still gets the built-in patterns.
        let mut s = Settings::default();
        s.mods.new_maps_ignore = vec!["wip_*".to_owned()];
        let f = SuggestFilter::from_settings(&s);
        assert!(f.working_copy("wip_cave") && f.working_copy("hill01-review") && !f.working_copy("hill01"));
        let kept = f.keep(vec![
            Suggestion { first: "hill01".into(), second: "hill02".into(), reason: "name" },
            Suggestion { first: "hill01".into(), second: "hill02_review".into(), reason: "changelevel" },
            Suggestion { first: "wip_cave".into(), second: "hill01".into(), reason: "changelevel" },
        ]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].second, "hill02");
    }

    #[test]
    fn no_pair_is_suggested_for_working_copies() {
        let dir = std::env::temp_dir().join(format!("hp_trans_copies_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Real maps hill01 -> hill02, and junk beside them that links to them or looks like a neighbour.
        map_with_changelevel(&dir, "hill02", "hill01");
        map_with_changelevel(&dir, "hill02_review", "hill01");
        map_with_changelevel(&dir, "hill02.before-fix", "hill01");
        map_with_changelevel(&dir, "hill01.acoustic_probes-review", "hill02");
        map_with_changelevel(&dir, "hill00_backup", "hill01");
        map_with_changelevel(&dir.join("compile-1"), "hill01", "hill02");
        let mut state = crate::testing::test_state();
        state.settings.mods.ignore_paths.clear();
        state.doc = map_with_changelevel(&dir, "hill01", "hill02");
        let pairs = |state: &AppState| -> Vec<(String, String)> {
            pending_suggestions(state).into_iter().map(|s| (s.first, s.second)).collect()
        };
        assert_eq!(pairs(&state), [("hill01".to_owned(), "hill02".to_owned())], "only the real pair");
        // The open map is a working copy itself: nothing, by its name or by its folder.
        state.doc = map_with_changelevel(&dir, "hill01_review", "hill02");
        assert!(pairs(&state).is_empty());
        state.doc = map_with_changelevel(&dir, "hill01.acoustic_probes-review", "hill02");
        assert!(pairs(&state).is_empty());
        state.doc = map_with_changelevel(&dir.join("compile-1"), "hill01", "hill02");
        assert!(pairs(&state).is_empty());
        // The temp folder is an ignored folder by default (`mods.ignore_paths`).
        state.doc = map_with_changelevel(&dir, "hill01", "hill02");
        state.settings.mods.ignore_paths = crate::mod_profiles::mods::default_ignore_paths();
        if crate::mod_profiles::mods::ignored_by(&state.settings.mods.ignore_paths, &dir).is_some() {
            assert!(pairs(&state).is_empty(), "a map under an ignored folder");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_pair_is_suggested_in_a_test_copy_of_a_mod() {
        let root = std::env::temp_dir().join(format!("hp_trans_testcopy_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let gameinfo = "\"GameInfo\"\n{\n\tgame \"My Mod\"\n\tFileSystem\n\t{\n\t\tSteamAppId 243730\n\t\tSearchPaths\n\t\t{\n\t\t\tgame |gameinfo_path|.\n\t\t}\n\t}\n}\n";
        let (real, copy) = (root.join("mymod"), root.join("mymod_playtest"));
        for d in [&real, &copy] {
            std::fs::create_dir_all(d.join("mapsrc")).expect("dir");
            std::fs::write(d.join("gameinfo.txt"), gameinfo).expect("gameinfo");
            map_with_changelevel(&d.join("mapsrc"), "hill02", "hill01");
        }
        let mut state = crate::testing::test_state();
        state.settings.mods.ignore_paths.clear();
        state
            .settings
            .mod_profiles
            .add(crate::mod_profiles::ModProfile::for_game_dir("My Mod", &real))
            .expect("profile");
        state.doc = map_with_changelevel(&real.join("mapsrc"), "hill01", "hill02");
        assert_eq!(pending_suggestions(&state).len(), 1, "the real mod is offered its pair");
        state.doc = map_with_changelevel(&copy.join("mapsrc"), "hill01", "hill02");
        assert!(pending_suggestions(&state).is_empty(), "a copy with the same gameinfo.txt is a test copy");
        state.settings.mods.hide_test_copies = false;
        assert_eq!(pending_suggestions(&state).len(), 1, "unless test copies are not hidden");
        state.settings.mods.hide_test_copies = true;
        state.settings.mods.ignore_paths = vec![r"*\mymod\*".to_owned()];
        state.doc = map_with_changelevel(&real.join("mapsrc"), "hill01", "hill02");
        assert!(pending_suggestions(&state).is_empty(), "mods.ignore_paths");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn stop_suggesting_turns_the_setting_off_and_the_prompt_follows_automation() {
        let mut state = crate::testing::test_state();
        assert!(prompt_allowed(&state));
        crate::automation::apply_command(&mut state, "global quiet on").expect("quiet");
        assert!(!prompt_allowed(&state), "Quiet mode");
        crate::automation::apply_command(&mut state, "global quiet off").expect("quiet");
        crate::automation::apply_command(&mut state, "transition_sync interval off").expect("off");
        assert!(!prompt_allowed(&state), "the task is Off");
        crate::automation::apply_command(&mut state, "transition_sync interval 5").expect("on");
        assert!(prompt_allowed(&state));
        state.settings_dirty = false;
        stop_suggesting(&mut state);
        assert!(!state.settings.transitions.suggest_pairs);
        assert!(state.settings_dirty, "saved by the next settings save");
        assert!(!prompt_allowed(&state));
        // The switch survives a save and a load of the settings file (a temp file, never the user's).
        let file = std::env::temp_dir().join(format!("hp_trans_settings_{}.toml", std::process::id()));
        state.settings.save(&file).expect("save");
        let back = Settings::load_or_default(&file);
        assert!(!back.transitions.suggest_pairs);
        assert!(back.transitions.live_pair_checks);
        let _ = std::fs::remove_file(&file);
    }
}
