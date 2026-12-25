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
use super::{EdgeSample, EdgeStatus, ShapeFn, SkyAlignError, SkyAlignOptions};

/// Places a player may look from, and the heights that hide things from there.
pub(super) struct Sight {
    pub eyes: Vec<DVec3>,
    org: DVec2,
    cell: f64,
    nx: usize,
    ny: usize,
    /// Sky ground heights, NaN where there is none.
    sky: Vec<f64>,
}

const EYES: usize = 120;

impl Sight {
    pub fn new(w: &Work, eye_height: f64) -> Self {
        let g = &w.grid;
        let mut inside: Vec<usize> = (0..g.inside.len()).filter(|i| g.inside[*i]).collect();
        // Spread over the map: every so many cells along a zigzag of coarse blocks.
        inside.sort_by_key(|i| (i / g.nx / 6, i % g.nx / 6, *i));
        let step = (inside.len() / EYES).max(1);
        let eyes = inside.iter().step_by(step).map(|i| g.center(*i).extend(g.ground[*i] + eye_height)).collect();
        let b = w.sky.bounds;
        let size = b.size().truncate();
        let cell = (size.max_element() / 400.0).max(64.0);
        let (nx, ny) = ((size.x / cell) as usize + 1, (size.y / cell) as usize + 1);
        let org = b.min.truncate();
        let sky = (0..nx * ny)
            .into_par_iter()
            .map(|i| {
                let q = org + DVec2::new((i % nx) as f64 + 0.5, (i / nx) as f64 + 0.5) * cell;
                w.sky.column(q).filter(|g| matches!(g.kind, Kind::Disp | Kind::Model)).map(|g| g.z).fold(f64::NAN, f64::max)
            })
            .collect();
        Self { eyes, org, cell, nx, ny, sky }
    }

    /// Height of the ground seen at `q`: the map's inside its outline, else the sky ground. NaN: none.
    fn ground(&self, w: &Work, q: DVec2) -> f64 {
        if let Some(i) = w.grid.index(q).filter(|i| w.grid.inside[*i]) {
            return w.grid.ground[i];
        }
        let r = (q - self.org) / self.cell;
        if r.x < 0.0 || r.y < 0.0 || r.x >= self.nx as f64 || r.y >= self.ny as f64 {
            f64::NAN
        } else {
            self.sky[r.y as usize * self.nx + r.x as usize]
        }
    }

    /// The skyline from `eye` in `n` directions: how high the ground reaches (rise over run) and how far away.
    pub fn skyline(&self, w: &Work, eye: DVec3, n: usize) -> Vec<(f64, f64)> {
        let end = self.org + DVec2::new(self.nx as f64, self.ny as f64) * self.cell;
        (0..n)
            .map(|k| {
                let dir = DVec2::from_angle(k as f64 / n as f64 * std::f64::consts::TAU);
                let mut top = (f64::NEG_INFINITY, 0.0);
                let mut d = 96.0;
                loop {
                    let q = eye.truncate() + dir * d;
                    let left = q.x < self.org.x || q.y < self.org.y || q.x > end.x || q.y > end.y;
                    if (left && w.grid.index(q).is_none()) || d > 131_072.0 {
                        break;
                    }
                    let up = (self.ground(w, q) - eye.z) / d;
                    if up > top.0 {
                        top = (up, d);
                    }
                    d += (self.cell * 0.7).max(d * 0.004);
                }
                top
            })
            .collect()
    }

    /// Does `p` show against the sky from one of the places? The sky room is drawn behind everything of the map:
    /// what stands inside the outline shows only where no ground of the map lies behind it either.
    pub fn against_sky(&self, w: &Work, p: DVec3) -> bool {
        self.eyes.iter().any(|e| {
            let flat = e.truncate().distance(p.truncate());
            if flat < 64.0 {
                return false;
            }
            let dir = (p - *e) / flat;
            let mut d = 128.0;
            while d < 24576.0 {
                let at = *e + dir * d;
                match w.grid.index(at.truncate()) {
                    None => return true,
                    Some(i) if w.grid.inside[i] && w.grid.ground[i] > at.z + 8.0 => return false,
                    Some(_) => {}
                }
                d += 96.0;
            }
            true
        })
    }

    /// Can `p` be seen from one of the places? Only the ground of the map and of the sky room hides it.
    pub fn sees(&self, w: &Work, p: DVec3) -> bool {
        self.eyes.iter().any(|e| {
            let flat = e.truncate().distance(p.truncate());
            let n = (flat / 96.0).ceil().max(1.0) as usize;
            (1..n).all(|k| {
                let t = k as f64 / n as f64;
                if t * flat < 128.0 || (1.0 - t) * flat < 192.0 {
                    return true;
                }
                let at = e.lerp(p, t);
                let q = at.truncate();
                let ground = match w.grid.index(q).filter(|i| w.grid.inside[*i]) {
                    Some(i) => w.grid.ground[i],
                    None => {
                        let r = (q - self.org) / self.cell;
                        if r.x < 0.0 || r.y < 0.0 || r.x >= self.nx as f64 || r.y >= self.ny as f64 {
                            f64::NAN
                        } else {
                            self.sky[r.y as usize * self.nx + r.x as usize]
                        }
                    }
                };
                ground.is_nan() || ground <= at.z + 8.0
            })
        })
    }
}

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

/// Sky models that hang in the air on purpose.
const AIRBORNE: &[&str] = &[
    "cloud", "moon", "sun", "star", "bird", "crow", "gull", "planet", "balloon", "smoke", "fog", "dome", "light",
    "beam", "glow", "heli", "plane", "wire", "cable", "rain", "aurora",
];

/// A cloud sheet, the moon, a bird ...: neither ground nor something that stands on it.
pub(super) fn airborne(model: &str) -> bool {
    let name = model.rsplit('/').next().unwrap_or(model);
    AIRBORNE.iter().any(|w| name.contains(w)) || model.contains("cloud")
}

/// Props of the map from this height on are looked at behind sky ground (trees, not bushes).
const TALL: f64 = 192.0;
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

    /// Inside, or in a cell next to one that is.
    pub fn near_inside(&self, q: DVec2) -> bool {
        self.index(q).is_some_and(|i| self.around(i, 1).any(|(_, _, k)| self.inside[k]))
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
    /// Per cell of the grid: the top of a tall prop of the map that stands there.
    pub tops: Vec<Option<f64>>,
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
    let pts: Vec<DVec3> = s.verts.iter().map(|v| scene.space.to_world(p.origin + p.rot * (*v * p.scale))).collect();
    let bounds = Aabb::from_points(pts.iter().copied());
    if bounds.is_empty() {
        return None;
    }
    let band = bounds.min.z + bounds.size().z * 0.05 + 1e-6;
    let low: Vec<DVec3> = pts.into_iter().filter(|v| v.z <= band).collect();
    let mut base: Vec<DVec3> = Vec::new();
    // Points inside the outline as well: a cluster of trees has many feet.
    base.extend(low.iter().copied().step_by((low.len() / 24).max(1)));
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
        let (mut sky, world) =
            rayon::join(|| triangles(&scene.sky, |p| scene.space.to_world(p)), || triangles(&scene.world, |p| p));
        let mut is_ground = vec![false; scene.props.len()];
        for (i, b) in bodies.iter().enumerate() {
            let Some((b, s)) = b else { continue };
            let p = &scene.props[i];
            if b.bounds.size().truncate().max_element() < 2048.0 || airborne(&p.model) {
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
        let (world, sky) = rayon::join(|| Field::new(world, opts.edge_step), || Field::new(sky, opts.edge_step));
        check(cancel)?;
        let grid = outline(&world, shell, opts);
        check(cancel)?;
        let ceiling = world.bounds.max.z;
        let mut tops: Vec<Option<f64>> = vec![None; grid.inside.len()];
        if opts.props {
            let map = shapes_of(&scene.world_props, shapes);
            let sizes: HashMap<&(String, u32), Aabb> = map
                .iter()
                .filter_map(|(k, s)| Some((k, Aabb::from_points(s.as_ref()?.verts.iter().copied()))))
                .collect();
            for p in &scene.world_props {
                let Some(b) = sizes.get(&(p.model.clone(), p.body)) else { continue };
                let corners = (0..8).map(|k| {
                    let c = |a: usize| if k >> a & 1 == 0 { b.min[a] } else { b.max[a] };
                    p.origin + p.rot * (DVec3::new(c(0), c(1), c(2)) * p.scale)
                });
                let b = Aabb::from_points(corners);
                let Some(i) = grid.index(p.origin.truncate()).filter(|i| grid.inside[*i]) else { continue };
                if b.size().z >= TALL && b.max.z > grid.ground[i] && !airborne(&p.model) {
                    tops[i] = Some(tops[i].map_or(b.max.z, |z| z.max(b.max.z)));
                }
            }
        }
        check(cancel)?;
        let bodies = bodies.into_iter().map(|b| b.map(|(b, _)| b)).collect();
        Ok(Self { world, sky, grid, shell, ceiling, bodies, is_ground, tops })
    }

    /// The playable ground at `q`.
    pub fn world_ground(&self, q: DVec2) -> Option<Ground> {
        playable(&self.world, self.shell, q)
    }

    /// Clearly inside the outline: the ground goes on 64 units further each way.
    pub fn well_inside(&self, q: DVec2) -> bool {
        self.grid.is_inside(q)
            && [DVec2::ZERO, DVec2::X, DVec2::NEG_X, DVec2::Y, DVec2::NEG_Y]
                .iter()
                .all(|d| self.world_ground(q + *d * 64.0).is_some())
    }

    /// The ground a prop of the sky room stands on at `q`: the map's own inside its outline, else the sky ground.
    pub fn floor(&self, q: DVec2) -> Option<f64> {
        self.world_ground(q).or_else(|| self.sky_ground(q)).map(|g| g.z)
    }

    /// Points on the rim of the map, inside the open edge, on it and a step outside, each with the height of the map
    /// there (outside: of the edge next to it).
    pub fn rim(&self, samples: &[EdgeSample]) -> Vec<DVec3> {
        let seen = |q: DVec2| {
            let g = self.world_ground(q)?;
            Some(self.world.water(q).map_or(g.z, |w| w.z.max(g.z)))
        };
        samples
            .par_iter()
            .filter(|s| s.status != EdgeStatus::Closed)
            .flat_map_iter(|s| {
                let out = s.outward.truncate();
                let along = out.perp();
                (-4..=4).flat_map(move |a| {
                    let e = s.world_pos.truncate() + along * f64::from(a) * 16.0;
                    [-6.0, 0.0, 4.0, 24.0, 48.0, 80.0, 112.0].map(|d| (e, out, d))
                })
            })
            .filter_map(|(e, out, d)| {
                let q = e - out * d;
                if let Some(z) = seen(q) {
                    return Some(q.extend(z));
                }
                (d <= 0.0).then(|| seen(e - out * 2.0)).flatten().map(|z| q.extend(z))
            })
            .collect()
    }

    /// On the map's ground or within 64 units of it.
    pub fn near_map(&self, q: DVec2) -> bool {
        [DVec2::ZERO, DVec2::X, DVec2::NEG_X, DVec2::Y, DVec2::NEG_Y]
            .iter()
            .any(|d| self.world_ground(q + *d * 64.0).is_some())
    }

    /// Slope of the sky ground around `q`, in degrees.
    pub fn slope(&self, q: DVec2) -> Option<f64> {
        const R: f64 = 48.0;
        let z = |x: f64, y: f64| self.sky_ground(q + DVec2::new(x, y)).map(|g| g.z);
        let dx = (z(R, 0.0)? - z(-R, 0.0)?) / (2.0 * R);
        let dy = (z(0.0, R)? - z(0.0, -R)?) / (2.0 * R);
        Some(dx.hypot(dy).atan().to_degrees())
    }

    /// Is the ground at `q` under sky water?
    pub fn wet(&self, q: DVec2) -> bool {
        self.sky.water(q).is_some_and(|w| self.sky_ground(q).is_none_or(|g| g.kind == Kind::Water || g.z < w.z))
    }

    /// Why nothing should stand at `q`: Some(0) in water, Some(slope) on ground steeper than `limit`.
    pub fn bad_ground(&self, q: DVec2, limit: f64) -> Option<f64> {
        if self.wet(q) {
            return Some(0.0);
        }
        self.slope(q).filter(|s| *s > limit)
    }

    /// The surface a point of a prop's base stands on: something it rests on (a bridge, a model) when that is
    /// nearer than the ground, else the ground. A point below the ground is buried, whatever lies deeper.
    pub fn support(&self, v: DVec3, tol: f64) -> Option<f64> {
        let q = v.truncate();
        let floor = self.floor(q);
        if floor.is_some_and(|z| z >= v.z - tol) {
            return floor;
        }
        let on = self
            .sky
            .column(q)
            .filter(|g| matches!(g.kind, Kind::Disp | Kind::Water | Kind::Brush | Kind::Model) && g.z <= v.z + tol)
            .map(|g| g.z)
            .fold(floor.unwrap_or(f64::NEG_INFINITY), f64::max);
        on.is_finite().then_some(on)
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
    g.ground =
        (0..nx * ny).into_par_iter().map(|i| playable(world, shell, g.center(i)).map_or(f64::NAN, |x| x.z)).collect();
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
