//! The analysis itself: the edge of the map, then the sky ground, then the props.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};

use glam::{DVec2, DVec3};
use hp_geom::Aabb;
use rayon::prelude::*;

use super::field::{Ground, Kind};
use super::scene::{SkyScene, Tile};
use super::work::{Body, Sight, Work, airborne};
use super::{
    EdgeSample, EdgeStatus, Finding, FindingKind, FindingNote, FindingSeverity, ShapeFn, SkyAlignError,
    SkyAlignOptions, SkyAlignReport, SkyAlignStats,
};
use crate::ObjRef;

/// Sky ground this close to the edge still counts as "at the edge".
const AT_EDGE: f64 = 64.0;
/// A step that is gone this far from the edge is not seen over the edge.
const RECOVERS: f64 = 128.0;
/// ... and this far, hardly.
const HARDLY: f64 = 512.0;
/// Height above the edge at which a wall closes the view.
const WALL_CHECK: f64 = 96.0;
/// Sky tiles further apart than this on a shared edge (world units) have a crack between them.
const SEAM: f64 = 2.0;
/// Sky ground this much above the rim of the map shows over it.
const RIM_OVER: f64 = 2.0;
/// Trees keep this far off a river.
pub(super) const WATERSIDE: f64 = 96.0;
/// Slope (rise over run) of a bank under the rim of the map.
pub(super) const BANK: f64 = 0.84;
/// The same where the ground has to get out of a line of sight: as steep as it can be without being a cliff.
pub(super) const STEEP_BANK: f64 = 1.4;
/// Objects listed per finding.
const MAX_OBJECTS: usize = 64;
/// Base points of a prop this far under the ground (share of its height) make it sunk.
const SUNK_SHARE: f64 = 0.7;

fn stop(cancel: &AtomicBool) -> Result<(), SkyAlignError> {
    if cancel.load(Ordering::Relaxed) { Err(SkyAlignError::Cancelled) } else { Ok(()) }
}

/// The analysis. `cancel` stops it early with [`SkyAlignError::Cancelled`].
pub fn analyse(
    scene: &SkyScene,
    opts: &SkyAlignOptions,
    shapes: ShapeFn<'_>,
    cancel: &AtomicBool,
) -> Result<SkyAlignReport, SkyAlignError> {
    let run = || analyse_here(scene, opts, shapes, cancel);
    if rayon::current_thread_index().is_some() {
        return run();
    }
    // Normal priority: it takes a fraction of a second and the user is waiting; low priority threads get no time at
    // all while a compile keeps every core busy.
    match hp_sched::builder("hp-sky-align", hp_sched::background_threads(), hp_sched::Level::Normal).build() {
        Ok(pool) => pool.install(run),
        Err(_) => run(),
    }
}

fn analyse_here(
    scene: &SkyScene,
    opts: &SkyAlignOptions,
    shapes: ShapeFn<'_>,
    cancel: &AtomicBool,
) -> Result<SkyAlignReport, SkyAlignError> {
    let started = std::time::Instant::now();
    let w = Work::build(scene, opts, shapes, cancel)?;
    let (samples, cells) = edge_samples(&w, opts);
    stop(cancel)?;
    let has_ground = w.sky.tris.iter().any(|t| matches!(t.kind, Kind::Disp | Kind::Water | Kind::Brush | Kind::Model));
    let sight = Sight::new(&w, opts.eye_height);
    let mut a = Analysis { scene, opts, w: &w, sight, samples, cells, findings: Vec::new(), offset: 0.0 };
    a.room();
    if has_ground {
        a.constant_offset();
        a.edges();
        stop(cancel)?;
        a.cliffs();
        a.above_world();
        a.over_the_rim();
        stop(cancel)?;
        a.slots();
        a.in_front();
        stop(cancel)?;
        a.holes();
        a.seams();
        a.water();
    } else {
        a.no_ground();
    }
    stop(cancel)?;
    if opts.props {
        a.props();
    }
    stop(cancel)?;
    let footprint = a.footprint();
    let median = a.median();
    let Analysis { samples, mut findings, .. } = a;
    findings.sort_by(|x, y| {
        y.severity.cmp(&x.severity).then(x.kind.cmp(&y.kind)).then(y.value.abs().total_cmp(&x.value.abs()))
    });
    let count = |s: EdgeStatus| samples.iter().filter(|e| e.status == s).count();
    let closed = count(EdgeStatus::Closed);
    let stats = SkyAlignStats {
        world_triangles: w.world.tris.len(),
        sky_triangles: w.sky.tris.len(),
        sky_displacements: scene.sky.tiles.len(),
        sky_props: scene.props.len(),
        props_without_model: if opts.props { w.bodies.iter().filter(|b| b.is_none()).count() } else { 0 },
        edge_ok: count(EdgeStatus::Ok),
        edge_open: samples.len() - closed,
        edge_closed: closed,
        median_delta: median,
        edge_step: w.grid.cell,
        elapsed_ms: started.elapsed().as_millis() as u64,
    };
    Ok(SkyAlignReport {
        camera: scene.camera,
        space: scene.space,
        room: scene.room,
        footprint,
        samples,
        findings,
        stats,
    })
}

/// The samples along the outline, with the grid cell of each.
fn edge_samples(w: &Work, opts: &SkyAlignOptions) -> (Vec<EdgeSample>, Vec<usize>) {
    let g = &w.grid;
    let edge: Vec<usize> = (0..g.nx * g.ny)
        .filter(|&i| g.inside[i] && g.around(i, 1).any(|(dx, dy, k)| dx.abs() + dy.abs() == 1 && g.outside[k]))
        .collect();
    let found: Vec<Option<(EdgeSample, usize)>> = edge.par_iter().map(|&i| Some((sample(w, opts, i)?, i))).collect();
    found.into_iter().flatten().unzip()
}

fn sample(w: &Work, opts: &SkyAlignOptions, i: usize) -> Option<EdgeSample> {
    let g = &w.grid;
    let mut out = DVec2::ZERO;
    let mut near = DVec2::ZERO;
    for (dx, dy, k) in g.around(i, 2) {
        if g.outside[k] {
            let d = DVec2::new(dx as f64, dy as f64);
            out += d / d.length_squared();
            if dx.abs() + dy.abs() == 1 {
                near = d;
            }
        }
    }
    // A thin spit of ground can have as much outside on both sides.
    let out = if out.length() > 0.2 && out.dot(near) > 0.0 { out.normalize() } else { near };
    let c = g.center(i);
    let ground = |q: DVec2| w.world_ground(q);
    let mut lo = 0.0;
    let mut hi = None;
    let step = g.cell * 0.25;
    for k in 0..=10 {
        let t = f64::from(k) * step;
        if ground(c + out * t).is_some() {
            lo = t;
        } else if t > 0.0 {
            hi = Some(t);
            break;
        }
    }
    let mut hi = hi?;
    for _ in 0..12 {
        let m = (lo + hi) * 0.5;
        if ground(c + out * m).is_some() { lo = m } else { hi = m }
    }
    let e = c + out * lo;
    let e_ground = ground(e)?;
    let pos = e.extend(e_ground.z);
    let outward = out.extend(0.0);
    // Water over the edge: the bed is what the sky ground goes on from when the sky room has water there too.
    let wet = w.world.water(e).filter(|g| g.z > e_ground.z).map(|g| g.z);
    let mut s = EdgeSample {
        world_pos: pos,
        outward,
        world_z: Some(e_ground.z),
        sky_z: None,
        delta: None,
        status: EdgeStatus::Closed,
        visible: false,
    };
    if closed(w, pos, outward, e_ground) {
        return Some(s);
    }
    s.visible = visible(w, opts, pos, out);
    let mut d = 8.0;
    let mut first: Option<(f64, f64)> = None;
    let mut recovers = f64::INFINITY;
    while d <= opts.reach.max(HARDLY) {
        let q = e + out * d;
        if !g.is_inside(q) || d < g.cell {
            if let Some(k) = w.sky_ground(q) {
                let from = match wet {
                    Some(z) if w.sky.water(q).is_none() => z,
                    _ => e_ground.z,
                };
                let delta = k.z - from;
                if first.is_none() && d <= opts.reach {
                    first = Some((d, k.z));
                    s.world_z = Some(from);
                }
                if level(opts, delta) {
                    recovers = d;
                    break;
                }
            }
        }
        d += if d < AT_EDGE { 8.0 } else { 32.0 };
    }
    let Some((d, z)) = first else {
        s.status = EdgeStatus::NoSky;
        return Some(s);
    };
    let delta = z - s.world_z.unwrap_or(e_ground.z);
    s.sky_z = Some(z);
    s.delta = Some(delta);
    // The land drops into the river right behind the edge: a bank. Laying the ground up to it would bury the water.
    let river = (1..=8).any(|k| w.wet(e + out * f64::from(k) * 8.0))
        && w.sky.water(e + out * 8.0).or_else(|| w.sky.water(e + out * AT_EDGE)).is_some_and(|x| x.z <= e_ground.z);
    if river && d <= AT_EDGE && delta < -opts.height_tolerance {
        s.delta = None;
        s.status = EdgeStatus::Ok;
        return Some(s);
    }
    s.status = if d > AT_EDGE {
        EdgeStatus::Gap
    } else if level(opts, delta) || (delta < 0.0 && recovers <= RECOVERS) {
        EdgeStatus::Ok
    } else if delta > 0.0 {
        EdgeStatus::StepUp
    } else {
        // A narrow ditch behind the edge is not seen over the edge.
        s.visible &= recovers > HARDLY;
        EdgeStatus::StepDown
    };
    Some(s)
}

/// A wall, a building or the end of an indoor part: no 3D sky is seen past this point.
fn closed(w: &Work, pos: DVec3, outward: DVec3, ground: Ground) -> bool {
    if ground.kind == Kind::Brush {
        // The edge of a roof, seen against the ground around the building.
        let g = &w.grid;
        if let Some(i) = g.index(pos.truncate()) {
            let low = g.around(i, 3).map(|(_, _, k)| g.ground[k]).filter(|z| !z.is_nan()).fold(f64::INFINITY, f64::min);
            if pos.z - low > WALL_CHECK {
                return true;
            }
        }
    }
    let from = pos - outward * 48.0 + DVec3::Z * WALL_CHECK;
    let span = w.world.bounds.size().truncate().length();
    match w.world.ray(from, outward, span) {
        Some((_, Kind::Sky)) => false,
        Some(_) => true,
        // Nothing at all: open only when the map has no sky shell to hit.
        None => w.shell && !w.world.sky_above(pos.truncate(), pos.z),
    }
}

/// Can a player on the ground see the edge at `pos`? Only the shape of the ground is looked at.
fn visible(w: &Work, opts: &SkyAlignOptions, pos: DVec3, out: DVec2) -> bool {
    let g = &w.grid;
    let e = pos.truncate();
    for dist in [192.0, 640.0, 1536.0, 3072.0] {
        for turn in [0.0f64, 0.7, -0.7] {
            let dir = DVec2::from_angle(turn).rotate(-out);
            let q = e + dir * dist;
            let Some(i) = g.index(q).filter(|i| g.inside[*i]) else { continue };
            let eye = g.ground[i] + opts.eye_height;
            let n = (dist / (g.cell * 0.5)).ceil().max(2.0);
            let clear = (1..n as usize).all(|k| {
                let t = k as f64 / n;
                if t * dist < g.cell || (1.0 - t) * dist < g.cell {
                    return true;
                }
                let line = eye + (pos.z + 8.0 - eye) * t;
                g.index(q.lerp(e, t)).is_none_or(|k| g.ground[k].is_nan() || g.ground[k] <= line + 8.0)
            });
            if clear {
                return true;
            }
        }
    }
    false
}

struct Analysis<'a> {
    scene: &'a SkyScene,
    opts: &'a SkyAlignOptions,
    w: &'a Work,
    sight: Sight,
    samples: Vec<EdgeSample>,
    cells: Vec<usize>,
    findings: Vec<Finding>,
    /// The constant height error that was found (0: none).
    offset: f64,
}

/// Groups points closer than `r` to each other (horizontally).
pub(super) fn clusters(points: &[DVec2], r: f64) -> Vec<Vec<usize>> {
    let key = |p: DVec2| ((p.x / r).floor() as i64, (p.y / r).floor() as i64);
    let mut bins: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, p) in points.iter().enumerate() {
        bins.entry(key(*p)).or_default().push(i);
    }
    let mut seen = vec![false; points.len()];
    let mut out = Vec::new();
    for s in 0..points.len() {
        if seen[s] {
            continue;
        }
        seen[s] = true;
        let mut part = vec![s];
        let mut at = 0;
        while at < part.len() {
            let p = points[part[at]];
            at += 1;
            let (kx, ky) = key(p);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    let Some(list) = bins.get(&(kx + dx, ky + dy)) else { continue };
                    for &j in list {
                        if !seen[j] && points[j].distance(p) <= r {
                            seen[j] = true;
                            part.push(j);
                        }
                    }
                }
            }
        }
        out.push(part);
    }
    out
}

/// Is a height difference at the edge fine?
fn level(opts: &SkyAlignOptions, delta: f64) -> bool {
    delta <= opts.height_tolerance && delta >= -opts.sink_tolerance.max(opts.height_tolerance)
}

fn graded(visible: bool, big: bool) -> FindingSeverity {
    match (visible, big) {
        (false, _) => FindingSeverity::Low,
        (true, false) => FindingSeverity::Medium,
        (true, true) => FindingSeverity::High,
    }
}

impl Analysis<'_> {
    fn push(
        &mut self,
        kind: FindingKind,
        severity: FindingSeverity,
        pos: DVec3,
        extent: Aabb,
        value: f64,
        objects: BTreeSet<ObjRef>,
        notes: Vec<FindingNote>,
    ) {
        self.findings.push(Finding {
            kind,
            severity,
            world_pos: pos,
            sky_pos: self.scene.space.to_sky(pos),
            extent,
            value,
            objects: objects.into_iter().take(MAX_OBJECTS).collect(),
            notes,
        });
    }

    fn sky_object(&self, g: &Ground) -> Option<ObjRef> {
        let src = self.w.sky.tris.get(g.tri as usize)?.src as usize;
        match g.kind {
            Kind::Disp => self.scene.sky.tiles.get(src).map(Tile::obj),
            Kind::Model => self.scene.props.get(src).map(|p| p.obj),
            _ => self.scene.sky.brushes.get(src).map(|b| b.obj),
        }
    }

    /// The outline: each sample joined to the samples of the neighbouring cells.
    fn footprint(&self) -> Vec<[DVec3; 2]> {
        let at: HashMap<usize, usize> = self.cells.iter().enumerate().map(|(k, c)| (*c, k)).collect();
        let g = &self.w.grid;
        let mut out = Vec::new();
        for (k, c) in self.cells.iter().enumerate() {
            for (dx, dy, n) in g.around(*c, 1) {
                // Straight neighbours first; a diagonal only when no straight step joins the two.
                if (dx, dy) <= (0, 0) {
                    continue;
                }
                let Some(&m) = at.get(&n) else { continue };
                if dx != 0 && dy != 0 {
                    let i = *c as isize;
                    let (a, b) = ((i + dx) as usize, (i + dy * g.nx as isize) as usize);
                    if at.contains_key(&a) || at.contains_key(&b) {
                        continue;
                    }
                }
                out.push([self.samples[k].world_pos, self.samples[m].world_pos]);
            }
        }
        out
    }

    fn deltas(&self) -> Vec<f64> {
        self.samples
            .iter()
            .filter(|s| matches!(s.status, EdgeStatus::Ok | EdgeStatus::StepUp | EdgeStatus::StepDown))
            .filter_map(|s| s.delta)
            .collect()
    }

    fn median(&self) -> Option<f64> {
        let mut d = self.deltas();
        d.sort_by(f64::total_cmp);
        d.get(d.len() / 2).copied()
    }

    fn room(&mut self) {
        let cam = self.scene.space.to_world(self.scene.space.camera);
        let mut notes = Vec::new();
        if self.scene.bad_scale {
            notes.push(FindingNote::BadScale);
        }
        if self.scene.angles_ignored {
            notes.push(FindingNote::CameraAnglesIgnored);
        }
        let me = BTreeSet::from([ObjRef::Entity(self.scene.camera)]);
        if self.scene.room.is_none() {
            self.push(FindingKind::OutsideRoom, FindingSeverity::High, cam, Aabb::new(cam, cam), 0.0, me, notes);
        } else if !notes.is_empty() {
            self.push(FindingKind::OutsideRoom, FindingSeverity::Medium, cam, Aabb::new(cam, cam), 0.0, me, notes);
        }
        for (obj, p) in self.scene.strays.clone() {
            let q = self.scene.space.to_world(p);
            let objs = BTreeSet::from([obj]);
            self.push(FindingKind::OutsideRoom, FindingSeverity::Medium, q, Aabb::new(q, q), 0.0, objs, Vec::new());
        }
    }

    fn no_ground(&mut self) {
        let mut extent = Aabb::EMPTY;
        let mut at = None;
        for s in self.samples.iter().filter(|s| s.status == EdgeStatus::NoSky) {
            extent.extend(s.world_pos);
            if at.is_none() || (s.visible && !at.is_some_and(|(_, v)| v)) {
                at = Some((s.world_pos, s.visible));
            }
        }
        let Some((pos, seen)) = at else { return };
        let severity = if seen { FindingSeverity::Medium } else { FindingSeverity::Low };
        let notes = vec![FindingNote::MayBeOnPurpose, FindingNote::VisibilityGuess];
        self.push(FindingKind::Gap, severity, pos, extent, self.opts.reach, BTreeSet::new(), notes);
    }

    fn constant_offset(&mut self) {
        let d = self.deltas();
        let Some(m) = self.median() else { return };
        let tol = self.opts.height_tolerance;
        if d.len() < 8 || level(self.opts, m) {
            return;
        }
        let near = d.iter().filter(|x| (*x - m).abs() <= tol.max(m.abs() * 0.1)).count();
        if near * 4 < d.len() * 3 {
            return;
        }
        // Sunk ground that would come up through the map is not a constant error.
        if m < 0.0 && self.cells_above(-m) > self.cells_above(0.0) + self.samples.len() / 4 {
            return;
        }
        self.offset = m;
        let mut extent = Aabb::EMPTY;
        let mut seen = false;
        for s in self.samples.iter().filter(|s| s.delta.is_some()) {
            extent.extend(s.world_pos);
            seen |= s.visible;
        }
        let at = self
            .samples
            .iter()
            .filter(|s| s.delta.is_some_and(|x| (x - m).abs() <= tol.max(m.abs() * 0.1)))
            .max_by_key(|s| s.visible)
            .map_or(DVec3::ZERO, |s| s.world_pos);
        let severity = graded(seen, true).max(FindingSeverity::Medium);
        let me = BTreeSet::from([ObjRef::Entity(self.scene.camera)]);
        self.push(FindingKind::WrongScaleOrCamera, severity, at, extent, m, me, Vec::new());
    }

    /// Cells well inside the map whose sky ground, raised by `up`, is above the playable ground.
    fn above(&self, up: f64) -> Vec<(usize, f64, Ground)> {
        let g = &self.w.grid;
        (0..g.nx * g.ny)
            .into_par_iter()
            .filter(|&i| g.inside[i] && g.around(i, 1).all(|(_, _, k)| g.inside[k]))
            .filter_map(|i| {
                let s = self.w.sky_ground(g.center(i))?;
                let d = s.z + up - g.ground[i];
                (d > self.opts.height_tolerance).then_some((i, d, s))
            })
            .collect()
    }

    fn cells_above(&self, up: f64) -> usize {
        self.above(up).len()
    }

    fn edges(&mut self) {
        let r = self.w.grid.cell * 2.5;
        for (status, kind) in [
            (EdgeStatus::Gap, FindingKind::Gap),
            (EdgeStatus::NoSky, FindingKind::Gap),
            (EdgeStatus::StepUp, FindingKind::StepUp),
            (EdgeStatus::StepDown, FindingKind::StepDown),
        ] {
            let list: Vec<usize> = (0..self.samples.len())
                .filter(|&i| {
                    let s = &self.samples[i];
                    let left = s.delta.unwrap_or(0.0) - self.offset;
                    let step = matches!(status, EdgeStatus::StepUp | EdgeStatus::StepDown);
                    let rest = self.opts.height_tolerance.max(self.offset.abs() * 0.1);
                    s.status == status && !(step && self.offset != 0.0 && left.abs() <= rest)
                })
                .collect();
            let pts: Vec<DVec2> = list.iter().map(|&i| self.samples[i].world_pos.truncate()).collect();
            for part in clusters(&pts, r) {
                let mut extent = Aabb::EMPTY;
                let mut objects = BTreeSet::new();
                let mut worst: Option<(bool, f64, DVec3)> = None;
                let mut seen = 0;
                for &k in &part {
                    let s = &self.samples[list[k]];
                    let value = match status {
                        EdgeStatus::Gap => self.gap_width(s),
                        EdgeStatus::NoSky => self.opts.reach,
                        _ => s.delta.unwrap_or(0.0).abs(),
                    };
                    extent.extend(s.world_pos);
                    seen += usize::from(s.visible);
                    if worst.is_none_or(|(v, x, _)| (s.visible, value) > (v, x)) {
                        worst = Some((s.visible, value, s.world_pos));
                    }
                    let mut d = 8.0;
                    while objects.len() < MAX_OBJECTS && d <= self.opts.reach {
                        let q = (s.world_pos + s.outward * d).truncate();
                        if let Some(o) = self.w.sky_ground(q).and_then(|g| self.sky_object(&g)) {
                            objects.insert(o);
                            break;
                        }
                        d += 64.0;
                    }
                }
                let Some((_, value, pos)) = worst else { continue };
                let big =
                    matches!(status, EdgeStatus::Gap | EdgeStatus::NoSky) || value > self.opts.height_tolerance * 4.0;
                // One lone sample is more often a corner of the sampling than a fault.
                let severity = if part.len() < 2 { FindingSeverity::Low } else { graded(seen * 5 >= part.len(), big) };
                self.push(kind, severity, pos, extent, value, objects, vec![FindingNote::VisibilityGuess]);
            }
        }
    }

    fn gap_width(&self, s: &EdgeSample) -> f64 {
        let mut d = AT_EDGE;
        while d < self.opts.reach {
            if self.w.sky_ground((s.world_pos + s.outward * d).truncate()).is_some() {
                return d;
            }
            d += 32.0;
        }
        self.opts.reach
    }

    /// For every cell outside the map: the nearest edge sample and how far it is (in cells).
    fn nearest_edge(&self) -> Vec<Option<(u32, u32)>> {
        let g = &self.w.grid;
        let mut near: Vec<Option<(u32, u32)>> = vec![None; g.nx * g.ny];
        let mut queue = VecDeque::new();
        for (k, c) in self.cells.iter().enumerate() {
            near[*c] = Some((k as u32, 0));
            queue.push_back(*c);
        }
        while let Some(i) = queue.pop_front() {
            let Some((k, d)) = near[i] else { continue };
            for (_, _, n) in g.around(i, 1).collect::<Vec<_>>() {
                if near[n].is_none() && !g.inside[n] {
                    near[n] = Some((k, d + 1));
                    queue.push_back(n);
                }
            }
        }
        near
    }

    /// Steep sky ground outside the map that starts below the map's edge.
    fn cliffs(&mut self) {
        let near = self.nearest_edge();
        let g = &self.w.grid;
        let flat = self.opts.cliff_slope.to_radians().cos();
        let far = (self.opts.reach * 4.0 / g.cell) as u32;
        // Where the edge itself runs up a bank that steep, the sky ground beside it only carries the bank on.
        let limit = self.opts.cliff_slope.to_radians().tan() * 0.75;
        let bank: Vec<bool> = self
            .samples
            .par_iter()
            .map(|a| {
                self.samples.iter().any(|b| {
                    let run = a.world_pos.truncate().distance(b.world_pos.truncate());
                    run > 1.0 && run < g.cell * 2.0 && (a.world_pos.z - b.world_pos.z).abs() / run > limit
                })
            })
            .collect();
        // ... and the last bit of the edge on either side of the bank.
        let bank: Vec<bool> = self
            .samples
            .par_iter()
            .enumerate()
            .map(|(i, a)| {
                bank[i]
                    || self.samples.iter().zip(&bank).any(|(b, steep)| {
                        *steep && a.world_pos.truncate().distance(b.world_pos.truncate()) < g.cell * 1.5
                    })
            })
            .collect();
        let beside = (256.0 / g.cell).ceil() as u32;
        let steep: Vec<(usize, u32, bool, bool)> = self
            .w
            .sky
            .tris
            .par_iter()
            .enumerate()
            .filter(|(_, t)| t.kind == Kind::Disp && t.normal().z.abs() < flat)
            .filter_map(|(i, t)| {
                let c = (t.p[0] + t.p[1] + t.p[2]) / 3.0;
                let cell = g.index(c.truncate())?;
                if !g.outside[cell] || self.w.world_ground(c.truncate()).is_some() {
                    return None;
                }
                let (k, d) = near[cell]?;
                let low = t.p[0].z.min(t.p[1].z).min(t.p[2].z);
                let edge = self.samples[k as usize].world_pos.z;
                let carries_on = d <= beside && bank[k as usize];
                (d <= far).then_some((i, k, low < edge - self.opts.cliff_height * 0.5, carries_on))
            })
            .collect();
        if steep.is_empty() {
            return;
        }
        let mid = |i: usize| {
            let p = self.w.sky.tris[i].p;
            ((p[0] + p[1] + p[2]) / 3.0).truncate()
        };
        let widest = steep
            .iter()
            .map(|(i, _, _, _)| {
                let p = self.w.sky.tris[*i].p;
                (p[0] - p[1]).truncate().length().max((p[1] - p[2]).truncate().length())
            })
            .fold(0.0, f64::max);
        // What carries a bank of the edge on is listed for itself, as harmless.
        let (banks, cliffs): (Vec<_>, Vec<_>) = steep.into_iter().partition(|s| s.3);
        for (steep, carries_on) in [(cliffs, false), (banks, true)] {
            let pts: Vec<DVec2> = steep.iter().map(|(i, _, _, _)| mid(*i)).collect();
            for part in clusters(&pts, (widest * 1.5).max(g.cell * 2.0)) {
                let mut extent = Aabb::EMPTY;
                let mut objects = BTreeSet::new();
                let mut faulty = false;
                let mut tallest = (0.0, DVec3::ZERO);
                for &k in &part {
                    let (i, edge, deep, _) = steep[k];
                    let t = &self.w.sky.tris[i];
                    let b = Aabb::from_points(t.p);
                    extent = extent.union(&b);
                    if b.size().z > tallest.0 {
                        tallest = (b.size().z, b.center());
                    }
                    let e = &self.samples[edge as usize];
                    faulty |= deep && e.status != EdgeStatus::Ok;
                    if let Some(tile) = self.scene.sky.tiles.get(t.src as usize) {
                        objects.insert(tile.obj());
                    }
                }
                let height = extent.size().z;
                if height >= self.opts.cliff_height {
                    let seen = part.iter().step_by((part.len() / 12).max(1)).any(|k| {
                        let p = self.w.sky.tris[steep[*k].0].p;
                        let c = (p[0] + p[1] + p[2]) / 3.0;
                        self.seen(c.with_z(p[0].z.max(p[1].z).max(p[2].z)))
                    });
                    // A river bank or a hillside that starts level with the edge can be meant.
                    let natural = !faulty && height < self.opts.cliff_height * 4.0;
                    let mut notes = vec![FindingNote::VisibilityGuess];
                    if carries_on {
                        notes = vec![FindingNote::ContinuesTheEdge];
                    } else if natural {
                        notes.push(FindingNote::MayBeOnPurpose);
                    }
                    self.push(
                        FindingKind::SkyCliff,
                        if carries_on { FindingSeverity::Low } else { graded(seen, !natural) },
                        tallest.1,
                        extent,
                        height,
                        objects,
                        notes,
                    );
                }
            }
        }
    }

    fn above_world(&mut self) {
        let cells = self.above(0.0);
        let pts: Vec<DVec2> = cells.iter().map(|(i, _, _)| self.w.grid.center(*i)).collect();
        for part in clusters(&pts, self.w.grid.cell * 1.5) {
            if part.len() < 2 {
                continue;
            }
            let mut extent = Aabb::EMPTY;
            let mut objects = BTreeSet::new();
            let mut worst = (0.0, DVec3::ZERO);
            for &k in &part {
                let (_, d, g) = cells[k];
                let p = pts[k].extend(g.z);
                extent.extend(p);
                if d > worst.0 {
                    worst = (d, p);
                }
                objects.extend(self.sky_object(&g));
            }
            self.push(FindingKind::SkyAboveWorld, FindingSeverity::High, worst.1, extent, worst.0, objects, Vec::new());
        }
    }

    /// Sky ground that comes up over the rim of the map: it shows as a strip in front of what lies behind.
    fn over_the_rim(&mut self) {
        if self.offset != 0.0 {
            return;
        }
        let over: Vec<(DVec3, f64, Ground)> = self
            .w
            .rim(&self.samples)
            .into_par_iter()
            .filter_map(|p| {
                let g = self.w.sky_ground(p.truncate())?;
                (g.z - p.z > RIM_OVER).then_some((p, g.z - p.z, g))
            })
            .collect();
        let pts: Vec<DVec2> = over.iter().map(|o| o.0.truncate()).collect();
        for part in clusters(&pts, self.w.grid.cell * 1.5) {
            let mut extent = Aabb::EMPTY;
            let mut objects = BTreeSet::new();
            let mut worst = (0.0, DVec3::ZERO);
            for &k in &part {
                let (p, d, g) = &over[k];
                extent.extend(*p);
                if *d > worst.0 {
                    worst = (*d, *p);
                }
                objects.extend(self.sky_object(g));
            }
            let severity = if worst.0 <= RIM_OVER * 4.0 {
                FindingSeverity::Low
            } else {
                graded(self.seen(worst.1), worst.0 > self.opts.height_tolerance * 4.0)
            };
            let notes = vec![FindingNote::AtTheEdge, FindingNote::VisibilityGuess];
            self.push(FindingKind::SkyAboveWorld, severity, worst.1, extent, worst.0, objects, notes);
        }
    }

    /// Sky hills between a player and another part of the map: the map shows through them.
    fn in_front(&mut self) {
        let front = super::front::Front::new(self.w, &self.scene.starts, self.opts.eye_height);
        let found = front.hides(self.w, self.opts.height_tolerance * 1.5);
        // A bank under the rim of the map has to be there, however the player looks along it.
        let bank = |p: DVec3| {
            self.samples.iter().any(|s| {
                let d = s.world_pos.truncate().distance(p.truncate());
                d < 1536.0 && p.z <= s.world_pos.z - (d - 96.0).max(0.0) * STEEP_BANK + 32.0
            })
        };
        let (banks, hills): (Vec<_>, Vec<_>) = found.into_iter().partition(|h| bank(h.at));
        for (found, bank) in [(hills, false), (banks, true)] {
        let pts: Vec<DVec2> = found.iter().map(|f| f.at.truncate()).collect();
        for part in clusters(&pts, 1024.0) {
            let mut extent = Aabb::EMPTY;
            let mut objects = BTreeSet::new();
            let mut eyes = BTreeSet::new();
            for &k in &part {
                extent.extend(found[k].at);
                eyes.insert(found[k].eye);
                if objects.len() < MAX_OBJECTS {
                    objects.extend(self.w.sky_ground(pts[k]).and_then(|g| self.sky_object(&g)));
                }
            }
            let Some(worst) = part.iter().map(|k| &found[*k]).max_by(|a, b| a.by.total_cmp(&b.by)) else { continue };
            let severity = if bank || worst.by <= self.opts.height_tolerance * 3.0 {
                FindingSeverity::Low
            } else {
                graded(true, eyes.len() > 2)
            };
            let mut notes = vec![FindingNote::VisibilityGuess];
            if bank {
                notes.push(FindingNote::ContinuesTheEdge);
            }
            self.push(FindingKind::SkyInFrontOfMap, severity, worst.at, extent, worst.by, objects, notes);
        }
        }
    }

    /// Narrow slots in the ground through which the 2D sky shows below the horizon.
    fn slots(&mut self) {
        /// Directions looked in: two per degree.
        const N: usize = 720;
        /// A wider opening is the open end of a landscape, not a slot.
        const WIDEST: usize = 24;
        let mut eyes = self.sight.eyes.clone();
        for m in super::water::mouths(self.w, &self.samples) {
            let p = ((m.sheet.lo + m.sheet.hi) * 0.5).extend(m.sheet.z);
            eyes.extend([p + DVec3::Z * 64.0, p + DVec3::Z * 128.0]);
        }
        let found: Vec<(DVec3, f64)> = eyes
            .par_iter()
            .flat_map_iter(|eye| {
                let line = self.sight.skyline(self.w, *eye, N);
                let low = |k: usize| line[k % N].0 < -0.005;
                let mut out = Vec::new();
                for s in 0..N {
                    if !low(s) || low(s + N - 1) {
                        continue;
                    }
                    let n = (1..=WIDEST).find(|n| !low(s + n));
                    let Some(n) = n else { continue };
                    let side = |from: usize| {
                        (from..from + 6).map(|k| line[k % N]).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or((0.0, 0.0))
                    };
                    let (a, b) = (side(s + N - 6), side(s + n));
                    if a.0 > 0.02 && b.0 > 0.02 {
                        let mid = (s as f64 + n as f64 * 0.5 - 0.5) / N as f64 * std::f64::consts::TAU;
                        let at = *eye + (DVec2::from_angle(mid) * a.1.min(b.1)).extend(0.0);
                        out.push((at, n as f64 * 360.0 / N as f64));
                    }
                }
                out
            })
            .collect();
        let pts: Vec<DVec2> = found.iter().map(|f| f.0.truncate()).collect();
        for part in clusters(&pts, 1024.0) {
            let extent = Aabb::from_points(part.iter().map(|k| found[*k].0));
            let worst = part.iter().map(|k| found[*k]).max_by(|a, b| a.1.total_cmp(&b.1));
            let Some((pos, wide)) = worst else { continue };
            let objects: BTreeSet<ObjRef> =
                self.w.sky_ground(pos.truncate()).and_then(|g| self.sky_object(&g)).into_iter().collect();
            let severity = graded(true, wide >= 2.0 && part.len() > 2);
            let notes = vec![FindingNote::VisibilityGuess];
            self.push(FindingKind::SkyBelowHorizon, severity, pos, extent, wide, objects, notes);
        }
    }

    /// Can a player on the map's ground probably see `p`?
    fn seen(&self, p: DVec3) -> bool {
        self.sight.sees(self.w, p)
    }

    fn holes(&mut self) {
        let mut ground = Aabb::EMPTY;
        for t in self.w.sky.tris.iter().filter(|t| matches!(t.kind, Kind::Disp | Kind::Water)) {
            for p in t.p {
                ground.extend(p);
            }
        }
        if ground.is_empty() {
            return;
        }
        let mut widths: Vec<f64> = self
            .scene
            .sky
            .tiles
            .iter()
            .map(|t| {
                let s = Aabb::from_points(t.mesh.base_positions.iter().copied()).size() * self.scene.space.scale;
                s.x.min(s.y)
            })
            .filter(|w| *w > 1.0)
            .collect();
        widths.sort_by(f64::total_cmp);
        let Some(tile) = widths.get(widths.len() / 2).copied() else { return };
        let size = ground.size();
        let cell = (tile / 4.0).max(size.x / 384.0).max(size.y / 384.0);
        let (nx, ny) = ((size.x / cell).round().max(1.0) as usize, (size.y / cell).round().max(1.0) as usize);
        let at = |i: usize| ground.min.truncate() + DVec2::new((i % nx) as f64 + 0.5, (i / nx) as f64 + 0.5) * cell;
        let covered: Vec<bool> = (0..nx * ny).into_par_iter().map(|i| self.w.sky_ground(at(i)).is_some()).collect();
        // Closed holes: not reached from the border of the sky ground.
        let mut open = vec![false; nx * ny];
        let mut queue: VecDeque<usize> = (0..nx * ny)
            .filter(|i| {
                let (x, y) = (i % nx, i / nx);
                !covered[*i] && (x == 0 || y == 0 || x == nx - 1 || y == ny - 1)
            })
            .collect();
        for i in &queue {
            open[*i] = true;
        }
        while let Some(i) = queue.pop_front() {
            let (x, y) = (i % nx, i / nx);
            let mut go = |j: usize| {
                if !covered[j] && !open[j] {
                    open[j] = true;
                    queue.push_back(j);
                }
            };
            if x > 0 {
                go(i - 1)
            }
            if x + 1 < nx {
                go(i + 1)
            }
            if y > 0 {
                go(i - nx)
            }
            if y + 1 < ny {
                go(i + nx)
            }
        }
        // Notches: a missing tile at the border has ground on two opposite sides.
        let span = (tile * 1.1 / cell).ceil() as usize;
        let notch = |i: usize| {
            let (x, y) = (i % nx, i / nx);
            let run =
                |ok: &dyn Fn(usize) -> Option<usize>| (1..=span).find_map(|k| ok(k).filter(|j| covered[*j]).map(|_| k));
            let w = run(&|k| x.checked_sub(k).map(|x| y * nx + x));
            let e = run(&|k| (x + k < nx).then(|| y * nx + x + k));
            let s = run(&|k| y.checked_sub(k).map(|y| y * nx + x));
            let n = run(&|k| (y + k < ny).then(|| (y + k) * nx + x));
            let both = |a: Option<usize>, b: Option<usize>| matches!((a, b), (Some(a), Some(b)) if a + b <= span + 1);
            both(w, e) || both(s, n)
        };
        let missing: Vec<usize> = (0..nx * ny)
            .into_par_iter()
            .filter(|&i| !covered[i] && (!open[i] || notch(i)))
            // Under the map nobody sees it.
            .filter(|&i| !self.w.grid.is_inside(at(i)))
            .collect();
        let pts: Vec<DVec2> = missing.iter().map(|i| at(*i)).collect();
        for part in clusters(&pts, cell * 1.1) {
            let area = part.len() as f64 * cell * cell;
            if part.len() < 3 || area < tile * tile * 0.1 {
                continue;
            }
            let closed = part.iter().any(|k| !open[missing[*k]]);
            let mut flat = Aabb::EMPTY;
            for &k in &part {
                flat.extend(pts[k].extend(0.0));
            }
            let flat = flat.expand(cell * 0.5);
            // The height and the tiles around the hole.
            let mut objects = BTreeSet::new();
            let mut z = (f64::INFINITY, f64::NEG_INFINITY);
            for &k in &part {
                let i = missing[k];
                let (x, y) = (i % nx, i / nx);
                let mut nb = Vec::new();
                if x > 0 {
                    nb.push(i - 1)
                }
                if x + 1 < nx {
                    nb.push(i + 1)
                }
                if y > 0 {
                    nb.push(i - nx)
                }
                if y + 1 < ny {
                    nb.push(i + nx)
                }
                for j in nb.into_iter().filter(|j| covered[*j]) {
                    if let Some(g) = self.w.sky_ground(at(j)) {
                        z = (z.0.min(g.z), z.1.max(g.z));
                        objects.extend(self.sky_object(&g));
                    }
                }
            }
            if z.0 > z.1 {
                continue;
            }
            let mid = part.iter().map(|k| pts[*k]).sum::<DVec2>() / part.len() as f64;
            let c =
                part.iter().map(|k| pts[*k]).min_by(|a, b| a.distance(mid).total_cmp(&b.distance(mid))).unwrap_or(mid);
            let seen = self.seen(c.extend(z.1));
            let severity = match (seen, closed) {
                (true, true) => FindingSeverity::High,
                (true, false) => FindingSeverity::Medium,
                (false, _) => FindingSeverity::Low,
            };
            let extent = Aabb::new(flat.min.with_z(z.0), flat.max.with_z(z.1));
            let pos = c.extend((z.0 + z.1) * 0.5);
            self.push(FindingKind::HoleInSky, severity, pos, extent, area, objects, vec![FindingNote::VisibilityGuess]);
        }
    }

    /// Rivers that leave the map: does the water of the sky room carry them on?
    fn water(&mut self) {
        let strips = super::water::strips(self.scene);
        if strips.is_empty() {
            return;
        }
        let tol = self.opts.height_tolerance;
        for m in super::water::mouths(self.w, &self.samples) {
            let Some((i, gap)) = super::water::next_strip(&m, &strips) else { continue };
            if m.short > AT_EDGE {
                let mid = (m.sheet.lo + m.sheet.hi) * 0.5;
                let extent = Aabb::new(m.sheet.lo.extend(m.sheet.z), m.sheet.hi.extend(m.sheet.z));
                let severity = if m.visible { FindingSeverity::Medium } else { FindingSeverity::Low };
                let notes = vec![FindingNote::MapWaterEnds, FindingNote::VisibilityGuess];
                let at = mid.extend(m.sheet.z);
                self.push(FindingKind::WaterBreak, severity, at, extent, m.short, BTreeSet::new(), notes);
            }
            if let Some(c) = super::water::course(self.w, &m).filter(|c| c.closed || !c.lip.is_empty()) {
                let mut objects = BTreeSet::new();
                let mut extent = Aabb::new(c.worst, c.worst);
                for p in &c.lip {
                    extent.extend(*p);
                    objects.extend(self.w.sky_ground(p.truncate()).and_then(|g| self.sky_object(&g)));
                }
                let mut notes = vec![FindingNote::GroundOverWater, FindingNote::VisibilityGuess];
                if c.closed {
                    notes.push(FindingNote::MayBeOnPurpose);
                }
                let severity = graded(m.visible, c.rise > tol);
                self.push(FindingKind::WaterBreak, severity, c.worst, extent, c.rise, objects, notes);
            }
            let off = strips[i].sheet.z - m.sheet.z;
            if off.abs() <= tol && gap <= AT_EDGE {
                continue;
            }
            let value = if off.abs() > tol { off } else { gap };
            let mid = (m.sheet.lo + m.sheet.hi) * 0.5;
            let extent = Aabb::new(m.sheet.lo.extend(m.sheet.z), m.sheet.hi.extend(m.sheet.z));
            let objs = BTreeSet::from([self.scene.sky.brushes[strips[i].brush].obj]);
            let severity = graded(m.visible, true);
            let notes = vec![FindingNote::VisibilityGuess];
            self.push(FindingKind::WaterBreak, severity, mid.extend(m.sheet.z), extent, value, objs, notes);
        }
        for g in super::water::gaps(self.w, &strips) {
            let (a, b) = (g.from, g.to);
            let mid = (a.lo.max(b.lo) + a.hi.min(b.hi)) * 0.5;
            let extent = Aabb::new(a.lo.min(b.lo).extend(a.z), a.hi.max(b.hi).extend(a.z));
            let severity = if self.seen(mid.extend(a.z)) { FindingSeverity::Medium } else { FindingSeverity::Low };
            let objs = strips
                .iter()
                .filter(|s| s.sheet == a || s.sheet == b)
                .map(|s| self.scene.sky.brushes[s.brush].obj)
                .collect();
            let notes = vec![FindingNote::VisibilityGuess];
            self.push(FindingKind::WaterBreak, severity, mid.extend(a.z), extent, g.length, objs, notes);
        }
    }

    /// Sky displacements whose edges run along each other but do not meet: same size, or a fine tile (or two small
    /// ones) against a coarse one. Every vertex of one edge is held against the line of the other.
    fn seams(&mut self) {
        /// One edge of a tile, in the sky room: its base ends and its vertices.
        struct Edge {
            tile: usize,
            a: DVec2,
            b: DVec2,
            line: Vec<DVec3>,
        }
        const BIN: f64 = 64.0;
        let mut edges: Vec<Edge> = Vec::new();
        for (i, t) in self.scene.sky.tiles.iter().enumerate() {
            let n = t.mesh.row_len;
            if n < 2 || t.mesh.positions.len() != n * n {
                continue;
            }
            for e in 0..4 {
                let idx = edge_line(n, e);
                let base = |k: usize| t.mesh.base_positions[k].truncate();
                edges.push(Edge {
                    tile: i,
                    a: base(idx[0]),
                    b: base(idx[n - 1]),
                    line: idx.iter().map(|k| t.mesh.positions[*k]).collect(),
                });
            }
        }
        let mut bins: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
        for (k, e) in edges.iter().enumerate() {
            let (lo, hi) = ((e.a.min(e.b) - 0.5) / BIN, (e.a.max(e.b) + 0.5) / BIN);
            for x in lo.x.floor() as i64..=hi.x.floor() as i64 {
                for y in lo.y.floor() as i64..=hi.y.floor() as i64 {
                    bins.entry((x, y)).or_default().push(k);
                }
            }
        }
        // The widest opening of edge `e` against edge `o`, in the sky room.
        let opening = |e: &Edge, o: &Edge| -> Option<(f64, DVec3)> {
            let along = o.b - o.a;
            let len = along.length();
            if len < 1.0 {
                return None;
            }
            let u = along / len;
            if u.perp_dot(e.a - o.a).abs() > 0.1 || u.perp_dot(e.b - o.a).abs() > 0.1 {
                return None;
            }
            let last = e.line.len() - 1;
            let mut worst: Option<(f64, DVec3)> = None;
            let mut shared = 0;
            for (k, v) in e.line.iter().enumerate() {
                let s = u.dot(e.a.lerp(e.b, k as f64 / last as f64) - o.a) / len;
                if !(-1e-4..=1.0 + 1e-4).contains(&s) {
                    continue;
                }
                shared += 1;
                let t = s.clamp(0.0, 1.0) * (o.line.len() - 1) as f64;
                let i = (t as usize).min(o.line.len() - 2);
                let at = o.line[i].lerp(o.line[i + 1], t - i as f64);
                let d = v.distance(at);
                if worst.is_none_or(|w| d > w.0) {
                    worst = Some((d, v.lerp(at, 0.5)));
                }
            }
            // Touching at one corner only is no shared edge.
            worst.filter(|_| shared > 1)
        };
        let scale = self.scene.space.scale;
        let mut bad: HashMap<(usize, usize), (f64, DVec3)> = HashMap::new();
        for e in &edges {
            let mut near: Vec<usize> = Vec::new();
            for p in [e.a, e.b, (e.a + e.b) * 0.5] {
                let key = ((p.x / BIN).floor() as i64, (p.y / BIN).floor() as i64);
                near.extend(bins.get(&key).into_iter().flatten());
            }
            near.sort_unstable();
            near.dedup();
            for o in near.into_iter().map(|k| &edges[k]).filter(|o| o.tile != e.tile) {
                let Some((d, p)) = opening(e, o) else { continue };
                let (gap, pos) = (d * scale, self.scene.space.to_world(p));
                if gap <= SEAM || self.w.grid.deep(pos.truncate()) {
                    continue;
                }
                let slot = bad.entry((e.tile.min(o.tile), e.tile.max(o.tile))).or_insert((gap, pos));
                if gap > slot.0 {
                    *slot = (gap, pos);
                }
            }
        }
        let mut bad: Vec<_> = bad.into_iter().collect();
        bad.sort_by(|a, b| b.1.0.total_cmp(&a.1.0).then(a.0.cmp(&b.0)));
        for ((a, b), (gap, pos)) in bad {
            let objects = BTreeSet::from([self.scene.sky.tiles[a].obj(), self.scene.sky.tiles[b].obj()]);
            let severity = if gap <= self.opts.height_tolerance {
                FindingSeverity::Low
            } else {
                graded(self.seen(pos), gap > self.opts.height_tolerance * 4.0)
            };
            let extent = Aabb::new(pos, pos).expand(gap);
            let notes = vec![FindingNote::VisibilityGuess];
            self.push(FindingKind::UnsewnSkySeam, severity, pos, extent, gap, objects, notes);
        }
    }

    fn props(&mut self) {
        let list: Vec<Option<(FindingKind, FindingSeverity, DVec3, Aabb, f64, Vec<FindingNote>)>> =
            (0..self.scene.props.len())
                .into_par_iter()
                .map(|i| if self.w.is_ground[i] { None } else { self.prop(i) })
                .collect();
        for (i, f) in list.into_iter().enumerate() {
            let Some((kind, severity, pos, extent, value, notes)) = f else { continue };
            let objects = BTreeSet::from([self.scene.props[i].obj]);
            self.push(kind, severity, pos, extent, value, objects, notes);
        }
    }

    fn prop(&self, i: usize) -> Option<(FindingKind, FindingSeverity, DVec3, Aabb, f64, Vec<FindingNote>)> {
        let p = &self.scene.props[i];
        if airborne(&p.model) {
            return None;
        }
        let at = self.scene.space.to_world(p.origin);
        let tol = self.opts.prop_tolerance;
        let body = self.w.bodies[i].as_ref();
        let bounds = body.map_or(Aabb::new(at, at), |b| b.bounds);
        let mid = bounds.center().truncate();
        if self.w.well_inside(mid) {
            let ground = self.w.grid.index(mid).map(|k| self.w.grid.ground[k]).filter(|z| !z.is_nan())?;
            let over = bounds.max.z - ground;
            if over <= 0.0 {
                return None;
            }
            // It only shows where the player looks past it at the sky.
            let shows = self.sight.against_sky(self.w, mid.extend(bounds.max.z));
            let severity = graded(shows, over > self.opts.eye_height);
            let mut notes = vec![FindingNote::VisibilityGuess];
            if body.is_none() {
                notes.push(FindingNote::OriginOnly);
            }
            return Some((FindingKind::SkyPropInsideMap, severity, mid.extend(bounds.min.z), bounds, over, notes));
        }
        let Some(body) = body else {
            let g = self.w.support(at, tol * 2.0)?;
            let gap = at.z - g;
            return (gap > tol * 2.0).then(|| {
                let severity = if self.seen(at) { FindingSeverity::Medium } else { FindingSeverity::Low };
                (FindingKind::FloatingSkyProp, severity, at, bounds, gap, vec![FindingNote::OriginOnly])
            });
        };
        // Every foot has to reach the ground: a cluster on a slope may be buried uphill, but not hang downhill.
        let mut feet: Vec<(f64, DVec3)> =
            body.base.iter().filter_map(|v| self.w.support(*v, tol).map(|g| (v.z - g, *v))).collect();
        feet.sort_by(|a, b| a.0.total_cmp(&b.0));
        let middle = feet.get(feet.len() / 2).map_or(0.0, |f| f.0);
        let Some((gap, foot)) = feet.last().copied() else {
            let foot = mid.extend(bounds.min.z);
            let severity = if self.seen(foot) { FindingSeverity::Medium } else { FindingSeverity::Low };
            let over = bounds.min.z - self.w.sky.bounds.min.z;
            let notes = vec![FindingNote::NoGroundBelow, FindingNote::VisibilityGuess];
            return Some((FindingKind::FloatingSkyProp, severity, foot, bounds, over.max(0.0), notes));
        };
        let height = bounds.size().z;
        if gap > tol {
            // Hanging as a whole is worse than one side of a cluster over a slope.
            let severity = graded(self.seen(foot), middle > tol * 2.0);
            return Some((
                FindingKind::FloatingSkyProp,
                severity,
                foot,
                bounds,
                gap,
                vec![FindingNote::VisibilityGuess],
            ));
        }
        if -gap > tol && -gap > height * SUNK_SHARE {
            return Some((FindingKind::SunkSkyProp, FindingSeverity::Low, foot, bounds, -gap, Vec::new()));
        }
        if let Some(bad) = misplaced(self.w, body, self.opts.prop_slope) {
            let severity = if self.seen(foot) { FindingSeverity::Medium } else { FindingSeverity::Low };
            let mut notes = vec![FindingNote::VisibilityGuess];
            let value = match bad {
                Bad::Steep(slope) => slope,
                Bad::Water => {
                    notes.push(FindingNote::InWater);
                    0.0
                }
                Bad::Rim => {
                    notes.push(FindingNote::AtTheEdge);
                    0.0
                }
            };
            return Some((FindingKind::MisplacedSkyProp, severity, foot, bounds, value, notes));
        }
        None
    }
}

/// Why a prop does not belong where it stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Bad {
    Water,
    /// Across the rim of the map.
    Rim,
    /// Ground this steep, in degrees.
    Steep(f64),
}

/// Judged at the feet of a prop: one of them in water (a tree of a cluster), or half of them on the map's own rim or
/// a steep slope.
pub(super) fn misplaced(w: &Work, body: &Body, limit: f64) -> Option<Bad> {
    let feet = body.base.len();
    let share = |f: &dyn Fn(DVec2) -> bool| body.base.iter().filter(|v| f(v.truncate())).count();
    // Not one tree of a cluster in the water, nor leaning over it.
    let shore = |q: DVec2| {
        w.wet(q) || (0..8).any(|k| w.wet(q + DVec2::from_angle(f64::from(k) * std::f64::consts::TAU / 8.0) * WATERSIDE))
    };
    if share(&shore) > 0 {
        return Some(Bad::Water);
    }
    let on_map = |q: DVec2| {
        [DVec2::ZERO, DVec2::X, DVec2::NEG_X, DVec2::Y, DVec2::NEG_Y]
            .iter()
            .any(|d| w.world_ground(q + *d * 64.0).is_some())
    };
    if share(&on_map) * 2 >= feet {
        return Some(Bad::Rim);
    }
    let steep: Vec<f64> =
        body.base.iter().filter_map(|v| w.slope(v.truncate())).filter(|s| *s > limit).collect();
    (steep.len() * 2 > feet).then(|| Bad::Steep(steep.iter().copied().fold(0.0, f64::max)))
}

/// Grid indices of edge `e` of a displacement with `n` vertices a side.
pub(super) fn edge_line(n: usize, e: usize) -> Vec<usize> {
    (0..n)
        .map(|k| match e {
            0 => k,
            1 => k * n,
            2 => (n - 1) * n + k,
            _ => k * n + n - 1,
        })
        .collect()
}
