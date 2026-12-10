//! CSEET: fixes for the Map Audit Tool integrity and terrain checks (`limits::integrity`): "Repair ids",
//! displacement start positions, unused planes, parent loops, and random texture variation on tiling terrain.

use std::collections::{HashMap, HashSet};

use glam::{DQuat, DVec3};
use hp_vmf::Solid;

use crate::document::Document;
use crate::problems::Problem;
use crate::selection::{FaceRef, ObjRef};
use crate::{EditResult, Id};

/// Undo label of [`Document::repair_ids`].
pub const REPAIR_IDS_LABEL: &str = "Repair ids";
/// Undo label of [`Document::vary_texture_alignment`].
pub const VARY_TEXTURE_LABEL: &str = "Vary terrain texture";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RepairIdsReport {
    /// Faces that got a new id.
    pub sides: usize,
    /// Entities and groups that got a new id.
    pub objects: usize,
    /// Face references (overlay and cubemap `sides` lists) moved to a renumbered face.
    pub references: usize,
}

impl RepairIdsReport {
    pub fn is_empty(&self) -> bool {
        self.sides == 0 && self.objects == 0
    }
}

fn has_side_list(class: &str) -> bool {
    let c = class.trim();
    c.eq_ignore_ascii_case("info_overlay")
        || c.eq_ignore_ascii_case("info_overlay_transition")
        || c.eq_ignore_ascii_case("env_cubemap")
}

fn parse_vec(v: &str) -> Option<DVec3> {
    let n: Vec<f64> = v.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    (n.len() == 3 && n.iter().all(|x| x.is_finite())).then(|| DVec3::new(n[0], n[1], n[2]))
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// A seed from the clock, for fixes that should differ each time they are used.
pub fn clock_seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64)
}

impl Document {
    /// Gives a new id to every face, entity and group whose id is already used, keeping the first one in
    /// file order. Overlay and cubemap face lists that named a duplicated face id follow the face nearest
    /// to the entity (its `BasisOrigin` or `origin`). One undo step ("Repair ids").
    pub fn repair_ids(&mut self) -> EditResult<RepairIdsReport> {
        // Faces in file order: the first keeps its id.
        let mut first: HashMap<Id, Option<DVec3>> = HashMap::new();
        let mut moved: HashMap<Id, Vec<(Id, Option<DVec3>)>> = HashMap::new();
        let mut updates: Vec<(Id, Solid)> = Vec::new();
        let mut used: HashSet<Id> = HashSet::new();
        for n in self.scene.solids.values() {
            for s in &n.solid.sides {
                used.insert(s.id);
            }
        }
        let mut next = self.next_side_id.max(used.iter().copied().max().unwrap_or(0).saturating_add(1));
        let mut report = RepairIdsReport::default();
        for n in self.scene.solids.values() {
            let mut solid: Option<Solid> = None;
            for (i, s) in n.solid.sides.iter().enumerate() {
                let center = n.geom.face_for_side(i).map(hp_geom::FaceGeom::center);
                if let std::collections::hash_map::Entry::Vacant(e) = first.entry(s.id) {
                    e.insert(center);
                    continue;
                }
                while used.contains(&next) {
                    next = next.saturating_add(1);
                }
                let new = next;
                used.insert(new);
                next = next.saturating_add(1);
                moved.entry(s.id).or_default().push((new, center));
                if let Some(side) = solid.get_or_insert_with(|| n.solid.clone()).sides.get_mut(i) {
                    side.id = new;
                }
                report.sides += 1;
            }
            if let Some(s) = solid {
                updates.push((n.solid.id, s));
            }
        }
        let mut entity_changes: Vec<(Id, Vec<(String, String)>)> = Vec::new();
        if !moved.is_empty() {
            for n in self.scene.entities.values() {
                let e = &n.entity;
                if !has_side_list(&e.classname) {
                    continue;
                }
                let at = e.get("BasisOrigin").and_then(parse_vec).or_else(|| e.origin());
                let mut keys = Vec::new();
                for (k, v) in &e.props {
                    if !(k.eq_ignore_ascii_case("sides") || k.eq_ignore_ascii_case("sides2")) {
                        continue;
                    }
                    let mut changed = false;
                    let toks: Vec<String> = v
                        .split_ascii_whitespace()
                        .map(|t| {
                            let Ok(id) = t.parse::<Id>() else { return t.to_owned() };
                            let Some(others) = moved.get(&id) else { return t.to_owned() };
                            let Some(at) = at else { return t.to_owned() };
                            let dist = |c: &Option<DVec3>| c.map_or(f64::INFINITY, |c| c.distance_squared(at));
                            let mut best = dist(first.get(&id).unwrap_or(&None));
                            let mut pick = id;
                            for (new, c) in others {
                                let d = dist(c);
                                if d < best {
                                    best = d;
                                    pick = *new;
                                }
                            }
                            if pick == id {
                                t.to_owned()
                            } else {
                                changed = true;
                                report.references += 1;
                                pick.to_string()
                            }
                        })
                        .collect();
                    if changed {
                        keys.push((k.clone(), toks.join(" ")));
                    }
                }
                if !keys.is_empty() {
                    entity_changes.push((e.id, keys));
                }
            }
        }
        self.tx(REPAIR_IDS_LABEL, |doc| {
            doc.next_side_id = doc.next_side_id.max(next);
            if !updates.is_empty() {
                doc.update_solids(updates);
            }
            for (id, keys) in entity_changes {
                doc.update_entity(id, |e| {
                    for (k, v) in keys {
                        e.set(&k, v);
                    }
                });
            }
            report.objects = doc.renumber_shared_object_ids();
            Ok(report)
        })
    }

    /// Moves the `startposition` of the given displacements to the nearest corner of their face.
    pub fn snap_disp_starts(&mut self, faces: &[FaceRef]) -> EditResult<usize> {
        let mut by_solid: HashMap<Id, Solid> = HashMap::new();
        let mut count = 0;
        for f in faces {
            let Some(n) = self.scene.solids.get(&f.solid) else { continue };
            let Some(face) = n.geom.face_for_side(f.side).filter(|g| g.vertices.len() == 4) else { continue };
            let Some(d) = n.solid.sides.get(f.side).and_then(|s| s.disp.as_ref()) else { continue };
            let Some(corner) =
                face.vertices.iter().copied().min_by(|a, b| {
                    a.distance_squared(d.start_position).total_cmp(&b.distance_squared(d.start_position))
                })
            else {
                continue;
            };
            if corner.distance(d.start_position) <= 1e-9 {
                continue;
            }
            let s = by_solid.entry(f.solid).or_insert_with(|| n.solid.clone());
            if let Some(d) = s.sides.get_mut(f.side).and_then(|s| s.disp.as_mut()) {
                d.start_position = corner;
                count += 1;
            }
        }
        if count == 0 {
            return Ok(0);
        }
        self.tx("Fix problems", |doc| {
            doc.update_solids(by_solid.into_iter().collect());
            Ok(count)
        })
    }

    /// Removes faces whose plane builds no polygon, when the solid keeps at least 4 faces and stays valid.
    pub fn remove_unused_planes(&mut self, faces: &[FaceRef]) -> EditResult<usize> {
        let mut by_solid: HashMap<Id, Vec<usize>> = HashMap::new();
        for f in faces {
            by_solid.entry(f.solid).or_default().push(f.side);
        }
        let mut updates = Vec::new();
        let mut count = 0;
        for (id, mut sides) in by_solid {
            let Some(n) = self.scene.solids.get(&id) else { continue };
            if !n.geom.valid {
                continue;
            }
            sides.retain(|&i| i < n.solid.sides.len() && n.geom.face_for_side(i).is_none());
            sides.sort_unstable();
            sides.dedup();
            if sides.is_empty() || n.solid.sides.len() - sides.len() < 4 {
                continue;
            }
            let mut s = n.solid.clone();
            for &i in sides.iter().rev() {
                s.sides.remove(i);
            }
            if !hp_geom::build_solid(&s.sides).valid {
                continue;
            }
            count += sides.len();
            updates.push((id, s));
        }
        if updates.is_empty() {
            return Ok(0);
        }
        self.tx("Fix problems", |doc| {
            doc.update_solids(updates);
            doc.deselect_missing();
            Ok(count)
        })
    }

    /// Breaks a parent loop by clearing the `parentname` of its first entity.
    pub(crate) fn break_parent_cycle(&mut self, problem: &Problem) -> EditResult<bool> {
        let Some(id) = problem.objects.iter().find_map(|o| match *o {
            ObjRef::Entity(id)
                if self.scene.entities.get(&id).is_some_and(|n| n.entity.get("parentname").is_some()) =>
            {
                Some(id)
            }
            _ => None,
        }) else {
            return Ok(false);
        };
        self.tx("Fix problems", |doc| {
            doc.update_entity(id, |e| e.set("parentname", ""));
            Ok(true)
        })
    }

    /// Rotates and offsets the texture of the given faces at random, to break up visible tiling. Faces with
    /// the same material and texture alignment move together (one rotation about their common centre, one
    /// offset), so the seams they share stay continuous. One undo step ("Vary terrain texture").
    pub fn vary_texture_alignment(&mut self, faces: &[FaceRef], seed: u64) -> EditResult<usize> {
        let mut groups: Vec<(String, Vec<FaceRef>)> = Vec::new();
        for f in faces {
            let Some(s) = self.face_side(*f) else { continue };
            let key = crate::limits::integrity::tiling_key(&s.material, &s.uaxis, &s.vaxis);
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, v)) => {
                    if !v.contains(f) {
                        v.push(*f);
                    }
                }
                None => groups.push((key, vec![*f])),
            }
        }
        let mut rng = Rng(seed ^ 0x5EED_CAFE_F00D);
        let mut by_solid: HashMap<Id, Solid> = HashMap::new();
        let mut count = 0;
        for (_, list) in groups {
            let Some(side) = self.face_side(list[0]).cloned() else { continue };
            let axis = side.uaxis.axis.cross(side.vaxis.axis).normalize_or_zero();
            if axis == DVec3::ZERO || side.uaxis.scale == 0.0 || side.vaxis.scale == 0.0 {
                continue;
            }
            let centers: Vec<DVec3> = list
                .iter()
                .filter_map(|f| self.scene.solids.get(&f.solid).and_then(|n| n.geom.face_for_side(f.side)))
                .map(hp_geom::FaceGeom::center)
                .collect();
            if centers.is_empty() {
                continue;
            }
            let pivot = centers.iter().copied().sum::<DVec3>() / centers.len() as f64;
            let sign = if rng.unit() < 0.5 { -1.0 } else { 1.0 };
            let degrees = sign * (15.0 + rng.unit() * 60.0);
            let rot = DQuat::from_axis_angle(axis, degrees.to_radians());
            let (off_u, off_v) = (rng.unit() * 512.0, rng.unit() * 512.0);
            let (u, v) = (rot * side.uaxis.axis, rot * side.vaxis.axis);
            let shift_u = side.uaxis.shift + (pivot.dot(side.uaxis.axis) - pivot.dot(u)) / side.uaxis.scale + off_u;
            let shift_v = side.vaxis.shift + (pivot.dot(side.vaxis.axis) - pivot.dot(v)) / side.vaxis.scale + off_v;
            let wrap = |x: f64| x.rem_euclid(1024.0);
            for f in &list {
                let Some(n) = self.scene.solids.get(&f.solid) else { continue };
                let s = by_solid.entry(f.solid).or_insert_with(|| n.solid.clone());
                let Some(side) = s.sides.get_mut(f.side) else { continue };
                side.uaxis.axis = u;
                side.vaxis.axis = v;
                side.uaxis.shift = wrap(shift_u);
                side.vaxis.shift = wrap(shift_v);
                side.rotation = (side.rotation + degrees).rem_euclid(360.0);
                count += 1;
            }
        }
        if count == 0 {
            return Ok(0);
        }
        self.tx(VARY_TEXTURE_LABEL, |doc| {
            doc.update_solids(by_solid.into_iter().collect());
            Ok(count)
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::float_cmp)]

    use super::*;
    use crate::Owner;
    use crate::tests::{box_sides, check_undo_redo, cube};
    use glam::DVec3;

    fn uv(side: &hp_vmf::Side, p: DVec3) -> (f64, f64) {
        (
            p.dot(side.uaxis.axis) / side.uaxis.scale + side.uaxis.shift,
            p.dot(side.vaxis.axis) / side.vaxis.scale + side.vaxis.shift,
        )
    }

    #[test]
    fn repair_ids_renumbers_and_moves_references() {
        let mut doc = Document::new_empty();
        let a = doc.create_solid(cube(DVec3::ZERO, 64.0), Owner::World).unwrap();
        let b = doc.create_solid(cube(DVec3::new(512.0, 0.0, 0.0), 64.0), Owner::World).unwrap();
        let a_ids: Vec<Id> = doc.scene().solid(a).unwrap().solid.sides.iter().map(|s| s.id).collect();
        let mut sb = doc.scene().solid(b).unwrap().solid.clone();
        for (s, id) in sb.sides.iter_mut().zip(&a_ids) {
            s.id = *id;
        }
        doc.update_solid(b, sb);
        // An overlay on the top face of b, and a cubemap near a, both naming the shared top face id.
        let top = a_ids[0];
        let kv = |k: &str, v: String| (k.to_owned(), v);
        let ov = doc
            .create_point_entity(
                "info_overlay",
                DVec3::new(544.0, 32.0, 64.0),
                &[kv("BasisOrigin", "544 32 64".to_owned()), kv("sides", top.to_string())],
            )
            .unwrap();
        let cm = doc
            .create_point_entity(
                "env_cubemap",
                DVec3::new(32.0, 32.0, 96.0),
                &[kv("sides", format!("{top} {}", a_ids[1]))],
            )
            .unwrap();
        doc.clear_history();
        let p = doc.check_problems(None);
        assert!(p.iter().any(|p| p.code == "duplicate_side_id"));

        let report = check_undo_redo(&mut doc, |d| d.repair_ids().unwrap());
        assert_eq!(report.sides, 6);
        assert_eq!(report.references, 1);
        assert_eq!(doc.undo_label(), Some(REPAIR_IDS_LABEL));
        let p = doc.check_problems(None);
        assert!(!p.iter().any(|p| p.code == "duplicate_side_id" || p.code == "overlay_missing_faces"));
        let new_top = doc.scene().solid(b).unwrap().solid.sides[0].id;
        assert_ne!(new_top, top);
        assert_eq!(doc.scene().entity(ov).unwrap().entity.get("sides"), Some(new_top.to_string().as_str()));
        assert_eq!(doc.scene().entity(cm).unwrap().entity.get("sides"), Some(format!("{top} {}", a_ids[1]).as_str()));
        assert!(doc.repair_ids().unwrap().is_empty());
    }

    #[test]
    fn vary_texture_keeps_seams() {
        let mut doc = Document::new_empty();
        let mut faces = Vec::new();
        for i in 0..3 {
            let x = f64::from(i) * 256.0;
            let id = doc
                .create_solid(
                    box_sides(DVec3::new(x, 0.0, -16.0), DVec3::new(x + 256.0, 256.0, 0.0), "NATURE/GRASS"),
                    Owner::World,
                )
                .unwrap();
            faces.push(FaceRef::new(id, 0));
        }
        doc.clear_history();
        let n = check_undo_redo(&mut doc, |d| d.vary_texture_alignment(&faces, 7).unwrap());
        assert_eq!(n, 3);
        assert_eq!(doc.undo_label(), Some(VARY_TEXTURE_LABEL));
        let a = doc.face_side(faces[0]).unwrap().clone();
        let b = doc.face_side(faces[1]).unwrap().clone();
        assert_ne!(a.uaxis.axis, DVec3::X);
        // The shared edge at x = 256 maps to the same texture coordinates on both faces.
        for y in [0.0, 128.0, 256.0] {
            let p = DVec3::new(256.0, y, 0.0);
            let (ua, va) = uv(&a, p);
            let (ub, vb) = uv(&b, p);
            assert!((ua - ub).abs() < 1e-6 && (va - vb).abs() < 1e-6);
        }
    }
}
