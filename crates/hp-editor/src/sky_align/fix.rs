//! The repairs. Every one is planned first (nothing changes) and applied as one undo step.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::AtomicBool;

use glam::{DVec2, DVec3};
use rayon::prelude::*;

use super::analyse::clusters;
use super::scene::{SkyScene, Tile};
use super::work::Work;
use super::{
    EdgeSample, EdgeStatus, FindingKind, ShapeFn, SkyAlignOptions, SkyAlignReport, SkyFixKind, SkyFixPlan,
    SkyFixRequest, SkyFixSkip,
};
use crate::seamless::snap::write_disp_surface;
use crate::{Document, EditResult, ObjRef, Owner};

const MAX_PREVIEW: usize = 6000;
/// New tiles per run.
const MAX_TILES: usize = 256;
/// The sky ground is laid this far under the map's edge, so the two never flicker.
const UNDER: f64 = 4.0;
/// Sky ground inside the outline stays at least this far under the playable ground.
const CLEAR: f64 = 8.0;
/// Lower than the edge by more than this = sunk on purpose (the part that belongs under the map).
const SUNK: f64 = 256.0;

/// Plans a repair from a fresh report.
pub fn plan_fix(
    doc: &Document,
    scene: &SkyScene,
    report: &SkyAlignReport,
    req: &SkyFixRequest,
    shapes: ShapeFn<'_>,
) -> SkyFixPlan {
    let mut plan = SkyFixPlan::default();
    let wanted = |o: ObjRef| req.only.is_empty() || req.only.contains(&o);
    match req.kind {
        SkyFixKind::OffsetGround | SkyFixKind::OffsetCamera => {
            offset(doc, scene, report, req.kind == SkyFixKind::OffsetCamera, &mut plan);
        }
        SkyFixKind::RemoveInsideProps => {
            for f in report.findings.iter().filter(|f| f.kind == FindingKind::SkyPropInsideMap) {
                for o in f.objects.iter().copied().filter(|o| wanted(*o)) {
                    if is_instance(doc, o) {
                        plan.skipped.push((Some(o), SkyFixSkip::InInstance));
                    } else {
                        plan.remove.push(o);
                        plan.preview.push([f.sky_pos, f.sky_pos + DVec3::Z * f.extent.size().z / scene.space.scale]);
                    }
                }
            }
        }
        SkyFixKind::DropProps | SkyFixKind::MatchEdge | SkyFixKind::FillHoles => {
            // The outline has to be the one of the report.
            let opts = SkyAlignOptions { edge_step: report.stats.edge_step.max(8.0), ..SkyAlignOptions::default() };
            let Ok(w) = Work::build(scene, &opts, shapes, &AtomicBool::new(false)) else { return plan };
            match req.kind {
                SkyFixKind::DropProps => drop_props(doc, scene, report, &w, &wanted, &mut plan),
                SkyFixKind::MatchEdge => match_edge(doc, scene, report, &w, req, &mut plan),
                _ => fill(doc, scene, report, &w, &mut plan),
            }
        }
    }
    plan.preview.truncate(MAX_PREVIEW);
    plan
}

fn is_instance(doc: &Document, o: ObjRef) -> bool {
    matches!(o, ObjRef::Entity(id) if doc.scene().entity(id).is_some_and(|n| crate::instances::is_instance(&n.entity)))
}

fn offset(doc: &Document, scene: &SkyScene, report: &SkyAlignReport, camera: bool, plan: &mut SkyFixPlan) {
    let Some(f) = report.worst(FindingKind::WrongScaleOrCamera) else {
        plan.skipped.push((None, SkyFixSkip::NoConstantOffset));
        return;
    };
    let up = f.value / scene.space.scale;
    let cam = scene.space.camera;
    if camera {
        let d = DVec3::Z * up;
        plan.moves.push((ObjRef::Entity(scene.camera), d));
        plan.preview.push([cam, cam + d]);
        return;
    }
    let d = DVec3::Z * -up;
    let mut objs: Vec<ObjRef> = Vec::new();
    if let Some(room) = crate::sky::find_sky_room(doc, cam) {
        let s = doc.scene();
        objs.extend(room.entities.iter().filter(|id| **id != scene.camera).map(|id| ObjRef::Entity(*id)));
        objs.extend(room.solids.iter().filter(|id| {
            s.solid(**id).is_some_and(|n| {
                n.owner == Owner::World
                    && !n.solid.sides.iter().any(|x| x.material.to_ascii_lowercase().contains("toolsskybox"))
            })
        }).map(|id| ObjRef::Solid(*id)));
    } else {
        let s = doc.scene();
        objs.extend(scene.sky.tiles.iter().map(Tile::obj));
        objs.extend(scene.sky.brushes.iter().filter(|b| !b.mats.contains(&super::scene::Mat::Sky)).map(|b| b.obj));
        for o in &mut objs {
            if let ObjRef::Solid(id) = *o
                && let Some(Owner::Entity(e)) = s.solid(id).map(|n| n.owner)
            {
                *o = ObjRef::Entity(e);
            }
        }
        objs.extend(scene.props.iter().map(|p| p.obj));
    }
    objs.sort_unstable();
    objs.dedup();
    plan.preview.push([f.sky_pos + DVec3::Z * up, f.sky_pos]);
    plan.moves.extend(objs.into_iter().map(|o| (o, d)));
}

fn drop_props(
    doc: &Document,
    scene: &SkyScene,
    report: &SkyAlignReport,
    w: &Work,
    wanted: &dyn Fn(ObjRef) -> bool,
    plan: &mut SkyFixPlan,
) {
    let flagged: HashSet<ObjRef> = report
        .findings
        .iter()
        .filter(|f| matches!(f.kind, FindingKind::FloatingSkyProp | FindingKind::SunkSkyProp))
        .flat_map(|f| f.objects.iter().copied())
        .filter(|o| wanted(*o))
        .collect();
    for (i, p) in scene.props.iter().enumerate() {
        if !flagged.contains(&p.obj) || w.is_ground[i] {
            continue;
        }
        if p.in_instance || is_instance(doc, p.obj) {
            if !plan.skipped.contains(&(Some(p.obj), SkyFixSkip::InInstance)) {
                plan.skipped.push((Some(p.obj), SkyFixSkip::InInstance));
            }
            continue;
        }
        let Some(b) = &w.bodies[i] else {
            plan.skipped.push((Some(p.obj), SkyFixSkip::NoModel));
            continue;
        };
        let gaps: Vec<f64> =
            b.base.iter().filter_map(|v| w.sky_ground(v.truncate()).map(|g| v.z - g.z)).collect();
        if gaps.is_empty() {
            plan.skipped.push((Some(p.obj), SkyFixSkip::NoGroundBelow));
            continue;
        }
        // The whole base meets the ground; on ground much steeper than the prop, its lowest point does.
        let hi = gaps.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let lo = gaps.iter().copied().fold(f64::INFINITY, f64::min);
        let down = if hi - lo <= 0.4 * b.bounds.size().z { hi } else { lo };
        let d = DVec3::Z * (-down / scene.space.scale);
        if d.z.abs() > 0.01 {
            plan.moves.push((p.obj, d));
            plan.preview.push([p.origin, p.origin + d]);
        }
    }
}

/// The vertices of all editable sky tiles, shared where tiles meet.
struct Net {
    /// World xy and height.
    xy: Vec<DVec2>,
    z: Vec<f64>,
    /// Per tile (index into the scene's tiles): vertex of each grid point.
    tiles: Vec<Vec<usize>>,
    /// First triangle of each tile in the sky field.
    first: Vec<usize>,
}

fn net(scene: &SkyScene) -> Net {
    let mut n = Net { xy: Vec::new(), z: Vec::new(), tiles: Vec::new(), first: Vec::new() };
    let mut at: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let mut tri = 0;
    for t in &scene.sky.tiles {
        n.first.push(tri);
        tri += t.mesh.indices.len() / 3;
        let ids = t
            .mesh
            .positions
            .iter()
            .map(|p| {
                let q = scene.space.to_world(*p);
                let key = ((p.x * 8.0).round() as i64, (p.y * 8.0).round() as i64);
                let list = at.entry(key).or_default();
                if let Some(&k) = list.iter().find(|k| (n.z[**k] - q.z).abs() < 8.0) {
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
    n
}

fn fade(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn nearest<'a>(samples: &'a [&'a EdgeSample], q: DVec2) -> Option<(&'a EdgeSample, f64)> {
    samples
        .iter()
        .map(|s| (*s, s.world_pos.truncate().distance_squared(q)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(s, d)| (s, d.sqrt()))
}

fn match_edge(
    doc: &Document,
    scene: &SkyScene,
    report: &SkyAlignReport,
    w: &Work,
    req: &SkyFixRequest,
    plan: &mut SkyFixPlan,
) {
    let open: Vec<&EdgeSample> = report.samples.iter().filter(|s| s.status != EdgeStatus::Closed).collect();
    let faulty = |s: &EdgeSample| matches!(s.status, EdgeStatus::StepUp | EdgeStatus::StepDown);
    if !open.iter().any(|s| faulty(s)) {
        return;
    }
    let blend = if req.blend.is_finite() { req.blend.clamp(64.0, 16384.0) } else { 1600.0 };
    let mut n = net(scene);
    let old = n.z.clone();
    let near: Vec<Option<(&EdgeSample, f64)>> = n.xy.par_iter().map(|q| nearest(&open, *q)).collect();
    let inside: Vec<bool> = n.xy.par_iter().map(|q| w.grid.is_inside(*q) && w.world_ground(*q).is_some()).collect();
    // Triangles by vertex: how far a vertex reaches, and which inner ones touch the outline.
    let mut reach = vec![0.0f64; n.z.len()];
    let mut border = vec![false; n.z.len()];
    for (t, ids) in scene.sky.tiles.iter().zip(&n.tiles) {
        for k in t.mesh.indices.chunks_exact(3) {
            let v = [ids[k[0] as usize], ids[k[1] as usize], ids[k[2] as usize]];
            let mixed = v.iter().any(|x| inside[*x]) && v.iter().any(|x| !inside[*x]);
            for a in v {
                border[a] |= mixed;
                for b in v {
                    reach[a] = reach[a].max(n.xy[a].distance(n.xy[b]));
                }
            }
        }
    }
    // The highest an inner vertex may go without coming up through the map.
    let cap: Vec<f64> = (0..n.z.len())
        .into_par_iter()
        .map(|i| {
            if !inside[i] || !border[i] {
                return f64::INFINITY;
            }
            let g = &w.grid;
            let r = (reach[i] / g.cell).ceil() as isize;
            let Some(c) = g.index(n.xy[i]) else { return f64::INFINITY };
            let low = g
                .around(c, r.min(24))
                .filter(|(_, _, k)| g.inside[*k] && g.center(*k).distance(n.xy[i]) <= reach[i])
                .map(|(_, _, k)| g.ground[k])
                .fold(f64::INFINITY, f64::min);
            low.min(w.world_ground(n.xy[i]).map_or(f64::INFINITY, |x| x.z)) - CLEAR
        })
        .collect();
    let sunk = |i: usize, s: &EdgeSample| old[i] < s.world_pos.z - SUNK;
    let risen: Vec<usize> =
        (0..n.z.len()).filter(|i| !inside[*i] && near[*i].is_some_and(|(s, _)| !sunk(*i, s))).collect();
    let step = 1024.0;
    let mut bins: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let key = |q: DVec2| ((q.x / step).floor() as i64, (q.y / step).floor() as i64);
    for &i in &risen {
        bins.entry(key(n.xy[i])).or_default().push(i);
    }
    let risen_near = |q: DVec2| -> Option<f64> {
        let (kx, ky) = key(q);
        let mut best: Option<(f64, f64)> = None;
        for r in 0..12i64 {
            for dx in -r..=r {
                for dy in -r..=r {
                    if dx.abs().max(dy.abs()) != r {
                        continue;
                    }
                    for &i in bins.get(&(kx + dx, ky + dy)).into_iter().flatten() {
                        let d = n.xy[i].distance(q);
                        if best.is_none_or(|b| d < b.0) {
                            best = Some((d, old[i]));
                        }
                    }
                }
            }
            if best.is_some_and(|b| b.0 <= r as f64 * step) {
                break;
            }
        }
        best.map(|b| b.1)
    };
    let planned: Vec<f64> = (0..n.z.len())
        .into_par_iter()
        .map(|i| {
            let Some((s, d)) = near[i] else { return old[i] };
            let target = s.world_pos.z - UNDER;
            if inside[i] {
                // Only what a triangle over the edge hangs on; the rest stays sunk.
                return if border[i] && faulty(s) { cap[i].min(target) } else { old[i] };
            }
            if d >= blend {
                return old[i];
            }
            let f = fade(d / blend);
            if sunk(i, s) {
                return if faulty(s) { target + (risen_near(n.xy[i]).unwrap_or(target) - target) * f } else { old[i] };
            }
            match s.delta {
                Some(x) if faulty(s) && x > -SUNK => old[i] + (target - s.world_pos.z - x) * (1.0 - f),
                _ => old[i],
            }
        })
        .collect();
    n.z = planned.clone();
    // The tiles are coarse: settle the heights so that the surface itself meets the edge.
    let ties: Vec<([usize; 3], [f64; 3], f64)> = open
        .iter()
        .filter(|s| matches!(s.status, EdgeStatus::Ok | EdgeStatus::StepUp | EdgeStatus::StepDown))
        .filter_map(|s| {
            let q = (s.world_pos + s.outward * 8.0).truncate();
            let g = w.sky_ground(q)?;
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
            Some((v, [1.0 - wb - wc, wb, wc], s.world_pos.z - UNDER))
        })
        .collect();
    let changed = |z: &[f64], i: usize| (z[i] - old[i]).abs() > 0.05;
    let loose = report.space.scale * 16.0;
    for _ in 0..60 {
        let mut worst: f64 = 0.0;
        for (v, b, target) in &ties {
            if !v.iter().any(|i| changed(&planned, *i)) {
                continue;
            }
            let now: f64 = (0..3).map(|k| n.z[v[k]] * b[k]).sum();
            let err = target - now;
            worst = worst.max(err.abs());
            if err.abs() < 1.0 {
                continue;
            }
            let sum: f64 = b.iter().map(|x| x * x).sum();
            for k in 0..3 {
                let i = v[k];
                let to = n.z[i] + 0.8 * err * b[k] / sum;
                n.z[i] = to.clamp(planned[i] - loose, planned[i] + loose).min(cap[i]);
            }
        }
        if worst < 4.0 {
            break;
        }
    }
    // Write the tiles back.
    for (t, ids) in scene.sky.tiles.iter().zip(&n.tiles) {
        if !ids.iter().any(|i| changed(&n.z, *i)) {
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
            .map(|(p, i)| if changed(&n.z, *i) { p.with_z(p.z + (n.z[*i] - old[*i]) / scene.space.scale) } else { *p })
            .collect();
        for (a, b) in t.mesh.positions.iter().zip(&v) {
            if a != b {
                plan.preview.push([*a, *b]);
            }
        }
        if let Some(d) = tile_with(doc, t, &v) {
            plan.tiles.push((t.face, d));
        }
    }
    brush_notes(scene, w, report, plan);
    // Props standing on ground that moved go with it.
    let lifted = lifted_field(scene, &n);
    for (i, p) in scene.props.iter().enumerate() {
        if p.in_instance || w.is_ground[i] {
            continue;
        }
        let q = scene.space.to_world(p.origin).truncate();
        let (Some(a), Some(b)) = (w.sky_ground(q), lifted.ground(q, w.ceiling)) else { continue };
        if (b.z - a.z).abs() > 1.0 && a.kind == super::field::Kind::Disp {
            let d = DVec3::Z * ((b.z - a.z) / scene.space.scale);
            plan.moves.push((p.obj, d));
            plan.preview.push([p.origin, p.origin + d]);
        }
    }
}

/// The sky tiles with the heights of `n`.
fn lifted_field(scene: &SkyScene, n: &Net) -> super::field::Field {
    let mut tris = Vec::new();
    for (k, (t, ids)) in scene.sky.tiles.iter().zip(&n.tiles).enumerate() {
        if t.mesh.face_normal.z <= 0.05 {
            continue;
        }
        for i in t.mesh.indices.chunks_exact(3) {
            let p = [i[0], i[1], i[2]].map(|j| n.xy[ids[j as usize]].extend(n.z[ids[j as usize]]));
            tris.push(super::field::Tri { p, kind: super::field::Kind::Disp, src: k as u32 });
        }
    }
    super::field::Field::new(tris, 128.0)
}

/// The faulty edges where the sky ground is a brush or a model: said, not touched.
fn brush_notes(scene: &SkyScene, w: &Work, report: &SkyAlignReport, plan: &mut SkyFixPlan) {
    let mut seen = HashSet::new();
    for s in report.samples.iter().filter(|s| matches!(s.status, EdgeStatus::StepUp | EdgeStatus::StepDown)) {
        let Some(g) = w.sky_ground((s.world_pos + s.outward * 8.0).truncate()) else { continue };
        let src = w.sky.tris[g.tri as usize].src as usize;
        let obj = match g.kind {
            super::field::Kind::Disp => continue,
            super::field::Kind::Model => scene.props.get(src).map(|p| p.obj),
            _ => scene.sky.brushes.get(src).map(|b| b.obj),
        };
        if let Some(o) = obj
            && seen.insert(o)
        {
            plan.skipped.push((Some(o), SkyFixSkip::NotADisplacement));
        }
    }
}

/// The displacement data of `t` with its surface at `v` (sky room).
fn tile_with(doc: &Document, t: &Tile, v: &[DVec3]) -> Option<hp_vmf::DispInfo> {
    let node = doc.scene().solid(t.face.solid)?;
    let mut side = node.solid.sides.get(t.face.side)?.clone();
    let b = &t.mesh.base_positions;
    let n = t.mesh.row_len;
    write_disp_surface(&mut side, &[b[0], b[(n - 1) * n], b[n * n - 1], b[n - 1]], v);
    let mut d = side.disp?;
    hp_geom::update_disp_tags(&mut d, &node.geom.face_for_side(t.face.side)?.vertices);
    Some(*d)
}

/// A rectangle in the sky room.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    lo: DVec2,
    hi: DVec2,
}

impl Rect {
    fn of(t: &Tile) -> Option<Rect> {
        let b = &t.mesh.base_positions;
        let n = t.mesh.row_len;
        if n < 2 || b.len() != n * n || t.mesh.face_normal.z < 0.05 {
            return None;
        }
        let c = [b[0], b[(n - 1) * n], b[n * n - 1], b[n - 1]].map(|p| p.truncate());
        let lo = c.iter().copied().reduce(DVec2::min)?;
        let hi = c.iter().copied().reduce(DVec2::max)?;
        let square = c.iter().all(|p| {
            ((p.x - lo.x).abs() < 0.1 || (p.x - hi.x).abs() < 0.1) && ((p.y - lo.y).abs() < 0.1 || (p.y - hi.y).abs() < 0.1)
        });
        (square && (hi - lo).min_element() > 1.0).then_some(Rect { lo, hi })
    }

    fn overlaps(&self, o: &Rect) -> bool {
        let s = self.hi.min(o.hi) - self.lo.max(o.lo);
        s.x > 0.5 && s.y > 0.5
    }
}

fn fill(doc: &Document, scene: &SkyScene, report: &SkyAlignReport, w: &Work, plan: &mut SkyFixPlan) {
    let holes: Vec<_> = report.findings.iter().filter(|f| f.kind == FindingKind::HoleInSky).collect();
    let gaps: Vec<&EdgeSample> =
        report.samples.iter().filter(|s| matches!(s.status, EdgeStatus::Gap | EdgeStatus::NoSky)).collect();
    if holes.is_empty() && gaps.is_empty() {
        return;
    }
    let tiles: Vec<(Rect, usize)> =
        scene.sky.tiles.iter().enumerate().filter_map(|(i, t)| Some((Rect::of(t)?, i))).collect();
    let mut taken: Vec<Rect> = tiles.iter().map(|t| t.0).collect();
    let mut queue: Vec<(Rect, usize)> =
        tiles.iter().filter(|(_, i)| scene.sky.tiles[*i].in_instance.is_none()).copied().collect();
    // Heights at tile vertices, for the borders of the new tiles.
    let key = |p: DVec2| ((p.x * 8.0).round() as i64, (p.y * 8.0).round() as i64);
    let mut heights: HashMap<(i64, i64), f64> = HashMap::new();
    for t in &scene.sky.tiles {
        for p in &t.mesh.positions {
            heights.insert(key(p.truncate()), p.z);
        }
    }
    let world = |q: DVec2| scene.space.to_world(q.extend(0.0)).truncate();
    let wants = |q: DVec2, tile: f64| {
        let p = world(q);
        if w.sky_ground(p).is_some() || w.grid.is_inside(p) {
            return false;
        }
        holes.iter().any(|f| {
            p.x >= f.extent.min.x && p.y >= f.extent.min.y && p.x <= f.extent.max.x && p.y <= f.extent.max.y
        }) || gaps.iter().any(|s| s.world_pos.truncate().distance(p) <= tile * scene.space.scale * 0.75)
    };
    let mut refused = false;
    let mut at = 0;
    while at < queue.len() && plan.create.len() < MAX_TILES {
        let (r, src) = queue[at];
        at += 1;
        let size = r.hi - r.lo;
        for d in [DVec2::X, DVec2::NEG_X, DVec2::Y, DVec2::NEG_Y] {
            let new = Rect { lo: r.lo + d * size, hi: r.hi + d * size };
            let mut want = 0;
            for i in 0..5 {
                for j in 0..5 {
                    let f = DVec2::new(f64::from(i) + 0.5, f64::from(j) + 0.5) / 5.0;
                    want += usize::from(wants(new.lo + size * f, size.max_element()));
                }
            }
            if want < 5 || plan.create.len() >= MAX_TILES {
                continue;
            }
            if taken.iter().any(|t| t.overlaps(&new)) {
                refused |= !taken.contains(&new);
                continue;
            }
            let t = &scene.sky.tiles[src];
            // Between tiles of different powers no tile fits both: never mix powers in one terrain.
            let grown = Rect { lo: new.lo - DVec2::splat(1.0), hi: new.hi + DVec2::splat(1.0) };
            if tiles.iter().any(|(r, i)| r.overlaps(&grown) && scene.sky.tiles[*i].power != t.power) {
                refused = true;
                continue;
            }
            let shift = (new.lo - tiles.iter().find(|x| x.1 == src).map_or(r.lo, |x| x.0.lo)).extend(0.0);
            let Some((solid, pts)) = new_tile(doc, scene, w, t, shift, &heights, &key) else {
                refused = true;
                continue;
            };
            let room = scene.room.is_none_or(|b| {
                new.lo.x >= b.min.x && new.lo.y >= b.min.y && new.hi.x <= b.max.x && new.hi.y <= b.max.y
            });
            if !room {
                refused = true;
                continue;
            }
            for p in &pts {
                heights.entry(key(p.truncate())).or_insert(p.z);
            }
            let n = t.mesh.row_len;
            let c = [pts[0], pts[(n - 1) * n], pts[n * n - 1], pts[n - 1]];
            for k in 0..4 {
                plan.preview.push([c[k], c[(k + 1) % 4]]);
            }
            taken.push(new);
            queue.push((new, src));
            plan.create.push(solid);
        }
    }
    if refused || plan.create.is_empty() {
        plan.skipped.push((None, SkyFixSkip::NoTileFits));
    }
}

/// A copy of tile `t` moved by `shift`, its surface laid between the tiles around it.
fn new_tile(
    doc: &Document,
    scene: &SkyScene,
    w: &Work,
    t: &Tile,
    shift: DVec3,
    heights: &HashMap<(i64, i64), f64>,
    key: &dyn Fn(DVec2) -> (i64, i64),
) -> Option<(hp_vmf::Solid, Vec<DVec3>)> {
    let node = doc.scene().solid(t.face.solid)?;
    // A brush with more than one displacement face is not a plain tile.
    if node.solid.sides.iter().filter(|s| s.disp.is_some()).count() != 1 || node.owner != Owner::World {
        return None;
    }
    let mut solid = node.solid.clone();
    for s in &mut solid.sides {
        for p in &mut s.plane {
            *p += shift;
        }
        for p in s.vertices_plus.iter_mut().flatten() {
            *p += shift;
        }
    }
    let n = t.mesh.row_len;
    let base: Vec<DVec3> = t.mesh.base_positions.iter().map(|p| *p + shift).collect();
    let fixed: Vec<Option<f64>> = base
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let (r, c) = (i / n, i % n);
            if r > 0 && c > 0 && r + 1 < n && c + 1 < n {
                return None;
            }
            heights.get(&key(p.truncate())).copied()
        })
        .collect();
    let known: Vec<f64> = fixed.iter().flatten().copied().collect();
    if known.len() < 2 {
        return None;
    }
    let mean = known.iter().sum::<f64>() / known.len() as f64;
    let mut z: Vec<f64> = fixed.iter().map(|f| f.unwrap_or(mean)).collect();
    for _ in 0..400 {
        for i in 0..n * n {
            if fixed[i].is_some() {
                continue;
            }
            let (r, c) = (i / n, i % n);
            let mut sum = 0.0;
            let mut count = 0.0;
            for (ok, j) in [
                (r > 0, i.wrapping_sub(n)),
                (r + 1 < n, i + n),
                (c > 0, i.wrapping_sub(1)),
                (c + 1 < n, i + 1),
            ] {
                if ok {
                    sum += z[j];
                    count += 1.0;
                }
            }
            z[i] = sum / count;
        }
    }
    let pts: Vec<DVec3> = base
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let mut v = p.with_z(z[i]);
            // Never up through the map.
            let q = scene.space.to_world(v);
            if fixed[i].is_none()
                && let Some(g) = w.world_ground(q.truncate())
            {
                v.z = v.z.min(scene.space.to_sky(DVec3::Z * (g.z - CLEAR)).z);
            }
            v
        })
        .collect();
    let side = solid.sides.get_mut(t.face.side)?;
    write_disp_surface(side, &[base[0], base[(n - 1) * n], base[n * n - 1], base[n - 1]], &pts);
    let face: Vec<DVec3> = node.geom.face_for_side(t.face.side)?.vertices.iter().map(|p| *p + shift).collect();
    let d = side.disp.as_mut()?;
    if !d.alphas.is_empty() {
        let a = d.alphas.iter().sum::<f64>() / d.alphas.len() as f64;
        d.alphas.fill(a.round());
    }
    hp_geom::update_disp_tags(d, &face);
    Some((solid, pts))
}

impl Document {
    /// Applies a plan in one undo step `label`. Everything created goes into `visgroup`. Returns the number
    /// of changed objects.
    pub fn apply_sky_fix(&mut self, plan: &SkyFixPlan, label: &str, visgroup: Option<&str>) -> EditResult<usize> {
        if plan.is_empty() {
            return Ok(0);
        }
        let selection = self.selection().clone();
        self.tx(label, |doc| {
            let mut done = 0;
            if !plan.tiles.is_empty() {
                done += doc.set_disp_data(label, plan.tiles.clone())?;
            }
            let mut by: BTreeMap<[i64; 3], (DVec3, Vec<ObjRef>)> = BTreeMap::new();
            for (o, d) in &plan.moves {
                if doc.scene().contains(*o) {
                    let k = [d.x, d.y, d.z].map(|v| (v * 1000.0).round() as i64);
                    by.entry(k).or_insert_with(|| (*d, Vec::new())).1.push(*o);
                }
            }
            for (d, objs) in by.values() {
                doc.translate(objs, *d)?;
                done += objs.len();
            }
            let gone: Vec<ObjRef> = plan.remove.iter().copied().filter(|o| doc.scene().contains(*o)).collect();
            if !gone.is_empty() {
                done += doc.delete(&gone)?;
            }
            if !plan.create.is_empty() {
                let sides = plan.create.iter().map(|s| s.sides.clone()).collect();
                let ids = doc.create_solids(sides, Owner::World)?;
                done += ids.len();
                let objs: Vec<ObjRef> = ids.into_iter().map(ObjRef::Solid).collect();
                if let Some(v) = visgroup.map(str::trim).filter(|v| !v.is_empty()) {
                    doc.add_to_named_visgroup(v, &objs)?;
                }
                let keep: Vec<ObjRef> = selection.objects.iter().copied().filter(|o| doc.scene().contains(*o)).collect();
                doc.select(&keep, crate::SelectOp::Replace);
            }
            Ok(done)
        })
    }
}

/// How many separate spots a list of findings covers (for summaries).
pub fn spots(points: &[DVec3], within: f64) -> usize {
    let flat: Vec<DVec2> = points.iter().map(|p| p.truncate()).collect();
    clusters(&flat, within.max(1.0)).len()
}
