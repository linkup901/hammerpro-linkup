//! The two grounds in world units, the outline of the playable ground and the models of the sky room: what
//! both the analysis and the repairs look at.

use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use glam::{DVec2, DVec3};
use hp_geom::Aabb;
use rayon::prelude::*;

use super::field::{Field, Ground, Kind, Tri, triangles};
use super::scene::{SkyProp, SkyScene};
use super::{ShapeFn, SkyAlignError, SkyAlignOptions};

/// A model reduced to what the checks need.
#[derive(Clone, Debug)]
pub(super) struct Shape {
    pub verts: Vec<DVec3>,
    pub tris: Vec<[DVec3; 3]>,
}

/// A sky prop in world units.
#[derive(Clone, Debug)]
pub(super) struct Body {
    pub bounds: Aabb,
    /// Points of its base, spread over the footprint.
    pub base: Vec<DVec3>,
}

/// The largest side of the outline grid, in cells.
const MAX_CELLS: f64 = 640.0;
/// A hole in the playable ground from this size on is "outside" (a lake or a mountain left to the 3D sky).
const COURTYARD: f64 = 1024.0;

pub(super) struct Grid {
    pub org: DVec2,
    pub cell: f64,
    pub nx: usize,
    pub ny: usize,
    /// Height of the playable ground, NaN where there is none.
    pub ground: Vec<f64>,
    pub inside: Vec<bool>,
    /// Not inside, and seen from the map's edge.
    pub outside: Vec<bool>,
}

impl Grid {
    pub fn center(&self, i: usize) -> DVec2 {
        self.org + DVec2::new((i % self.nx) as f64 + 0.5, (i / self.nx) as f64 + 0.5) * self.cell
    }

    pub fn index(&self, q: DVec2) -> Option<usize> {
        let r = (q - self.org) / self.cell;
        (r.x >= 0.0 && r.y >= 0.0 && r.x < self.nx as f64 && r.y < self.ny as f64)
            .then(|| r.y as usize * self.nx + r.x as usize)
    }

    pub fn is_inside(&self, q: DVec2) -> bool {
        self.index(q).is_some_and(|i| self.inside[i])
    }

    /// Cells around `i`, within `r` cells.
    pub fn around(&self, i: usize, r: isize) -> impl Iterator<Item = (isize, isize, usize)> + '_ {
        let (x, y) = ((i % self.nx) as isize, (i / self.nx) as isize);
        (-r..=r).flat_map(move |dy| (-r..=r).map(move |dx| (dx, dy))).filter_map(move |(dx, dy)| {
            let (u, v) = (x + dx, y + dy);
            (u >= 0 && v >= 0 && u < self.nx as isize && v < self.ny as isize)
                .then(|| (dx, dy, v as usize * self.nx + u as usize))
        })
    }

    /// Inside, and not next to the outline.
    pub fn deep(&self, q: DVec2) -> bool {
        self.index(q).is_some_and(|i| self.inside[i] && self.around(i, 1).all(|(_, _, k)| self.inside[k]))
    }
}

pub(super) struct Work {
    pub world: Field,
    pub sky: Field,
    pub grid: Grid,
    /// The map has a tools/toolsskybox ceiling: only ground under it counts.
    pub shell: bool,
    /// Sky room brushes above this are no ground.
    pub ceiling: f64,
    /// Per sky prop: its shape in world units (None: the model could not be read).
    pub bodies: Vec<Option<Body>>,
    /// Props that are ground themselves (mountain models).
    pub is_ground: Vec<bool>,
}

fn shapes_of(props: &[SkyProp], shapes: ShapeFn<'_>) -> HashMap<(String, u32), Option<Arc<Shape>>> {
    let mut keys: Vec<(String, u32)> = props.iter().map(|p| (p.model.clone(), p.body)).collect();
    keys.sort();
    keys.dedup();
    keys.into_par_iter()
        .map(|k| {
            let s = shapes(&k.0, k.1).filter(|s| !s.tris.is_empty()).map(|s| {
                let mut verts: Vec<DVec3> = s.tris.iter().flatten().copied().filter(|v| v.is_finite()).collect();
                verts.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)).then(a.z.total_cmp(&b.z)));
                verts.dedup();
                Arc::new(Shape { verts, tris: s.tris })
            });
            (k, s)
        })
        .collect()
}

fn body_of(scene: &SkyScene, p: &SkyProp, s: &Shape) -> Option<Body> {
    let pts: Vec<DVec3> =
        s.verts.iter().map(|v| scene.space.to_world(p.origin + p.rot * (*v * p.scale))).collect();
    let bounds = Aabb::from_points(pts.iter().copied());
    if bounds.is_empty() {
        return None;
    }
    let band = bounds.min.z + bounds.size().z * 0.05 + 1e-6;
    let low: Vec<DVec3> = pts.into_iter().filter(|v| v.z <= band).collect();
    let mut base: Vec<DVec3> = Vec::new();
    for k in 0..12 {
        let a = f64::from(k) * std::f64::consts::TAU / 12.0;
        let d = DVec3::new(a.cos(), a.sin(), 0.0);
        if let Some(v) = low.iter().copied().max_by(|x, y| x.dot(d).total_cmp(&y.dot(d)))
            && !base.contains(&v)
        {
            base.push(v);
        }
    }
    Some(Body { bounds, base })
}

/// A wide model with a mostly closed top is ground (a mountain, a baked terrain), not a thing on the ground.
fn ground_model(b: &Body, tris: &[[DVec3; 3]]) -> bool {
    let size = b.bounds.size();
    if size.x.max(size.y) < 2048.0 {
        return false;
    }
    let up: f64 = tris
        .iter()
        .map(|t| (t[1] - t[0]).cross(t[2] - t[0]))
        .filter(|n| n.z.abs() > 0.3 * n.length())
        .map(|n| n.z.abs() * 0.5)
        .sum();
    up > 0.3 * size.x * size.y
}

fn check(cancel: &AtomicBool) -> Result<(), SkyAlignError> {
    if cancel.load(Ordering::Relaxed) { Err(SkyAlignError::Cancelled) } else { Ok(()) }
}

impl Work {
    pub fn build(
        scene: &SkyScene,
        opts: &SkyAlignOptions,
        shapes: ShapeFn<'_>,
        cancel: &AtomicBool,
    ) -> Result<Self, SkyAlignError> {
        let bodies: Vec<Option<(Body, Arc<Shape>)>> = if opts.props {
            let map = shapes_of(&scene.props, shapes);
            check(cancel)?;
            scene
                .props
                .par_iter()
                .map(|p| {
                    let s = map.get(&(p.model.clone(), p.body))?.clone()?;
                    Some((body_of(scene, p, &s)?, s))
                })
                .collect()
        } else {
            vec![None; scene.props.len()]
        };
        check(cancel)?;
        let (mut sky, world) = rayon::join(
            || triangles(&scene.sky, |p| scene.space.to_world(p)),
            || triangles(&scene.world, |p| p),
        );
        let mut is_ground = vec![false; scene.props.len()];
        for (i, b) in bodies.iter().enumerate() {
            let Some((b, s)) = b else { continue };
            let p = &scene.props[i];
            if b.bounds.size().truncate().max_element() < 2048.0 {
                continue;
            }
            let at = |v: DVec3| scene.space.to_world(p.origin + p.rot * (v * p.scale));
            let tris: Vec<[DVec3; 3]> = s.tris.iter().map(|t| t.map(at)).collect();
            if ground_model(b, &tris) {
                is_ground[i] = true;
                sky.extend(tris.into_iter().map(|p| Tri { p, kind: Kind::Model, src: i as u32 }));
            }
        }
        check(cancel)?;
        let has_ground = world.iter().any(|t| matches!(t.kind, Kind::Disp | Kind::Water | Kind::Brush));
        if !has_ground {
            return Err(SkyAlignError::NoWorldGround);
        }
        let shell = world.iter().any(|t| t.kind == Kind::Sky && t.normal().z.abs() > 0.5);
        let (world, sky) =
            rayon::join(|| Field::new(world, opts.edge_step), || Field::new(sky, opts.edge_step));
        check(cancel)?;
        let grid = outline(&world, shell, opts);
        check(cancel)?;
        let ceiling = world.bounds.max.z;
        let bodies = bodies.into_iter().map(|b| b.map(|(b, _)| b)).collect();
        Ok(Self { world, sky, grid, shell, ceiling, bodies, is_ground })
    }

    /// The playable ground at `q`.
    pub fn world_ground(&self, q: DVec2) -> Option<Ground> {
        playable(&self.world, self.shell, q)
    }

    pub fn sky_ground(&self, q: DVec2) -> Option<Ground> {
        self.sky.ground(q, self.ceiling)
    }
}

fn playable(world: &Field, shell: bool, q: DVec2) -> Option<Ground> {
    world.ground(q, f64::INFINITY).filter(|g| !shell || world.sky_above(q, g.z))
}

fn outline(world: &Field, shell: bool, opts: &SkyAlignOptions) -> Grid {
    // The outline of what counts, not of every tool brush of the map.
    let mut b = Aabb::EMPTY;
    for t in world.tris.iter().filter(|t| matches!(t.kind, Kind::Disp | Kind::Water | Kind::Brush)) {
        for p in t.p {
            b.extend(p);
        }
    }
    let margin = opts.reach * 4.0;
    let size = b.size() + DVec3::splat(margin * 2.0);
    let cell = opts.edge_step.max(8.0).max(size.x.max(size.y) / MAX_CELLS);
    let (nx, ny) = ((size.x / cell).ceil() as usize + 1, (size.y / cell).ceil() as usize + 1);
    let mut g = Grid {
        org: b.min.truncate() - DVec2::splat(margin),
        cell,
        nx,
        ny,
        ground: Vec::new(),
        inside: Vec::new(),
        outside: vec![false; nx * ny],
    };
    g.ground = (0..nx * ny)
        .into_par_iter()
        .map(|i| playable(world, shell, g.center(i)).map_or(f64::NAN, |x| x.z))
        .collect();
    // One missed cell between covered ones is a crack, not an edge.
    let before = g.ground.clone();
    for i in 0..nx * ny {
        if before[i].is_nan() {
            let near: Vec<f64> = g
                .around(i, 1)
                .filter(|(dx, dy, _)| dx.abs() + dy.abs() == 1)
                .map(|(_, _, k)| before[k])
                .filter(|z| !z.is_nan())
                .collect();
            if near.len() >= 3 {
                g.ground[i] = near.iter().sum::<f64>() / near.len() as f64;
            }
        }
    }
    g.inside = g.ground.iter().map(|z| !z.is_nan()).collect();
    // Outside: everything reached from the border, and large holes under open sky.
    let mut seen = vec![false; nx * ny];
    let mut first = true;
    let mut from = 0;
    loop {
        let seed = if first { Some(0) } else { (from..nx * ny).find(|i| !g.inside[*i] && !seen[*i]) };
        let Some(seed) = seed else { break };
        from = if first { 0 } else { seed };
        seen[seed] = true;
        let mut part = vec![seed];
        let mut queue = VecDeque::from([seed]);
        while let Some(i) = queue.pop_front() {
            let next: Vec<usize> = g
                .around(i, 1)
                .filter(|(dx, dy, k)| dx.abs() + dy.abs() == 1 && !g.inside[*k] && !seen[*k])
                .map(|(_, _, k)| k)
                .collect();
            for k in next {
                seen[k] = true;
                part.push(k);
                queue.push_back(k);
            }
        }
        let big = part.len() as f64 * cell * cell >= COURTYARD * COURTYARD;
        let open = || !shell || part.iter().any(|i| world.sky_above(g.center(*i), f64::NEG_INFINITY));
        if first || (big && open()) {
            for i in part {
                g.outside[i] = true;
            }
        }
        first = false;
    }
    g
}
