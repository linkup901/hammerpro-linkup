//! CSEET: transition sync settings and the mod map order (master list).
//!
//! The map order is stored per game configuration (the active game id): an ordered list of maps, explicit
//! pairs, and the answers to "turn on transition sync between them?" for guessed pairs. Transition sync only
//! runs for confirmed pairs: neighbours in the list, explicit pairs, or guessed pairs answered Yes.
//!
//! When there is no list, or a map is not in it, likely neighbours are guessed from numbered or lettered
//! names (`hill01` -> `hill02`, `_a` -> `_b`, `_b1` -> `_b2`, `_b3` -> `_c1`) and from the changelevel
//! targets found in the VMFs and BSPs of the map folder.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use hp_editor::transition::{MapSummary, map_key};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairAnswer {
    /// Sync this pair.
    Yes,
    /// Not now: no sync; offered again from the Transitions tab only.
    No,
    /// Never offer this pair again.
    Never,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MapOrder {
    /// Maps in play order (names without folder or extension).
    pub maps: Vec<String>,
    /// Extra confirmed pairs (branches, hubs, maps outside the order).
    pub pairs: Vec<[String; 2]>,
    /// Answers for guessed pairs, keyed by [`pair_key`].
    pub answers: BTreeMap<String, PairAnswer>,
}

/// The key of an unordered pair of maps.
pub fn pair_key(a: &str, b: &str) -> String {
    let (a, b) = (map_key(a), map_key(b));
    if a <= b { format!("{a}|{b}") } else { format!("{b}|{a}") }
}

impl MapOrder {
    pub fn is_empty(&self) -> bool {
        self.maps.is_empty() && self.pairs.is_empty() && self.answers.is_empty()
    }

    pub fn contains(&self, map: &str) -> bool {
        let k = map_key(map);
        self.maps.iter().any(|m| map_key(m) == k)
    }

    pub fn answer(&self, a: &str, b: &str) -> Option<PairAnswer> {
        self.answers.get(&pair_key(a, b)).copied()
    }

    pub fn set_answer(&mut self, a: &str, b: &str, answer: PairAnswer) {
        self.answers.insert(pair_key(a, b), answer);
    }

    /// Next to each other in the list, or an explicit pair.
    pub fn listed_pair(&self, a: &str, b: &str) -> bool {
        let (a, b) = (map_key(a), map_key(b));
        let adjacent = self.maps.windows(2).any(|w| {
            let (x, y) = (map_key(&w[0]), map_key(&w[1]));
            (x == a && y == b) || (x == b && y == a)
        });
        adjacent
            || self.pairs.iter().any(|[x, y]| {
                let (x, y) = (map_key(x), map_key(y));
                (x == a && y == b) || (x == b && y == a)
            })
    }

    /// Transition sync may run between `a` and `b`.
    pub fn confirmed(&self, a: &str, b: &str) -> bool {
        if map_key(a) == map_key(b) || map_key(a).is_empty() || map_key(b).is_empty() {
            return false;
        }
        match self.answer(a, b) {
            Some(PairAnswer::Yes) => true,
            Some(PairAnswer::No | PairAnswer::Never) => false,
            None => self.listed_pair(a, b),
        }
    }

    /// The confirmed neighbours of `map`.
    pub fn neighbours(&self, map: &str, known: &[String]) -> Vec<String> {
        let mut out: BTreeSet<String> = BTreeSet::new();
        for m in self.maps.iter().chain(self.pairs.iter().flatten()).chain(known) {
            if self.confirmed(map, m) {
                out.insert(map_key(m));
            }
        }
        for k in self.answers.keys() {
            if let Some((x, y)) = k.split_once('|') {
                for (p, q) in [(x, y), (y, x)] {
                    if p == map_key(map) && self.confirmed(p, q) {
                        out.insert(q.to_owned());
                    }
                }
            }
        }
        out.into_iter().collect()
    }

    /// Replaces the list with `maps` (deduplicated, empty names left out).
    pub fn set_maps(&mut self, maps: impl IntoIterator<Item = String>) {
        let mut seen = BTreeSet::new();
        self.maps = maps
            .into_iter()
            .map(|m| map_key(&m))
            .filter(|m| !m.is_empty() && seen.insert(m.clone()))
            .collect();
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TransitionSettings {
    /// Run the transition checks that read the paired maps (confirmed pairs only).
    pub live_pair_checks: bool,
    /// Offer guessed neighbours ("hill02 looks like it follows hill01...").
    pub suggest_pairs: bool,
    /// Compare radius around the landmark (units).
    pub radius: f64,
    /// The map order of each game configuration, by game id.
    pub games: BTreeMap<String, MapOrder>,
}

impl Default for TransitionSettings {
    fn default() -> Self {
        Self { live_pair_checks: true, suggest_pairs: true, radius: 1024.0, games: BTreeMap::new() }
    }
}

impl TransitionSettings {
    pub fn order(&self, game: &str) -> Option<&MapOrder> {
        self.games.get(&game.trim().to_ascii_lowercase())
    }

    pub fn order_mut(&mut self, game: &str) -> &mut MapOrder {
        self.games.entry(game.trim().to_ascii_lowercase()).or_default()
    }

    pub fn radius(&self) -> f64 {
        if self.radius.is_finite() { self.radius.clamp(64.0, 32768.0) } else { 1024.0 }
    }
}

/// Splits a map name into (prefix, letter, number): `hill01` -> ("hill", None, Some(1)), `town_b2` ->
/// ("town_", Some('b'), Some(2)), `town_a` -> ("town_", Some('a'), None), `c1a` -> ("c1", Some('a'), None).
/// A letter counts only when it stands alone (after `_`, `-`, a digit, or at the start).
pub fn split_name(name: &str) -> (String, Option<char>, Option<u64>) {
    let n = map_key(name);
    let digits = n.chars().rev().take_while(char::is_ascii_digit).count();
    let (rest, num) = n.split_at(n.len() - digits);
    let num = if digits > 0 && digits <= 9 { num.parse().ok() } else { None };
    let rest = if num.is_some() { rest } else { n.as_str() };
    let mut chars = rest.chars().rev();
    let letter = match (chars.next(), chars.next()) {
        (Some(l), before) if l.is_ascii_alphabetic() && before.is_none_or(|b| b == '_' || b == '-' || b.is_ascii_digit()) => {
            // "map1a" style needs a digit or separator before; a bare single letter name is not a sequence.
            if before.is_none() { None } else { Some(l) }
        }
        _ => None,
    };
    let prefix = if letter.is_some() { &rest[..rest.len() - 1] } else { rest };
    (prefix.to_owned(), letter, num)
}

/// Whether `b` looks like the map that follows `a`: the next number (`hill01` -> `hill02`), the next letter
/// (`_a` -> `_b`), the next number in the same letter (`_b1` -> `_b2`), or the first part of the next letter
/// (`_b3` -> `_c1` or `_c`).
pub fn looks_next(a: &str, b: &str) -> bool {
    let (pa, la, na) = split_name(a);
    let (pb, lb, nb) = split_name(b);
    if pa != pb || (pa.is_empty() && la.is_none()) {
        return false;
    }
    let next_letter = |x: Option<char>, y: Option<char>| match (x, y) {
        (Some(x), Some(y)) => (x as u8).checked_add(1) == Some(y as u8),
        _ => false,
    };
    match (na, nb) {
        (Some(x), Some(y)) if la == lb => x.checked_add(1) == Some(y),
        (Some(_), Some(y)) => next_letter(la, lb) && y <= 1,
        (None, None) => next_letter(la, lb),
        (Some(_), None) => next_letter(la, lb),
        (None, Some(y)) => (la.is_some() && la == lb && y == 2) || (next_letter(la, lb) && y <= 1),
    }
}

/// The maps in `dir` (VMF and BSP, names without extension), sorted.
pub fn maps_in_folder(dir: &Path) -> Vec<String> {
    let mut out: BTreeSet<String> = BTreeSet::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            let ext = p.extension().map(|x| x.to_string_lossy().to_ascii_lowercase());
            if matches!(ext.as_deref(), Some("vmf" | "bsp")) && p.is_file() {
                out.insert(map_key(&p.file_name().unwrap_or_default().to_string_lossy()));
            }
        }
    }
    out.into_iter().collect()
}

/// Map names pairs ordered as found: (map, target) for each trigger_changelevel in the VMFs and BSPs of `dir`.
pub fn changelevel_links(dir: &Path) -> Vec<(String, String)> {
    let mut out: BTreeSet<(String, String)> = BTreeSet::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut vmfs: BTreeSet<String> = BTreeSet::new();
    let files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    for p in &files {
        if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("vmf"))
            && let Ok(s) = MapSummary::of_file(p)
        {
            let me = map_key(&p.file_name().unwrap_or_default().to_string_lossy());
            vmfs.insert(me.clone());
            for c in s.changelevels.iter().filter(|c| !c.map.is_empty()) {
                out.insert((me.clone(), map_key(&c.map)));
            }
        }
    }
    for p in &files {
        if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("bsp")) {
            continue;
        }
        let me = map_key(&p.file_name().unwrap_or_default().to_string_lossy());
        if vmfs.contains(&me) {
            continue;
        }
        for target in bsp_changelevels(p) {
            out.insert((me.clone(), map_key(&target)));
        }
    }
    out.into_iter().collect()
}

/// The `map` keys of the trigger_changelevels in the entity lump of a BSP.
pub fn bsp_changelevels(path: &Path) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return Vec::new() };
    let mut head = [0u8; 8 + 16];
    if f.read_exact(&mut head).is_err() || &head[0..4] != b"VBSP" {
        return Vec::new();
    }
    let ofs = u32::from_le_bytes([head[8], head[9], head[10], head[11]]) as u64;
    let len = u32::from_le_bytes([head[12], head[13], head[14], head[15]]) as usize;
    if len == 0 || len > 64 << 20 || f.seek(SeekFrom::Start(ofs)).is_err() {
        return Vec::new();
    }
    let mut buf = vec![0u8; len];
    if f.read_exact(&mut buf).is_err() {
        return Vec::new();
    }
    changelevels_in_entity_text(&String::from_utf8_lossy(&buf))
}

pub fn changelevels_in_entity_text(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for block in text.split('}') {
        let Some(body) = block.rsplit('{').next() else { continue };
        let quoted: Vec<&str> = body.split('"').skip(1).step_by(2).collect();
        let mut class = "";
        let mut map = "";
        for kv in quoted.chunks(2) {
            if let [k, v] = kv {
                if k.eq_ignore_ascii_case("classname") {
                    class = v;
                } else if k.eq_ignore_ascii_case("map") {
                    map = v;
                }
            }
        }
        if class.eq_ignore_ascii_case("trigger_changelevel") && !map.trim().is_empty() {
            out.push(map.trim().to_owned());
        }
    }
    out
}

/// A guessed neighbour of the current map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// The map that comes first.
    pub first: String,
    pub second: String,
    /// `name` (numbered names) or `changelevel` (a changelevel links them).
    pub reason: &'static str,
}

/// Guessed neighbours of `map` not yet answered and not already confirmed by the order. `maps` are the maps
/// of the folder, `links` its changelevel links.
pub fn suggestions(order: Option<&MapOrder>, map: &str, maps: &[String], links: &[(String, String)]) -> Vec<Suggestion> {
    let me = map_key(map);
    let mut out: Vec<Suggestion> = Vec::new();
    let mut push = |first: String, second: String, reason| {
        if first == second || out.iter().any(|s| pair_key(&s.first, &s.second) == pair_key(&first, &second)) {
            return;
        }
        if let Some(o) = order
            && (o.answer(&first, &second).is_some() || o.listed_pair(&first, &second))
        {
            return;
        }
        out.push(Suggestion { first, second, reason });
    };
    for (a, b) in links {
        if *a == me {
            push(me.clone(), b.clone(), "changelevel");
        } else if *b == me {
            push(a.clone(), me.clone(), "changelevel");
        }
    }
    for m in maps {
        let m = map_key(m);
        if looks_next(&me, &m) {
            push(me.clone(), m, "name");
        } else if looks_next(&m, &me) {
            push(m, me.clone(), "name");
        }
    }
    out
}

/// An order built from the changelevel links of a folder: chains followed from maps nothing leads to.
pub fn order_from_links(links: &[(String, String)]) -> Vec<String> {
    let mut next: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut has_prev: BTreeSet<&str> = BTreeSet::new();
    let mut all: BTreeSet<&str> = BTreeSet::new();
    for (a, b) in links {
        next.entry(a.as_str()).or_default().push(b.as_str());
        all.insert(a);
        all.insert(b);
    }
    // A link both ways (back and forth) does not make the later map a start.
    for (a, b) in links {
        let back = links.iter().any(|(x, y)| x == b && y == a);
        if !back || a < b {
            has_prev.insert(b.as_str());
        }
    }
    let mut out: Vec<String> = Vec::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let starts: Vec<&str> = all.iter().copied().filter(|m| !has_prev.contains(m)).collect();
    for s in starts.into_iter().chain(all.iter().copied()) {
        let mut cur = Some(s);
        while let Some(c) = cur {
            if !seen.insert(c) {
                break;
            }
            out.push(c.to_owned());
            cur = next.get(c).and_then(|n| n.iter().copied().find(|m| !seen.contains(m)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_guessing_numbers_letters_and_mixed() {
        assert!(looks_next("hill01", "hill02"));
        assert!(looks_next("hill09", "hill10"));
        assert!(looks_next("Hill1.vmf", "hill2"));
        assert!(!looks_next("hill01", "hill03"));
        assert!(!looks_next("hill02", "hill01"));
        assert!(!looks_next("hill01", "dale02"));
        assert!(looks_next("town_a", "town_b"));
        assert!(!looks_next("town_a", "town_c"));
        assert!(looks_next("c1a", "c1b"));
        assert!(looks_next("town_b1", "town_b2"));
        assert!(looks_next("town_b3", "town_c1"));
        assert!(looks_next("town_b3", "town_c"));
        assert!(looks_next("town_b", "town_b2"));
        assert!(!looks_next("town_b1", "town_c3"));
        assert!(!looks_next("hill", "hilm"));
        assert!(!looks_next("a", "b"));
        assert_eq!(split_name("town_b2"), ("town_".to_owned(), Some('b'), Some(2)));
        assert_eq!(split_name("hill01"), ("hill".to_owned(), None, Some(1)));
        assert_eq!(split_name("hill"), ("hill".to_owned(), None, None));
    }

    #[test]
    fn stored_answers_and_confirmed_pairs() {
        let mut o = MapOrder::default();
        assert!(!o.confirmed("hill01", "hill02"));
        o.set_maps(["Hill01".to_owned(), "hill02".to_owned(), "hill02".to_owned(), "hill03".to_owned()]);
        assert_eq!(o.maps, ["hill01", "hill02", "hill03"]);
        assert!(o.confirmed("hill02", "HILL01.vmf"));
        assert!(!o.confirmed("hill01", "hill03"));
        o.pairs.push(["hill01".to_owned(), "cave".to_owned()]);
        assert!(o.confirmed("cave", "hill01"));
        o.set_answer("hill02", "hill01", PairAnswer::Never);
        assert_eq!(o.answer("hill01", "hill02"), Some(PairAnswer::Never));
        assert!(!o.confirmed("hill01", "hill02"), "an answer wins over the list");
        o.set_answer("hill03", "bonus", PairAnswer::Yes);
        assert!(o.confirmed("bonus", "hill03"));
        assert_eq!(o.neighbours("hill03", &[]), ["bonus", "hill02"]);
        let mut s = TransitionSettings::default();
        *s.order_mut("Episodic") = o.clone();
        let text = toml::to_string(&s).expect("write");
        let back: TransitionSettings = toml::from_str(&text).expect("read");
        assert_eq!(back, s);
        assert_eq!(back.order("episodic"), Some(&o));
        assert_eq!(TransitionSettings::default().radius(), 1024.0);
    }

    #[test]
    fn suggestions_skip_answered_and_listed_pairs() {
        let maps: Vec<String> = ["hill01", "hill02", "hill03", "other"].map(str::to_owned).to_vec();
        let links = vec![("hill02".to_owned(), "cave".to_owned())];
        let s = suggestions(None, "hill02", &maps, &links);
        let pairs: Vec<(&str, &str, &str)> =
            s.iter().map(|s| (s.first.as_str(), s.second.as_str(), s.reason)).collect();
        assert_eq!(pairs, [("hill02", "cave", "changelevel"), ("hill01", "hill02", "name"), ("hill02", "hill03", "name")]);
        let mut o = MapOrder::default();
        o.set_answer("hill01", "hill02", PairAnswer::No);
        o.set_maps(["hill02".to_owned(), "hill03".to_owned()]);
        let s = suggestions(Some(&o), "hill02", &maps, &links);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].second, "cave");
    }

    #[test]
    fn order_from_changelevel_links() {
        let l = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        let links = vec![l("b", "c"), l("a", "b"), l("b", "a"), l("c", "b")];
        assert_eq!(order_from_links(&links), ["a", "b", "c"]);
        let text = "{\n\"classname\" \"worldspawn\"\n}\n{\n\"map\" \"next02\"\n\"classname\" \"trigger_changelevel\"\n}\n";
        assert_eq!(changelevels_in_entity_text(text), ["next02"]);
    }
}
