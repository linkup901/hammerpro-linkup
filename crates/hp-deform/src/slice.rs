//! Crack-free planar slicing of an indexed triangle mesh across one axis.
//!
//! * Vertices are welded by exact position into position ids; corners keep their own vertex
//!   (hard edges, UV seams and material borders stay split).
//! * Each plane cuts a *position edge* (pair of position ids) once: the new position is computed
//!   from that edge alone and shared through a hash map, so faces on both sides of a seam get the
//!   same point and no crack or T-junction can appear (every crossing triangle is split along the
//!   whole plane).
//! * Each split corner pair gets its own new vertex with attributes lerped from its own endpoints
//!   at the same t ([`SliceVertex::lerp`]).
//! * Vertices closer to a plane than `snap` count as lying on it: no sliver triangles.
//! * A triangle crossing planes is cut by all of them at once: the part between two neighbouring
//!   planes is a convex polygon fanned into triangles. Winding and the group are kept.

use std::collections::HashMap;

use glam::DVec3;

pub trait SliceVertex: Clone {
    fn pos(&self) -> DVec3;
    /// The vertex at `t` from `self` to `other`, placed at `pos` (lerp attributes, renormalize).
    fn lerp(&self, other: &Self, t: f64, pos: DVec3) -> Self;
}

#[derive(Clone, Debug, PartialEq)]
pub struct SliceMesh<V> {
    pub verts: Vec<V>,
    pub tris: Vec<[u32; 3]>,
    /// Per triangle group (material, part...), carried to the pieces.
    pub groups: Vec<u32>,
}

impl<V> Default for SliceMesh<V> {
    fn default() -> Self {
        Self { verts: Vec::new(), tris: Vec::new(), groups: Vec::new() }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SliceStats {
    pub split_triangles: usize,
    pub new_positions: usize,
    pub new_vertices: usize,
}

/// Slices `mesh` with planes `dot(p, axis) = x` for each x in `planes` (`axis` a unit vector).
///
/// All planes are applied to a triangle at once: its outline gets every crossing point (shared per
/// position edge and plane), the part between two neighbouring planes is a convex polygon made of the
/// outline points inside that slab, and it is fanned into triangles. A long triangle crossing k slabs
/// becomes about 2k triangles (no fans growing plane after plane).
pub fn slice<V: SliceVertex>(mesh: &SliceMesh<V>, axis: DVec3, planes: &[f64], snap: f64) -> (SliceMesh<V>, SliceStats) {
    let mut out = SliceMesh { verts: mesh.verts.clone(), tris: Vec::with_capacity(mesh.tris.len()), groups: Vec::new() };
    let mut stats = SliceStats::default();
    let mut sorted: Vec<f64> = planes.iter().copied().filter(|x| x.is_finite()).collect();
    sorted.sort_by(f64::total_cmp);
    sorted.dedup();
    // Position ids by exact bits.
    let pkey = |p: DVec3| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
    let mut ids: HashMap<[u64; 3], u32> = HashMap::new();
    let mut pid: Vec<u32> = Vec::with_capacity(out.verts.len());
    let mut ppos: Vec<DVec3> = Vec::new();
    for v in &out.verts {
        let p = v.pos();
        let next = ppos.len() as u32;
        let id = *ids.entry(pkey(p)).or_insert(next);
        if id == next {
            ppos.push(p);
        }
        pid.push(id);
    }
    // New position per (position edge, plane); new vertex per (vertex edge, plane).
    let mut pos_cut: HashMap<(u32, u32, usize), u32> = HashMap::new();
    let mut vert_cut: HashMap<(u32, u32, usize), u32> = HashMap::new();
    for (ti, t) in mesh.tris.iter().enumerate() {
        let g = mesh.groups.get(ti).copied().unwrap_or(0);
        if t.iter().any(|&i| i as usize >= mesh.verts.len()) {
            continue;
        }
        let d = t.map(|i| ppos[pid[i as usize] as usize].dot(axis));
        let (lo, hi) = (d[0].min(d[1]).min(d[2]), d[0].max(d[1]).max(d[2]));
        let first = sorted.partition_point(|x| *x <= lo + snap);
        let last = sorted.partition_point(|x| *x < hi - snap);
        if first >= last {
            out.tris.push(*t);
            out.groups.push(g);
            continue;
        }
        stats.split_triangles += 1;
        let inner = &sorted[first..last];
        // Outline: each corner, then the crossings of its edge toward the next corner, in order.
        let mut ring: Vec<(u32, f64)> = Vec::with_capacity(3 + 2 * inner.len());
        for k in 0..3 {
            let (va, vb) = (t[k], t[(k + 1) % 3]);
            let (da, db) = (d[k], d[(k + 1) % 3]);
            ring.push((va, da));
            let mut cross: Vec<usize> = (first..last)
                .filter(|&j| {
                    let x = sorted[j];
                    (da - x).abs() > snap && (db - x).abs() > snap && ((da < x) != (db < x))
                })
                .collect();
            if db < da {
                cross.reverse();
            }
            for j in cross {
                let x = sorted[j];
                let (ka, kb) = (va.min(vb), va.max(vb));
                let v = if let Some(&v) = vert_cut.get(&(ka, kb, j)) {
                    v
                } else {
                    let (pa, pb) = (pid[va as usize], pid[vb as usize]);
                    // Orient by position (not by id): the same edge cuts to the same bits anywhere.
                    let (lo_p, hi_p) = if pkey(ppos[pa as usize]) <= pkey(ppos[pb as usize]) { (pa, pb) } else { (pb, pa) };
                    let p0 = ppos[lo_p as usize];
                    let p1 = ppos[hi_p as usize];
                    let d0 = p0.dot(axis) - x;
                    let d1 = p1.dot(axis) - x;
                    let t_edge = (d0 / (d0 - d1)).clamp(0.0, 1.0);
                    let np = *pos_cut.entry((pa.min(pb), pa.max(pb), j)).or_insert_with(|| {
                        let mut p = p0 + (p1 - p0) * t_edge;
                        p += axis * (x - p.dot(axis));
                        ppos.push(p);
                        stats.new_positions += 1;
                        (ppos.len() - 1) as u32
                    });
                    let pos = ppos[np as usize];
                    let tv = if pa == lo_p { t_edge } else { 1.0 - t_edge };
                    let nv = out.verts[va as usize].lerp(&out.verts[vb as usize], tv, pos);
                    out.verts.push(nv);
                    pid.push(np);
                    stats.new_vertices += 1;
                    let idx = (out.verts.len() - 1) as u32;
                    vert_cut.insert((ka, kb, j), idx);
                    idx
                };
                ring.push((v, x));
            }
        }
        // Slabs: below the first inner plane, between planes, above the last.
        for s in 0..=inner.len() {
            let a = if s == 0 { f64::NEG_INFINITY } else { inner[s - 1] - snap };
            let b = if s == inner.len() { f64::INFINITY } else { inner[s] + snap };
            let poly: Vec<u32> = ring.iter().filter(|(_, dv)| *dv >= a && *dv <= b).map(|(v, _)| *v).collect();
            if poly.len() < 3 {
                continue;
            }
            for k in 1..poly.len() - 1 {
                out.tris.push([poly[0], poly[k], poly[k + 1]]);
                out.groups.push(g);
            }
        }
    }
    (out, stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec2;

    #[derive(Clone, Debug, PartialEq)]
    struct V {
        p: DVec3,
        uv: DVec2,
    }

    impl SliceVertex for V {
        fn pos(&self) -> DVec3 {
            self.p
        }
        fn lerp(&self, o: &Self, t: f64, pos: DVec3) -> Self {
            V { p: pos, uv: self.uv.lerp(o.uv, t) }
        }
    }

    /// Box 4 x 100 x 4, each face with its own 4 vertices (hard edges, own UVs).
    fn cube() -> SliceMesh<V> {
        let c = |x: f64, y: f64, z: f64| DVec3::new(x * 2.0, y * 50.0, z * 2.0);
        let faces = [
            [c(-1., -1., -1.), c(1., -1., -1.), c(1., -1., 1.), c(-1., -1., 1.)],
            [c(-1., 1., -1.), c(-1., 1., 1.), c(1., 1., 1.), c(1., 1., -1.)],
            [c(-1., -1., -1.), c(-1., 1., -1.), c(1., 1., -1.), c(1., -1., -1.)],
            [c(1., -1., -1.), c(1., 1., -1.), c(1., 1., 1.), c(1., -1., 1.)],
            [c(1., -1., 1.), c(1., 1., 1.), c(-1., 1., 1.), c(-1., -1., 1.)],
            [c(-1., -1., 1.), c(-1., 1., 1.), c(-1., 1., -1.), c(-1., -1., -1.)],
        ];
        let mut m = SliceMesh::default();
        for (fi, f) in faces.iter().enumerate() {
            let b = m.verts.len() as u32;
            for (i, p) in f.iter().enumerate() {
                m.verts.push(V { p: *p, uv: DVec2::new(i as f64, fi as f64) });
            }
            m.tris.push([b, b + 1, b + 2]);
            m.tris.push([b, b + 2, b + 3]);
            m.groups.extend([fi as u32, fi as u32]);
        }
        m
    }

    fn area(m: &SliceMesh<V>) -> f64 {
        m.tris
            .iter()
            .map(|t| {
                let p = t.map(|i| m.verts[i as usize].p);
                (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5
            })
            .sum()
    }

    /// Every position edge is used by exactly two triangle sides (closed, no T-junction).
    fn watertight(m: &SliceMesh<V>) -> bool {
        let key = |p: DVec3| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
        let mut edges: HashMap<([u64; 3], [u64; 3]), i32> = HashMap::new();
        for t in &m.tris {
            for i in 0..3 {
                let a = key(m.verts[t[i] as usize].p);
                let b = key(m.verts[t[(i + 1) % 3] as usize].p);
                *edges.entry((a, b)).or_default() += 1;
                *edges.entry((b, a)).or_default() -= 1;
            }
        }
        edges.values().all(|c| *c == 0)
    }

    #[test]
    fn slicing_keeps_the_surface_closed_and_area_equal() {
        let m = cube();
        assert!(watertight(&m));
        let planes: Vec<f64> = (-9..=9).map(|i| i as f64 * 5.0).collect();
        let (s, stats) = slice(&m, DVec3::Y, &planes, 1e-4);
        assert!(watertight(&s), "no cracks");
        assert!((area(&s) - area(&m)).abs() < 1e-6);
        assert!(s.tris.len() > 12 + 19 * 8);
        // The 4 box edges are hard: each cut point there has two vertices (one per face), one position.
        assert!(stats.new_vertices > stats.new_positions);
        let on_edge = s.verts.iter().filter(|v| v.p.y == 0.0 && v.p.x.abs() == 2.0 && v.p.z.abs() == 2.0).count();
        assert_eq!(on_edge, 8);
        assert_eq!(s.groups.len(), s.tris.len());
        // Winding kept: all normals still point outward.
        for t in &s.tris {
            let p = t.map(|i| s.verts[i as usize].p);
            let n = (p[1] - p[0]).cross(p[2] - p[0]);
            let c = (p[0] + p[1] + p[2]) / 3.0;
            assert!(n.dot(c) > 0.0);
        }
    }

    #[test]
    fn uvs_are_lerped_per_corner_and_slivers_snap() {
        let m = cube();
        let (s, _) = slice(&m, DVec3::Y, &[0.0], 1e-4);
        // Face 2 (z = -2): corners 0 (y=-50, uv x 0) and 1 (y=50, uv x 1): cut at the middle.
        assert!(s.verts.iter().any(|v| v.p.y == 0.0 && v.uv == DVec2::new(0.5, 2.0)));
        // Plane 0.00001 from the end ring with snap 0.001: nothing is split.
        let (s2, stats) = slice(&m, DVec3::Y, &[49.99999], 1e-3);
        assert_eq!(stats.split_triangles, 0);
        assert_eq!(s2.tris.len(), 12);
    }

    #[test]
    fn many_planes_give_strips_not_fans() {
        // A long box face of 2 triangles cut by 13 planes: about 4 triangles per strip, not hundreds.
        let (s, _) = slice(&cube(), DVec3::Y, &(1..=13).map(|i| -50.0 + 100.0 * f64::from(i) / 14.0).collect::<Vec<_>>(), 1e-4);
        assert_eq!(s.tris.len(), 220);
        assert!(watertight(&s));
    }
}
