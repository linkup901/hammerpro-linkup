//! CSEET: transition sync (ported from the Map Audit Tool's transition tools).
//!
//! A `trigger_changelevel` names the next map and an `info_landmark`. The game carries the player and the
//! entities across by keeping their position relative to the landmark, so the area around the landmark must
//! look the same in both maps. This module:
//! - summarises the landmarks and changelevels of a map ([`MapSummary`]) and reports changelevel pairs that do
//!   not match ([`pair_issues`]): next map missing, landmark missing in it, no changelevel back, landmark
//!   angles that differ;
//! - compares the brushes, displacements, props and lights around a landmark in both maps, in
//!   landmark-relative coordinates ([`compare`]), and guesses a landmark offset when the same content sits
//!   shifted;
//! - copies chosen differences from the other map into this one, in one undo step
//!   ([`Document::copy_from_other`]). The other map is only read, never written.
//!
//! Which maps are neighbours comes from the mod map order (`crate::map_order`): sync runs only for pairs the
//! user confirmed.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use glam::DVec3;
use hp_geom::Aabb;

use crate::document::Document;
use crate::scene::Owner;
use crate::selection::ObjRef;
use crate::{EditError, EditResult, Id};

/// Undo label of [`Document::copy_from_other`].
pub const COPY_FROM_OTHER_LABEL: &str = "Copy from other map";
/// Default compare radius around the landmark (units).
pub const DEFAULT_RADIUS: f64 = 1024.0;
pub const MAX_RADIUS: f64 = 32768.0;
/// Two objects at most this far apart (landmark-relative) are the same place.
const POS_TOL: f64 = 1.0;

/// The map name as the game uses it: no folder, no `.bsp` or `.vmf`, lower case.
pub fn map_key(name: &str) -> String {
    let n = name.trim().replace('\\', "/");
    let n = n.rsplit('/').next().unwrap_or("");
    let lower = n.to_ascii_lowercase();
    lower.strip_suffix(".bsp").or_else(|| lower.strip_suffix(".vmf")).unwrap_or(&lower).to_owned()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Landmark {
    pub id: Id,
    pub name: String,
    pub origin: DVec3,
    pub angles: DVec3,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Changelevel {
    pub id: Id,
    pub map: String,
    pub landmark: String,
}

/// The landmarks and changelevels of a map.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MapSummary {
    pub landmarks: Vec<Landmark>,
    pub changelevels: Vec<Changelevel>,
}

impl MapSummary {
    pub fn from_entities<'a>(entities: impl IntoIterator<Item = &'a hp_vmf::Entity>) -> Self {
        let mut s = Self::default();
        for e in entities {
            if e.classname.eq_ignore_ascii_case("info_landmark") {
                let name = e.get("targetname").unwrap_or("").trim().to_owned();
                if name.is_empty() {
                    continue;
                }
                s.landmarks.push(Landmark {
                    id: e.id,
                    name,
                    origin: e.origin().unwrap_or(DVec3::ZERO),
                    angles: e.angles().unwrap_or(DVec3::ZERO),
                });
            } else if e.classname.eq_ignore_ascii_case("trigger_changelevel") {
                s.changelevels.push(Changelevel {
                    id: e.id,
                    map: e.get("map").unwrap_or("").trim().to_owned(),
                    landmark: e.get("landmark").unwrap_or("").trim().to_owned(),
                });
            }
        }
        s
    }

    pub fn of_map(map: &hp_vmf::Map) -> Self {
        Self::from_entities(map.entities.iter())
    }

    pub fn of_document(doc: &Document) -> Self {
        let mut nodes: Vec<_> = doc.scene().entities.values().collect();
        nodes.sort_by_key(|n| n.order);
        Self::from_entities(nodes.into_iter().map(|n| &n.entity))
    }

    /// Reads the landmarks and changelevels of a VMF file.
    pub fn of_file(path: &Path) -> EditResult<Self> {
        Ok(Self::of_map(&hp_vmf::load(path)?))
    }

    pub fn landmarks_named(&self, name: &str) -> Vec<&Landmark> {
        let name = name.trim();
        self.landmarks.iter().filter(|l| l.name.eq_ignore_ascii_case(name)).collect()
    }

    pub fn landmark(&self, name: &str) -> Option<&Landmark> {
        self.landmarks_named(name).into_iter().next()
    }
}

/// What is known about the map a changelevel names.
#[derive(Clone, Debug)]
pub enum Paired {
    /// Not looked up (no folder yet, the pair is not a confirmed neighbour, or no lookup available).
    Unknown,
    /// No such VMF in the folder of the current map.
    Missing,
    Found(Arc<MapSummary>),
}

/// The VMF named `map` in `dir` (file name compared without case).
pub fn find_map_file(dir: &Path, map: &str) -> Option<PathBuf> {
    let key = map_key(map);
    if key.is_empty() {
        return None;
    }
    let exact = dir.join(format!("{key}.vmf"));
    if exact.is_file() {
        return Some(exact);
    }
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| {
        p.is_file()
            && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("vmf"))
            && p.file_stem().is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(&key))
    })
}

/// A changelevel pair that does not match.
#[derive(Clone, Debug, PartialEq)]
pub struct PairIssue {
    /// `changelevel_target_missing`, `changelevel_target_no_landmark`, `changelevel_no_reverse` or
    /// `changelevel_landmark_angles`.
    pub code: &'static str,
    pub changelevel: Id,
    pub map: String,
    pub landmark: String,
    /// The landmark of this map.
    pub landmark_id: Option<Id>,
}

/// The changelevel pairs of `here` that do not match the maps they lead to. `this_map` is the name of the
/// current map (for the changelevel back); `lookup` answers for the map names. Changelevels without a map or
/// without a landmark in this map are left to the single-map checks.
pub fn pair_issues(this_map: Option<&str>, here: &MapSummary, lookup: &dyn Fn(&str) -> Paired) -> Vec<PairIssue> {
    let mut out = Vec::new();
    let this_key = this_map.map(map_key).filter(|k| !k.is_empty());
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for c in &here.changelevels {
        if c.map.is_empty() || c.landmark.is_empty() {
            continue;
        }
        let Some(lm) = here.landmark(&c.landmark) else { continue };
        let issue = |code| PairIssue {
            code,
            changelevel: c.id,
            map: c.map.clone(),
            landmark: c.landmark.clone(),
            landmark_id: Some(lm.id),
        };
        let first = seen.insert((map_key(&c.map), c.landmark.to_ascii_lowercase()));
        match lookup(&c.map) {
            Paired::Unknown => {}
            Paired::Missing => out.push(issue("changelevel_target_missing")),
            Paired::Found(s) => {
                let Some(theirs) = s.landmark(&c.landmark) else {
                    out.push(issue("changelevel_target_no_landmark"));
                    continue;
                };
                if !first {
                    continue;
                }
                if let Some(me) = &this_key {
                    let back = s
                        .changelevels
                        .iter()
                        .any(|r| map_key(&r.map) == *me && r.landmark.eq_ignore_ascii_case(&c.landmark));
                    if !back {
                        out.push(issue("changelevel_no_reverse"));
                    }
                }
                if (theirs.angles - lm.angles).abs().max_element() > 0.01 {
                    out.push(issue("changelevel_landmark_angles"));
                }
            }
        }
    }
    out
}

/// [`pair_issues`] reading the maps from the folder of the current map file. `allowed` says whether the
/// pair (this map, other map) may be synced (a confirmed pair of the map order); other maps stay `Unknown`.
pub fn pair_issues_in_folder(doc: &Document, allowed: &dyn Fn(&str, &str) -> bool) -> Vec<PairIssue> {
    let here = MapSummary::of_document(doc);
    let Some(path) = doc.path().or(doc.opened_from()) else { return Vec::new() };
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let cache: std::cell::RefCell<HashMap<String, Paired>> = std::cell::RefCell::default();
    let lookup = |m: &str| -> Paired {
        let k = map_key(m);
        if !allowed(&map_key(&name), &k) {
            return Paired::Unknown;
        }
        if let Some(p) = cache.borrow().get(&k) {
            return p.clone();
        }
        let p = match find_map_file(dir, m) {
            None => Paired::Missing,
            Some(f) => MapSummary::of_file(&f).map_or(Paired::Unknown, |s| Paired::Found(Arc::new(s))),
        };
        cache.borrow_mut().insert(k, p.clone());
        p
    };
    pair_issues(Some(&name), &here, &lookup)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ItemKind {
    Brush,
    Displacement,
    Prop,
    Light,
}

impl ItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ItemKind::Brush => "brush",
            ItemKind::Displacement => "displacement",
            ItemKind::Prop => "prop",
            ItemKind::Light => "light",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiffStatus {
    /// Only in the current map.
    OnlyHere,
    /// Only in the other map.
    OnlyOther,
    /// At the same place in both, but not the same (material, model, shape, light...).
    Changed,
}

impl DiffStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            DiffStatus::OnlyHere => "only_here",
            DiffStatus::OnlyOther => "only_other",
            DiffStatus::Changed => "changed",
        }
    }
}

/// One object near a landmark.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub kind: ItemKind,
    pub obj: ObjRef,
    /// Center relative to the landmark.
    pub rel: DVec3,
    pub size: DVec3,
    /// What must be equal for both maps to show the same thing.
    pub sig: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TransitionDiff {
    pub kind: ItemKind,
    pub status: DiffStatus,
    pub here: Option<ObjRef>,
    pub other: Option<ObjRef>,
    /// Landmark-relative center.
    pub rel: DVec3,
    pub label: String,
    /// For `Changed`: the other map's label.
    pub other_label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TransitionCompare {
    pub landmark: String,
    pub here_landmark: DVec3,
    pub other_landmark: DVec3,
    pub radius: f64,
    pub here_items: usize,
    pub other_items: usize,
    pub same: usize,
    pub diffs: Vec<TransitionDiff>,
    /// When much of the content of the other map sits shifted by the same amount (landmark-relative), that
    /// shift: the landmark is probably off by it in one of the maps.
    pub offset_hint: Option<DVec3>,
}

impl TransitionCompare {
    /// What to add to a position of the other map to get the position here.
    pub fn offset(&self) -> DVec3 {
        self.here_landmark - self.other_landmark
    }

    pub fn count(&self, status: DiffStatus) -> usize {
        self.diffs.iter().filter(|d| d.status == status).count()
    }

    pub fn count_kind(&self, kind: ItemKind) -> usize {
        self.diffs.iter().filter(|d| d.kind == kind).count()
    }
}

fn round_key(v: f64, step: f64) -> i64 {
    (v / step).round() as i64
}

fn vec_text(v: DVec3) -> String {
    format!("{} {} {}", round_key(v.x, 1.0), round_key(v.y, 1.0), round_key(v.z, 1.0))
}

fn near(b: &Aabb, p: DVec3, radius: f64) -> bool {
    !b.is_empty() && (p.clamp(b.min, b.max) - p).length() <= radius
}

const LIGHT_KEYS: [&str; 8] =
    ["_light", "_lighthdr", "_constant_attn", "_linear_attn", "_quadratic_attn", "_distance", "_cone", "_inner_cone"];

fn is_light(class: &str) -> bool {
    matches!(class, "light" | "light_spot" | "light_dynamic")
}

/// The brushes, displacements, props and lights within `radius` of `center`, in coordinates relative to it.
pub fn items_near(doc: &Document, center: DVec3, radius: f64) -> Vec<Item> {
    let scene = doc.scene();
    let mut out = Vec::new();
    let mut solids: Vec<_> = scene.solids.values().filter(|n| n.owner == Owner::World).collect();
    solids.sort_by_key(|n| n.order);
    for n in solids {
        if !near(&n.bounds, center, radius) {
            continue;
        }
        let disp = n.solid.sides.iter().any(|s| s.disp.is_some());
        let mut mats: Vec<String> = n.solid.sides.iter().map(|s| s.material.to_ascii_uppercase()).collect();
        mats.sort();
        mats.dedup();
        let mut sig = format!("{}|{}", n.solid.sides.len(), mats.join(","));
        if disp {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            for m in n.disp.iter().flatten() {
                for p in &m.positions {
                    let r = *p - center;
                    (round_key(r.x, 0.5), round_key(r.y, 0.5), round_key(r.z, 0.5)).hash(&mut h);
                }
                for a in &m.alphas {
                    round_key(*a, 1.0).hash(&mut h);
                }
            }
            sig.push_str(&format!("|{:x}", h.finish()));
        }
        out.push(Item {
            kind: if disp { ItemKind::Displacement } else { ItemKind::Brush },
            obj: ObjRef::Solid(n.solid.id),
            rel: n.bounds.center() - center,
            size: n.bounds.max - n.bounds.min,
            sig,
            label: mats.join(", "),
        });
    }
    let mut ents: Vec<_> = scene.entities.values().collect();
    ents.sort_by_key(|n| n.order);
    for n in ents {
        let e = &n.entity;
        let class = e.classname.trim().to_ascii_lowercase();
        if let Some(ids) = scene.entity_solids.get(&e.id).filter(|s| !s.is_empty()) {
            if class.starts_with("trigger_") || class.starts_with("func_areaportal") || class == "func_viscluster" {
                continue;
            }
            let mut b = Aabb::EMPTY;
            let mut mats: Vec<String> = Vec::new();
            for id in ids {
                if let Some(s) = scene.solid(*id) {
                    b.extend(s.bounds.min);
                    b.extend(s.bounds.max);
                    mats.extend(s.solid.sides.iter().map(|x| x.material.to_ascii_uppercase()));
                }
            }
            if !near(&b, center, radius) {
                continue;
            }
            mats.sort();
            mats.dedup();
            out.push(Item {
                kind: ItemKind::Brush,
                obj: ObjRef::Entity(e.id),
                rel: b.center() - center,
                size: b.max - b.min,
                sig: format!("{class}|{}|{}", ids.len(), mats.join(",")),
                label: format!("{class}: {}", mats.join(", ")),
            });
            continue;
        }
        let Some(o) = e.origin().filter(|o| o.is_finite()) else { continue };
        if (o - center).length() > radius {
            continue;
        }
        let key = |k: &str| e.get(k).unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
        let angles = e.angles().map_or_else(|| "0 0 0".to_owned(), vec_text);
        let (kind, sig, label) = if class.starts_with("prop_") {
            let model = key("model").to_ascii_lowercase().replace('\\', "/");
            let sig =
                format!("{class}|{model}|{angles}|{}|{}|{}", key("skin"), key("modelscale"), key("rendercolor"));
            (ItemKind::Prop, sig, model)
        } else if is_light(&class) {
            let mut sig = format!("{class}|{angles}");
            for k in LIGHT_KEYS {
                sig.push('|');
                sig.push_str(&key(k));
            }
            (ItemKind::Light, sig, format!("{class} {}", key("_light")))
        } else {
            continue;
        };
        out.push(Item { kind, obj: ObjRef::Entity(e.id), rel: o - center, size: DVec3::ZERO, sig, label });
    }
    out
}

fn same_place(a: &Item, b: &Item) -> bool {
    a.kind == b.kind
        && (a.rel - b.rel).abs().max_element() <= POS_TOL
        && (a.size - b.size).abs().max_element() <= POS_TOL
}

/// Compares the area within `radius` of the landmark `landmark` in `here` and `other`.
pub fn compare(here: &Document, other: &Document, landmark: &str, radius: f64) -> EditResult<TransitionCompare> {
    if !(radius.is_finite() && radius > 0.0 && radius <= MAX_RADIUS) {
        return Err(EditError::Invalid(format!("radius must be above 0 and at most {MAX_RADIUS}")));
    }
    let a = MapSummary::of_document(here);
    let b = MapSummary::of_document(other);
    let la = a
        .landmark(landmark)
        .ok_or_else(|| EditError::Invalid(format!("no info_landmark named \"{landmark}\" in this map")))?;
    let lb = b
        .landmark(landmark)
        .ok_or_else(|| EditError::Invalid(format!("no info_landmark named \"{landmark}\" in the other map")))?;
    let mine = items_near(here, la.origin, radius);
    let theirs = items_near(other, lb.origin, radius);
    Ok(diff_items(landmark, la.origin, lb.origin, radius, &mine, &theirs))
}

pub(crate) fn diff_items(
    landmark: &str,
    here_landmark: DVec3,
    other_landmark: DVec3,
    radius: f64,
    mine: &[Item],
    theirs: &[Item],
) -> TransitionCompare {
    let cell = |p: DVec3| (round_key(p.x, 8.0), round_key(p.y, 8.0), round_key(p.z, 8.0));
    let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::new();
    for (i, t) in theirs.iter().enumerate() {
        grid.entry(cell(t.rel)).or_default().push(i);
    }
    let mut used = vec![false; theirs.len()];
    let mut diffs = Vec::new();
    let mut same = 0;
    let mut unmatched_mine: Vec<&Item> = Vec::new();
    for m in mine {
        let c = cell(m.rel);
        let mut best: Option<usize> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let Some(list) = grid.get(&(c.0 + dx, c.1 + dy, c.2 + dz)) else { continue };
                    for &i in list {
                        if used[i] || !same_place(m, &theirs[i]) {
                            continue;
                        }
                        if best.is_none() || theirs[i].sig == m.sig {
                            best = Some(i);
                        }
                    }
                }
            }
        }
        match best {
            Some(i) => {
                used[i] = true;
                if theirs[i].sig == m.sig {
                    same += 1;
                } else {
                    diffs.push(TransitionDiff {
                        kind: m.kind,
                        status: DiffStatus::Changed,
                        here: Some(m.obj),
                        other: Some(theirs[i].obj),
                        rel: m.rel,
                        label: m.label.clone(),
                        other_label: theirs[i].label.clone(),
                    });
                }
            }
            None => {
                unmatched_mine.push(m);
                diffs.push(TransitionDiff {
                    kind: m.kind,
                    status: DiffStatus::OnlyHere,
                    here: Some(m.obj),
                    other: None,
                    rel: m.rel,
                    label: m.label.clone(),
                    other_label: String::new(),
                });
            }
        }
    }
    let unmatched_theirs: Vec<&Item> = theirs.iter().zip(&used).filter(|(_, u)| !**u).map(|(t, _)| t).collect();
    for t in &unmatched_theirs {
        diffs.push(TransitionDiff {
            kind: t.kind,
            status: DiffStatus::OnlyOther,
            here: None,
            other: Some(t.obj),
            rel: t.rel,
            label: t.label.clone(),
            other_label: String::new(),
        });
    }
    // The same objects shifted by one common amount point at a landmark that is off.
    let mut by_sig: HashMap<&str, Vec<&Item>> = HashMap::new();
    for t in &unmatched_theirs {
        by_sig.entry(t.sig.as_str()).or_default().push(t);
    }
    let mut votes: HashMap<(i64, i64, i64), usize> = HashMap::new();
    for m in &unmatched_mine {
        if m.kind == ItemKind::Displacement {
            continue;
        }
        let Some(list) = by_sig.get(m.sig.as_str()) else { continue };
        let mut keys: HashSet<(i64, i64, i64)> = HashSet::new();
        for t in list {
            if t.kind == m.kind && (t.size - m.size).abs().max_element() <= POS_TOL {
                let d = t.rel - m.rel;
                keys.insert((round_key(d.x, 1.0), round_key(d.y, 1.0), round_key(d.z, 1.0)));
            }
        }
        for k in keys {
            *votes.entry(k).or_default() += 1;
        }
    }
    let offset_hint = votes
        .into_iter()
        .filter(|(_, n)| *n >= 3 && *n * 2 >= unmatched_mine.len())
        .max_by_key(|(k, n)| (*n, std::cmp::Reverse(*k)))
        .map(|((x, y, z), _)| DVec3::new(x as f64, y as f64, z as f64));
    diffs.sort_by(|a, b| {
        a.kind
            .cmp(&b.kind)
            .then_with(|| a.rel.length().partial_cmp(&b.rel.length()).unwrap_or(std::cmp::Ordering::Equal))
    });
    TransitionCompare {
        landmark: landmark.to_owned(),
        here_landmark,
        other_landmark,
        radius,
        here_items: mine.len(),
        other_items: theirs.len(),
        same,
        diffs,
        offset_hint,
    }
}

/// Opens the map a changelevel names, from the folder of `current` (read only: the result is never saved).
pub fn open_paired(current: &Path, map: &str) -> EditResult<(PathBuf, Document)> {
    let dir = current.parent().unwrap_or(Path::new("."));
    let path = find_map_file(dir, map)
        .ok_or_else(|| EditError::Invalid(format!("no {}.vmf next to {}", map_key(map), current.display())))?;
    if path.canonicalize().ok() == current.canonicalize().ok() {
        return Err(EditError::Invalid("the changelevel leads to this same map".to_owned()));
    }
    let doc = Document::open(&path)?;
    Ok((path, doc))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CopyReport {
    pub removed: usize,
    pub added: usize,
}

impl Document {
    /// Makes the chosen differences of `cmp` match the other map, in this map only and in one undo step
    /// ("Copy from other map"): objects only here are deleted, objects only in the other map are copied here
    /// (moved by the landmark offset), changed objects are replaced by the other map's.
    pub fn copy_from_other(
        &mut self,
        other: &Document,
        cmp: &TransitionCompare,
        chosen: &[usize],
    ) -> EditResult<CopyReport> {
        let mut remove: Vec<ObjRef> = Vec::new();
        let mut add: Vec<ObjRef> = Vec::new();
        for &i in chosen {
            let d = cmp.diffs.get(i).ok_or_else(|| EditError::Invalid(format!("no difference {i}")))?;
            if matches!(d.status, DiffStatus::OnlyHere | DiffStatus::Changed)
                && let Some(h) = d.here
            {
                let exists = match h {
                    ObjRef::Solid(id) => self.scene().solid(id).is_some(),
                    ObjRef::Entity(id) => self.scene().entity(id).is_some(),
                };
                if !exists {
                    return Err(EditError::NotFound(h));
                }
                remove.push(h);
            }
            if matches!(d.status, DiffStatus::OnlyOther | DiffStatus::Changed)
                && let Some(o) = d.other
            {
                add.push(o);
            }
        }
        remove.sort();
        remove.dedup();
        add.sort();
        add.dedup();
        if remove.is_empty() && add.is_empty() {
            return Ok(CopyReport::default());
        }
        let text = (!add.is_empty()).then(|| other.copy(&add));
        let offset = cmp.offset();
        self.tx(COPY_FROM_OTHER_LABEL, |doc| {
            let mut r = CopyReport::default();
            if !remove.is_empty() {
                r.removed = doc.delete(&remove)?;
            }
            if let Some(t) = &text {
                r.added = doc.paste(t, offset)?.len();
            }
            Ok(r)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::box_sides;

    fn kv(k: &str, v: &str) -> (String, String) {
        (k.to_owned(), v.to_owned())
    }

    fn map(lm: DVec3, shift: DVec3, extra: bool) -> Document {
        let mut d = Document::new_empty();
        let at = lm + shift;
        d.create_point_entity("info_landmark", lm, &[kv("targetname", "seam")]).expect("lm");
        d.create_solid(
            box_sides(at + DVec3::new(-64.0, -64.0, -16.0), at + DVec3::new(64.0, 64.0, 0.0), "DEV/FLOOR"),
            Owner::World,
        )
        .expect("floor");
        d.create_solid(
            box_sides(at + DVec3::new(100.0, -64.0, 0.0), at + DVec3::new(116.0, 64.0, 128.0), "DEV/WALL"),
            Owner::World,
        )
        .expect("wall");
        d.create_point_entity("prop_static", at + DVec3::new(32.0, 0.0, 0.0), &[kv("model", "models/a.mdl")])
            .expect("prop");
        d.create_point_entity("light", at + DVec3::new(0.0, 0.0, 96.0), &[kv("_light", "255 255 255 200")])
            .expect("light");
        if extra {
            d.create_point_entity("prop_static", lm + DVec3::new(-200.0, 0.0, 0.0), &[kv("model", "models/b.mdl")])
                .expect("extra");
        }
        d
    }

    #[test]
    fn map_keys() {
        assert_eq!(map_key("maps\\Next_Map.bsp"), "next_map");
        assert_eq!(map_key(" a.vmf "), "a");
    }

    #[test]
    fn compare_matches_in_landmark_space_and_copies() {
        let mut here = map(DVec3::ZERO, DVec3::ZERO, false);
        let other = map(DVec3::new(5000.0, -300.0, 64.0), DVec3::ZERO, true);
        let cmp = compare(&here, &other, "SEAM", 512.0).expect("compare");
        assert_eq!(cmp.same, 4, "{cmp:?}");
        assert_eq!(cmp.diffs.len(), 1);
        assert_eq!(cmp.diffs[0].status, DiffStatus::OnlyOther);
        assert_eq!(cmp.diffs[0].kind, ItemKind::Prop);
        let before = here.scene().entities.len();
        let r = here.copy_from_other(&other, &cmp, &[0]).expect("copy");
        assert_eq!(r, CopyReport { removed: 0, added: 1 });
        assert_eq!(here.scene().entities.len(), before + 1);
        let again = compare(&here, &other, "seam", 512.0).expect("again");
        assert!(again.diffs.is_empty(), "{again:?}");
        assert!(here.undo());
        assert_eq!(here.scene().entities.len(), before);
    }

    #[test]
    fn changed_prop_is_replaced_and_offset_is_guessed() {
        let mut here = map(DVec3::ZERO, DVec3::ZERO, false);
        let mut other = map(DVec3::new(1000.0, 0.0, 0.0), DVec3::ZERO, false);
        let id = other
            .scene()
            .entities
            .values()
            .find(|n| n.entity.classname == "prop_static")
            .map(|n| n.entity.id)
            .expect("prop");
        other.set_entity_key(&[id], "model", "models/c.mdl").expect("set");
        let cmp = compare(&here, &other, "seam", 512.0).expect("cmp");
        assert_eq!(cmp.count(DiffStatus::Changed), 1, "{cmp:?}");
        let i = cmp.diffs.iter().position(|d| d.status == DiffStatus::Changed).expect("changed");
        let r = here.copy_from_other(&other, &cmp, &[i]).expect("copy");
        assert_eq!(r, CopyReport { removed: 1, added: 1 });
        assert!(here.scene().entities.values().any(|n| n.entity.get("model") == Some("models/c.mdl")));
        let shifted = map(DVec3::ZERO, DVec3::new(16.0, 0.0, 0.0), false);
        let base = map(DVec3::ZERO, DVec3::ZERO, false);
        let cmp = compare(&base, &shifted, "seam", 512.0).expect("cmp");
        assert_eq!(cmp.offset_hint, Some(DVec3::new(16.0, 0.0, 0.0)), "{cmp:?}");
        assert!(compare(&base, &shifted, "nope", 512.0).is_err());
        assert!(compare(&base, &shifted, "seam", 0.0).is_err());
    }

    #[test]
    fn pair_issue_codes() {
        let summary = |cl: &[(&str, &str)], lms: &[(&str, DVec3)]| MapSummary {
            landmarks: lms
                .iter()
                .enumerate()
                .map(|(i, (n, a))| Landmark { id: i as Id + 100, name: (*n).to_owned(), origin: DVec3::ZERO, angles: *a })
                .collect(),
            changelevels: cl
                .iter()
                .enumerate()
                .map(|(i, (m, l))| Changelevel { id: i as Id + 1, map: (*m).to_owned(), landmark: (*l).to_owned() })
                .collect(),
        };
        let here = summary(
            &[("gone", "a"), ("next", "b"), ("next", "c"), ("back", "d"), ("tilt", "e")],
            &[("a", DVec3::ZERO), ("b", DVec3::ZERO), ("c", DVec3::ZERO), ("d", DVec3::ZERO), ("e", DVec3::ZERO)],
        );
        let next = Arc::new(summary(&[], &[("c", DVec3::ZERO)]));
        let back = Arc::new(summary(&[("THIS", "d")], &[("d", DVec3::ZERO)]));
        let tilt = Arc::new(summary(&[("this.bsp", "e")], &[("e", DVec3::new(0.0, 90.0, 0.0))]));
        let lookup = |m: &str| match map_key(m).as_str() {
            "next" => Paired::Found(Arc::clone(&next)),
            "back" => Paired::Found(Arc::clone(&back)),
            "tilt" => Paired::Found(Arc::clone(&tilt)),
            _ => Paired::Missing,
        };
        let issues = pair_issues(Some("this"), &here, &lookup);
        let codes: Vec<(&str, Id)> = issues.iter().map(|i| (i.code, i.changelevel)).collect();
        assert_eq!(
            codes,
            vec![
                ("changelevel_target_missing", 1),
                ("changelevel_target_no_landmark", 2),
                ("changelevel_no_reverse", 3),
                ("changelevel_landmark_angles", 5),
            ]
        );
        assert!(pair_issues(Some("this"), &here, &|_| Paired::Unknown).is_empty());
    }

    #[test]
    fn folder_lookup_reads_confirmed_pairs_only() {
        let dir = std::env::temp_dir().join(format!("hp_trans_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let mut a = map(DVec3::ZERO, DVec3::ZERO, false);
        let cl = a
            .create_point_entity("trigger_changelevel", DVec3::ZERO, &[kv("map", "Bmap"), kv("landmark", "seam")])
            .expect("cl");
        let pa = dir.join("amap.vmf");
        a.save(&pa).expect("save a");
        let yes = |_: &str, _: &str| true;
        let issues = pair_issues_in_folder(&a, &yes);
        assert_eq!(issues.iter().map(|i| i.code).collect::<Vec<_>>(), vec!["changelevel_target_missing"]);
        let mut b = map(DVec3::ZERO, DVec3::ZERO, false);
        b.save(&dir.join("bmap.vmf")).expect("save b");
        let issues = pair_issues_in_folder(&a, &yes);
        assert_eq!(
            issues.iter().map(|i| (i.code, i.changelevel)).collect::<Vec<_>>(),
            vec![("changelevel_no_reverse", cl)]
        );
        assert!(pair_issues_in_folder(&a, &|_, _| false).is_empty());
        let (_, other) = open_paired(&pa, "bmap").expect("open");
        assert_eq!(compare(&a, &other, "seam", 256.0).expect("cmp").diffs.len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
