//! Source 2 style mesh operations that still produce valid convex Source 1 brushes:
//! bridge two faces (convex hull of both outlines) and insert edge loops (cut every
//! brush crossed by an edge ring with planes through the ring).

use glam::DVec3;
use hp_geom::{Aabb, Plane, Primitive, PrimitiveParams};

use super::bevel::EdgeRef;
use super::csg::ClipKeep;
use super::edge_loops::RunKind;
use crate::scene::Owner;
use crate::selection::{FaceRef, ObjRef, SelectOp};
use crate::{Document, EditError, EditResult, Id};

/// Most loops one insert may add per ring.
pub const MAX_EDGE_LOOP_CUTS: u32 = 32;

/// The outline of one face and the way it looks.
#[derive(Clone, Debug)]
pub struct FaceOutline {
    pub points: Vec<DVec3>,
    pub normal: DVec3,
}

impl FaceOutline {
    fn center(&self) -> DVec3 {
        self.points.iter().copied().sum::<DVec3>() / self.points.len().max(1) as f64
    }
}

/// Points of the brush that joins two faces, or why it cannot be made.
/// The faces must look at each other: each one is in front of the other.
pub fn bridge_face_points(f1: &FaceOutline, f2: &FaceOutline) -> Result<Vec<DVec3>, &'static str> {
    if f1.points.len() < 3 || f2.points.len() < 3 {
        return Err("a face has fewer than 3 corners");
    }
    let (c1, c2) = (f1.center(), f2.center());
    let gap = c2 - c1;
    if gap.length() < 0.05 {
        return Err("the two faces are at the same place");
    }
    // Every corner of the other face must be in front of a face (not behind it), else the
    // hull would swallow part of the brush the face belongs to.
    let in_front = |f: &FaceOutline, other: &FaceOutline| {
        let d = f.normal.dot(f.points[0]);
        other.points.iter().all(|p| f.normal.dot(*p) - d > -0.01)
            && other.points.iter().any(|p| f.normal.dot(*p) - d > 0.05)
    };
    if !in_front(f1, f2) || !in_front(f2, f1) {
        return Err("the faces do not look at each other");
    }
    let mut out = f1.points.clone();
    out.extend(f2.points.iter().copied());
    Ok(out)
}

/// Orients the ring edges like the seed (so fractions along them line up) and
/// gives the cut planes of one brush: `cuts` planes evenly spaced along the ring.
pub fn loop_planes(ring: &[(DVec3, DVec3)], cuts: u32) -> Vec<Plane> {
    if ring.is_empty() || cuts == 0 {
        return Vec::new();
    }
    let mut dir_sum = DVec3::ZERO;
    let reference = (ring[0].1 - ring[0].0).normalize_or_zero();
    let edges: Vec<(DVec3, DVec3)> = ring
        .iter()
        .map(|&(a, b)| if (b - a).dot(reference) < 0.0 { (b, a) } else { (a, b) })
        .collect();
    for (a, b) in &edges {
        dir_sum += (*b - *a).normalize_or_zero();
    }
    let Some(normal) = dir_sum.try_normalize() else { return Vec::new() };
    let mut planes = Vec::with_capacity(cuts as usize);
    for k in 1..=cuts {
        let t = f64::from(k) / f64::from(cuts + 1);
        let mean = edges.iter().map(|(a, b)| a.lerp(*b, t)).sum::<DVec3>() / edges.len() as f64;
        if let Some(p) = Plane::new(normal, normal.dot(mean)) {
            planes.push(p);
        }
    }
    planes
}

impl Document {
    pub fn face_outline(&self, face: &FaceRef) -> Option<(FaceOutline, String)> {
        let n = self.scene.solids.get(&face.solid)?;
        let g = n.geom.face_for_side(face.side)?;
        let material = n.solid.sides.get(face.side)?.material.clone();
        Some((FaceOutline { points: g.vertices.clone(), normal: g.plane.normal }, material))
    }

    /// Bridge two faces: one new convex brush, the hull of both outlines, textured like
    /// the first face (or `material`). One undo step; the new brush is selected.
    pub fn bridge_faces(&mut self, f1: &FaceRef, f2: &FaceRef, material: Option<&str>) -> EditResult<Id> {
        if f1 == f2 {
            return Err(EditError::Invalid("pick two different faces".to_owned()));
        }
        let (o1, m1) = self.face_outline(f1).ok_or_else(|| EditError::Invalid("the first face does not exist".to_owned()))?;
        let (o2, _) = self.face_outline(f2).ok_or_else(|| EditError::Invalid("the second face does not exist".to_owned()))?;
        let points = bridge_face_points(&o1, &o2).map_err(|e| EditError::Invalid(e.to_owned()))?;
        let bounds = Aabb::from_points(points.iter().copied());
        if bounds.size().min_element() < 0.05 && bounds.size().max_element() < 0.05 {
            return Err(EditError::Invalid("the bridge has no volume".to_owned()));
        }
        let material = material.map(str::trim).filter(|m| !m.is_empty()).map_or(m1, str::to_owned);
        let params = PrimitiveParams { kind: Primitive::Block, bounds, material: material.clone(), ..PrimitiveParams::default() };
        self.tx("Bridge faces", |doc| {
            let ids = doc.create_primitive(&params, Owner::World)?;
            let id = *ids.first().ok_or(EditError::Nothing("no solid created"))?;
            doc.set_solid_vertices(id, &points)?;
            if let Some(n) = doc.scene.solids.get(&id) {
                let mut solid = n.solid.clone();
                for s in &mut solid.sides {
                    s.material = material.clone();
                }
                doc.update_solid(id, solid);
            }
            doc.select(&[ObjRef::Solid(id)], SelectOp::Replace);
            Ok(id)
        })
    }

    /// Insert `cuts` edge loops across the edge ring of every seed edge: every brush the
    /// ring crosses is cut by planes through the ring, so each piece stays convex and keeps
    /// its textures. One undo step; answers the ids of the brushes made or changed.
    pub fn insert_edge_loops(&mut self, seeds: &[EdgeRef], cuts: u32) -> EditResult<Vec<Id>> {
        if seeds.is_empty() {
            return Err(EditError::Nothing("no edge"));
        }
        if cuts == 0 || cuts > MAX_EDGE_LOOP_CUTS {
            return Err(EditError::Invalid(format!("1 to {MAX_EDGE_LOOP_CUTS} loops")));
        }
        let selected = self.selected_solid_ids();
        let mut per_solid: Vec<(Id, Vec<(DVec3, DVec3)>)> = Vec::new();
        for seed in seeds {
            let ring = self.edge_run_refs(RunKind::Ring, seed, &selected, None)?;
            let ring = if ring.is_empty() { vec![*seed] } else { ring };
            // Orient every edge of the ring like the seed, through the ring order.
            let mut prev = seed.b - seed.a;
            for e in ring {
                let (a, b) = if (e.b - e.a).dot(prev) < 0.0 { (e.b, e.a) } else { (e.a, e.b) };
                prev = b - a;
                match per_solid.iter_mut().find(|(id, _)| *id == e.solid) {
                    Some((_, list)) => {
                        if !list.iter().any(|(p, q)| (p.distance(a) < 0.01 && q.distance(b) < 0.01) || (p.distance(b) < 0.01 && q.distance(a) < 0.01)) {
                            list.push((a, b));
                        }
                    }
                    None => per_solid.push((e.solid, vec![(a, b)])),
                }
            }
        }
        self.tx("Insert edge loop", |doc| {
            let mut out: Vec<Id> = Vec::new();
            for (id, ring) in &per_solid {
                let planes = loop_planes(ring, cuts);
                let mut working = vec![*id];
                for plane in &planes {
                    let touched = doc.clip_with(&working, plane, ClipKeep::Both, None)?;
                    for t in touched {
                        if !working.contains(&t) {
                            working.push(t);
                        }
                    }
                }
                if working.len() > 1 {
                    out.extend(working);
                }
            }
            if out.is_empty() {
                return Err(EditError::Nothing("the loop does not cross any brush"));
            }
            let refs: Vec<ObjRef> = out.iter().map(|i| ObjRef::Solid(*i)).collect();
            doc.select(&refs, SelectOp::Replace);
            Ok(out)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(z: f64, size: f64, normal: DVec3) -> FaceOutline {
        let points = vec![
            DVec3::new(0.0, 0.0, z),
            DVec3::new(size, 0.0, z),
            DVec3::new(size, size, z),
            DVec3::new(0.0, size, z),
        ];
        FaceOutline { points, normal }
    }

    #[test]
    fn faces_that_look_at_each_other_are_bridged() {
        let low = square(64.0, 128.0, DVec3::Z);
        let high = square(192.0, 64.0, -DVec3::Z);
        let p = bridge_face_points(&low, &high).expect("bridge");
        assert_eq!(p.len(), 8);
        let away = square(192.0, 64.0, DVec3::Z);
        assert!(bridge_face_points(&low, &away).is_err(), "the top face of the upper brush looks away");
        assert!(bridge_face_points(&low, &low).is_err());
    }

    #[test]
    fn loop_planes_split_a_ring_evenly() {
        let ring = vec![
            (DVec3::new(0.0, 0.0, 0.0), DVec3::new(0.0, 0.0, 120.0)),
            (DVec3::new(64.0, 0.0, 120.0), DVec3::new(64.0, 0.0, 0.0)),
        ];
        let planes = loop_planes(&ring, 2);
        assert_eq!(planes.len(), 2);
        assert!((planes[0].normal - DVec3::Z).length() < 1e-9);
        assert!((planes[0].dist - 40.0).abs() < 1e-9 && (planes[1].dist - 80.0).abs() < 1e-9);
        assert!(loop_planes(&ring, 0).is_empty());
    }

    fn block(doc: &mut Document, min: DVec3, max: DVec3) -> Id {
        let params = PrimitiveParams {
            kind: Primitive::Block,
            bounds: Aabb::new(min, max),
            material: "BRICK/BRICKWALL001A".to_owned(),
            ..PrimitiveParams::default()
        };
        doc.create_primitive(&params, Owner::World).expect("block")[0]
    }

    fn side_facing(doc: &Document, id: Id, n: DVec3) -> usize {
        let s = doc.scene().solid(id).expect("solid");
        (0..s.solid.sides.len())
            .find(|i| s.geom.face_for_side(*i).is_some_and(|f| f.plane.normal.dot(n) > 0.99))
            .expect("face")
    }

    #[test]
    fn bridge_faces_of_two_brushes_makes_one_convex_brush_and_undoes() {
        let mut doc = Document::new_empty();
        let a = block(&mut doc, DVec3::ZERO, DVec3::new(128.0, 128.0, 64.0));
        let b = block(&mut doc, DVec3::new(32.0, 32.0, 192.0), DVec3::new(96.0, 96.0, 256.0));
        let top = FaceRef::new(a, side_facing(&doc, a, DVec3::Z));
        let bottom = FaceRef::new(b, side_facing(&doc, b, -DVec3::Z));
        let before = doc.scene().solids.len();
        let id = doc.bridge_faces(&top, &bottom, None).expect("bridge");
        let n = doc.scene().solid(id).expect("new");
        assert!(n.geom.valid);
        // A frustum: 128x128 at z 64 to 64x64 at z 192.
        let expected = 128.0 / 3.0 * (128.0 * 128.0 + 64.0 * 64.0 + 128.0 * 64.0);
        assert!((n.geom.volume() - expected).abs() < 1.0, "{}", n.geom.volume());
        assert!(n.solid.sides.iter().all(|s| s.material == "BRICK/BRICKWALL001A"));
        assert_eq!(doc.scene().solids.len(), before + 1);
        assert!(doc.undo());
        assert_eq!(doc.scene().solids.len(), before);
        let side = FaceRef::new(b, side_facing(&doc, b, DVec3::Z));
        assert!(doc.bridge_faces(&top, &side, None).is_err(), "the top of the upper brush looks away");
    }

    #[test]
    fn insert_edge_loop_cuts_the_ring_into_convex_pieces() {
        let mut doc = Document::new_empty();
        let a = block(&mut doc, DVec3::ZERO, DVec3::new(64.0, 64.0, 120.0));
        let vol = doc.scene().solid(a).expect("a").geom.volume();
        let seed = EdgeRef::new(a, DVec3::new(0.0, 0.0, 0.0), DVec3::new(0.0, 0.0, 120.0));
        let ids = doc.insert_edge_loops(&[seed], 2).expect("loop");
        assert_eq!(ids.len(), 3);
        let mut total = 0.0;
        for id in &ids {
            let n = doc.scene().solid(*id).expect("piece");
            assert!(n.geom.valid);
            total += n.geom.volume();
            let b = Aabb::from_points(n.geom.vertices());
            assert!((b.size().z - 40.0).abs() < 1e-6, "{b:?}");
        }
        assert!((total - vol).abs() < 1e-6);
        assert!(doc.undo());
        assert_eq!(doc.scene().solids.len(), 1);
        assert!(doc.insert_edge_loops(&[seed], 0).is_err());
    }
}
