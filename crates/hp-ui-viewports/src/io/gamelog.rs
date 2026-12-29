//! CSEET Sequence Preview: the console log of a scene that was played in the game, beside the simulated one. Reads the
//! lines that `developer 2` writes for inputs and outputs and pairs them with what the Scene timeline did.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use hp_app::AppState;
use hp_vmf::{Entity, Id};

use super::run::FireInput;
use super::timeline::{LaneKind, Link, Timeline, is_sound};
use super::{class, names};

/// Bytes read at most: the end of a bigger file, where the last session is.
const TAIL: u64 = 96 << 20;
/// Inputs and outputs kept at most, the last ones.
const MOST: usize = 400_000;
/// Outputs of one moment. The log has hundredths of a second.
const TOGETHER: f64 = 0.03;
/// Seconds one may be behind the other at the end of the simulation or of the log.
const BEHIND: f64 = 10.0;
/// Pairs that are tried at most for one input.
const TRIES: usize = 4_000_000;

#[derive(Clone, Debug, PartialEq)]
pub enum Said {
    /// An entity received an input.
    Input { caller: String, target: String, input: String },
    /// An entity fired an output that sends an input.
    Output { class: String, sender: String, target: String, input: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub at: f64,
    pub said: Said,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GameLog {
    pub lines: Vec<Line>,
    /// The file is big: only its end was read.
    pub cut: bool,
}

/// `input <NULL>: cp_door.Open()` and `output: (class,name) -> (target,Input,0.5)(value)`, after the time.
fn said(kind: &str, rest: &str) -> Option<Said> {
    let own = |s: &str| s.trim().to_owned();
    let (from, to) = rest.split_once(": ")?;
    if kind == "input" {
        let (target, input) = to.split_once('(')?.0.rsplit_once('.')?;
        let known = !target.trim().is_empty() && !input.trim().is_empty();
        return known.then(|| Said::Input { caller: own(from), target: own(target), input: own(input) });
    }
    let (sender, receiver) = to.split_once(") -> (")?;
    let (class, name) = sender.trim_start().strip_prefix('(')?.split_once(',')?;
    let mut parts = receiver.split_once(')')?.0.split(',');
    let (target, input) = (parts.next()?, parts.next()?);
    Some(Said::Output { class: own(class), sender: own(name), target: own(target), input: own(input) })
}

fn line(text: &str) -> Option<Line> {
    for kind in ["input", "output"] {
        // Other text can stand before it, when two messages share a line.
        for (i, _) in text.match_indices(") ").filter(|(i, _)| text[i + 2..].starts_with(kind)) {
            let time = text[..i].rfind('(').and_then(|from| text[from + 1..i].parse::<f64>().ok());
            let Some(at) = time.filter(|t| t.is_finite() && *t >= 0.0) else { continue };
            if let Some(said) = said(kind, &text[i + 2 + kind.len()..]) {
                return Some(Line { at, said });
            }
        }
    }
    None
}

/// The text of a log in UTF-16 or UTF-8. Lines that are neither are taken as Latin-1.
fn lines_of(start: &[u8], data: &[u8], mut each: impl FnMut(&str)) {
    let zeros = |odd: usize| start.iter().skip(odd).step_by(2).filter(|b| **b == 0).count() * 3 > start.len();
    let little = start.starts_with(&[0xFF, 0xFE]) || zeros(1);
    let big = start.starts_with(&[0xFE, 0xFF]) || zeros(0);
    if little || big {
        let units = data.chunks_exact(2).map(|b| {
            let b = [b[0], b[1]];
            if little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) }
        });
        let mut row = Vec::new();
        for unit in units.chain([u16::from(b'\n')]) {
            if unit == u16::from(b'\n') {
                each(&String::from_utf16_lossy(&row));
                row.clear();
            } else {
                row.push(unit);
            }
        }
        return;
    }
    for row in data.split(|b| *b == b'\n') {
        match std::str::from_utf8(row) {
            Ok(text) => each(text),
            Err(_) => each(&row.iter().map(|b| char::from(*b)).collect::<String>()),
        }
    }
}

impl GameLog {
    pub fn parse(data: &[u8]) -> GameLog {
        Self::parse_end(&data[..data.len().min(64)], data)
    }

    fn parse_end(start: &[u8], data: &[u8]) -> GameLog {
        let mut out = GameLog::default();
        lines_of(start, data, |text| out.lines.extend(line(text)));
        if out.lines.len() > MOST {
            out.lines.drain(..out.lines.len() - MOST);
            out.cut = true;
        }
        out
    }

    /// Takes a while with a big file: not for the thread of the window.
    pub fn read(path: &Path) -> Result<GameLog, String> {
        Self::read_tail(path, TAIL)
    }

    fn read_tail(path: &Path, tail: u64) -> Result<GameLog, String> {
        let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let size = file.metadata().map_err(|e| e.to_string())?.len();
        let mut start = Vec::new();
        file.by_ref().take(64).read_to_end(&mut start).map_err(|e| e.to_string())?;
        // On an even byte, for UTF-16.
        let from = size.saturating_sub(tail) & !1;
        file.seek(SeekFrom::Start(from)).map_err(|e| e.to_string())?;
        let mut data = Vec::new();
        // The game can still be writing.
        file.take(tail + 2).read_to_end(&mut data).map_err(|e| e.to_string())?;
        let mut out = Self::parse_end(&start, &data);
        out.cut |= from > 0;
        Ok(out)
    }

    /// The lines from `first` on, until the time starts again with another map or a loaded game.
    fn session(&self, first: usize) -> &[Line] {
        let all = &self.lines[first.min(self.lines.len())..];
        let back = all.windows(2).position(|w| w[1].at < w[0].at - 1.0);
        &all[..back.map_or(all.len(), |i| i + 1)]
    }

    /// Where the log has what starts the scene: the index of the line.
    fn starts(&self, state: &AppState, fire: Option<&FireInput>) -> Vec<usize> {
        let Some(fire) = fire else {
            // The start of a map: the first line of every session.
            let back = |i: &usize| *i == 0 || self.lines[*i].at < self.lines[i - 1].at - 1.0;
            return (0..self.lines.len()).filter(back).collect();
        };
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b.trim());
        let sender = fire.target.strip_prefix('#').and_then(|id| id.parse().ok()).and_then(|id: Id| state.doc.scene().entity(id));
        let mut out: Vec<usize> = Vec::new();
        for (i, l) in self.lines.iter().enumerate() {
            let fits = match (&l.said, sender) {
                (Said::Input { target, input, .. }, None) => same(target, &fire.target) && same(input, &fire.input),
                (Said::Output { class, sender, target, input }, Some(n)) => {
                    let e = &n.entity;
                    let sends = |c: &hp_vmf::Connection| {
                        same(&c.output, &fire.input) && same(target, &c.target) && same(input, &c.input)
                    };
                    let name = e.get("targetname").unwrap_or_default();
                    same(class, &e.classname) && same(sender, name) && e.connections.iter().any(sends)
                }
                _ => false,
            };
            // Several outputs or entities of one moment are one start.
            if fits && !out.last().is_some_and(|o| (0.0..TOGETHER).contains(&(l.at - self.lines[*o].at))) {
                out.push(i);
            }
        }
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// An entity received an input.
    Input,
    /// A `scripted_sequence` fired its outputs: it began or ended.
    Script,
}

/// One thing that happened in the game, in the preview or in both.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub kind: RowKind,
    pub entity: Option<Id>,
    pub name: String,
    pub input: String,
    /// Seconds after the start.
    pub game: Option<f64>,
    pub preview: Option<f64>,
    /// The lanes of the timeline it belongs to.
    pub lanes: Vec<usize>,
}

impl Row {
    /// How much later the preview is.
    pub fn difference(&self) -> Option<f64> {
        Some(self.preview? - self.game?)
    }

    pub fn at(&self) -> f64 {
        self.preview.or(self.game).unwrap_or_default()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Comparison {
    /// The biggest differences first, then what only the game did, then what only the preview did.
    pub rows: Vec<Row>,
    /// The times in the log at which the scene started, and which one this is.
    pub starts: Vec<f64>,
    pub start: usize,
    /// Until when both know what happened.
    pub until: f64,
    /// Names in the log that this map does not have.
    pub unknown: usize,
}

impl Comparison {
    /// How many are in both, the biggest difference and the middle one, in seconds.
    pub fn sums(&self) -> (usize, f64, f64) {
        let all: Vec<f64> = self.rows.iter().filter_map(Row::difference).map(f64::abs).collect();
        // They are sorted.
        (all.len(), all.first().copied().unwrap_or_default(), all.get(all.len() / 2).copied().unwrap_or_default())
    }

    /// How many only the game did, and how many only the preview did.
    pub fn alone(&self) -> (usize, usize) {
        let only = |game: bool| self.rows.iter().filter(|r| r.difference().is_none() && r.game.is_some() == game).count();
        (only(true), only(false))
    }
}

/// Pairs two sorted lists of times in their order: all of the shorter one, with the smallest differences.
fn pair(a: &[f64], b: &[f64]) -> Vec<(usize, usize)> {
    if a.len() > b.len() {
        return pair(b, a).into_iter().map(|(x, y)| (y, x)).collect();
    }
    let (n, m) = (a.len(), b.len());
    if n == m || n * m > TRIES {
        return (0..n).map(|i| (i, i)).collect();
    }
    let mut costs = vec![0.0; m + 1];
    let mut taken = vec![false; n * m];
    for i in 0..n {
        let mut next = vec![f64::INFINITY; m + 1];
        for j in i..m {
            let with = costs[j] + (a[i] - b[j]).abs();
            taken[i * m + j] = with < next[j];
            next[j + 1] = with.min(next[j]);
        }
        costs = next;
    }
    let (mut out, mut j) = (Vec::new(), m);
    for i in (0..n).rev() {
        while j > 1 && !taken[i * m + j - 1] {
            j -= 1;
        }
        j = j.saturating_sub(1);
        out.push((i, j));
    }
    out.reverse();
    out
}

/// The entities of the map by the name that the log gives them.
struct Called<'a> {
    by_name: HashMap<String, Vec<&'a Entity>>,
}

fn called(e: &Entity) -> String {
    let name = e.get("targetname").map(str::trim).filter(|n| !n.is_empty());
    name.unwrap_or(&e.classname).to_ascii_lowercase()
}

impl<'a> Called<'a> {
    fn new(state: &'a AppState) -> Self {
        let mut by_name: HashMap<String, Vec<&Entity>> = HashMap::new();
        for n in state.doc.scene().entities().values() {
            by_name.entry(called(&n.entity)).or_default().push(&n.entity);
        }
        Called { by_name }
    }

    fn get(&self, name: &str) -> &[&'a Entity] {
        let name = name.to_ascii_lowercase();
        // Templates number the names of what they make: door&0001.
        let plain = name.split_once('&').map_or(name.as_str(), |n| n.0);
        self.by_name.get(plain).map_or(&[], Vec::as_slice)
    }
}

/// What the scene can send: its entities, and the inputs of their connections.
struct Reach<'a> {
    called: &'a Called<'a>,
    part: HashSet<Id>,
    sends: HashSet<(Id, String)>,
}

impl<'a> Reach<'a> {
    fn add(&mut self, e: &Entity) {
        if self.part.insert(e.id) {
            self.sends(e);
        }
    }

    fn sends(&mut self, e: &Entity) {
        for c in &e.connections {
            let (target, input) = (c.target.trim(), c.input.trim().to_ascii_lowercase());
            let called: &'a Called<'a> = self.called;
            if target.eq_ignore_ascii_case("!self") {
                self.sends.insert((e.id, input));
            } else if target.contains('*') {
                let all = called.by_name.values().flatten().filter(|t| names(t, target));
                self.sends.extend(all.map(|t| (t.id, input.clone())));
            } else {
                self.sends.extend(called.get(target).iter().map(|t| (t.id, input.clone())));
            }
        }
    }
}

/// Both lists of one thing: the times, and what is known of the preview's.
#[derive(Default)]
struct Both {
    name: String,
    input: String,
    entity: Option<Id>,
    game: Vec<(f64, Option<Id>)>,
    preview: Vec<(f64, Option<Link>, Option<Id>)>,
}

type Key = (bool, String, String);

/// What the game did in the scene, from the line `first` of the log on. Returns the time of its last line too.
fn played(log: &GameLog, first: usize, reach: &mut Reach<'_>, until: f64, found: &mut BTreeMap<Key, Both>) -> (f64, usize) {
    let lines = log.session(first);
    let zero = lines.first().map_or(0.0, |l| l.at);
    let mut unknown = HashSet::new();
    for (i, l) in lines.iter().enumerate() {
        let at = l.at - zero;
        if at > until + BEHIND {
            break;
        }
        match &l.said {
            Said::Input { caller, target, input } => {
                let to = reach.called.get(target);
                if to.is_empty() {
                    unknown.insert(target.to_ascii_lowercase());
                    continue;
                }
                let from = reach.called.get(caller);
                // Other logic of the map sends the same now and then.
                if i > 0 && !from.is_empty() && !from.iter().any(|e| reach.part.contains(&e.id)) {
                    continue;
                }
                let key = input.to_ascii_lowercase();
                // Also drops what the engine sends by itself, like InPass.
                if i > 0 && !to.iter().any(|e| reach.sends.contains(&(e.id, key.clone()))) {
                    continue;
                }
                let sender = from.first().map(|e| e.id);
                for e in to {
                    reach.add(e);
                }
                let both = found.entry((false, called(to[0]), key)).or_default();
                both.entity = both.entity.or(Some(to[0].id));
                both.name.clone_from(target);
                both.input.clone_from(input);
                both.game.push((at, sender));
            }
            Said::Output { class, sender, .. } if class.eq_ignore_ascii_case("scripted_sequence") => {
                let Some(e) = reach.called.get(sender).iter().find(|e| reach.part.contains(&e.id)) else { continue };
                let both = found.entry((true, called(e), String::new())).or_default();
                both.entity = both.entity.or(Some(e.id));
                both.name.clone_from(sender);
                if both.game.last().is_none_or(|last| at - last.0 > TOGETHER) {
                    both.game.push((at, None));
                }
            }
            Said::Output { .. } => {}
        }
    }
    (lines.last().map_or(0.0, |l| l.at - zero), unknown.len())
}

/// What the preview did in the scene until then.
fn simulated(state: &AppState, t: &Timeline, until: f64, found: &mut BTreeMap<Key, Both>) {
    let entity = |id: Id| state.doc.scene().entity(id).map(|n| &n.entity);
    for h in t.happened.iter().filter(|h| h.at <= until) {
        let sender = h.link.and_then(|l| entity(l.entity));
        if h.link.is_some_and(|l| !t.part.contains(&l.entity)) {
            continue;
        }
        if let Some(e) = h.entity.and_then(entity).filter(|e| h.link.is_some() || t.part.contains(&e.id)) {
            let both = found.entry((false, called(e), h.input.to_ascii_lowercase())).or_default();
            if both.name.is_empty() {
                both.name = e.get("targetname").map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&e.classname).to_owned();
                both.input.clone_from(&h.input);
            }
            both.entity = Some(e.id);
            both.preview.push((h.at, h.link, sender.map(|s| s.id)));
        }
        if let (Some(s), Some(link)) = (sender.filter(|s| class(s) == "scripted_sequence"), h.link) {
            let both = found.entry((true, called(s), String::new())).or_default();
            both.entity = Some(s.id);
            both.name = s.get("targetname").map(str::trim).unwrap_or_default().to_owned();
            if !both.preview.iter().any(|p| (p.0 - link.fired_at).abs() <= TOGETHER) {
                both.preview.push((link.fired_at, None, None));
            }
        }
    }
}

/// The lanes of the timeline by what they show.
struct Lanes<'a> {
    timeline: &'a Timeline,
    /// By the connection of a mark and when it fired.
    marks: HashMap<(Id, usize, u64), Vec<usize>>,
    /// Actors by their scripts, and lights.
    shows: HashMap<Id, Vec<usize>>,
}

impl<'a> Lanes<'a> {
    fn new(timeline: &'a Timeline) -> Self {
        let mut marks: HashMap<_, Vec<usize>> = HashMap::new();
        let mut shows: HashMap<Id, Vec<usize>> = HashMap::new();
        for (i, lane) in timeline.lanes.iter().enumerate() {
            for l in lane.marks.iter().filter_map(|m| m.link) {
                marks.entry((l.entity, l.connection, l.fired_at.to_bits())).or_default().push(i);
            }
            let ids = match lane.kind {
                LaneKind::Actor => lane.bars.iter().map(|b| b.entity).chain(lane.entity).collect(),
                LaneKind::Light | LaneKind::Door => lane.entity.into_iter().collect(),
                _ => HashSet::new(),
            };
            for id in ids {
                shows.entry(id).or_default().push(i);
            }
        }
        Lanes { timeline, marks, shows }
    }

    fn of(&self, both: &Both, link: Option<Link>, sender: Option<Id>) -> Vec<usize> {
        let mut out = both.entity.and_then(|id| self.shows.get(&id)).cloned().unwrap_or_default();
        match link {
            Some(l) => out.extend(self.marks.get(&(l.entity, l.connection, l.fired_at.to_bits())).into_iter().flatten()),
            None => {
                let sound = is_sound(&both.input);
                let own = |l: &super::timeline::Lane| match l.kind {
                    LaneKind::Logic => sender.is_some() && l.entity == sender,
                    LaneKind::Sound => sound && !l.other,
                    _ => false,
                };
                out.extend(self.timeline.lanes.iter().enumerate().filter(|(_, l)| own(l)).map(|(i, _)| i));
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// Compares the timeline with the log, from the `start`-th time on that the scene starts in it.
pub fn compare(state: &AppState, t: &Timeline, log: &GameLog, start: usize) -> Comparison {
    let starts = log.starts(state, t.options.fire.first());
    let start = start.min(starts.len().saturating_sub(1));
    let mut out = Comparison { starts: starts.iter().map(|i| log.lines[*i].at).collect(), start, ..Default::default() };
    let Some(first) = starts.get(start) else { return out };
    let called = Called::new(state);
    let mut reach = Reach { called: &called, part: t.part.clone(), sends: HashSet::new() };
    for id in &t.part {
        if let Some(n) = state.doc.scene().entity(*id) {
            reach.sends(&n.entity);
        }
    }
    let mut found: BTreeMap<Key, Both> = BTreeMap::new();
    let (last, unknown) = played(log, *first, &mut reach, t.seconds, &mut found);
    out.unknown = unknown;
    out.until = t.seconds.min(last);
    simulated(state, t, out.until + BEHIND, &mut found);
    let lanes = Lanes::new(t);
    for (key, mut both) in found {
        let kind = if key.0 { RowKind::Script } else { RowKind::Input };
        both.preview.sort_by(|a, b| a.0.total_cmp(&b.0));
        let game: Vec<f64> = both.game.iter().map(|g| g.0).collect();
        let preview: Vec<f64> = both.preview.iter().map(|p| p.0).collect();
        let pairs = pair(&game, &preview);
        let mut row = |g: Option<usize>, p: Option<usize>| {
            let (link, sender) = p.map_or((None, g.and_then(|g| both.game[g].1)), |p| (both.preview[p].1, both.preview[p].2));
            out.rows.push(Row {
                kind,
                entity: both.entity,
                name: both.name.clone(),
                input: both.input.clone(),
                game: g.map(|g| game[g]),
                preview: p.map(|p| preview[p]),
                lanes: lanes.of(&both, link, sender),
            });
        };
        let (with, against): (HashSet<usize>, HashSet<usize>) = pairs.iter().copied().unzip();
        for (g, p) in pairs {
            row(Some(g), Some(p));
        }
        for g in (0..game.len()).filter(|g| !with.contains(g) && game[*g] <= t.seconds) {
            row(Some(g), None);
        }
        for p in (0..preview.len()).filter(|p| !against.contains(p) && preview[*p] <= out.until) {
            row(None, Some(p));
        }
    }
    let group = |r: &Row| match (r.game, r.preview) {
        (Some(_), Some(_)) => 0,
        (Some(_), None) => 1,
        _ => 2,
    };
    out.rows.sort_by(|a, b| {
        let size = |r: &Row| r.difference().unwrap_or_default().abs();
        group(a).cmp(&group(b)).then(size(b).total_cmp(&size(a))).then(a.at().total_cmp(&b.at()))
    });
    out
}

#[cfg(test)]
#[path = "gamelog_tests.rs"]
mod tests;
