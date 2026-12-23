//! World Mode uses the live document as one node and saved sibling VMFs for the rest.
//! The directed graph is independent of permission to synchronise objects between maps.
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

use glam::DVec3;
use hp_editor::transition::{MapSummary, map_key};
use serde::Serialize;

use crate::AppState;
use crate::settings::transitions::MapOrder;
use crate::transition_sync as ts;

pub const MAX_MAPS: usize = 128;
pub const RETARGET: &str = "World Mode: retarget changelevel";

#[derive(Serialize, Debug)]
pub struct World {
    pub active: String,
    pub start: String,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

#[derive(Serialize, Debug)]
pub struct Node {
    pub name: String,
    pub order: Option<usize>,
    pub error: Option<String>,
    pub file: Option<PathBuf>,
    /// Translation to add to local positions to put them in the start map's frame.
    pub world_offset: Option<DVec3>,
    pub hops: Option<usize>,
    pub landmarks: Vec<String>,
}

#[derive(Serialize, Debug)]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub trigger: u32,
    pub landmark: String,
    pub confirmed: bool,
    pub issues: Vec<&'static str>,
    pub offset: Option<DVec3>,
}

pub struct Scan {
    pub dir: PathBuf,
    pub active: String,
    pub order: MapOrder,
    pub live: MapSummary,
    pub path: PathBuf,
    pub sources: Vec<PathBuf>,
}

fn name(s: &str) -> Result<String, String> {
    let k = map_key(s);
    if k.is_empty() || k == "." || k == ".." || s.contains(['/', '\\', ':', '\0']) {
        return Err(format!("Expected a sibling map name, got {s:?}"));
    }
    Ok(k)
}

// Never join a supplied name onto a filesystem path. Only real VMF files are eligible.
fn files(dir: &Path) -> Result<BTreeMap<String, PathBuf>, String> {
    let mut result = BTreeMap::new();
    for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("vmf"))
            && entry.file_type().is_ok_and(|t| t.is_file())
            && let Some(file) = path.file_name().and_then(|f| f.to_str())
        {
            let key = map_key(file);
            if result.insert(key.clone(), path).is_some() {
                return Err(format!("Ambiguous VMF name: {key}"));
            }
        }
    }
    Ok(result)
}

fn read_summary(path: &Path) -> Result<MapSummary, String> {
    let (map, report) = hp_vmf::load_with_report(path).map_err(|e| e.to_string())?;
    if report.is_damaged() {
        return Err("Truncated VMF".into());
    }
    Ok(MapSummary::of_map(&map))
}

impl Scan {
    pub fn new(state: &AppState) -> Result<Self, String> {
        let (dir, active) = ts::current_map(&state.doc).ok_or("Save the active VMF first")?;
        Ok(Self {
            dir,
            active,
            order: ts::order(state).cloned().unwrap_or_default(),
            live: MapSummary::of_document(&state.doc),
            path: state.doc.path().or(state.doc.opened_from()).ok_or("Save the active VMF first")?.to_owned(),
            sources: Vec::new(),
        })
    }

    fn index(&self) -> Result<BTreeMap<String, PathBuf>, String> {
        if self.sources.len() > MAX_MAPS {
            return Err(format!("At most {MAX_MAPS} VMF paths"));
        }
        let mut files = files(&self.dir)?;
        let mut explicit = BTreeSet::new();
        for path in &self.sources {
            if !path.is_absolute()
                || !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("vmf"))
                || path.to_string_lossy().replace('\\', "/").starts_with("//")
                || !path.symlink_metadata().is_ok_and(|m| m.is_file())
            {
                return Err(format!("Expected an absolute local VMF file: {}", path.display()));
            }
            let key = map_key(&path.file_name().unwrap_or_default().to_string_lossy());
            if !explicit.insert(key.clone())
                || (key == self.active
                    && path.canonicalize().map_err(|e| e.to_string())?
                        != self.path.canonicalize().map_err(|e| e.to_string())?)
            {
                return Err(format!("Ambiguous VMF name: {key}"));
            }
            files.insert(key, path.clone());
        }
        Ok(files)
    }

    pub fn run(self, start: Option<&str>, include: &[String]) -> Result<World, String> {
        let files = self.index()?;
        let start = name(start.or_else(|| self.order.maps.first().map(String::as_str)).unwrap_or(&self.active))?;
        let mut pending = BTreeSet::from([self.active.clone(), start.clone()]);
        for (pair, answer) in &self.order.answers {
            if *answer == crate::settings::PairAnswer::Yes
                && let Some((a, b)) = pair.split_once('|')
            {
                pending.insert(name(a)?);
                pending.insert(name(b)?);
            }
        }
        for seed in self.order.maps.iter().chain(self.order.pairs.iter().flatten()).chain(include) {
            pending.insert(name(seed)?);
        }
        for path in &self.sources {
            pending.insert(map_key(&path.file_name().unwrap_or_default().to_string_lossy()));
        }
        let mut maps = BTreeMap::new();
        let mut errors = BTreeMap::new();
        while let Some(k) = pending.pop_first() {
            if maps.len() + pending.len() + errors.len() >= MAX_MAPS {
                return Err(format!("Campaign exceeds {MAX_MAPS} maps"));
            }
            let summary = if k == self.active {
                self.live.clone()
            } else if let Some(path) = files.get(&k) {
                match read_summary(path) {
                    Ok(s) => s,
                    Err(e) => {
                        errors.insert(k, format!("Unreadable VMF: {e}"));
                        continue;
                    }
                }
            } else {
                errors.insert(k, "Missing sibling VMF".to_owned());
                continue;
            };
            for c in &summary.changelevels {
                if let Ok(target) = name(&c.map)
                    && target != k
                    && !maps.contains_key(&target)
                    && !errors.contains_key(&target)
                {
                    pending.insert(target);
                }
            }
            maps.insert(k, summary);
        }

        let mut edges = Vec::new();
        for (from, map) in &maps {
            for trigger in &map.changelevels {
                let to = name(&trigger.map);
                let mut edge = Edge {
                    from: from.clone(),
                    to: to.clone().unwrap_or_else(|_| trigger.map.clone()),
                    trigger: trigger.id,
                    landmark: trigger.landmark.clone(),
                    confirmed: self.order.confirmed(from, &trigger.map),
                    offset: None,
                    issues: Vec::new(),
                };
                if let Ok(to) = to {
                    if from == &to {
                        edge.issues.push("self_transition");
                    }
                    if let Some(other) = maps.get(&to) {
                        let lm = &trigger.landmark;
                        match seam(map, other, lm) {
                            Ok(offset) => edge.offset = Some(offset),
                            Err(code) => edge.issues.push(code),
                        }
                        if !other
                            .changelevels
                            .iter()
                            .any(|r| name(&r.map).as_ref() == Ok(from) && r.landmark.eq_ignore_ascii_case(lm))
                        {
                            edge.issues.push("no_reverse");
                        }
                    } else {
                        edge.issues.push("target_unavailable");
                    }
                } else {
                    edge.issues.push("invalid_target");
                }
                edges.push(edge);
            }
        }

        // A one-way exit can be intentional. Traverse it, but never invent a transform for a broken seam.
        let mut offsets = BTreeMap::new();
        let mut queue = VecDeque::new();
        if maps.contains_key(&start) {
            offsets.insert(start.clone(), (0, DVec3::ZERO));
            queue.push_back(start.clone());
        }
        while let Some(from) = queue.pop_front() {
            let (hops, origin) = offsets[&from];
            for edge in edges.iter_mut().filter(|e| e.from == from) {
                let Some(delta) = edge.offset else { continue };
                let expected = origin + delta;
                if let Some((_, prev)) = offsets.get(&edge.to) {
                    if (*prev - expected).abs().max_element() > 1.0 {
                        edge.issues.push("inconsistent_world_offset");
                    }
                } else {
                    offsets.insert(edge.to.clone(), (hops + 1, expected));
                    queue.push_back(edge.to.clone());
                }
            }
        }
        let mut nodes = Vec::new();
        for k in maps.keys().chain(errors.keys()) {
            let pos = offsets.get(k);
            nodes.push(Node {
                name: k.clone(),
                order: self.order.maps.iter().position(|m| map_key(m) == *k).map(|p| p + 1),
                error: errors.get(k).cloned(),
                file: if k == &self.active { Some(self.path.clone()) } else { files.get(k).cloned() },
                world_offset: pos.map(|p| p.1),
                hops: pos.map(|p| p.0),
                landmarks: maps.get(k).into_iter().flat_map(|m| m.landmarks.iter().map(|l| l.name.clone())).collect(),
            });
        }
        nodes.sort_by_key(|n| (n.order.unwrap_or(usize::MAX), n.hops.unwrap_or(usize::MAX), n.name.clone()));
        Ok(World { active: self.active, start, edges, nodes })
    }
}

fn seam(here: &MapSummary, there: &MapSummary, landmark: &str) -> Result<DVec3, &'static str> {
    let a = here.landmarks_named(landmark);
    let b = there.landmarks_named(landmark);
    if a.is_empty() {
        return Err("missing_source_landmark");
    }
    if b.is_empty() {
        return Err("missing_target_landmark");
    }
    if a.len() != 1 || b.len() != 1 {
        return Err("ambiguous_landmark");
    }
    let delta = a[0].origin - b[0].origin;
    let angles = a[0].angles - b[0].angles;
    if !angles.is_finite() || !delta.is_finite() {
        return Err("invalid_pose");
    }
    if angles.abs().max_element() > 0.01 {
        return Err("landmark_angles");
    }
    Ok(delta)
}

/// Compute the proposed undo step without touching either document. Always re-read the target on apply.
pub fn retarget(
    state: &AppState,
    id: u32,
    target: &str,
    landmark: &str,
    sources: Vec<PathBuf>,
) -> Result<Vec<(u32, String, String)>, String> {
    let mut scan = Scan::new(state)?;
    scan.sources = sources;
    let to = name(target)?;
    let lm = landmark.trim();
    if lm.contains('"') || lm.chars().any(char::is_control) || to.contains('"') || to.chars().any(char::is_control) {
        return Err("Invalid characters in map or landmark name".into());
    }
    if !scan.order.confirmed(&scan.active, &to) {
        return Err("Confirm the destination in the map order first".into());
    }
    let files = scan.index()?;
    let path = files.get(&to).ok_or("Missing destination VMF")?;
    let c =
        scan.live.changelevels.iter().find(|c| c.id == id).ok_or("Expected a trigger_changelevel in the active map")?;
    let other = read_summary(path)?;
    seam(&scan.live, &other, lm)?;
    if name(&c.map).as_ref() == Ok(&to) && c.landmark.eq_ignore_ascii_case(lm) {
        return Err("The trigger already uses this destination and landmark".into());
    }
    Ok(vec![(id, "map".into(), to), (id, "landmark".into(), lm.into())])
}
