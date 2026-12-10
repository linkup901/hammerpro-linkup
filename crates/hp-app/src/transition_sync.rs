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
use crate::settings::transitions::{
    MapOrder, PairAnswer, Suggestion, changelevel_links, maps_in_folder, order_from_links, suggestions,
};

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

/// Guessed neighbours of the open map not answered yet.
pub fn pending_suggestions(state: &AppState) -> Vec<Suggestion> {
    let Some((dir, me)) = current_map(&state.doc) else { return Vec::new() };
    let mut links = changelevel_links(&dir);
    for c in MapSummary::of_document(&state.doc).changelevels {
        if !c.map.is_empty() {
            links.push((me.clone(), map_key(&c.map)));
        }
    }
    suggestions(order(state), &me, &maps_in_folder(&dir), &links)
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
}
