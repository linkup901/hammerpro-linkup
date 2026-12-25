use glam::DVec3;
use hp_geom::Aabb;

use crate::mesh::TriMesh;

const LEAF: usize = 4;

#[derive(Clone, Debug)]
struct Node {
    bounds: Aabb,
    /// First child (the second one follows it), or the first item of a leaf.
    first: u32,
    /// 0 for an inner node.
    count: u32,
}

/// A box tree over the triangles of one mesh.
#[derive(Clone, Debug, Default)]
pub struct Bvh {
    nodes: Vec<Node>,
    items: Vec<u32>,
}

pub(super) fn tri_box(t: &[DVec3; 3]) -> Aabb {
    Aabb { min: t[0].min(t[1]).min(t[2]), max: t[0].max(t[1]).max(t[2]) }
}

/// Shortest distance between two boxes, squared.
pub(super) fn box_gap2(a: &Aabb, b: &Aabb) -> f64 {
    let d = (b.min - a.max).max(a.min - b.max).max(DVec3::ZERO);
    d.length_squared()
}

pub(super) fn point_gap2(a: &Aabb, p: DVec3) -> f64 {
    (a.min - p).max(p - a.max).max(DVec3::ZERO).length_squared()
}

impl Bvh {
    pub fn build(mesh: &TriMesh) -> Self {
        let n = mesh.tris.len();
        if n == 0 {
            return Self::default();
        }
        let boxes: Vec<Aabb> = (0..n).map(|i| tri_box(&mesh.tri(i))).collect();
        let mids: Vec<DVec3> = boxes.iter().map(|b| (b.min + b.max) * 0.5).collect();
        let mut items: Vec<u32> = (0..n as u32).collect();
        let mut nodes = vec![Node { bounds: Aabb::EMPTY, first: 0, count: n as u32 }];
        let mut stack = vec![0usize];
        while let Some(k) = stack.pop() {
            let (first, count) = (nodes[k].first as usize, nodes[k].count as usize);
            let slice = &mut items[first..first + count];
            let mut b = Aabb::EMPTY;
            let (mut lo, mut hi) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
            for &i in slice.iter() {
                b.min = b.min.min(boxes[i as usize].min);
                b.max = b.max.max(boxes[i as usize].max);
                lo = lo.min(mids[i as usize]);
                hi = hi.max(mids[i as usize]);
            }
            nodes[k].bounds = b;
            if count <= LEAF {
                continue;
            }
            let axis = (hi - lo).max_position();
            let half = count / 2;
            slice.select_nth_unstable_by(half, |x, y| mids[*x as usize][axis].total_cmp(&mids[*y as usize][axis]));
            let child = nodes.len();
            nodes.push(Node { bounds: Aabb::EMPTY, first: first as u32, count: half as u32 });
            nodes.push(Node { bounds: Aabb::EMPTY, first: (first + half) as u32, count: (count - half) as u32 });
            nodes[k].first = child as u32;
            nodes[k].count = 0;
            stack.push(child);
            stack.push(child + 1);
        }
        Self { nodes, items }
    }

    /// The same tree for triangles that were only shifted.
    pub fn shifted(&self, d: DVec3) -> Self {
        let mut out = self.clone();
        for n in &mut out.nodes {
            n.bounds.min += d;
            n.bounds.max += d;
        }
        out
    }

    /// The same tree for the same triangles at other places (one pass over the vertices).
    pub fn refit(&self, mesh: &TriMesh) -> Self {
        let mut out = self.clone();
        for k in (0..out.nodes.len()).rev() {
            let (first, count) = (out.nodes[k].first as usize, out.nodes[k].count as usize);
            out.nodes[k].bounds = if count == 0 {
                out.nodes[first].bounds.union(&out.nodes[first + 1].bounds)
            } else {
                out.items[first..first + count]
                    .iter()
                    .map(|i| tri_box(&mesh.tri(*i as usize)))
                    .reduce(|a, b| a.union(&b))
                    .unwrap_or(Aabb::EMPTY)
            };
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn bounds(&self) -> Aabb {
        self.nodes.first().map_or(Aabb::EMPTY, |n| n.bounds)
    }

    /// Calls `f` for every triangle whose leaf box touches `region`.
    pub fn query(&self, region: &Aabb, mut f: impl FnMut(u32)) {
        if self.nodes.is_empty() {
            return;
        }
        let mut stack = vec![0u32];
        while let Some(k) = stack.pop() {
            let n = &self.nodes[k as usize];
            if box_gap2(&n.bounds, region) > 0.0 {
                continue;
            }
            if n.count == 0 {
                stack.push(n.first);
                stack.push(n.first + 1);
            } else {
                for i in &self.items[n.first as usize..(n.first + n.count) as usize] {
                    f(*i);
                }
            }
        }
    }

    /// Visits triangles near a point, nearest boxes first, while `limit2()` allows it.
    /// `f` gets a triangle and returns the new squared limit.
    pub fn nearest(&self, p: DVec3, mut limit2: f64, mut f: impl FnMut(u32) -> f64) {
        if self.nodes.is_empty() {
            return;
        }
        let mut stack = vec![(point_gap2(&self.nodes[0].bounds, p), 0u32)];
        while let Some((d, k)) = stack.pop() {
            if d > limit2 {
                continue;
            }
            let n = &self.nodes[k as usize];
            if n.count == 0 {
                let (a, b) = (n.first, n.first + 1);
                let da = point_gap2(&self.nodes[a as usize].bounds, p);
                let db = point_gap2(&self.nodes[b as usize].bounds, p);
                if da <= db {
                    stack.push((db, b));
                    stack.push((da, a));
                } else {
                    stack.push((da, a));
                    stack.push((db, b));
                }
            } else {
                for i in &self.items[n.first as usize..(n.first + n.count) as usize] {
                    limit2 = f(*i);
                }
            }
        }
    }

    /// Visits pairs of triangles of two trees whose boxes are within `limit2` (squared) of
    /// each other, nearest first. `f` returns the new squared limit; a pair at exactly the
    /// limit is skipped, so ties do not multiply.
    pub fn pairs(&self, other: &Bvh, mut limit2: f64, strict: bool, mut f: impl FnMut(u32, u32) -> f64) {
        if self.nodes.is_empty() || other.nodes.is_empty() {
            return;
        }
        let mut stack = vec![(box_gap2(&self.nodes[0].bounds, &other.nodes[0].bounds), 0u32, 0u32)];
        while let Some((d, i, j)) = stack.pop() {
            if d > limit2 || (strict && d >= limit2) {
                continue;
            }
            let (a, b) = (&self.nodes[i as usize], &other.nodes[j as usize]);
            if a.count > 0 && b.count > 0 {
                for x in &self.items[a.first as usize..(a.first + a.count) as usize] {
                    for y in &other.items[b.first as usize..(b.first + b.count) as usize] {
                        limit2 = f(*x, *y);
                    }
                }
                continue;
            }
            let split_a = b.count > 0
                || (a.count == 0 && a.bounds.size().length_squared() >= b.bounds.size().length_squared());
            let kids = if split_a { [(a.first, j), (a.first + 1, j)] } else { [(i, b.first), (i, b.first + 1)] };
            let gap = |(x, y): (u32, u32)| box_gap2(&self.nodes[x as usize].bounds, &other.nodes[y as usize].bounds);
            let (g0, g1) = (gap(kids[0]), gap(kids[1]));
            if g0 <= g1 {
                stack.push((g1, kids[1].0, kids[1].1));
                stack.push((g0, kids[0].0, kids[0].1));
            } else {
                stack.push((g0, kids[0].0, kids[0].1));
                stack.push((g1, kids[1].0, kids[1].1));
            }
        }
    }
}
