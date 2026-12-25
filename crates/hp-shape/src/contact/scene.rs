use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use glam::{DMat4, DVec3};
use hp_geom::Aabb;

use super::bvh::{Bvh, box_gap2};
use super::tri::{closest_on_tri, corner_weight, cross_segment, split, tri_tri};
use super::types::{
    BuriedPart, CastHit, ContactArea, ContactLevels, ContactReport, ReceiverContact, ReceiverId, ReceiverKind,
    SurfacePoint,
};
use crate::intersect::tri_cross;
use crate::mesh::TriMesh;
use crate::model::ModelShape;
use crate::sweep::{exit_depth, sweep};

/// Crossings shallower than this are touching, not overlapping.
const CROSS_EPS: f64 = 1e-3;
/// How far an object is lifted off a surface it slides on, so the seams of the surface do
/// not stop it.
const GRAZE_LIFT: f64 = 0.02;
const MAX_SPLITS: usize = 48;
const MAX_BURIED: usize = 60_000;

/// One piece of geometry of an object. Models are kept in their own space and only placed
/// when something comes near them.
#[derive(Clone, Debug)]
pub enum Piece {
    Mesh(Arc<TriMesh>),
    Model { shape: Arc<ModelShape>, matrix: DMat4, collision: bool },
}

impl Piece {
    fn meshes(&self) -> Vec<TriMesh> {
        match self {
            Piece::Mesh(m) => vec![(**m).clone()],
            Piece::Model { shape, matrix, collision } => {
                if *collision && !shape.collision.is_empty() {
                    shape.collision.iter().map(|p| p.transformed(matrix)).collect()
                } else {
                    vec![shape.render.transformed(matrix)]
                }
            }
        }
    }

    /// A box around the piece (not tight for turned models).
    pub fn loose_bounds(&self) -> Aabb {
        match self {
            Piece::Mesh(m) => m.bounds(),
            Piece::Model { shape, matrix, .. } => {
                let mut b = shape.render.bounds();
                for c in &shape.collision {
                    b = b.union(&c.bounds());
                }
                if b.is_empty() {
                    return b;
                }
                Aabb::from_points(b.corners().map(|c| matrix.transform_point3(c)))
            }
        }
    }
}

#[derive(Clone, Debug)]
struct Ready {
    mesh: TriMesh,
    bvh: Bvh,
    /// Outward planes of a convex brush.
    planes: Vec<(DVec3, f64, u32)>,
}

/// A surface that can receive the moving object: one convex brush, one displacement or one
/// model. A brush entity or an instance gives several receivers with the same id.
#[derive(Clone, Debug)]
pub struct Receiver {
    pub id: ReceiverId,
    pub kind: ReceiverKind,
    pub label: String,
    piece: Piece,
    bounds: Aabb,
    ready: OnceLock<Ready>,
}

impl Receiver {
    pub fn new(id: ReceiverId, kind: ReceiverKind, label: String, piece: Piece) -> Self {
        let bounds = piece.loose_bounds();
        Self { id, kind, label, piece, bounds, ready: OnceLock::new() }
    }

    /// A box around the receiver (not tight for turned models).
    pub fn bounds(&self) -> Aabb {
        self.bounds
    }

    fn ready(&self) -> &Ready {
        self.ready.get_or_init(|| {
            let mut mesh = TriMesh::new();
            let mut parts = self.piece.meshes();
            if parts.len() == 1 {
                mesh = parts.remove(0);
            } else {
                for p in &parts {
                    mesh.append(p);
                }
            }
            let mut planes: Vec<(DVec3, f64, u32)> = Vec::new();
            if self.kind == ReceiverKind::Brush {
                for (i, n) in mesh.normals.iter().enumerate() {
                    let d = n.dot(mesh.verts[mesh.tris[i][0] as usize]);
                    if !planes.iter().any(|(m, e, _)| m.dot(*n) > 1.0 - 1e-9 && (e - d).abs() < 1e-4) {
                        planes.push((*n, d, mesh.tags[i]));
                    }
                }
            }
            let bvh = Bvh::build(&mesh);
            Ready { mesh, bvh, planes }
        })
    }

    /// The box tree of [`Receiver::mesh`].
    pub fn bvh(&self) -> &Bvh {
        &self.ready().bvh
    }

    /// The surface in world space.
    pub fn mesh(&self) -> &TriMesh {
        &self.ready().mesh
    }
}

impl Ready {
    /// Nearest point of the surface, its triangle, and the side of the surface `p` is on
    /// (negative: behind it).
    fn nearest(&self, p: DVec3, max: f64) -> Option<(f64, DVec3, u32, f64)> {
        let mut best: Option<(f64, DVec3, u32)> = None;
        let mut ties: Vec<(DVec3, u32)> = Vec::new();
        self.bvh.nearest(p, max * max, |i| {
            let q = closest_on_tri(p, &self.mesh.tri(i as usize));
            let d = p.distance_squared(q);
            let limit = best.map_or(max * max, |b| b.0);
            if d <= limit + 1e-9 {
                if best.is_none_or(|b| d < b.0) {
                    best = Some((d, q, i));
                }
                ties.push((q, i));
            }
            best.map_or(max * max, |b| b.0) + 1e-9
        });
        let (d, q, tri) = best?;
        let mut n = DVec3::ZERO;
        for (tq, i) in &ties {
            if tq.distance_squared(q) < 1e-8 {
                n += self.mesh.normals[*i as usize] * corner_weight(q, &self.mesh.tri(*i as usize));
            }
        }
        Some((d.sqrt(), q, tri, (p - q).dot(n)))
    }

    fn inside_planes(&self, p: DVec3) -> bool {
        !self.planes.is_empty() && self.planes.iter().all(|(n, d, _)| p.dot(*n) <= *d)
    }
}

/// The object being placed.
#[derive(Clone, Debug)]
pub struct MovingShape {
    mesh: TriMesh,
    bvh: Bvh,
    bounds: Aabb,
}

impl MovingShape {
    /// From the object's pieces at the place it has in the map.
    pub fn new(pieces: &[Piece]) -> Self {
        let mut mesh = TriMesh::new();
        let mut parts: Vec<TriMesh> = pieces.iter().flat_map(Piece::meshes).collect();
        if parts.len() == 1 {
            mesh = parts.remove(0);
        } else {
            for p in &parts {
                mesh.append(p);
            }
        }
        Self::from_mesh(mesh)
    }

    pub fn from_mesh(mesh: TriMesh) -> Self {
        let bvh = Bvh::build(&mesh);
        let bounds = mesh.bounds();
        Self { mesh, bvh, bounds }
    }

    /// Only these points of the object count (custom contact points).
    pub fn from_points(points: &[DVec3]) -> Self {
        let mut mesh = TriMesh::new();
        for (i, p) in points.iter().enumerate() {
            mesh.append(&TriMesh::convex_box(*p - DVec3::splat(1e-5), *p + DVec3::splat(1e-5), i as u32));
        }
        Self::from_mesh(mesh)
    }

    pub fn is_empty(&self) -> bool {
        self.mesh.is_empty()
    }

    /// Where its weight is, near enough: the centre of its surface.
    pub fn weight_point(&self) -> DVec3 {
        let (mut sum, mut area) = (DVec3::ZERO, 0.0);
        for i in 0..self.mesh.tris.len() {
            let [a, b, c] = self.mesh.tri(i);
            let w = (b - a).cross(c - a).length();
            sum += (a + b + c) / 3.0 * w;
            area += w;
        }
        if area > 0.0 { sum / area } else { self.bounds.center() }
    }

    pub fn mesh(&self) -> &TriMesh {
        &self.mesh
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }

    fn at(&self, m: &DMat4) -> MovingShape {
        if *m == DMat4::IDENTITY {
            return self.clone();
        }
        if glam::DMat3::from_mat4(*m) == glam::DMat3::IDENTITY {
            let d = m.w_axis.truncate();
            let bounds = Aabb { min: self.bounds.min + d, max: self.bounds.max + d };
            return MovingShape { mesh: self.mesh.translated(d), bvh: self.bvh.shifted(d), bounds };
        }
        let mesh = self.mesh.transformed(m);
        let bvh = self.bvh.refit(&mesh);
        let bounds = bvh.bounds();
        MovingShape { mesh, bvh, bounds }
    }
}

/// The moving object and every surface near it, prepared once per drag or per command.
/// All calls take the matrix that moves the object from the place it had when the scene was
/// built (`DMat4::IDENTITY` = where it is now).
#[derive(Clone, Debug)]
pub struct ContactScene {
    moving: MovingShape,
    receivers: Arc<Vec<Receiver>>,
    /// Receivers that belong to the moving object itself.
    own: Vec<ReceiverId>,
    region: Aabb,
    reach: f64,
    levels: ContactLevels,
}

fn cut(mesh: &TriMesh, bvh: &Bvh, region: &Aabb) -> (TriMesh, Vec<u32>) {
    let mut out = TriMesh::new();
    let mut source = Vec::new();
    let mut remap: HashMap<u32, u32> = HashMap::new();
    bvh.query(region, |i| {
        let t = mesh.tris[i as usize];
        if box_gap2(&super::bvh::tri_box(&mesh.tri(i as usize)), region) > 0.0 {
            return;
        }
        let t = t.map(|v| *remap.entry(v).or_insert_with(|| out.add_vertex(mesh.verts[v as usize])));
        out.tris.push(t);
        out.normals.push(mesh.normals[i as usize]);
        out.tags.push(mesh.tags[i as usize]);
        source.push(i);
    });
    (out, source)
}

fn crossing(a: &MovingShape, r: &Ready) -> bool {
    crossing_beyond(a, r, 0.0)
}

/// Do the surfaces still cut each other when the object is `tol` farther out of the receiver?
fn crossing_beyond(a: &MovingShape, r: &Ready, tol: f64) -> bool {
    let mut hit = false;
    a.bvh.pairs(&r.bvh, 0.0, false, |i, j| {
        if hit {
            return -1.0;
        }
        let n = r.mesh.normals[j as usize];
        let (x, y) = (a.mesh.tri(i as usize).map(|p| p + n * tol), r.mesh.tri(j as usize));
        if tri_cross(&x, a.mesh.normals[i as usize], &y, n, CROSS_EPS).is_some() {
            hit = true;
            return -1.0;
        }
        0.0
    });
    hit
}

fn swept(b: &Aabb, d: DVec3, max: f64) -> Aabb {
    b.union(&Aabb { min: b.min + d * max, max: b.max + d * max })
}

struct Way {
    depth: f64,
    normal: DVec3,
    point: DVec3,
    face: u32,
}

impl ContactScene {
    /// `region` is the box the receivers were collected in, `reach` how far away a surface
    /// still counts for [`ContactScene::probe`].
    pub fn new(moving: MovingShape, receivers: Vec<Receiver>, region: Aabb, reach: f64, levels: ContactLevels) -> Self {
        Self { moving, receivers: Arc::new(receivers), own: Vec::new(), region, reach: reach.max(0.0), levels }
    }

    /// The same surfaces for another object; `own` are the receivers that are that object.
    /// The receivers are shared, so checking many objects of a map is cheap.
    pub fn with_moving(&self, moving: MovingShape, own: Vec<ReceiverId>) -> Self {
        Self { moving, receivers: Arc::clone(&self.receivers), own, ..*self }
    }

    pub fn moving(&self) -> &MovingShape {
        &self.moving
    }

    pub fn receivers(&self) -> &[Receiver] {
        &self.receivers
    }

    pub fn receiver(&self, i: usize) -> Option<&Receiver> {
        self.receivers.get(i)
    }

    pub fn levels(&self) -> &ContactLevels {
        &self.levels
    }

    pub fn set_levels(&mut self, levels: ContactLevels) {
        self.levels = levels;
    }

    pub fn reach(&self) -> f64 {
        self.reach
    }

    /// False when the object left the region the receivers were collected for: build a new
    /// scene.
    pub fn covers(&self, matrix: &DMat4) -> bool {
        let b = Aabb::from_points(self.moving.bounds.corners().map(|c| matrix.transform_point3(c)));
        b.is_empty() || self.region.contains_aabb(&b.expand(self.reach))
    }

    fn near(&self, b: &Aabb) -> impl Iterator<Item = (usize, &Receiver)> {
        let b = *b;
        self.receivers.iter().enumerate().filter(move |(_, r)| {
            !r.bounds.is_empty() && r.bounds.intersects(&b) && !self.own.contains(&r.id)
        })
    }

    /// Signed distances to every receiver within reach, most important first.
    pub fn probe(&self, matrix: &DMat4) -> ContactReport {
        let m = self.moving.at(matrix);
        if m.is_empty() {
            return ContactReport::default();
        }
        let mut contacts: Vec<ReceiverContact> =
            self.near(&m.bounds.expand(self.reach)).filter_map(|(i, r)| self.pair(&m, i, r)).collect();
        self.sort(&mut contacts);
        ContactReport { contacts, bounds: Some(m.bounds) }
    }

    fn sort(&self, contacts: &mut [ReceiverContact]) {
        contacts.sort_by(|a, b| {
            let rank = |c: &ReceiverContact| if c.distance < -self.levels.tolerance { c.distance } else { 0.0 };
            rank(a).total_cmp(&rank(b)).then(a.distance.abs().total_cmp(&b.distance.abs()))
        });
    }

    /// Like [`ContactScene::probe`], but only the `count` nearest gaps are worked out; overlaps
    /// are always complete. Much faster among many receivers: use it while dragging.
    pub fn probe_near(&self, matrix: &DMat4, count: usize) -> ContactReport {
        let m = self.moving.at(matrix);
        if m.is_empty() {
            return ContactReport::default();
        }
        let mut order: Vec<(f64, usize, &Receiver)> = self
            .near(&m.bounds.expand(self.reach))
            .map(|(i, r)| (box_gap2(&r.bounds, &m.bounds).sqrt(), i, r))
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut contacts: Vec<ReceiverContact> = Vec::new();
        let mut gaps: Vec<f64> = Vec::new();
        for (gap, i, r) in order {
            let limit = if gaps.len() >= count.max(1) { gaps[count.max(1) - 1] } else { self.reach };
            if gap > limit {
                break;
            }
            let Some(c) = self.pair_within(&m, i, r, limit) else { continue };
            if c.distance >= 0.0 {
                let at = gaps.partition_point(|g| *g < c.distance);
                gaps.insert(at, c.distance);
            }
            contacts.push(c);
        }
        self.sort(&mut contacts);
        let mut left = count.max(1);
        contacts.retain(|c| {
            if c.distance < -self.levels.tolerance {
                return true;
            }
            let keep = left > 0;
            left = left.saturating_sub(1);
            keep
        });
        ContactReport { contacts, bounds: Some(m.bounds) }
    }

    /// Only true gaps up to `max` to the receivers wanted: (receiver, distance, point on the
    /// object, normal). Pairs that touch or cross are left out without working out their depth.
    pub fn gaps(&self, matrix: &DMat4, max: f64, want: impl Fn(&Receiver) -> bool) -> Vec<(usize, f64, DVec3, DVec3)> {
        let m = self.moving.at(matrix);
        let mut out = Vec::new();
        for (i, r) in self.near(&m.bounds.expand(max)).filter(|(_, r)| want(r)) {
            let w = r.ready();
            let limit = max * max + 1e-12;
            let mut best: Option<(f64, DVec3, DVec3)> = None;
            m.bvh.pairs(&w.bvh, limit, true, |a, b| {
                let now = best.map_or(limit, |x| x.0);
                if now <= 1e-8 {
                    return -1.0;
                }
                let (d, p, q) = tri_tri(&m.mesh.tri(a as usize), &w.mesh.tri(b as usize));
                if d < now {
                    best = Some((d, p, q));
                }
                best.map_or(limit, |x| if x.0 <= 1e-8 { -1.0 } else { x.0 })
            });
            if let Some((d2, p, q)) = best.filter(|b| b.0 > 1e-8) {
                let d = d2.sqrt();
                out.push((i, d, p, (p - q) / d));
            }
        }
        out
    }

    /// The first receiver the object goes into by more than the tolerance, without working out
    /// how deep or which way is out: much cheaper than a probe for dense shapes in terrain.
    pub fn overlaps(&self, matrix: &DMat4, ignore: &[ReceiverId]) -> Option<ReceiverKind> {
        let m = self.moving.at(matrix);
        let first = m.mesh.verts[m.mesh.tris.first()?[0] as usize];
        let tol = self.levels.tolerance;
        self.near(&m.bounds).filter(|(_, r)| !ignore.contains(&r.id)).find_map(|(_, r)| {
            let w = r.ready();
            let hit = if !w.planes.is_empty() {
                self.brush_depth(&m, w).is_some_and(|d| d.iter().all(|x| x.0 > tol))
            } else if crossing_beyond(&m, w, tol) {
                true
            } else if r.kind == ReceiverKind::Displacement {
                // Under the surface without cutting it.
                w.nearest(first, m.bounds.size().max_element() * 0.5).is_some_and(|x| x.3 < -tol)
                    && !crossing(&m, w)
                    && r.bounds.expand(1.0).contains_point(m.bounds.center())
            } else {
                r.bounds.contains_aabb(&m.bounds)
                    && w.nearest(first, self.reach).is_some_and(|x| x.3 < -tol)
                    && !crossing(&m, w)
            };
            hit.then_some(r.kind)
        })
    }

    /// The signed distance to one receiver only.
    pub fn probe_one(&self, matrix: &DMat4, receiver: usize) -> Option<ReceiverContact> {
        let r = self.receivers.get(receiver)?;
        self.pair(&self.moving.at(matrix), receiver, r)
    }

    fn pair(&self, m: &MovingShape, i: usize, r: &Receiver) -> Option<ReceiverContact> {
        self.pair_within(m, i, r, self.reach)
    }

    fn pair_within(&self, m: &MovingShape, i: usize, r: &Receiver, reach: f64) -> Option<ReceiverContact> {
        let w = r.ready();
        // Something that may be swallowed by the receiver is looked at in full.
        let reach = if r.bounds.contains_aabb(&m.bounds) { self.reach } else { reach };
        let limit = reach * reach + 1e-12;
        let mut best: Option<(f64, DVec3, DVec3, u32, u32)> = None;
        m.bvh.pairs(&w.bvh, limit, true, |a, b| {
            let now = best.map_or(limit, |x| x.0);
            let (d, p, q) = tri_tri(&m.mesh.tri(a as usize), &w.mesh.tri(b as usize));
            if d < now {
                best = Some((d, p, q, a, b));
            }
            best.map_or(limit, |x| x.0)
        });
        let make = |distance: f64, on_moving: DVec3, on_receiver: DVec3, normal: DVec3, face: u32, contained: bool| {
            ReceiverContact {
                receiver: i,
                id: r.id,
                kind: r.kind,
                face,
                distance,
                on_moving,
                on_receiver,
                normal,
                contained,
            }
        };
        let Some((d2, p, q, ta, tb)) = best else {
            // Nothing of the surface is within reach: only a brush that swallows the object.
            let v = m.mesh.verts[m.mesh.tris.first()?[0] as usize];
            if !w.inside_planes(v) {
                return None;
            }
            let way = self.way_out(m, r, w)?;
            return Some(make(-way.depth, way.point - way.normal * way.depth, way.point, way.normal, way.face, true));
        };
        let d = d2.sqrt();
        let face = w.mesh.tags[tb as usize];
        if d > 1e-4 {
            let inside = match r.kind {
                ReceiverKind::Brush => w.inside_planes(p),
                ReceiverKind::Displacement => {
                    d <= m.bounds.size().max_element() * 0.5
                        && w.nearest(p, d + 1.0).is_some_and(|x| x.3 < 0.0)
                        && r.bounds.expand(1.0).contains_point(m.bounds.center())
                }
                _ => {
                    r.bounds.contains_aabb(&m.bounds)
                        && w.bvh.bounds().contains_aabb(&m.bounds)
                        && w.nearest(p, d + 1.0).is_some_and(|x| x.3 < 0.0)
                }
            };
            if inside && let Some(way) = self.way_out(m, r, w) {
                let on = way.point - way.normal * way.depth;
                return Some(make(-way.depth, on, way.point, way.normal, way.face, true));
            }
            return Some(make(d, p, q, (p - q) / d, face, false));
        }
        let overlapping = if w.planes.is_empty() { crossing(m, w) } else { self.brush_depth(m, w).is_some() };
        if overlapping && let Some(way) = self.way_out(m, r, w) {
            let on = way.point - way.normal * way.depth;
            return Some(make(-way.depth, on, way.point, way.normal, way.face, false));
        }
        let (normal, face) = self.touch_normal(m, w, ta, tb).unwrap_or((w.mesh.normals[tb as usize], face));
        Some(make(d, p, q, normal, face, false))
    }

    /// The normal of a touching pair: the receiver's face the object lies on.
    fn touch_normal(&self, m: &MovingShape, w: &Ready, ta: u32, tb: u32) -> Option<(DVec3, u32)> {
        if !w.planes.is_empty() {
            return w
                .planes
                .iter()
                .map(|(n, d, f)| {
                    let s = m.mesh.tris.iter().flatten().map(|v| m.mesh.verts[*v as usize].dot(*n)).fold(f64::MAX, f64::min);
                    (s - d, *n, *f)
                })
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .map(|x| (x.1, x.2));
        }
        let mut sum: Vec<(DVec3, f64, u32)> = Vec::new();
        self.touching(m, w, self.levels.tolerance, |_, b, poly, area| {
            if poly.len() < 3 {
                return;
            }
            let n = w.mesh.normals[b as usize];
            match sum.iter_mut().find(|x| x.0.dot(n) > 0.999) {
                Some(x) => x.1 += area,
                None => sum.push((n, area, w.mesh.tags[b as usize])),
            }
        });
        if let Some(x) = sum.iter().max_by(|a, b| a.1.total_cmp(&b.1)) {
            return Some((x.0, x.2));
        }
        // A corner or an edge touches: the face that looks most against the other one.
        let nr = w.mesh.normals[tb as usize];
        let nm = -m.mesh.normals[ta as usize];
        let c = m.bounds.center();
        let q = tri_tri(&m.mesh.tri(ta as usize), &w.mesh.tri(tb as usize)).2;
        let toward = (c - q).normalize_or_zero();
        let n = if nm.dot(toward) > nr.dot(toward) + 0.2 { nm } else { nr };
        Some((n, w.mesh.tags[tb as usize]))
    }

    /// The part of the object inside a convex brush, per plane: how deep it goes under it.
    fn brush_depth(&self, m: &MovingShape, w: &Ready) -> Option<Vec<(f64, DVec3)>> {
        let mut deep: Vec<(f64, DVec3)> = vec![(f64::NEG_INFINITY, DVec3::ZERO); w.planes.len()];
        let mut any = false;
        m.bvh.query(&w.bvh.bounds(), |i| {
            let mut poly: Vec<DVec3> = m.mesh.tri(i as usize).to_vec();
            for (n, d, _) in &w.planes {
                poly = split(&poly, *n, *d, 0.0).1;
                if poly.len() < 3 {
                    return;
                }
            }
            any = true;
            for (k, (n, d, _)) in w.planes.iter().enumerate() {
                for p in &poly {
                    let h = d - p.dot(*n);
                    if h > deep[k].0 {
                        deep[k] = (h, *p);
                    }
                }
            }
        });
        (any && deep.iter().all(|x| x.0 > 1e-4)).then_some(deep)
    }

    /// The shortest way out of one receiver along the normals of its surface.
    fn way_out(&self, m: &MovingShape, r: &Receiver, w: &Ready) -> Option<Way> {
        if !w.planes.is_empty() {
            return self.way_out_of_brush(m, w);
        }
        let mut dirs: Vec<(DVec3, f64)> = Vec::new();
        let mut add = |n: DVec3, weight: f64| match dirs.iter_mut().find(|x| x.0.dot(n) > 0.95) {
            Some(x) => {
                x.0 = (x.0 * x.1 + n * weight).normalize_or(x.0);
                x.1 += weight;
            }
            None => dirs.push((n, weight)),
        };
        let mut seen: std::collections::HashSet<u32> = std::collections::HashSet::new();
        let mut mean = DVec3::ZERO;
        let mut face = 0;
        m.bvh.pairs(&w.bvh, 0.0, false, |i, j| {
            if seen.contains(&j) {
                return 0.0;
            }
            let (x, y) = (m.mesh.tri(i as usize), w.mesh.tri(j as usize));
            let n = w.mesh.normals[j as usize];
            if tri_cross(&x, m.mesh.normals[i as usize], &y, n, CROSS_EPS).is_some() {
                seen.insert(j);
                let area = (y[1] - y[0]).cross(y[2] - y[0]).length().max(1e-6);
                add(n, area);
                mean += n * area;
                face = w.mesh.tags[j as usize];
            }
            0.0
        });
        if seen.is_empty() {
            // Completely inside: out through the nearest surface.
            let c = m.bounds.center();
            let (_, _, t, _) = w.nearest(c, 1.0e5)?;
            add(w.mesh.normals[t as usize], 1.0);
            face = w.mesh.tags[t as usize];
        } else if let Some(n) = mean.try_normalize() {
            add(n, 1e-6);
        }
        dirs.sort_by(|a, b| b.1.total_cmp(&a.1));
        dirs.truncate(3);
        if r.kind == ReceiverKind::Displacement && !dirs.iter().any(|d| d.0.z > 0.95) && mean.z > 0.5 * mean.length() {
            dirs.push((DVec3::Z, 0.0));
        }
        let mut best: Option<Way> = None;
        for (n, _) in dirs {
            let limit = best.as_ref().map_or(f64::INFINITY, |b| b.depth);
            if let Some(way) = self.exit_along(m, w, n, limit, face)
                && way.depth < limit
            {
                best = Some(way);
            }
        }
        best
    }

    fn way_out_of_brush(&self, m: &MovingShape, w: &Ready) -> Option<Way> {
        let deep = self.brush_depth(m, w).unwrap_or_else(|| {
            // The brush is inside the object, or the object's faces do not enter it.
            w.planes
                .iter()
                .map(|(n, d, _)| {
                    m.mesh
                        .tris
                        .iter()
                        .flatten()
                        .map(|v| m.mesh.verts[*v as usize])
                        .map(|p| (d - p.dot(*n), p))
                        .max_by(|a, b| a.0.total_cmp(&b.0))
                        .unwrap_or((0.0, DVec3::ZERO))
                })
                .collect()
        });
        let mut order: Vec<usize> = (0..deep.len()).collect();
        order.sort_by(|a, b| deep[*a].0.total_cmp(&deep[*b].0));
        let mut best: Option<Way> = None;
        for k in order {
            let (n, _, face) = w.planes[k];
            let (mut t, mut p) = deep[k];
            if best.as_ref().is_some_and(|b| b.depth <= t) {
                break;
            }
            // Other parts of the object may come into the brush on the way.
            for _ in 0..6 {
                let moved = m.at(&DMat4::from_translation(n * t));
                let Some(next) = self.brush_depth(&moved, w) else { break };
                p = next[k].1 - n * t;
                t += next[k].0;
            }
            if best.as_ref().is_none_or(|b| t < b.depth) {
                best = Some(Way { depth: t, normal: n, point: p + n * t, face });
            }
        }
        best
    }

    /// How far along `n` the object must go to be clear of the surface it crosses.
    fn exit_along(&self, m: &MovingShape, w: &Ready, n: DVec3, limit: f64, face: u32) -> Option<Way> {
        let extent = m.bounds.size().length().max(1.0);
        let (sub, source) = cut(&w.mesh, &w.bvh, &swept(&m.bounds, n, extent.min(limit)).expand(0.5));
        if sub.is_empty() {
            return None;
        }
        let mut t = 0.0;
        let mut step = 0.02;
        for _ in 0..24 {
            let more = exit_depth(&m.mesh, n * t, &[&sub], -n, extent).map_or(0.0, |x| x.0);
            t += if more > 1e-6 { more } else { 0.0 };
            let moved = m.at(&DMat4::from_translation(n * t));
            if !crossing(&moved, w) {
                break;
            }
            if more <= 1e-6 {
                t += step;
                step *= 2.0;
            }
            if t > limit + step || t > extent * 2.0 {
                return None;
            }
        }
        let back = sweep(&m.mesh, n * (t + 0.01), &[&sub], -n, 0.0, t + 0.02);
        let (depth, point, tag) = match back {
            Some(c) => (
                t + 0.01 - c.t,
                c.point,
                c.tri.and_then(|i| source.get(i as usize)).map_or(face, |i| w.mesh.tags[*i as usize]),
            ),
            None => (t, m.bounds.center(), face),
        };
        Some(Way { depth: depth.max(0.0), normal: n, point, face: tag })
    }

    /// How far along `n` the object must go to be clear of one receiver.
    pub(super) fn exit_distance(&self, matrix: &DMat4, receiver: usize, n: DVec3) -> Option<f64> {
        let r = self.receivers.get(receiver)?;
        self.exit_along(&self.moving.at(matrix), r.ready(), n, f64::INFINITY, 0).map(|w| w.depth)
    }

    fn touching(&self, m: &MovingShape, w: &Ready, tol: f64, mut f: impl FnMut(u32, u32, Vec<DVec3>, f64)) {
        let limit = tol * tol;
        m.bvh.pairs(&w.bvh, limit, false, |a, b| {
            let (x, y) = (m.mesh.tri(a as usize), w.mesh.tri(b as usize));
            let n = w.mesh.normals[b as usize];
            let h = n.dot(y[0]);
            let mut poly = split(&x, n, h + tol, 0.0).1;
            if poly.len() >= 3 {
                poly = split(&poly, n, h - tol, 0.0).0;
            }
            for k in 0..3 {
                if poly.len() < 3 {
                    break;
                }
                let e = n.cross(y[(k + 1) % 3] - y[k]).normalize_or_zero();
                poly = split(&poly, e, e.dot(y[k]), 0.0).0;
            }
            for p in &mut poly {
                *p -= n * (p.dot(n) - h);
            }
            let area = if poly.len() >= 3 { hp_geom::polygon_area_vector(&poly).length() } else { 0.0 };
            if area > 1e-4 {
                f(a, b, poly, area);
            } else {
                let (d, _, q) = tri_tri(&x, &y);
                if d <= limit {
                    f(a, b, vec![q], 0.0);
                }
            }
            limit
        });
    }

    /// The exact area where the object touches one receiver. Empty when there is a gap; an
    /// overlap has no contact area but a [`BuriedPart::outline`].
    pub fn contact_area(&self, matrix: &DMat4, receiver: usize) -> ContactArea {
        let mut out = ContactArea::default();
        let Some(r) = self.receivers.get(receiver) else { return out };
        let m = self.moving.at(matrix);
        let mut points: Vec<DVec3> = Vec::new();
        self.touching(&m, r.ready(), self.levels.tolerance.max(1e-4), |_, _, poly, area| {
            if poly.len() >= 3 {
                out.area += area;
                out.polygons.push(poly);
            } else {
                points.extend(poly);
            }
        });
        for p in points {
            if out.points.len() >= 64 || out.points.iter().any(|q| q.distance_squared(p) < 0.01) {
                continue;
            }
            let covered = out.polygons.iter().any(|poly| {
                (1..poly.len() - 1).any(|k| closest_on_tri(p, &[poly[0], poly[k], poly[k + 1]]).distance_squared(p) < 0.01)
            });
            if !covered {
                out.points.push(p);
            }
        }
        out
    }

    /// The part of the object inside one receiver, cut at its surface (for the X-ray view).
    pub fn buried(&self, matrix: &DMat4, receiver: usize) -> BuriedPart {
        let mut out = BuriedPart::default();
        let Some(r) = self.receivers.get(receiver) else { return out };
        let w = r.ready();
        let m = self.moving.at(matrix);
        let fan = |poly: &[DVec3], out: &mut BuriedPart| {
            for k in 1..poly.len().saturating_sub(1) {
                if out.triangles.len() < MAX_BURIED {
                    out.triangles.push([poly[0], poly[k], poly[k + 1]]);
                } else {
                    out.approximate = true;
                }
            }
        };
        let mut cutters: HashMap<u32, Vec<u32>> = HashMap::new();
        m.bvh.pairs(&w.bvh, 0.0, false, |a, b| {
            if let Some(s) = cross_segment(&m.mesh.tri(a as usize), &w.mesh.tri(b as usize)) {
                out.outline.push(s);
                cutters.entry(a).or_default().push(b);
            }
            0.0
        });
        if !w.planes.is_empty() {
            m.bvh.query(&w.bvh.bounds(), |i| {
                let mut poly: Vec<DVec3> = m.mesh.tri(i as usize).to_vec();
                for (n, d, _) in &w.planes {
                    poly = split(&poly, *n, *d, 1e-9).1;
                    if poly.len() < 3 {
                        return;
                    }
                }
                fan(&poly, &mut out);
            });
            return out;
        }
        if out.outline.is_empty() && !self.pair(&m, receiver, r).is_some_and(|c| c.contained) {
            return out;
        }
        let far = m.bounds.size().length().max(1.0);
        let behind = |p: DVec3| w.nearest(p, far).is_some_and(|x| x.3 < 0.0 && x.0 > 1e-6);
        let region = w.bvh.bounds().expand(if r.kind == ReceiverKind::Displacement { far } else { 0.0 });
        m.bvh.query(&region, |i| {
            let mut pieces = vec![m.mesh.tri(i as usize).to_vec()];
            if let Some(list) = cutters.get(&i) {
                for (k, j) in list.iter().enumerate() {
                    if k >= MAX_SPLITS || pieces.len() >= 256 {
                        out.approximate = true;
                        break;
                    }
                    let y = w.mesh.tri(*j as usize);
                    let n = w.mesh.normals[*j as usize];
                    let yb = super::bvh::tri_box(&y).expand(1e-6);
                    let mut next = Vec::with_capacity(pieces.len() + 1);
                    for poly in pieces {
                        if !Aabb::from_points(poly.iter().copied()).intersects(&yb) {
                            next.push(poly);
                            continue;
                        }
                        let (f, b) = split(&poly, n, n.dot(y[0]), 1e-7);
                        next.extend([f, b].into_iter().filter(|p| p.len() >= 3));
                    }
                    pieces = next;
                }
            }
            for poly in pieces {
                let c = poly.iter().copied().sum::<DVec3>() / poly.len() as f64;
                if behind(c) {
                    fan(&poly, &mut out);
                }
            }
        });
        out
    }

    /// Moves the object from `matrix` along `dir` until it meets something. A surface it
    /// rests on or slides along does not stop it, nor does one it already overlaps when it
    /// moves out of it.
    pub fn cast(&self, matrix: &DMat4, dir: DVec3, max: f64) -> Option<CastHit> {
        self.cast_except(matrix, dir, max, &[])
    }

    /// Like [`ContactScene::cast`], going through the receivers of the listed objects.
    pub fn cast_except(&self, matrix: &DMat4, dir: DVec3, max: f64, ignore: &[ReceiverId]) -> Option<CastHit> {
        let d = dir.try_normalize().filter(|d| d.is_finite())?;
        let m = self.moving.at(matrix);
        if m.is_empty() || !(max >= 0.0) {
            return None;
        }
        let tol = self.levels.tolerance.max(1e-4);
        let mut lift = DVec3::ZERO;
        let mut skip: Vec<usize> = Vec::new();
        for (i, r) in self.near(&m.bounds.expand(tol * 2.0)) {
            if ignore.contains(&r.id) {
                continue;
            }
            let Some(c) = self.pair(&m, i, r) else { continue };
            if c.distance < -tol {
                skip.push(i);
            } else if c.distance <= tol * 2.0 {
                let along = c.normal.dot(d);
                if along < -0.02 {
                    let left = if c.distance > 1e-5 { c.distance / -along } else { 0.0 };
                    if left > max {
                        continue;
                    }
                    return Some(CastHit {
                        t: left,
                        point: c.on_receiver,
                        normal: c.normal,
                        receiver: i,
                        id: c.id,
                        kind: c.kind,
                        face: c.face,
                    });
                }
                if along < 0.02 && lift.dot(c.normal) < GRAZE_LIFT * 0.5 {
                    lift += c.normal * GRAZE_LIFT;
                }
            }
        }
        let path = swept(&m.bounds, d, max).expand(0.1);
        let mut best: Option<CastHit> = None;
        for (i, r) in self.near(&path) {
            if skip.contains(&i) || ignore.contains(&r.id) {
                continue;
            }
            let limit = best.map_or(max, |b| b.t);
            let w = r.ready();
            let (sub, source) = cut(&w.mesh, &w.bvh, &swept(&m.bounds, d, limit).expand(0.1));
            if sub.is_empty() {
                continue;
            }
            let Some(mut hit) = sweep(&m.mesh, lift, &[&sub], d, -tol, limit) else { continue };
            if lift != DVec3::ZERO
                && let Some(exact) = sweep(&m.mesh, DVec3::ZERO, &[&sub], d, (hit.t - 0.25).max(0.0), hit.t + 0.25)
                && exact.normal.dot(hit.normal) > 0.99
            {
                hit = exact;
            }
            if best.is_none_or(|b| hit.t < b.t) {
                let face = match hit.tri {
                    Some(t) => source.get(t as usize).map_or(0, |s| w.mesh.tags[*s as usize]),
                    None => w.nearest(hit.point, 1.0).map_or(0, |x| w.mesh.tags[x.2 as usize]),
                };
                best = Some(CastHit {
                    t: hit.t.max(0.0),
                    point: hit.point,
                    normal: hit.normal,
                    receiver: i,
                    id: r.id,
                    kind: r.kind,
                    face,
                });
            }
        }
        best
    }

    /// True when a brush (not one of `except`) has this point inside.
    pub fn inside_brush(&self, p: DVec3, except: &[ReceiverId]) -> bool {
        self.near(&Aabb { min: p, max: p }.expand(0.01))
            .any(|(_, r)| r.kind == ReceiverKind::Brush && !except.contains(&r.id) && r.ready().inside_planes(p))
    }

    /// The receivers whose box touches this one.
    pub fn receivers_in(&self, b: &Aabb) -> Vec<usize> {
        self.near(b).map(|(i, _)| i).collect()
    }

    /// The nearest receiving surface to a point.
    pub fn nearest_surface(&self, p: DVec3, max: f64) -> Option<SurfacePoint> {
        let mut best: Option<SurfacePoint> = None;
        for (i, r) in self.near(&Aabb { min: p, max: p }.expand(max)) {
            let limit = best.map_or(max, |b| b.distance);
            let w = r.ready();
            let Some((d, q, t, _)) = w.nearest(p, limit) else { continue };
            if best.is_none_or(|b| d < b.distance) {
                best = Some(SurfacePoint {
                    distance: d,
                    point: q,
                    normal: w.mesh.normals[t as usize],
                    receiver: i,
                    id: r.id,
                    kind: r.kind,
                    face: w.mesh.tags[t as usize],
                });
            }
        }
        best
    }

    /// The first receiving surface a ray meets.
    pub fn ray(&self, origin: DVec3, dir: DVec3, max: f64) -> Option<SurfacePoint> {
        let d = dir.try_normalize().filter(|d| d.is_finite())?;
        let seg = Aabb { min: origin, max: origin }.union(&Aabb { min: origin + d * max, max: origin + d * max }).expand(1e-3);
        let ray = hp_geom::Ray::new(origin, d);
        let mut best: Option<SurfacePoint> = None;
        for (i, r) in self.near(&seg) {
            let w = r.ready();
            w.bvh.query(&seg, |t| {
                let [a, b, c] = w.mesh.tri(t as usize);
                let Some(s) = hp_geom::ray_triangle(&ray, a, b, c, false) else { return };
                if s >= 0.0 && s <= max && best.is_none_or(|x| s < x.distance) {
                    best = Some(SurfacePoint {
                        distance: s,
                        point: origin + d * s,
                        normal: w.mesh.normals[t as usize],
                        receiver: i,
                        id: r.id,
                        kind: r.kind,
                        face: w.mesh.tags[t as usize],
                    });
                }
            });
        }
        best
    }
}
