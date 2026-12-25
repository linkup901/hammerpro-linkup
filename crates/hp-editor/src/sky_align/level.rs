//! Reshaping the sky ground: to the map's edge, off sky cliffs, out of the map, and under rivers.
//!
//! All sky displacements are one net of shared vertices, so tiles that meet keep meeting. Only heights change.

use std::collections::{HashMap, HashSet};

use glam::{DVec2, DVec3};
use rayon::prelude::*;

use super::analyse::edge_line;
use super::field::{Field, Kind, Tri};
use super::fix::tile_with;
use super::scene::SkyScene;
use super::water::{self, Sheet};
use super::work::Work;
use super::{EdgeSample, EdgeStatus, FindingKind, SkyAlignReport, SkyFixPlan, SkyFixRequest, SkyFixSkip};
use crate::{Document, ObjRef};

/// The sky ground is laid this far under the map's edge, so the two never flicker.
const UNDER: f64 = 4.0;
/// Sky ground inside the outline stays at least this far under the playable ground.
const CLEAR: f64 = 8.0;
/// Ground this much lower than anything playable, next to the map, was sunk on purpose.
const VOID: f64 = 32.0;
/// ... and it is the size of a map's surroundings, not a landscape of its own.
const VOID_REACH: f64 = 6000.0;
/// The steepest slope (rise over run) that smoothing leaves.
const STEEPEST: f64 = 0.84;
/// Smoothing stays within this distance of the map.
const NEAR_MAP: f64 = 6000.0;
/// A vertex this close to the edge takes the edge's height as it is, however steep the edge runs.
const RIM: f64 = 48.0;

/// The vertices of all sky tiles, shared where tiles meet. World units.
pub(super) struct Net {
    xy: Vec<DVec2>,
    z: Vec<f64>,
    old: Vec<f64>,
    /// Per tile (index into the scene's tiles): vertex of each grid point.
    tiles: Vec<Vec<usize>>,
    /// First triangle of each tile in the sky field.
    first: Vec<usize>,
    /// Vertices joined by a triangle edge.
    next: Vec<Vec<usize>>,
    /// Longest triangle edge at each vertex.
    reach: Vec<f64>,
}

impl Net {
    pub fn new(scene: &SkyScene) -> Net {
        let mut n = Net {
            xy: Vec::new(),
            z: Vec::new(),
            old: Vec::new(),
            tiles: Vec::new(),
            first: Vec::new(),
            next: Vec::new(),
            reach: Vec::new(),
        };
        let mut at: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
        let mut tri = 0;
        for t in &scene.sky.tiles {
            n.first.push(tri);
            tri += t.mesh.indices.len() / 3;
            let ids: Vec<usize> = t
                .mesh
                .positions
                .iter()
                .map(|p| {
                    let q = scene.space.to_world(*p);
                    let key = ((p.x * 8.0).round() as i64, (p.y * 8.0).round() as i64);
                    let list = at.entry(key).or_default();
                    if let Some(&k) = list.iter().find(|k| (n.z[**k] - q.z).abs() < 16.0) {
                        return k;
                    }
                    n.xy.push(q.truncate());
                    n.z.push(q.z);
                    list.push(n.xy.len() - 1);
                    n.xy.len() - 1
                })
                .collect();
            n.tiles.push(ids);
        }
        n.old = n.z.clone();
        n.next = vec![Vec::new(); n.z.len()];
        n.reach = vec![0.0; n.z.len()];
        for (t, ids) in scene.sky.tiles.iter().zip(&n.tiles) {
            for k in t.mesh.indices.chunks_exact(3) {
                let v = [ids[k[0] as usize], ids[k[1] as usize], ids[k[2] as usize]];
                for a in v {
                    for b in v {
                        if a != b && !n.next[a].contains(&b) {
                            n.next[a].push(b);
                            n.reach[a] = n.reach[a].max(n.xy[a].distance(n.xy[b]));
                        }
                    }
                }
            }
        }
        n
    }

    fn changed(&self, i: usize) -> bool {
        (self.z[i] - self.old[i]).abs() > 0.05
    }

    fn field(&self, scene: &SkyScene) -> Field {
        let mut tris = Vec::new();
        for (k, (t, ids)) in scene.sky.tiles.iter().zip(&self.tiles).enumerate() {
            if t.mesh.face_normal.z <= 0.05 {
                continue;
            }
            for i in t.mesh.indices.chunks_exact(3) {
                let p = [i[0], i[1], i[2]].map(|j| self.xy[ids[j as usize]].extend(self.z[ids[j as usize]]));
                tris.push(Tri { p, kind: Kind::Disp, src: k as u32 });
            }
        }
        Field::new(tris, 128.0)
    }

    /// Where a fine tile meets a coarse one, the fine vertices in between lie on the coarse edge.
    fn chords(&self, scene: &SkyScene) -> Vec<(usize, usize, usize, f64)> {
        let mut by_edge: HashMap<[i64; 4], Vec<(usize, Vec<usize>)>> = HashMap::new();
        for (t, ids) in scene.sky.tiles.iter().zip(&self.tiles) {
            let n = t.mesh.row_len;
            for e in 0..4 {
                let line = edge_line(n, e);
                let q = |k: usize| {
                    let p = t.mesh.base_positions[k];
                    [(p.x * 4.0).round() as i64, (p.y * 4.0).round() as i64]
                };
                let (a, b) = (q(line[0]), q(line[n - 1]));
                let mut v: Vec<usize> = line.iter().map(|k| ids[*k]).collect();
                let (a, b) = if a > b {
                    v.reverse();
                    (b, a)
                } else {
                    (a, b)
                };
                by_edge.entry([a[0], a[1], b[0], b[1]]).or_default().push((n, v));
            }
        }
        let mut out = Vec::new();
        for list in by_edge.values() {
            let Some(coarse) = list.iter().min_by_key(|l| l.0) else { continue };
            for fine in list.iter().filter(|l| l.0 > coarse.0) {
                let step = (fine.0 - 1) / (coarse.0 - 1);
                for (k, v) in fine.1.iter().enumerate() {
                    if k % step != 0 {
                        let i = k / step;
                        out.push((*v, coarse.1[i], coarse.1[i + 1], (k % step) as f64 / step as f64));
                    }
                }
            }
        }
        out
    }

    /// Slope at every vertex in degrees, with the heights `z`.
    fn slopes(&self, scene: &SkyScene, z: &[f64]) -> Vec<f64> {
        let mut sum = vec![DVec3::ZERO; z.len()];
        for (t, ids) in scene.sky.tiles.iter().zip(&self.tiles) {
            for k in t.mesh.indices.chunks_exact(3) {
                let v = [ids[k[0] as usize], ids[k[1] as usize], ids[k[2] as usize]];
                let p = v.map(|i| self.xy[i].extend(z[i]));
                let c = (p[1] - p[0]).cross(p[2] - p[0]);
                let c = if c.z < 0.0 { -c } else { c };
                for i in v {
                    sum[i] += c;
                }
            }
        }
        sum.iter().map(|c| c.truncate().length().atan2(c.z).to_degrees()).collect()
    }

    /// The blend that belongs to a slope, learned per material from the sky ground itself: many maps paint rock on
    /// what is steep. Materials without such a rule are left out.
    fn blends(&self, doc: &Document, scene: &SkyScene, slopes: &[f64]) -> HashMap<String, [f64; 5]> {
        let mut sums: HashMap<String, [(f64, f64); 5]> = HashMap::new();
        for (t, ids) in scene.sky.tiles.iter().zip(&self.tiles) {
            let Some(m) = material(doc, t) else { continue };
            if t.mesh.alphas.len() != ids.len() {
                continue;
            }
            let s = sums.entry(m).or_default();
            for (i, a) in ids.iter().zip(&t.mesh.alphas) {
                let k = ((slopes[*i] / 15.0) as usize).min(4);
                s[k].0 += a;
                s[k].1 += 1.0;
            }
        }
        sums.into_iter()
            .filter_map(|(m, s)| {
                let mean = |k: usize| s[k].0 / s[k].1;
                let flat = (0..2).filter(|k| s[*k].1 >= 50.0).map(mean).next()?;
                let steep = (3..5).rev().filter(|k| s[*k].1 >= 20.0).map(mean).next()?;
                if (steep - flat).abs() < 0.25 {
                    return None;
                }
                let mut out = [flat, flat, (flat + steep) * 0.5, steep, steep];
                for k in 0..5 {
                    if s[k].1 >= 20.0 {
                        out[k] = mean(k);
                    }
                }
                Some((m, out))
            })
            .collect()
    }

    /// Writes the changed tiles into `plan` and takes the props that stand on them along.
    pub fn commit(mut self, doc: &Document, scene: &SkyScene, w: &Work, plan: &mut SkyFixPlan) {
        for (v, a, b, t) in self.chords(scene) {
            if self.changed(a) || self.changed(b) || self.changed(v) {
                self.z[v] = self.z[a] * (1.0 - t) + self.z[b] * t;
            }
        }
        let (was, now) = (self.slopes(scene, &self.old), self.slopes(scene, &self.z));
        let blends = self.blends(doc, scene, &was);
        for (t, ids) in scene.sky.tiles.iter().zip(&self.tiles) {
            if !ids.iter().any(|i| self.changed(*i)) {
                continue;
            }
            if t.in_instance.is_some() {
                plan.skipped.push((Some(t.obj()), SkyFixSkip::InInstance));
                continue;
            }
            let v: Vec<DVec3> = t
                .mesh
                .positions
                .iter()
                .zip(ids)
                .map(|(p, i)| {
                    if self.changed(*i) { p.with_z(p.z + (self.z[*i] - self.old[*i]) / scene.space.scale) } else { *p }
                })
                .collect();
            for (a, b) in t.mesh.positions.iter().zip(&v) {
                if a != b {
                    plan.preview.push([*a, *b]);
                }
            }
            if let Some(mut d) = tile_with(doc, t, &v) {
                // Rock that was painted on a wall does not stay on the meadow it became, and the other way round.
                if let Some(rule) = material(doc, t).and_then(|m| blends.get(&m))
                    && d.alphas.len() == ids.len()
                {
                    for (a, i) in d.alphas.iter_mut().zip(ids) {
                        if (was[*i] - now[*i]).abs() > 8.0 {
                            let by = blend_at(rule, now[*i]) - blend_at(rule, was[*i]);
                            *a = (*a + by * 255.0).clamp(0.0, 255.0).round();
                        }
                    }
                }
                plan.tiles.push((t.face, d));
            }
        }
        if plan.tiles.is_empty() {
            return;
        }
        let after = self.field(scene);
        for (i, p) in scene.props.iter().enumerate() {
            if p.in_instance || w.is_ground[i] {
                continue;
            }
            let q = scene.space.to_world(p.origin).truncate();
            let (Some(a), Some(b)) = (w.sky_ground(q), after.ground(q, w.ceiling)) else { continue };
            // Only what stood on the ground goes with it; a tree over sunk ground was at the right height already.
            let (base, tall) = match &w.bodies[i] {
                Some(b) => (b.bounds.min.z, b.bounds.size().z),
                None => (scene.space.to_world(p.origin).z, 0.0),
            };
            let stood = (base - a.z).abs() <= 64.0 + tall * 0.75;
            let low = scene.space.to_sky(DVec3::Z * (base + b.z - a.z)).z;
            let stays = scene.room.is_none_or(|r| low >= r.min.z);
            if stood && stays && (b.z - a.z).abs() > 1.0 && a.kind == Kind::Disp {
                let d = DVec3::Z * ((b.z - a.z) / scene.space.scale);
                plan.moves.push((p.obj, d));
                plan.preview.push([p.origin, p.origin + d]);
            }
        }
    }
}

fn material(doc: &Document, t: &super::scene::Tile) -> Option<String> {
    let side = doc.scene().solid(t.face.solid)?.solid.sides.get(t.face.side)?;
    Some(side.material.to_ascii_lowercase())
}

/// The blend for a slope, between the middles of the 15 degree steps of `rule`.
fn blend_at(rule: &[f64; 5], slope: f64) -> f64 {
    let x = (slope / 15.0 - 0.5).clamp(0.0, 4.0);
    let k = (x as usize).min(3);
    rule[k] + (rule[k + 1] - rule[k]) * (x - k as f64)
}

fn fade(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// What the edge asks of one vertex.
#[derive(Clone, Copy, Default)]
struct Pull {
    /// Distance to the nearest open edge sample.
    d: f64,
    /// Height to lay the ground at when it is at the edge.
    target: f64,
    /// How far the ground at the edge has to move, averaged over the samples around.
    by: f64,
    /// Over what distance the change fades out.
    blend: f64,
    /// The nearest sample is not fine.
    faulty: bool,
    /// The nearest sample is one to lay the ground to.
    fix: bool,
}

/// Under the map, not on its rim: a vertex that lies on the outline itself belongs to the edge.
fn under_map(w: &Work, q: DVec2) -> bool {
    [DVec2::ZERO, DVec2::X, DVec2::NEG_X, DVec2::Y, DVec2::NEG_Y]
        .iter()
        .all(|d| w.world_ground(q + *d * 16.0).is_some())
}

fn is_faulty(s: &EdgeSample) -> bool {
    matches!(s.status, EdgeStatus::StepUp | EdgeStatus::StepDown)
}

pub(super) fn match_edge(
    doc: &Document,
    scene: &SkyScene,
    report: &SkyAlignReport,
    w: &Work,
    req: &SkyFixRequest,
    plan: &mut SkyFixPlan,
) {
    let open: Vec<&EdgeSample> = report.samples.iter().filter(|s| s.status != EdgeStatus::Closed).collect();
    let wrong = |k: FindingKind| report.findings.iter().any(|f| f.kind == k);
    let cliffs: HashSet<ObjRef> = report
        .findings
        .iter()
        .filter(|f| req.cliffs && f.kind == FindingKind::SkyCliff && f.severity > super::FindingSeverity::Low)
        .flat_map(|f| f.objects.iter().copied())
        .collect();
    let steps = open.iter().any(|s| is_faulty(s));
    if open.is_empty() || !(steps || !cliffs.is_empty() || wrong(FindingKind::SkyAboveWorld)) {
        return;
    }
    let base = if req.blend.is_finite() { req.blend.clamp(64.0, 16384.0) } else { 1600.0 };
    let mut n = Net::new(scene);
    let count = n.z.len();
    let inside: Vec<bool> =
        n.xy.par_iter().map(|q| w.grid.near_inside(*q) && under_map(w, *q)).collect();
    let low_world = w.grid.ground.iter().copied().filter(|z| !z.is_nan()).fold(f64::INFINITY, f64::min);
    let edge_z = |s: &EdgeSample| s.world_z.unwrap_or(s.world_pos.z);
    // Beside a fault the neighbouring edge is laid exactly as well, not only within the tolerance.
    let bad: Vec<DVec2> = open.iter().filter(|s| is_faulty(s)).map(|s| s.world_pos.truncate()).collect();
    let fix: Vec<bool> = open
        .iter()
        .map(|s| {
            is_faulty(s)
                || (s.status == EdgeStatus::Ok
                    && s.delta.is_some_and(|d| (d + UNDER).abs() > 6.0 && d.abs() < 64.0)
                    && bad.iter().any(|b| b.distance(s.world_pos.truncate()) < base))
        })
        .collect();
    // Sunk ground: a hole to be laid new, not a height to be corrected.
    let sunk = sunk_ground(&n, w, &inside, &open, low_world - VOID);
    let deep_edge = |s: &EdgeSample| s.sky_z.is_some_and(|z| z < low_world - VOID);
    let pulls: Vec<Pull> = n
        .xy
        .par_iter()
        .map(|q| {
            let mut p = Pull { d: f64::INFINITY, blend: base, ..Pull::default() };
            let (mut sum, mut by, mut blend) = (0.0, 0.0, 0.0);
            for (s, fix) in open.iter().zip(&fix) {
                let d = s.world_pos.truncate().distance(*q);
                if d < p.d {
                    p.d = d;
                    p.target = edge_z(s) - UNDER;
                    p.faulty = is_faulty(s);
                    p.fix = *fix;
                }
                if deep_edge(s) {
                    continue;
                }
                let Some(delta) = s.delta else { continue };
                let k = 1.0 / (d + 32.0).powi(3);
                let move_by = if *fix { -UNDER - delta } else { 0.0 };
                sum += k;
                by += k * move_by;
                blend += k * base.max(move_by.abs() * 2.5);
            }
            if sum > 0.0 {
                p.by = by / sum;
                p.blend = blend / sum;
            }
            p
        })
        .collect();
    let cap = caps(&n, w, &inside);
    // The bed of a river stays under its water, whatever the banks do.
    let lid: Vec<f64> = (0..count)
        .into_par_iter()
        .map(|i| match w.sky.water(n.xy[i]) {
            Some(g) if !inside[i] && n.old[i] < g.z => g.z - (g.z - n.old[i]).min(8.0),
            _ => f64::INFINITY,
        })
        .collect();
    let old = n.old.clone();
    for i in 0..count {
        let p = &pulls[i];
        if inside[i] {
            continue;
        }
        if sunk[i] {
            continue;
        }
        if p.d < RIM && p.fix {
            n.z[i] = p.target;
        } else if p.d < p.blend {
            n.z[i] = old[i] + p.by * (1.0 - fade(p.d / p.blend));
        }
    }
    lay_sunk(&mut n, &sunk, &inside, &pulls);
    // Inner vertices: sunk stays sunk, what comes up through the map goes down; the ones a triangle over the edge
    // hangs on come up as far as the map allows.
    let mut in_cliff = vec![false; count];
    for (t, ids) in scene.sky.tiles.iter().zip(&n.tiles).filter(|(t, _)| cliffs.contains(&t.obj())) {
        debug_assert_eq!(t.mesh.positions.len(), ids.len());
        for i in ids {
            in_cliff[*i] = true;
        }
    }
    let border: Vec<bool> = (0..count).map(|i| inside[i] && n.next[i].iter().any(|j| !inside[*j])).collect();
    for i in 0..count {
        if inside[i] {
            let up = border[i] && (pulls[i].faulty || in_cliff[i]);
            n.z[i] = if up { cap[i].min(pulls[i].target) } else { n.z[i].min(cap[i]) };
        }
    }
    // The tiles are coarse: settle the heights so that the surface itself meets the edge, and take the steepness
    // out of what was changed and of the cliffs.
    let ties = ties(scene, w, &n, &open, &fix, &w.rim(&report.samples));
    let below: Vec<Tie> = ties.iter().filter(|t| t.3).copied().collect();
    let mut loose = vec![false; count];
    for (t, ids) in scene.sky.tiles.iter().zip(&n.tiles) {
        let all = cliffs.contains(&t.obj());
        for i in ids {
            loose[*i] |= (all && pulls[*i].d < NEAR_MAP) || (n.changed(*i) && !inside[*i]);
        }
    }
    for i in 0..count {
        loose[i] &= !inside[i] && pulls[i].d >= RIM && lid[i].is_infinite();
    }
    let keep_wet = |n: &mut Net| n.z.iter_mut().zip(&lid).for_each(|(z, l)| *z = z.min(*l));
    keep_wet(&mut n);
    for _ in 0..4 {
        flatten(&mut n, &loose, &cap);
        settle(&mut n, &ties, &cap);
        keep_wet(&mut n);
    }
    // Never over the rim, even where the edge then lies a little deeper.
    for _ in 0..4 {
        settle(&mut n, &below, &cap);
        flatten(&mut n, &loose, &cap);
    }
    settle(&mut n, &below, &cap);
    keep_wet(&mut n);
    n.commit(doc, scene, w, plan);
    super::fix::brush_notes(scene, w, report, plan);
}

/// The highest each inner vertex may be without its triangles coming up through the map.
fn caps(n: &Net, w: &Work, inside: &[bool]) -> Vec<f64> {
    (0..n.z.len())
        .into_par_iter()
        .map(|i| {
            if !inside[i] {
                return f64::INFINITY;
            }
            let g = &w.grid;
            let Some(c) = g.index(n.xy[i]) else { return f64::INFINITY };
            let r = n.reach[i];
            let low = g
                .around(c, ((r / g.cell).ceil() as isize).min(24))
                .filter(|(_, _, k)| g.inside[*k] && g.center(*k).distance(n.xy[i]) <= r)
                .map(|(_, _, k)| g.ground[k])
                .fold(f64::INFINITY, f64::min);
            low.min(w.world_ground(n.xy[i]).map_or(f64::INFINITY, |x| x.z)) - CLEAR
        })
        .collect()
}

/// Ground outside the map that was sunk with the part under the map: deeper than anything playable, next to the
/// edge, no river bed, and not a landscape that goes on for miles.
fn sunk_ground(n: &Net, w: &Work, inside: &[bool], open: &[&EdgeSample], level: f64) -> Vec<bool> {
    let deep: Vec<bool> = (0..n.z.len())
        .into_par_iter()
        .map(|i| !inside[i] && n.z[i] < level && w.sky.water(n.xy[i]).is_none_or(|g| g.z < n.z[i]))
        .collect();
    let far = |q: DVec2| open.iter().all(|s| s.world_pos.truncate().distance(q) > VOID_REACH);
    let mut out = vec![false; n.z.len()];
    let mut seen = vec![false; n.z.len()];
    for s in 0..n.z.len() {
        if !deep[s] || seen[s] {
            continue;
        }
        seen[s] = true;
        let mut part = vec![s];
        let mut at = 0;
        while at < part.len() {
            for &j in &n.next[part[at]] {
                if deep[j] && !seen[j] {
                    seen[j] = true;
                    part.push(j);
                }
            }
            at += 1;
        }
        let touches = part.iter().any(|i| n.next[*i].iter().any(|j| inside[*j]));
        if touches && !part.iter().any(|i| far(n.xy[*i])) {
            for i in part {
                out[i] = true;
            }
        }
    }
    out
}

/// Lays sunk ground as a smooth sheet between the map's edge and the ground around.
fn lay_sunk(n: &mut Net, sunk: &[bool], inside: &[bool], pulls: &[Pull]) {
    let list: Vec<usize> = (0..n.z.len()).filter(|i| sunk[*i]).collect();
    if list.is_empty() {
        return;
    }
    let at_edge = |i: usize| pulls[i].d <= n.reach[i] * 0.75 || n.next[i].iter().any(|j| inside[*j]);
    let fixed: Vec<bool> = (0..n.z.len()).map(|i| sunk[i] && at_edge(i)).collect();
    for &i in &list {
        n.z[i] = pulls[i].target;
    }
    for _ in 0..600 {
        for &i in &list {
            if fixed[i] {
                continue;
            }
            let (mut sum, mut k) = (0.0, 0.0);
            for &j in &n.next[i] {
                if !inside[j] {
                    sum += n.z[j];
                    k += 1.0;
                }
            }
            if k > 0.0 {
                n.z[i] = sum / k;
            }
        }
    }
}

/// The corners of a triangle, the weights of a point in it, the height that point should have, and whether lower is
/// fine as well.
type Tie = ([usize; 3], [f64; 3], f64, bool);

/// The sky triangle under `q` and the weights of its corners there.
fn corners(scene: &SkyScene, w: &Work, n: &Net, q: DVec2) -> Option<([usize; 3], [f64; 3], f64)> {
    let g = w.sky_ground(q).filter(|g| g.kind == Kind::Disp)?;
    let k = g.tri as usize;
    let t = n.first.partition_point(|f| *f <= k).checked_sub(1)?;
    let idx = scene.sky.tiles.get(t)?.mesh.indices.get((k - n.first[t]) * 3..(k - n.first[t]) * 3 + 3)?;
    let v = [n.tiles[t][idx[0] as usize], n.tiles[t][idx[1] as usize], n.tiles[t][idx[2] as usize]];
    let (a, b, c) = (n.xy[v[0]], n.xy[v[1]], n.xy[v[2]]);
    let area = (b - a).perp_dot(c - a);
    if area.abs() < 1e-6 {
        return None;
    }
    let wb = (q - a).perp_dot(c - a) / area;
    let wc = (b - a).perp_dot(q - a) / area;
    Some((v, [1.0 - wb - wc, wb, wc], g.z))
}

/// For each point of the edge: the sky triangle just outside it and the height it should have there. And for the rim
/// inside the edge: no higher than the map.
fn ties(scene: &SkyScene, w: &Work, n: &Net, open: &[&EdgeSample], fix: &[bool], rim: &[DVec3]) -> Vec<Tie> {
    let mut out: Vec<Tie> = open
        .iter()
        .zip(fix)
        .filter(|(s, _)| matches!(s.status, EdgeStatus::Ok | EdgeStatus::StepUp | EdgeStatus::StepDown))
        .filter_map(|(s, fix)| {
            let (v, b, _) = corners(scene, w, n, (s.world_pos + s.outward * 8.0).truncate())?;
            let tie = (v, b, s.world_z.unwrap_or(s.world_pos.z) - UNDER, false);
            (*fix || v.iter().any(|i| n.changed(*i))).then_some(tie)
        })
        .collect();
    out.extend(rim.iter().filter_map(|p| {
        let (v, b, z) = corners(scene, w, n, p.truncate())?;
        (z > p.z || v.iter().any(|i| n.changed(*i))).then_some((v, b, p.z - UNDER, true))
    }));
    out
}

fn settle(n: &mut Net, ties: &[Tie], cap: &[f64]) {
    for _ in 0..80 {
        let mut worst: f64 = 0.0;
        for (v, b, target, lower) in ties {
            let now: f64 = (0..3).map(|k| n.z[v[k]] * b[k]).sum();
            let err = target - now;
            if *lower && err >= 0.0 {
                continue;
            }
            worst = worst.max(err.abs());
            if err.abs() < 1.0 {
                continue;
            }
            // Inner vertices only within what the map allows; the outer ones take the rest.
            let sum: f64 = b.iter().map(|x| x * x).sum();
            for k in 0..3 {
                let i = v[k];
                n.z[i] = (n.z[i] + 0.8 * err * b[k] / sum).min(cap[i]);
            }
        }
        if worst < 2.0 {
            break;
        }
    }
}

/// Takes slopes steeper than [`STEEPEST`] out of the loose vertices.
fn flatten(n: &mut Net, loose: &[bool], cap: &[f64]) {
    let list: Vec<usize> = (0..n.z.len()).filter(|i| loose[*i]).collect();
    for _ in 0..200 {
        let mut worst: f64 = 0.0;
        for &i in &list {
            for k in 0..n.next[i].len() {
                let j = n.next[i][k];
                if cap[j].is_finite() {
                    continue; // an inner vertex: sunk on purpose
                }
                let run = n.xy[i].distance(n.xy[j]);
                let rise = n.z[j] - n.z[i];
                let over = rise.abs() - run * STEEPEST;
                if over <= 1.0 {
                    continue;
                }
                worst = worst.max(over);
                let give = over.copysign(rise);
                if loose[j] {
                    n.z[i] += give * 0.5;
                    n.z[j] -= give * 0.5;
                } else {
                    n.z[i] += give;
                }
            }
        }
        if worst < 4.0 {
            break;
        }
    }
}

/// A river bed to lay under a sheet of water.
struct Bed {
    sheet: Sheet,
    axis: usize,
    /// The old height of the sheet (None: a new one).
    was: Option<f64>,
    /// The part of the sheet that is river; without it, wherever no hill covers the water.
    channel: Option<Channel>,
}

/// A channel that narrows or widens from one end to the other.
struct Channel {
    start: f64,
    end: f64,
    from: (f64, f64),
    to: (f64, f64),
}

impl Channel {
    fn at(&self, along: f64) -> (f64, f64) {
        let t = fade((along - self.start) / (self.end - self.start));
        let mix = |a: f64, b: f64| a + (b - a) * t;
        (mix(self.from.0, self.to.0), mix(self.from.1, self.to.1))
    }
}

/// Rivers: the sky water at the height of the map's water, gaps closed, and the bed under it.
pub(super) fn match_water(
    doc: &Document,
    scene: &SkyScene,
    report: &SkyAlignReport,
    w: &Work,
    plan: &mut SkyFixPlan,
) {
    let strips = water::strips(scene);
    if strips.is_empty() {
        return;
    }
    let river = water::rivers(&strips);
    let mut shift: HashMap<usize, f64> = HashMap::new();
    // Sheets to add: (from, to, axis, sign, strip to copy).
    let mut add: Vec<(Sheet, Sheet, usize, f64, usize)> = Vec::new();
    // Strip a river goes on in: where it is open across its near end.
    let mut open_river: HashMap<usize, (f64, f64)> = HashMap::new();
    let mut lips: Vec<DVec3> = Vec::new();
    for m in water::mouths(w, &report.samples) {
        lips.extend(water::course(w, &m).into_iter().flat_map(|c| c.lip));
        let Some((i, gap)) = water::next_strip(&m, &strips) else { continue };
        let off = m.sheet.z - strips[i].sheet.z;
        if off.abs() > 1.0 {
            shift.entry(river[i]).or_insert(off);
        }
        if let Some(o) = water::opening(w, &strips[i].sheet, m.axis, m.sign) {
            open_river.insert(i, o);
        }
        if gap > water::TOUCH {
            add.push((m.sheet, strips[i].sheet, m.axis, m.sign, i));
        }
    }
    for g in water::gaps(w, &strips) {
        if let Some(i) = strips.iter().position(|s| s.sheet == g.to) {
            add.push((g.from, g.to, g.axis, g.sign, i));
        }
    }
    if shift.is_empty() && add.is_empty() && lips.is_empty() {
        return;
    }
    let at = |i: usize| strips[i].sheet.z + shift.get(&river[i]).copied().unwrap_or(0.0);
    let mut beds: Vec<Bed> = Vec::new();
    let mut moved = HashSet::new();
    for (i, s) in strips.iter().enumerate() {
        let Some(off) = shift.get(&river[i]) else { continue };
        let obj = scene.sky.brushes[s.brush].obj;
        if matches!(obj, ObjRef::Entity(_)) {
            plan.skipped.push((Some(obj), SkyFixSkip::InInstance));
            continue;
        }
        if moved.insert(obj) {
            plan.moves.push((obj, DVec3::Z * (off / scene.space.scale)));
        }
        let long = usize::from(s.sheet.hi.y - s.sheet.lo.y >= s.sheet.hi.x - s.sheet.lo.x);
        beds.push(Bed { sheet: Sheet { z: at(i), ..s.sheet }, axis: long, was: Some(s.sheet.z), channel: None });
    }
    for (from, to, axis, sign, i) in add {
        let z = at(i);
        let k = 1 - axis;
        // From a little under the first sheet to the second.
        let (start, end) =
            if sign > 0.0 { (from.hi[axis] - 32.0, to.lo[axis]) } else { (from.lo[axis] + 32.0, to.hi[axis]) };
        let parts = ((end - start).abs() / 1024.0).ceil().max(1.0) as usize;
        let across = |t: f64| (from.lo[k] + (to.lo[k] - from.lo[k]) * t, from.hi[k] + (to.hi[k] - from.hi[k]) * t);
        for p in 0..parts {
            let (t0, t1) = (p as f64 / parts as f64, (p + 1) as f64 / parts as f64);
            let (a, b) = (across(t0), across(t1));
            let (y0, y1) = (start + (end - start) * t0, start + (end - start) * t1);
            let mut s = Sheet { lo: DVec2::ZERO, hi: DVec2::ZERO, z };
            s.lo[axis] = y0.min(y1);
            s.hi[axis] = y0.max(y1);
            s.lo[k] = a.0.min(b.0);
            s.hi[k] = a.1.max(b.1);
            match sheet_brush(doc, scene, &strips[i], &s) {
                Some(solid) => {
                    let c = |x: f64, y: f64| scene.space.to_sky(DVec3::new(x, y, z));
                    let q = [c(s.lo.x, s.lo.y), c(s.hi.x, s.lo.y), c(s.hi.x, s.hi.y), c(s.lo.x, s.hi.y)];
                    for e in 0..4 {
                        plan.preview.push([q[e], q[(e + 1) % 4]]);
                    }
                    plan.create.push(solid);
                    // From the whole mouth to where the old bed is open.
                    let channel = open_river.get(&i).map(|o| Channel { start, end, from: (from.lo[k], from.hi[k]), to: *o });
                    beds.push(Bed { sheet: s, axis, was: None, channel });
                }
                None => plan.skipped.push((Some(scene.sky.brushes[strips[i].brush].obj), SkyFixSkip::NotABox)),
            }
        }
    }
    // The bed: under the water in the channel, above it on the banks of new pieces. Ground that covers the water is a
    // hill the river ends behind: it stays, or the view goes through it.
    let mut n = Net::new(scene);
    for i in 0..n.z.len() {
        let q = n.xy[i];
        if w.grid.is_inside(q) {
            continue;
        }
        let mut bank: Option<f64> = None;
        let mut bed = f64::INFINITY;
        for Bed { sheet: s, axis, was, channel } in &beds {
            let k = 1 - axis;
            if q[*axis] < s.lo[*axis] - 1.0 || q[*axis] > s.hi[*axis] + 1.0 {
                continue;
            }
            let (lo, hi) = channel.as_ref().map_or((s.lo[k], s.hi[k]), |c| c.at(q[*axis]));
            let side = (q[k] - lo).min(hi - q[k]);
            let dig = channel.is_some() || was.map_or(n.old[i] < s.z + water::HILL, |z| n.old[i] < z);
            if side >= 0.0 {
                if !dig {
                    continue;
                }
                bed = bed.min(match was {
                    // The bed goes down with its water, no deeper than it was.
                    Some(z) => n.old[i] + (s.z - z).min(0.0),
                    None => s.z - (8.0 + side * 0.5).min(96.0),
                });
            } else if was.is_none() && side > -384.0 {
                let up = s.z + (6.0 - side * 0.1).min(24.0);
                bank = Some(bank.map_or(up, |b: f64| b.max(up)));
            }
        }
        if bed.is_finite() {
            n.z[i] = n.z[i].min(bed);
        } else if let Some(b) = bank {
            n.z[i] = n.z[i].max(b);
        }
    }
    for p in lips {
        for i in corners(scene, w, &n, p.truncate()).into_iter().flat_map(|c| c.0) {
            n.z[i] = n.z[i].min(p.z - 12.0);
        }
    }
    n.commit(doc, scene, w, plan);
}

/// A copy of the water brush of `strip` with its outline and height at `s`. Only plain boxes.
fn sheet_brush(doc: &Document, scene: &SkyScene, strip: &water::Strip, s: &Sheet) -> Option<hp_vmf::Solid> {
    let ObjRef::Solid(id) = scene.sky.brushes[strip.brush].obj else { return None };
    let node = doc.scene().solid(id)?;
    let b = node.bounds;
    let near = |v: f64, a: f64| (v - a).abs() < 0.05;
    let on_box = |p: DVec3| (0..3).any(|k| near(p[k], b.min[k]) || near(p[k], b.max[k]));
    if node.geom.faces.len() != 6 || node.geom.faces.iter().any(|f| f.plane.normal.abs().max_element() < 0.999) {
        return None;
    }
    let (lo, hi) = (scene.space.to_sky(s.lo.extend(s.z)), scene.space.to_sky(s.hi.extend(s.z)));
    let round = |v: f64| (v * 8.0).round() / 8.0;
    let (lo, hi) = (lo.truncate().map(round), hi.truncate().map(round));
    let up = (s.z - strip.sheet.z) / scene.space.scale;
    let map = |p: DVec3| {
        let f = |v: f64, k: usize| {
            let size = (b.max[k] - b.min[k]).max(1e-6);
            lo[k] + (v - b.min[k]) / size * (hi[k] - lo[k])
        };
        DVec3::new(f(p.x, 0), f(p.y, 1), p.z + up)
    };
    let mut solid = node.solid.clone();
    for side in &mut solid.sides {
        if !side.plane.iter().any(|p| on_box(*p)) {
            return None;
        }
        for p in &mut side.plane {
            *p = map(*p);
        }
        for p in side.vertices_plus.iter_mut().flatten() {
            *p = map(*p);
        }
    }
    hp_geom::validate_solid(&solid.sides).ok()?;
    Some(solid)
}
