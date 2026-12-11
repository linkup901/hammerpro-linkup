//! CSEET: staged edits ("proposals"). An automatic fix or an AI edit can be run without changing the map: its
//! changes are recorded object by object (before and after), the map is put back, and a reviewer approves them
//! later (all or some), each approval being one undo step.
//!
//! [`Document::begin_stage`] opens a staging step; the fix then runs as it normally would (its own undo steps nest
//! into it); [`Document::finish_stage`] records what changed and undoes it. [`Document::apply_staged`] writes the
//! chosen changes back, refusing the ones whose object was changed since (unless forced), and can put the changed
//! objects in a visgroup. Nothing here depends on a game or a mod.

use std::collections::{BTreeMap, HashSet};

use glam::DVec3;
use hp_geom::Aabb;
use hp_vmf::{Entity, Group, Solid, VisGroup};

use crate::scene::Owner;
use crate::selection::ObjRef;
use crate::{Document, EditError, EditResult, Id};

/// Label of the staging step (never committed).
pub const STAGE_LABEL: &str = "Stage for review";

/// Half size of the cross drawn for a point entity.
const CROSS: f64 = 12.0;

/// One changed object: its state before and after the staged edit (`None`: it does not exist).
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Solid { id: Id, before: Option<(Solid, Owner)>, after: Option<(Solid, Owner)> },
    Entity { id: Id, before: Option<Entity>, after: Option<Entity> },
    Group { id: Id, before: Option<Group>, after: Option<Group> },
    /// The worldspawn keys (its solids are separate items).
    World { before: Entity, after: Entity },
}

/// What a staged item does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ItemChange {
    Added,
    Removed,
    Changed,
}

impl ItemChange {
    pub fn id(self) -> &'static str {
        match self {
            ItemChange::Added => "added",
            ItemChange::Removed => "removed",
            ItemChange::Changed => "changed",
        }
    }
}

impl Item {
    pub fn change(&self) -> ItemChange {
        let (b, a) = match self {
            Item::Solid { before, after, .. } => (before.is_some(), after.is_some()),
            Item::Entity { before, after, .. } => (before.is_some(), after.is_some()),
            Item::Group { before, after, .. } => (before.is_some(), after.is_some()),
            Item::World { .. } => (true, true),
        };
        match (b, a) {
            (false, _) => ItemChange::Added,
            (true, false) => ItemChange::Removed,
            _ => ItemChange::Changed,
        }
    }

    /// "solid", "entity", "group" or "world".
    pub fn kind(&self) -> &'static str {
        match self {
            Item::Solid { .. } => "solid",
            Item::Entity { .. } => "entity",
            Item::Group { .. } => "group",
            Item::World { .. } => "world",
        }
    }

    pub fn id(&self) -> Id {
        match self {
            Item::Solid { id, .. } | Item::Entity { id, .. } | Item::Group { id, .. } => *id,
            Item::World { before, .. } => before.id,
        }
    }

    /// The map object, for selecting it (solids and entities).
    pub fn object(&self) -> Option<ObjRef> {
        match self {
            Item::Solid { id, .. } => Some(ObjRef::Solid(*id)),
            Item::Entity { id, .. } => Some(ObjRef::Entity(*id)),
            _ => None,
        }
    }

    /// A short description: class of an entity, owner of a solid.
    pub fn label(&self) -> String {
        match self {
            Item::Solid { id, before, after } => {
                let owner = after.as_ref().or(before.as_ref()).map(|(_, o)| *o).unwrap_or_default();
                match owner {
                    Owner::World => format!("solid {id}"),
                    Owner::Entity(e) => format!("solid {id} of entity {e}"),
                }
            }
            Item::Entity { id, before, after } => {
                let class = after.as_ref().or(before.as_ref()).map_or("", |e| e.classname.as_str());
                let name = after.as_ref().or(before.as_ref()).and_then(|e| e.get("targetname")).unwrap_or("");
                if name.is_empty() { format!("{class} {id}") } else { format!("{class} {id} \"{name}\"") }
            }
            Item::Group { id, .. } => format!("group {id}"),
            Item::World { .. } => "worldspawn".to_owned(),
        }
    }

    /// Wireframe of the object before (index 0) and after (index 1) the edit.
    pub fn ghost(&self) -> [Vec<[DVec3; 2]>; 2] {
        let solid_lines = |s: &Solid| {
            let geom = hp_geom::build_solid(&s.sides);
            let mut out = Vec::new();
            for f in &geom.faces {
                let n = f.vertices.len();
                for i in 0..n {
                    out.push([f.vertices[i], f.vertices[(i + 1) % n]]);
                }
            }
            out
        };
        let cross = |e: &Entity| {
            e.origin().map_or_else(Vec::new, |o| {
                [DVec3::X, DVec3::Y, DVec3::Z].into_iter().map(|a| [o - a * CROSS, o + a * CROSS]).collect()
            })
        };
        match self {
            Item::Solid { before, after, .. } => [
                before.as_ref().map_or_else(Vec::new, |(s, _)| solid_lines(s)),
                after.as_ref().map_or_else(Vec::new, |(s, _)| solid_lines(s)),
            ],
            Item::Entity { before, after, .. } => {
                [before.as_ref().map_or_else(Vec::new, cross), after.as_ref().map_or_else(Vec::new, cross)]
            }
            _ => [Vec::new(), Vec::new()],
        }
    }

    /// What changed, in words (keys of an entity, geometry or materials of a solid).
    pub fn details(&self) -> Vec<String> {
        match self {
            Item::Entity { before: Some(b), after: Some(a), .. } | Item::World { before: b, after: a } => {
                let mut out = Vec::new();
                if !b.classname.eq_ignore_ascii_case(&a.classname) {
                    out.push(format!("class: {} -> {}", b.classname, a.classname));
                }
                for (k, v) in &a.props {
                    match b.get(k) {
                        Some(w) if w == v => {}
                        Some(w) => out.push(format!("{k}: {w} -> {v}")),
                        None => out.push(format!("{k}: (none) -> {v}")),
                    }
                }
                for (k, w) in &b.props {
                    if a.get(k).is_none() {
                        out.push(format!("{k}: {w} -> (removed)"));
                    }
                }
                if b.connections != a.connections {
                    out.push(format!("outputs: {} -> {}", b.connections.len(), a.connections.len()));
                }
                if b.editor.visgroup_ids != a.editor.visgroup_ids {
                    out.push("visgroups".to_owned());
                }
                out
            }
            Item::Solid { before: Some((b, bo)), after: Some((a, ao)), .. } => {
                let mut out = Vec::new();
                let planes = b.sides.len() != a.sides.len() || b.sides.iter().zip(&a.sides).any(|(x, y)| x.plane != y.plane);
                if planes {
                    out.push("geometry".to_owned());
                }
                let mats = b.sides.iter().zip(&a.sides).filter(|(x, y)| !x.material.eq_ignore_ascii_case(&y.material)).count();
                if mats > 0 {
                    out.push(format!("materials of {mats} faces"));
                }
                let align = b
                    .sides
                    .iter()
                    .zip(&a.sides)
                    .filter(|(x, y)| x.uaxis != y.uaxis || x.vaxis != y.vaxis || x.lightmap_scale != y.lightmap_scale)
                    .count();
                if align > 0 {
                    out.push(format!("alignment of {align} faces"));
                }
                if b.sides.iter().zip(&a.sides).any(|(x, y)| x.disp != y.disp) {
                    out.push("displacement".to_owned());
                }
                if bo != ao {
                    out.push("owner".to_owned());
                }
                if b.editor.visgroup_ids != a.editor.visgroup_ids {
                    out.push("visgroups".to_owned());
                }
                out
            }
            _ => Vec::new(),
        }
    }
}

/// The changes a staged edit would make.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Staged {
    pub items: Vec<Item>,
    /// Names of the visgroups the edit had (id -> name), to recreate the ones it added.
    pub visgroup_names: BTreeMap<Id, String>,
}

/// Counts of a staged edit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StagedCounts {
    pub added: usize,
    pub removed: usize,
    pub changed: usize,
    pub solids: usize,
    pub entities: usize,
}

impl Staged {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn counts(&self) -> StagedCounts {
        let mut c = StagedCounts::default();
        for i in &self.items {
            match i.change() {
                ItemChange::Added => c.added += 1,
                ItemChange::Removed => c.removed += 1,
                ItemChange::Changed => c.changed += 1,
            }
            match i {
                Item::Solid { .. } => c.solids += 1,
                Item::Entity { .. } => c.entities += 1,
                _ => {}
            }
        }
        c
    }

    /// Everything the edit touches, before and after.
    pub fn bounds(&self) -> Option<Aabb> {
        let mut b: Option<Aabb> = None;
        for i in &self.items {
            let [x, y] = i.ghost();
            for [p, q] in x.iter().chain(&y) {
                let seg = Aabb::new(p.min(*q), p.max(*q));
                b = Some(b.map_or(seg, |a| a.union(&seg)));
            }
        }
        b
    }

    /// The ghost of every item: before (index 0) and after (index 1).
    pub fn ghost(&self, only: Option<&[usize]>) -> [Vec<[DVec3; 2]>; 2] {
        let mut out = [Vec::new(), Vec::new()];
        for (n, i) in self.items.iter().enumerate() {
            if only.is_some_and(|o| !o.contains(&n)) {
                continue;
            }
            let [b, a] = i.ghost();
            out[0].extend(b);
            out[1].extend(a);
        }
        out
    }
}

/// What applying a staged edit did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApplyReport {
    /// Items written.
    pub applied: usize,
    /// Items left out because their object changed since (index, reason).
    pub conflicts: Vec<(usize, String)>,
    /// The visgroup the changed objects went into.
    pub visgroup: Option<Id>,
}

fn flat_visgroups(list: &[VisGroup], out: &mut BTreeMap<Id, String>) {
    for g in list {
        out.insert(g.id, g.name.clone());
        flat_visgroups(&g.children, out);
    }
}

fn entity_without_solids(e: &Entity) -> Entity {
    let mut e = e.clone();
    e.solids.clear();
    e
}

impl Document {
    /// Whether a staging step is open (see [`Document::begin_stage`]).
    pub fn is_staging(&self) -> bool {
        self.history.tx.as_ref().is_some_and(|t| t.label == STAGE_LABEL)
    }

    /// Opens a staging step: edits made until [`Document::finish_stage`] are recorded, then undone.
    pub fn begin_stage(&mut self) -> EditResult<()> {
        if self.in_transaction() {
            return Err(EditError::TransactionOpen);
        }
        self.begin(STAGE_LABEL);
        Ok(())
    }

    /// Records what changed since [`Document::begin_stage`] and puts the map back as it was.
    pub fn finish_stage(&mut self) -> Staged {
        let Some(tx) = self.history.tx.as_ref().filter(|t| t.label == STAGE_LABEL) else { return Staged::default() };
        let snap = &tx.snap;
        let mut solid_ids: Vec<Id> = snap.solids.keys().chain(snap.solid_patches.keys()).copied().collect();
        let mut entity_ids: Vec<Id> = snap.entities.keys().chain(snap.entity_patches.keys()).copied().collect();
        let mut group_ids: Vec<Id> = snap.groups.keys().copied().collect();
        for v in [&mut solid_ids, &mut entity_ids, &mut group_ids] {
            v.sort_unstable();
            v.dedup();
        }
        let world = snap.world.is_some();
        let scene = &self.scene;
        let solid_state = |s: &crate::scene::Scene, id: &Id| s.solids.get(id).map(|n| (n.solid.clone(), n.owner));
        let after_solids: Vec<_> = solid_ids.iter().map(|id| solid_state(scene, id)).collect();
        let after_entities: Vec<_> =
            entity_ids.iter().map(|id| scene.entities.get(id).map(|n| entity_without_solids(&n.entity))).collect();
        let after_groups: Vec<_> = group_ids.iter().map(|id| scene.groups.get(id).map(|n| n.group.clone())).collect();
        let after_world = world.then(|| scene.world.clone());
        let mut visgroup_names = BTreeMap::new();
        flat_visgroups(&scene.visgroups, &mut visgroup_names);
        // Put the map back exactly as it was (the staging step is never committed).
        if let Some(t) = self.history.tx.as_mut() {
            t.depth = 1;
        }
        self.cancel();
        let scene = &self.scene;
        let mut items = Vec::new();
        for (id, after) in solid_ids.iter().zip(after_solids) {
            let before = solid_state(scene, id);
            if before != after {
                items.push(Item::Solid { id: *id, before, after });
            }
        }
        for (id, after) in entity_ids.iter().zip(after_entities) {
            let before = scene.entities.get(id).map(|n| entity_without_solids(&n.entity));
            if before != after {
                items.push(Item::Entity { id: *id, before, after });
            }
        }
        for (id, after) in group_ids.iter().zip(after_groups) {
            let before = scene.groups.get(id).map(|n| n.group.clone());
            if before != after {
                items.push(Item::Group { id: *id, before, after });
            }
        }
        if let Some(after) = after_world
            && after != scene.world
        {
            items.push(Item::World { before: scene.world.clone(), after });
        }
        Staged { items, visgroup_names }
    }

    /// Runs `f` staged: returns its result and the changes it would make; the map is not changed.
    pub fn stage<R>(&mut self, f: impl FnOnce(&mut Document) -> EditResult<R>) -> EditResult<(R, Staged)> {
        self.begin_stage()?;
        match f(self) {
            Ok(r) => Ok((r, self.finish_stage())),
            Err(e) => {
                if let Some(t) = self.history.tx.as_mut() {
            t.depth = 1;
        }
                self.cancel();
                Err(e)
            }
        }
    }

    /// The state of the object of `item` now, without editor-only data (visgroups, colours).
    fn staged_now(&self, item: &Item) -> Item {
        let bare_s = |s: &Solid| Solid { editor: Default::default(), ..s.clone() };
        let bare_e = |e: &Entity| Entity { editor: Default::default(), ..entity_without_solids(e) };
        match item {
            Item::Solid { id, .. } => {
                let now = self.scene.solids.get(id).map(|n| (bare_s(&n.solid), n.owner));
                Item::Solid { id: *id, before: now.clone(), after: now }
            }
            Item::Entity { id, .. } => {
                let now = self.scene.entities.get(id).map(|n| bare_e(&n.entity));
                Item::Entity { id: *id, before: now.clone(), after: now }
            }
            Item::Group { id, .. } => {
                let now = self.scene.groups.get(id).map(|n| n.group.clone());
                Item::Group { id: *id, before: now.clone(), after: now }
            }
            Item::World { .. } => Item::World { before: bare_e(&self.scene.world), after: bare_e(&self.scene.world) },
        }
    }

    /// Whether `item` is already exactly as the staged edit would leave it.
    fn staged_done(&self, item: &Item) -> bool {
        match item {
            Item::Solid { id, after, .. } => {
                self.scene.solids.get(id).map(|n| (n.solid.clone(), n.owner)).as_ref() == after.as_ref()
            }
            Item::Entity { id, after, .. } => {
                self.scene.entities.get(id).map(|n| entity_without_solids(&n.entity)).as_ref() == after.as_ref()
            }
            Item::Group { id, after, .. } => self.scene.groups.get(id).map(|n| &n.group) == after.as_ref(),
            Item::World { after, .. } => self.scene.world == *after,
        }
    }

    /// Whether the object of `item` is as the staged edit found it (`after` false) or would leave it (`after`).
    fn staged_matches(&self, item: &Item, after: bool) -> bool {
        let bare_s = |s: &Option<(Solid, Owner)>| s.as_ref().map(|(s, o)| (Solid { editor: Default::default(), ..s.clone() }, *o));
        let bare_e = |e: &Option<Entity>| e.as_ref().map(|e| Entity { editor: Default::default(), ..e.clone() });
        match (self.staged_now(item), item) {
            (Item::Solid { before: now, .. }, Item::Solid { before, after: a, .. }) => {
                now == bare_s(if after { a } else { before })
            }
            (Item::Entity { before: now, .. }, Item::Entity { before, after: a, .. }) => {
                now == bare_e(if after { a } else { before })
            }
            (Item::Group { before: now, .. }, Item::Group { before, after: a, .. }) => now == *(if after { a } else { before }),
            (Item::World { before: now, .. }, Item::World { before, after: a }) => {
                Some(now) == bare_e(&Some(if after { a.clone() } else { before.clone() }))
            }
            _ => false,
        }
    }

    /// Visgroup ids of `editor` that the map does not have: created by name (or found by name) and remapped.
    fn staged_visgroups(&mut self, ids: &mut [Id], names: &BTreeMap<Id, String>) -> EditResult<()> {
        for id in ids.iter_mut() {
            if self.visgroup(*id).is_some_and(|g| names.get(id).is_none_or(|n| g.name == *n)) {
                continue;
            }
            let Some(name) = names.get(id) else { continue };
            *id = match self.visgroup_by_name(name) {
                Some(found) => found,
                None => self.create_visgroup(name, None, &[])?,
            };
        }
        Ok(())
    }

    /// Writes the chosen items of a staged edit (`only`: their indices; `None`: all) as one undo step called
    /// `label`. Items whose object changed since staging are left out and listed, unless `force`. With
    /// `visgroup`, the solids and entities written also go into that visgroup.
    pub fn apply_staged(
        &mut self,
        staged: &Staged,
        only: Option<&[usize]>,
        label: &str,
        visgroup: Option<&str>,
        force: bool,
    ) -> EditResult<ApplyReport> {
        if self.in_transaction() {
            return Err(EditError::TransactionOpen);
        }
        let chosen: Vec<usize> = match only {
            Some(list) => {
                let mut v: Vec<usize> = list.to_vec();
                v.sort_unstable();
                v.dedup();
                if let Some(bad) = v.iter().find(|i| **i >= staged.items.len()) {
                    return Err(EditError::Invalid(format!("no item {bad} (the proposal has {})", staged.items.len())));
                }
                v
            }
            None => (0..staged.items.len()).collect(),
        };
        let mut report = ApplyReport::default();
        let mut todo: Vec<usize> = Vec::new();
        for i in chosen {
            let item = &staged.items[i];
            if self.staged_done(item) {
                continue;
            }
            if !force && !self.staged_matches(item, false) {
                report.conflicts.push((i, format!("{} was changed since the proposal was made", item.label())));
                continue;
            }
            todo.push(i);
        }
        // Order: world, groups, entities written, solids written, solids removed, entities removed.
        let rank = |item: &Item| match (item, item.change()) {
            (Item::World { .. }, _) => 0,
            (Item::Group { .. }, c) if c != ItemChange::Removed => 1,
            (Item::Entity { .. }, c) if c != ItemChange::Removed => 2,
            (Item::Solid { .. }, c) if c != ItemChange::Removed => 3,
            (Item::Solid { .. }, _) => 4,
            (Item::Entity { .. }, _) => 5,
            (Item::Group { .. }, _) => 6,
        };
        todo.sort_by_key(|i| (rank(&staged.items[*i]), *i));
        if todo.is_empty() {
            return Ok(report);
        }
        let names = &staged.visgroup_names;
        self.tx(label, |doc| {
            let mut touched: Vec<ObjRef> = Vec::new();
            let mut seen: HashSet<ObjRef> = HashSet::new();
            for i in &todo {
                match &staged.items[*i] {
                    Item::World { after, .. } => {
                        let mut w = after.clone();
                        doc.staged_visgroups(&mut w.editor.visgroup_ids, names)?;
                        *doc.world_mut() = w;
                    }
                    Item::Group { id, after, .. } => match after {
                        Some(g) => doc.put_group(g.clone()),
                        None => doc.remove_groups(&[*id]),
                    },
                    Item::Entity { id, after, .. } => match after {
                        Some(e) => {
                            let mut e = e.clone();
                            doc.staged_visgroups(&mut e.editor.visgroup_ids, names)?;
                            if doc.scene.entities.contains_key(id) {
                                doc.update_entities(vec![(*id, e)]);
                            } else {
                                doc.add_entity(e);
                            }
                            if seen.insert(ObjRef::Entity(*id)) {
                                touched.push(ObjRef::Entity(*id));
                            }
                        }
                        None => doc.remove_entities(&[*id]),
                    },
                    Item::Solid { id, after, .. } => match after {
                        Some((s, owner)) => {
                            if let Owner::Entity(e) = owner
                                && !doc.scene.entities.contains_key(e)
                            {
                                report.conflicts.push((*i, format!("solid {id}: its entity {e} is not in the map")));
                                continue;
                            }
                            let mut s = s.clone();
                            doc.staged_visgroups(&mut s.editor.visgroup_ids, names)?;
                            if doc.scene.solids.contains_key(id) {
                                doc.update_solid(*id, s);
                                doc.set_solid_owners(&[*id], *owner);
                            } else {
                                doc.add_solids(vec![(s, *owner)]);
                            }
                            let obj = doc.scene.object_of_solid(*id);
                            if seen.insert(obj) {
                                touched.push(obj);
                            }
                        }
                        None => doc.remove_solids(&[*id]),
                    },
                }
                report.applied += 1;
            }
            if let Some(name) = visgroup.map(str::trim).filter(|n| !n.is_empty()) {
                let objs: Vec<ObjRef> = touched.into_iter().filter(|o| doc.scene.contains(*o)).collect();
                if !objs.is_empty() {
                    report.visgroup = Some(doc.add_to_named_visgroup(name, &objs)?.0);
                }
            }
            doc.prune_selection();
            Ok(())
        })?;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::ObjRef;
    use hp_geom::PrimitiveParams;

    fn boxed(doc: &mut Document, at: DVec3) -> Id {
        let bounds = Aabb::new(at, at + DVec3::splat(64.0));
        doc.create_primitive(&PrimitiveParams { bounds, ..Default::default() }, Owner::World).unwrap()[0]
    }

    #[test]
    fn staging_records_changes_and_leaves_the_map_alone() {
        let mut doc = Document::new_empty();
        let a = boxed(&mut doc, DVec3::ZERO);
        let b = boxed(&mut doc, DVec3::splat(128.0));
        let steps = doc.history_len();
        let text = doc.to_vmf_string();
        let ((), staged) = doc
            .stage(|d| {
                d.delete(&[ObjRef::Solid(b)])?;
                d.translate(&[ObjRef::Solid(a)], DVec3::new(16.0, 0.0, 0.0))?;
                Ok(())
            })
            .unwrap();
        assert_eq!(doc.to_vmf_string(), text, "the map is as it was");
        assert_eq!(doc.history_len(), steps, "no undo step");
        let c = staged.counts();
        assert_eq!((c.changed, c.removed, c.added, c.solids), (1, 1, 0, 2), "{staged:#?}");
        assert!(staged.bounds().is_some());
        let [before, after] = staged.ghost(None);
        assert!(!before.is_empty() && !after.is_empty());

        // Partial approval: only the move.
        let moved = staged.items.iter().position(|i| i.change() == ItemChange::Changed).unwrap();
        let r = doc.apply_staged(&staged, Some(&[moved]), "Approve", Some("Review: test"), false).unwrap();
        assert_eq!(r.applied, 1);
        assert!(r.conflicts.is_empty());
        assert!(r.visgroup.is_some());
        assert_eq!(doc.history_len().0, steps.0 + 1, "one undo step");
        assert!(doc.scene().solid(b).is_some(), "the removal was not approved");
        assert_eq!(doc.scene().solid_bounds(a).unwrap().min.x, 16.0);
        // The rest later; the move is already done.
        let r = doc.apply_staged(&staged, None, "Approve", None, false).unwrap();
        assert_eq!(r.applied, 1);
        assert!(doc.scene().solid(b).is_none());
        assert!(doc.undo() && doc.undo());
        assert_eq!(doc.scene().solid_bounds(a).unwrap().min.x, 0.0);
        assert!(doc.scene().solid(b).is_some());
    }

    #[test]
    fn objects_changed_since_are_conflicts_unless_forced() {
        let mut doc = Document::new_empty();
        let a = boxed(&mut doc, DVec3::ZERO);
        let ((), staged) =
            doc.stage(|d| d.translate(&[ObjRef::Solid(a)], DVec3::new(0.0, 32.0, 0.0))).unwrap();
        doc.translate(&[ObjRef::Solid(a)], DVec3::new(0.0, 0.0, 8.0)).unwrap();
        let r = doc.apply_staged(&staged, None, "Approve", None, false).unwrap();
        assert_eq!(r.applied, 0);
        assert_eq!(r.conflicts.len(), 1);
        let r = doc.apply_staged(&staged, None, "Approve", None, true).unwrap();
        assert_eq!(r.applied, 1);
        assert_eq!(doc.scene().solid_bounds(a).unwrap().min.y, 32.0);
        assert!(doc.apply_staged(&staged, Some(&[5]), "Approve", None, false).is_err());
    }

    #[test]
    fn added_entities_and_their_visgroups_come_back() {
        let mut doc = Document::new_empty();
        let ((), staged) = doc
            .stage(|d| {
                let id = d.create_point_entity("info_target", DVec3::new(1.0, 2.0, 3.0), &[])?;
                d.add_to_named_visgroup("Fixed checks", &[ObjRef::Entity(id)])?;
                Ok(())
            })
            .unwrap();
        assert_eq!(doc.scene().entities().len(), 0);
        assert!(doc.visgroup_by_name("Fixed checks").is_none());
        assert_eq!(staged.counts().added, 1);
        let r = doc.apply_staged(&staged, None, "Approve", None, false).unwrap();
        assert_eq!(r.applied, 1);
        let vg = doc.visgroup_by_name("Fixed checks").expect("recreated");
        let e = doc.scene().entities().values().next().unwrap();
        assert_eq!(e.entity.editor.visgroup_ids, vec![vg]);
        assert!(staged.items[0].label().starts_with("info_target"));
    }
}
