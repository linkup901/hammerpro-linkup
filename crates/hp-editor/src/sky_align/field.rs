//! Triangles in a grid of square columns: fast heights at a point, and rays along the ground.

use glam::{DVec2, DVec3};
use hp_geom::{Aabb, Ray};

use super::scene::{Mat, Part};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Disp,
    Water,
    Brush,
    /// The surface of a large model of the sky room (a mountain).
    Model,
    /// A visible brush face that is no ground (walls, ceilings).
    Wall,
    /// A tools/toolsskybox face.
    Sky,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Tri {
    pub p: [DVec3; 3],
    pub kind: Kind,
    /// Index into the tiles, brushes or props of the part, by kind.
    pub src: u32,
}

impl Tri {
    pub fn normal(&self) -> DVec3 {
        (self.p[1] - self.p[0]).cross(self.p[2] - self.p[0]).normalize_or_zero()
    }

    /// Height of the triangle's plane at `q` when `q` is inside its outline.
    pub fn z_at(&self, q: DVec2) -> Option<f64> {
        let [a, b, c] = self.p;
        let (ax, ay) = (a.x - q.x, a.y - q.y);
        let (bx, by) = (b.x - q.x, b.y - q.y);
        let (cx, cy) = (c.x - q.x, c.y - q.y);
        let w0 = bx * cy - by * cx;
        let w1 = cx * ay - cy * ax;
        let w2 = ax * by - ay * bx;
        let s = w0 + w1 + w2;
        if s.abs() < 1e-9 {
            return None;
        }
        let e = -1e-9 * s.abs().max(1.0);
        let ok = if s > 0.0 { w0 >= e && w1 >= e && w2 >= e } else { w0 <= -e && w1 <= -e && w2 <= -e };
        ok.then(|| (w0 * a.z + w1 * b.z + w2 * c.z) / s)
    }
}

/// The triangles of `part`, moved by `f`.
pub(super) fn triangles(part: &Part, f: impl Fn(DVec3) -> DVec3) -> Vec<Tri> {
    let mut out = Vec::new();
    for (i, t) in part.tiles.iter().enumerate() {
        let up = t.mesh.face_normal.z;
        for k in t.mesh.indices.chunks_exact(3) {
            let g = |j: usize| t.mesh.positions.get(k[j] as usize).copied();
            let (Some(a), Some(b), Some(c)) = (g(0), g(1), g(2)) else { continue };
            let kind = if up > 0.05 { Kind::Disp } else { Kind::Wall };
            out.push(Tri { p: [f(a), f(b), f(c)], kind, src: i as u32 });
        }
    }
    for (i, b) in part.brushes.iter().enumerate() {
        for (face, mat) in b.geom.faces.iter().zip(&b.mats) {
            let up = face.plane.normal.z > 0.1;
            let kind = match mat {
                Mat::None => continue,
                Mat::Sky => Kind::Sky,
                Mat::Water if up => Kind::Water,
                Mat::Solid if up => Kind::Brush,
                _ => Kind::Wall,
            };
            for k in face.triangles() {
                let g = |j: usize| face.vertices.get(k[j]).copied();
                let (Some(a), Some(b), Some(c)) = (g(0), g(1), g(2)) else { continue };
                out.push(Tri { p: [f(a), f(b), f(c)], kind, src: i as u32 });
            }
        }
    }
    out
}

/// Ground under a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Ground {
    pub z: f64,
    pub tri: u32,
    pub kind: Kind,
}

pub(super) struct Field {
    pub tris: Vec<Tri>,
    pub bounds: Aabb,
    org: DVec2,
    cell: f64,
    nx: usize,
    ny: usize,
    start: Vec<u32>,
    items: Vec<u32>,
}

const MAX_SIDE: f64 = 512.0;

impl Field {
    pub fn new(tris: Vec<Tri>, cell: f64) -> Self {
        let mut bounds = Aabb::EMPTY;
        for t in &tris {
            for p in t.p {
                bounds.extend(p);
            }
        }
        if bounds.is_empty() {
            return Self { tris, bounds, org: DVec2::ZERO, cell: 1.0, nx: 0, ny: 0, start: vec![0], items: Vec::new() };
        }
        let size = bounds.size();
        let cell = cell.max(size.x / MAX_SIDE).max(size.y / MAX_SIDE).max(1e-3);
        let (nx, ny) = ((size.x / cell) as usize + 1, (size.y / cell) as usize + 1);
        let org = bounds.min.truncate();
        let range = |t: &Tri| {
            let lo = t.p[0].min(t.p[1]).min(t.p[2]).truncate() - org;
            let hi = t.p[0].max(t.p[1]).max(t.p[2]).truncate() - org;
            let i = |v: f64, n: usize| ((v / cell).max(0.0) as usize).min(n - 1);
            (i(lo.x, nx), i(hi.x, nx), i(lo.y, ny), i(hi.y, ny))
        };
        let mut start = vec![0u32; nx * ny + 1];
        for t in &tris {
            let (x0, x1, y0, y1) = range(t);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    start[y * nx + x + 1] += 1;
                }
            }
        }
        for i in 1..start.len() {
            start[i] += start[i - 1];
        }
        let mut at = start.clone();
        let mut items = vec![0u32; start[nx * ny] as usize];
        for (k, t) in tris.iter().enumerate() {
            let (x0, x1, y0, y1) = range(t);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let slot = &mut at[y * nx + x];
                    items[*slot as usize] = k as u32;
                    *slot += 1;
                }
            }
        }
        Self { tris, bounds, org, cell, nx, ny, start, items }
    }

    fn bin(&self, q: DVec2) -> &[u32] {
        let r = (q - self.org) / self.cell;
        if self.nx == 0 || r.x < 0.0 || r.y < 0.0 || r.x >= self.nx as f64 || r.y >= self.ny as f64 {
            return &[];
        }
        let i = r.y as usize * self.nx + r.x as usize;
        &self.items[self.start[i] as usize..self.start[i + 1] as usize]
    }

    /// Every surface in the column of `q`.
    pub fn column(&self, q: DVec2) -> impl Iterator<Item = Ground> + '_ {
        self.bin(q).iter().filter_map(move |&k| {
            let t = &self.tris[k as usize];
            t.z_at(q).map(|z| Ground { z, tri: k, kind: t.kind })
        })
    }

    /// The ground at `q`: the highest displacement, else the highest other surface that faces up and is not
    /// above `ceiling` (water too: see [`Field::water`] for what floats on the ground).
    pub fn ground(&self, q: DVec2, ceiling: f64) -> Option<Ground> {
        let mut terrain: Option<Ground> = None;
        let mut other: Option<Ground> = None;
        for g in self.column(q) {
            let slot = match g.kind {
                Kind::Disp => &mut terrain,
                Kind::Brush | Kind::Model | Kind::Water if g.z <= ceiling => &mut other,
                _ => continue,
            };
            if slot.is_none_or(|s| g.z > s.z) {
                *slot = Some(g);
            }
        }
        terrain.or(other)
    }

    /// The highest water surface at `q`.
    pub fn water(&self, q: DVec2) -> Option<Ground> {
        self.column(q).filter(|g| g.kind == Kind::Water).max_by(|a, b| a.z.total_cmp(&b.z))
    }

    /// True when a tools/toolsskybox face lies above `z` in the column.
    pub fn sky_above(&self, q: DVec2, z: f64) -> bool {
        self.column(q).any(|g| g.kind == Kind::Sky && g.z > z)
    }

    /// The first surface a ray meets within `max`.
    pub fn ray(&self, from: DVec3, dir: DVec3, max: f64) -> Option<(f64, Kind)> {
        let flat = dir.truncate().length();
        if flat < 1e-6 || self.nx == 0 {
            return None;
        }
        let ray = Ray::new(from, dir);
        let step = self.cell * 0.5 / flat;
        let mut best: Option<(f64, Kind)> = None;
        let mut t = 0.0;
        let mut last = usize::MAX;
        while t <= max + step {
            // Two steps past a hit, every column the hit can be in has been looked at.
            if best.is_some_and(|b| t > b.0 + 2.0 * step) {
                break;
            }
            let p = from + dir * t;
            for side in [DVec2::ZERO, DVec2::new(self.cell * 0.5, 0.0), DVec2::new(0.0, self.cell * 0.5)] {
                let bin = self.bin(p.truncate() + side);
                if side == DVec2::ZERO {
                    if bin.as_ptr() as usize == last {
                        break;
                    }
                    last = bin.as_ptr() as usize;
                }
                for &k in bin {
                    let tri = &self.tris[k as usize];
                    if let Some(h) = hp_geom::ray_triangle(&ray, tri.p[0], tri.p[1], tri.p[2], false)
                        && h > 1e-6
                        && h <= max
                        && best.is_none_or(|b| h < b.0)
                    {
                        best = Some((h, tri.kind));
                    }
                }
            }
            t += step;
        }
        best
    }
}
