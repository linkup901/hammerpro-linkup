//! Source 2 style mesh operations that still produce valid convex Source 1 brushes:
//! bridge two faces (convex hull of both outlines) and insert edge loops (cut every
//! brush crossed by an edge ring with planes through the ring).

use glam::DVec3;
use hp_geom::{Aabb, Plane, Primitive, PrimitiveParams};
use hp_vmf::Side;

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
    loop_planes_at(ring, &loop_fractions(cuts, 0.5))
}

/// Cut planes of one brush at the given fractions along its ring edges.
pub fn loop_planes_at(ring: &[(DVec3, DVec3)], fractions: &[f64]) -> Vec<Plane> {
    if ring.is_empty() || fractions.is_empty() {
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
    let mut planes = Vec::with_capacity(fractions.len());
    for &t in fractions {
        let mean = edges.iter().map(|(a, b)| a.lerp(*b, t)).sum::<DVec3>() / edges.len() as f64;
        if let Some(p) = Plane::new(normal, normal.dot(mean)) {
            planes.push(p);
        }
    }
    planes
}

/// Most points of one knife line.
pub const MAX_KNIFE_POINTS: usize = 64;

/// Keeps edge loops this far (as a fraction of the edge) from the ring corners.
const LOOP_EDGE_MARGIN: f64 = 0.01;

/// Fractions along the ring edges of `cuts` loops centred on `position` (0 at the start
/// of the seed edge, 1 at its end). At 0.5 the loops are evenly spaced; elsewhere the group
/// keeps its spacing and is squeezed only when it would leave the edge.
pub fn loop_fractions(cuts: u32, position: f64) -> Vec<f64> {
    if cuts == 0 {
        return Vec::new();
    }
    let pos = if position.is_finite() { position.clamp(LOOP_EDGE_MARGIN, 1.0 - LOOP_EDGE_MARGIN) } else { 0.5 };
    let step = 1.0 / f64::from(cuts + 1);
    let half = step * f64::from(cuts - 1) * 0.5;
    let room = (pos.min(1.0 - pos) - LOOP_EDGE_MARGIN).max(0.0);
    let scale = if half > room { room / half } else { 1.0 };
    (0..cuts).map(|k| pos + (f64::from(k) * step - half) * scale).collect()
}

/// Cut planes of a knife line drawn on a face: one plane per segment, through the segment
/// and perpendicular to the face. The points are first put on the face plane.
pub fn knife_planes(face: &Plane, points: &[DVec3]) -> Vec<(Plane, DVec3, DVec3)> {
    let mut pts: Vec<DVec3> = Vec::with_capacity(points.len());
    for p in points {
        let q = *p - face.normal * face.distance(*p);
        if pts.last().is_none_or(|l| l.distance(q) > 0.01) {
            pts.push(q);
        }
    }
    pts.windows(2)
        .filter_map(|w| Plane::from_normal_point((w[1] - w[0]).cross(face.normal), w[0]).map(|p| (p, w[0], w[1])))
        .collect()
}

/// True when the knife segment `a`-`b` (seen along `n`, the normal of the face it is drawn
/// on) passes over the inside of the solid, so its plane must cut that solid. The plane is
/// still infinite: it cuts the whole solid, which keeps every piece convex.
pub fn knife_segment_crosses(geom: &hp_geom::SolidGeom, n: DVec3, a: DVec3, b: DVec3) -> bool {
    let len = a.distance(b);
    let Some(u) = (b - a).try_normalize() else { return false };
    let Some(v) = n.cross(u).try_normalize() else { return false };
    // x along the segment, y across it: the segment is y = 0, 0 <= x <= len.
    let pts: Vec<(f64, f64)> = geom.vertices().map(|p| ((p - a).dot(u), (p - a).dot(v))).collect();
    if !pts.iter().any(|p| p.1 > 0.01) || !pts.iter().any(|p| p.1 < -0.01) {
        return false;
    }
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for (i, p) in pts.iter().enumerate() {
        for q in &pts[i..] {
            if (p.1 > 0.0) == (q.1 > 0.0) && p.1.abs() > 1e-9 && q.1.abs() > 1e-9 {
                continue;
            }
            let x = if (p.1 - q.1).abs() < 1e-12 { p.0 } else { p.0 + (q.0 - p.0) * (p.1 / (p.1 - q.1)) };
            lo = lo.min(x);
            hi = hi.max(x);
        }
    }
    hi.min(len) - lo.max(0.0) > 0.01
}

/// Three side points on `plane` near `near`, wound so the side looks along the plane normal.
fn side_points(plane: &Plane, near: DVec3) -> [DVec3; 3] {
    let o = near - plane.normal * plane.distance(near);
    let u = plane.normal.any_orthonormal_vector();
    let v = plane.normal.cross(u);
    [o + u * 64.0, o, o + v * 64.0]
}

/// The sides of a brush whose side `side` (looking along `normal`) is moved onto `target`,
/// or why it cannot be done. Sides left without a face are dropped, so the brush stays a
/// clean convex solid.
pub fn extended_sides(sides: &[Side], side: usize, normal: DVec3, near: DVec3, target: &Plane) -> Result<Vec<Side>, &'static str> {
    let facing = target.normal.dot(normal);
    if facing.abs() < 0.05 {
        return Err("the target plane is edge-on to the face");
    }
    let target = if facing < 0.0 { target.flip() } else { *target };
    match sides.get(side) {
        None => return Err("the face does not exist"),
        Some(s) if s.disp.is_some() => return Err("the face is a displacement"),
        Some(_) => {}
    }
    let mut out = sides.to_vec();
    out[side].plane = side_points(&target, near);
    for s in &mut out {
        s.vertices_plus = None;
    }
    let geom = hp_geom::validate_solid(&out).map_err(|_| "the brush would not be a valid solid")?;
    if geom.face_for_side(side).is_none() {
        return Err("the face would vanish: the plane does not cross the brush that way");
    }
    Ok(out.into_iter().enumerate().filter(|(i, _)| geom.face_for_side(*i).is_some()).map(|(_, s)| s).collect())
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

    /// The brushes the edge rings of the seeds cross, each with its ring edges oriented
    /// like the seed (so fractions along them line up).
    pub fn edge_loop_rings(&self, seeds: &[EdgeRef]) -> EditResult<Vec<(Id, Vec<(DVec3, DVec3)>)>> {
        if seeds.is_empty() {
            return Err(EditError::Nothing("no edge"));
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
        Ok(per_solid)
    }

    /// The cut planes an edge loop insert would use, per brush, without changing the map
    /// (the interactive tool previews them). `position` is 0..1 along the seed edge.
    pub fn edge_loop_planes(&self, seeds: &[EdgeRef], cuts: u32, position: f64) -> EditResult<Vec<(Id, Vec<Plane>)>> {
        if cuts == 0 || cuts > MAX_EDGE_LOOP_CUTS {
            return Err(EditError::Invalid(format!("1 to {MAX_EDGE_LOOP_CUTS} loops")));
        }
        let fractions = loop_fractions(cuts, position);
        Ok(self.edge_loop_rings(seeds)?.into_iter().map(|(id, ring)| (id, loop_planes_at(&ring, &fractions))).collect())
    }

    /// Insert `cuts` edge loops across the edge ring of every seed edge: every brush the
    /// ring crosses is cut by planes through the ring, so each piece stays convex and keeps
    /// its textures. One undo step; answers the ids of the brushes made or changed.
    pub fn insert_edge_loops(&mut self, seeds: &[EdgeRef], cuts: u32) -> EditResult<Vec<Id>> {
        self.insert_edge_loops_at(seeds, cuts, 0.5)
    }

    /// Like [`Document::insert_edge_loops`], with the loops centred on `position` (0..1
    /// along the seed edge) instead of evenly spaced.
    pub fn insert_edge_loops_at(&mut self, seeds: &[EdgeRef], cuts: u32, position: f64) -> EditResult<Vec<Id>> {
        if seeds.is_empty() {
            return Err(EditError::Nothing("no edge"));
        }
        let per_solid = self.edge_loop_planes(seeds, cuts, position)?;
        self.tx("Insert edge loop", |doc| {
            let mut out: Vec<Id> = Vec::new();
            for (id, planes) in &per_solid {
                let mut working = vec![*id];
                for plane in planes {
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

    /// Knife: cut the brush of `face` (and every selected brush when `all_selected`) along a
    /// polyline drawn on that face. Each segment is a plane through the segment,
    /// perpendicular to the face; it cuts the pieces the segment passes over, so a bent or
    /// concave line gives several convex pieces. One undo step; the pieces are selected.
    pub fn knife_cut(&mut self, face: &FaceRef, points: &[DVec3], all_selected: bool) -> EditResult<Vec<Id>> {
        if points.len() < 2 {
            return Err(EditError::Invalid("draw at least two points".to_owned()));
        }
        if points.len() > MAX_KNIFE_POINTS {
            return Err(EditError::Invalid(format!("at most {MAX_KNIFE_POINTS} points")));
        }
        if points.iter().any(|p| !p.is_finite()) {
            return Err(EditError::Invalid("point is not finite".to_owned()));
        }
        let plane = self
            .scene
            .solids
            .get(&face.solid)
            .and_then(|n| n.geom.face_for_side(face.side))
            .map(|f| f.plane)
            .ok_or(EditError::FaceNotFound(face.solid, face.side))?;
        let segments = knife_planes(&plane, points);
        if segments.is_empty() {
            return Err(EditError::Invalid("the knife line has no length".to_owned()));
        }
        let mut targets = vec![face.solid];
        if all_selected {
            for id in self.selected_solid_ids() {
                if !targets.contains(&id) {
                    targets.push(id);
                }
            }
        }
        self.tx("Knife", |doc| {
            let mut pieces = targets.clone();
            let mut changed: Vec<Id> = Vec::new();
            for (cut, a, b) in &segments {
                let crossing: Vec<Id> = pieces
                    .iter()
                    .copied()
                    .filter(|id| {
                        doc.scene.solids.get(id).is_some_and(|n| n.geom.valid && knife_segment_crosses(&n.geom, plane.normal, *a, *b))
                    })
                    .collect();
                if crossing.is_empty() {
                    continue;
                }
                let touched = doc.clip_with(&crossing, cut, ClipKeep::Both, None)?;
                for t in touched {
                    if !pieces.contains(&t) {
                        pieces.push(t);
                    }
                    if !changed.contains(&t) {
                        changed.push(t);
                    }
                }
            }
            if pieces.len() == targets.len() {
                return Err(EditError::Nothing("the knife line does not cut any brush"));
            }
            let refs: Vec<ObjRef> = changed.iter().map(|i| ObjRef::Solid(*i)).collect();
            doc.select(&refs, SelectOp::Replace);
            Ok(changed)
        })
    }

    /// Extend (or trim) a brush so `face` lies on `target`: the face's plane is replaced by
    /// the target plane, the brush stays the intersection of its planes (always convex),
    /// sides left without a face are removed. One undo step.
    pub fn extend_face_to_plane(&mut self, face: &FaceRef, target: &Plane) -> EditResult<()> {
        let n = self.scene.solids.get(&face.solid).ok_or(EditError::NotFound(ObjRef::Solid(face.solid)))?;
        let fg = n.geom.face_for_side(face.side).ok_or(EditError::FaceNotFound(face.solid, face.side))?;
        let sides = extended_sides(&n.solid.sides, face.side, fg.plane.normal, fg.center(), target)
            .map_err(|e| EditError::Invalid(e.to_owned()))?;
        let mut solid = n.solid.clone();
        solid.sides = sides;
        let id = face.solid;
        self.tx("Extend face to plane", |doc| {
            doc.update_solid(id, solid);
            doc.deselect_missing();
            Ok(())
        })
    }

    /// Extend `face` onto the plane of the face `onto` (of any brush).
    pub fn extend_face_to_face(&mut self, face: &FaceRef, onto: &FaceRef) -> EditResult<()> {
        if face == onto {
            return Err(EditError::Invalid("pick two different faces".to_owned()));
        }
        let target = self
            .scene
            .solids
            .get(&onto.solid)
            .and_then(|n| n.geom.face_for_side(onto.side))
            .map(|f| f.plane)
            .ok_or(EditError::FaceNotFound(onto.solid, onto.side))?;
        self.extend_face_to_plane(face, &target)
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

    #[test]
    fn loop_fractions_centre_on_the_position() {
        let even = loop_fractions(3, 0.5);
        assert!((even[0] - 0.25).abs() < 1e-12 && (even[1] - 0.5).abs() < 1e-12 && (even[2] - 0.75).abs() < 1e-12);
        assert_eq!(loop_fractions(1, 0.3), vec![0.3]);
        let squeezed = loop_fractions(3, 0.1);
        assert!(squeezed[0] >= 0.01 - 1e-12 && (squeezed[1] - 0.1).abs() < 1e-12 && squeezed[2] < 0.2);
        assert!(loop_fractions(0, 0.5).is_empty());
        assert_eq!(loop_fractions(1, f64::NAN), vec![0.5]);
    }

    #[test]
    fn insert_edge_loop_at_a_position() {
        let mut doc = Document::new_empty();
        let a = block(&mut doc, DVec3::ZERO, DVec3::new(64.0, 64.0, 120.0));
        let seed = EdgeRef::new(a, DVec3::new(0.0, 0.0, 0.0), DVec3::new(0.0, 0.0, 120.0));
        let history = doc.history_len().0;
        let planes = doc.edge_loop_planes(&[seed], 1, 0.25).expect("preview");
        assert_eq!(planes.len(), 1);
        assert!((planes[0].1[0].dist.abs() - 30.0).abs() < 1e-9, "{planes:?}");
        assert_eq!(doc.history_len().0, history, "the preview changes nothing");
        let ids = doc.insert_edge_loops_at(&[seed], 1, 0.25).expect("loop");
        let mut heights: Vec<f64> =
            ids.iter().map(|id| Aabb::from_points(doc.scene().solid(*id).expect("piece").geom.vertices()).size().z).collect();
        heights.sort_by(f64::total_cmp);
        assert!((heights[0] - 30.0).abs() < 1e-6 && (heights[1] - 90.0).abs() < 1e-6, "{heights:?}");
        // The reversed seed measures from the other end.
        assert!(doc.undo());
        let back = EdgeRef::new(a, seed.b, seed.a);
        doc.insert_edge_loops_at(&[back], 1, 0.25).expect("loop");
        let top = doc.scene().solids().values().map(|n| Aabb::from_points(n.geom.vertices()).min.z).fold(0.0, f64::max);
        assert!((top - 90.0).abs() < 1e-6, "{top}");
    }

    fn total_volume(doc: &Document) -> f64 {
        doc.scene().solids().values().map(|n| n.geom.volume()).sum()
    }

    #[test]
    fn knife_straight_line_cuts_a_brush_in_two() {
        let mut doc = Document::new_empty();
        let a = block(&mut doc, DVec3::ZERO, DVec3::new(128.0, 128.0, 64.0));
        let top = FaceRef::new(a, side_facing(&doc, a, DVec3::Z));
        let vol = total_volume(&doc);
        let history = doc.history_len().0;
        let pts = [DVec3::new(48.0, -8.0, 70.0), DVec3::new(48.0, 136.0, 70.0)];
        let ids = doc.knife_cut(&top, &pts, false).expect("knife");
        assert_eq!(ids.len(), 2);
        assert_eq!(doc.scene().solids().len(), 2);
        assert!((total_volume(&doc) - vol).abs() < 1e-6);
        assert!(doc.scene().solids().values().all(|n| n.geom.valid));
        assert_eq!(doc.history_len().0, history + 1, "one undo step");
        assert!(doc.undo());
        assert_eq!(doc.scene().solids().len(), 1);
    }

    #[test]
    fn knife_bent_line_makes_convex_pieces_only_where_it_passes() {
        let mut doc = Document::new_empty();
        let a = block(&mut doc, DVec3::ZERO, DVec3::new(128.0, 128.0, 64.0));
        let top = FaceRef::new(a, side_facing(&doc, a, DVec3::Z));
        let vol = total_volume(&doc);
        // An L: across from the left side to the middle, then up to the back side.
        let pts = [DVec3::new(-8.0, 64.0, 64.0), DVec3::new(64.0, 64.0, 64.0), DVec3::new(64.0, 136.0, 64.0)];
        let ids = doc.knife_cut(&top, &pts, false).expect("knife");
        assert_eq!(ids.len(), 3, "the second segment only cuts the back half");
        assert!((total_volume(&doc) - vol).abs() < 1e-6);
        assert!(doc.scene().solids().values().all(|n| n.geom.valid));
        assert!(doc.undo());
        let miss = [DVec3::new(-64.0, -64.0, 64.0), DVec3::new(-32.0, -64.0, 64.0)];
        assert!(doc.knife_cut(&top, &miss, false).is_err(), "a line off the face cuts nothing");
        assert!(doc.knife_cut(&top, &miss[..1], false).is_err());
    }

    #[test]
    fn knife_through_all_selected_brushes() {
        let mut doc = Document::new_empty();
        let a = block(&mut doc, DVec3::ZERO, DVec3::new(128.0, 128.0, 64.0));
        let b = block(&mut doc, DVec3::new(0.0, 0.0, -64.0), DVec3::new(128.0, 128.0, 0.0));
        doc.select(&[ObjRef::Solid(a), ObjRef::Solid(b)], SelectOp::Replace);
        let top = FaceRef::new(a, side_facing(&doc, a, DVec3::Z));
        let pts = [DVec3::new(32.0, -8.0, 64.0), DVec3::new(32.0, 136.0, 64.0)];
        let only = doc.knife_cut(&top, &pts, false).expect("knife");
        assert_eq!(only.len(), 2);
        assert!(doc.undo());
        doc.select(&[ObjRef::Solid(a), ObjRef::Solid(b)], SelectOp::Replace);
        let both = doc.knife_cut(&top, &pts, true).expect("knife");
        assert_eq!(both.len(), 4, "the brush below is cut too");
    }

    #[test]
    fn extend_face_to_a_plane_and_to_a_face() {
        let mut doc = Document::new_empty();
        let a = block(&mut doc, DVec3::ZERO, DVec3::new(64.0, 64.0, 64.0));
        let top = FaceRef::new(a, side_facing(&doc, a, DVec3::Z));
        let up = Plane::new(DVec3::Z, 200.0).expect("plane");
        doc.extend_face_to_plane(&top, &up).expect("extend");
        let n = doc.scene().solid(a).expect("a");
        assert!(n.geom.valid);
        assert!((n.geom.volume() - 64.0 * 64.0 * 200.0).abs() < 1e-6);
        assert!(doc.undo());
        // A sloped target, given with its normal pointing down: it is flipped.
        let slope = Plane::from_normal_point(DVec3::new(-1.0, 0.0, -1.0), DVec3::new(0.0, 0.0, 96.0)).expect("plane");
        doc.extend_face_to_plane(&top, &slope).expect("slope");
        let n = doc.scene().solid(a).expect("a");
        assert!(n.geom.valid);
        let expect = 64.0 * 64.0 * 96.0 - 0.5 * 64.0 * 64.0 * 64.0;
        assert!((n.geom.volume() - expect).abs() < 1e-6, "{}", n.geom.volume());
        assert!(doc.undo());
        let side = Plane::new(DVec3::X, 300.0).expect("plane");
        assert!(doc.extend_face_to_plane(&top, &side).is_err(), "edge-on plane");
        let under = Plane::new(DVec3::Z, -10.0).expect("plane");
        assert!(doc.extend_face_to_plane(&top, &under).is_err(), "the face would vanish");
        let b = block(&mut doc, DVec3::new(0.0, 0.0, 128.0), DVec3::new(64.0, 64.0, 160.0));
        let bottom = FaceRef::new(b, side_facing(&doc, b, -DVec3::Z));
        doc.extend_face_to_face(&top, &bottom).expect("onto the other brush");
        let n = doc.scene().solid(a).expect("a");
        assert!((Aabb::from_points(n.geom.vertices()).max.z - 128.0).abs() < 1e-6);
    }}
