//! The repairs. Every one is planned first (nothing changes) and applied as one undo step.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::AtomicBool;

use glam::{DVec2, DVec3};

use super::analyse::{WATERSIDE, clusters, misplaced};
use super::level::{extend_map_water, match_edge, match_water};
use super::scene::{SkyScene, Tile};
use super::work::{Body, Work};
use super::{
    EdgeSample, EdgeStatus, FindingKind, ShapeFn, SkyAlignOptions, SkyAlignReport, SkyFixKind, SkyFixPlan,
    SkyFixRequest, SkyFixSkip,
};
use crate::seamless::snap::write_disp_surface;
use crate::{Document, EditResult, ObjRef, Owner};

const MAX_PREVIEW: usize = 6000;
/// New tiles per run.
const MAX_TILES: usize = 256;
/// Sky ground inside the outline stays at least this far under the playable ground.
const CLEAR: f64 = 8.0;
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
        SkyFixKind::DropProps
        | SkyFixKind::MatchEdge
        | SkyFixKind::MatchWater
        | SkyFixKind::FillHoles
        | SkyFixKind::ExtendMapWater
        | SkyFixKind::PlantProps => {
            // The outline has to be the one of the report.
            let opts = SkyAlignOptions { edge_step: report.stats.edge_step.max(8.0), ..SkyAlignOptions::default() };
            let Ok(w) = Work::build(scene, &opts, shapes, &AtomicBool::new(false)) else { return plan };
            match req.kind {
                SkyFixKind::DropProps => drop_props(doc, scene, report, &w, &wanted, &mut plan),
                SkyFixKind::ExtendMapWater => extend_map_water(doc, scene, report, &w, &mut plan),
                SkyFixKind::PlantProps => plant(doc, scene, &w, &req.only, &mut plan),
                SkyFixKind::MatchWater => match_water(doc, scene, report, &w, &mut plan),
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
    let s = doc.scene();
    let owner = |o: ObjRef| match o {
        ObjRef::Solid(id) => match s.solid(id).map(|n| n.owner) {
            Some(Owner::Entity(e)) => ObjRef::Entity(e),
            _ => o,
        },
        ObjRef::Entity(_) => o,
    };
    objs.extend(scene.sky.tiles.iter().map(|t| owner(t.obj())));
    let shell = |b: &super::scene::Brush| b.mats.contains(&super::scene::Mat::Sky);
    objs.extend(scene.sky.brushes.iter().filter(|b| !shell(b)).map(|b| owner(b.obj)));
    objs.extend(scene.props.iter().map(|p| p.obj));
    if let Some(room) = scene.room {
        // Lights, sprites and the like.
        let point = |id: &u32| *id != scene.camera && !s.is_brush_entity(*id);
        objs.extend(
            s.entities()
                .iter()
                .filter(|(id, n)| point(id) && n.entity.origin().is_some_and(|o| room.contains_point(o)))
                .map(|(id, _)| ObjRef::Entity(*id)),
        );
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
        .filter(|f| {
            matches!(f.kind, FindingKind::FloatingSkyProp | FindingKind::SunkSkyProp | FindingKind::MisplacedSkyProp)
        })
        .flat_map(|f| f.objects.iter().copied())
        .filter(|o| wanted(*o))
        .collect();
    let limit = SkyAlignOptions::default().prop_slope;
    // Where props stand already, so that a moved one does not end up inside another.
    let mut taken: Vec<DVec2> = w.bodies.iter().flatten().map(|b| b.bounds.center().truncate()).collect();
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
        // Not into a river or onto a cliff: to the nearest ground beside it, or not at all.
        let Some(aside) = beside(w, b, limit, &taken) else {
            plan.skipped.push((Some(p.obj), SkyFixSkip::NoSensibleGround));
            continue;
        };
        if aside != DVec2::ZERO {
            taken.push(b.bounds.center().truncate() + aside);
        }
        let gaps: Vec<f64> = b.base.iter().filter_map(|v| w.floor(v.truncate() + aside).map(|z| v.z - z)).collect();
        if gaps.is_empty() {
            plan.skipped.push((Some(p.obj), SkyFixSkip::NoGroundBelow));
            continue;
        }
        // Every foot meets the ground; on a slope the uphill part goes into it.
        let down = gaps.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let d = aside.extend(-down) / scene.space.scale;
        // Ground that was sunk through the floor of the room is no ground to stand on.
        if scene.room.is_some_and(|r| scene.space.to_sky(b.bounds.min).z + d.z < r.min.z) {
            plan.skipped.push((Some(p.obj), SkyFixSkip::NoGroundBelow));
            continue;
        }
        if d.length() > 0.01 {
            plan.moves.push((p.obj, d));
            plan.preview.push([p.origin, p.origin + d]);
        }
    }
}

/// Copies of the props around the tiles `only`, as dense as there, spread over the tiles. The same map always gives
/// the same result.
fn plant(doc: &Document, scene: &SkyScene, w: &Work, only: &[ObjRef], plan: &mut SkyFixPlan) {
    let world = |q: DVec2| scene.space.to_world(q.extend(0.0)).truncate();
    let rects: Vec<Rect> = scene
        .sky
        .tiles
        .iter()
        .filter(|t| only.contains(&t.obj()))
        .filter_map(Rect::of)
        .map(|r| Rect { lo: world(r.lo), hi: world(r.hi) })
        .collect();
    let on = |q: DVec2| rects.iter().any(|r| q.cmpge(r.lo).all() && q.cmplt(r.hi).all());
    let Some(wide) = rects.iter().map(|r| (r.hi - r.lo).max_element()).reduce(f64::max) else { return };
    let band = |q: DVec2| {
        !on(q)
            && rects.iter().any(|r| {
                let d = (r.lo - q).max(q - r.hi).max(DVec2::ZERO);
                d.length() <= wide * 2.0
            })
    };
    // What grows around there, and on how much ground.
    let grows = |i: usize| {
        let p = &scene.props[i];
        let ObjRef::Entity(id) = p.obj else { return false };
        !p.in_instance
            && !w.is_ground[i]
            && !super::work::airborne(&p.model)
            && doc.scene().entity(id).is_some_and(|n| {
                n.entity.classname.eq_ignore_ascii_case("prop_static") && n.entity.get("targetname").is_none_or(|v| v.is_empty())
            })
    };
    let at = |b: &Body| b.bounds.center().truncate();
    let bodies: Vec<(usize, &Body)> =
        (0..scene.props.len()).filter(|i| grows(*i)).filter_map(|i| Some((i, w.bodies[i].as_ref()?))).collect();
    let around: Vec<(usize, &Body)> = bodies.iter().filter(|(_, b)| band(at(b))).copied().collect();
    let step = wide / 8.0;
    let lo = rects.iter().map(|r| r.lo).fold(DVec2::INFINITY, DVec2::min) - wide * 2.0;
    let hi = rects.iter().map(|r| r.hi).fold(DVec2::NEG_INFINITY, DVec2::max) + wide * 2.0;
    let n = ((hi - lo) / step).ceil();
    let ground = (0..n.x as usize)
        .flat_map(|x| (0..n.y as usize).map(move |y| lo + DVec2::new(x as f64 + 0.5, y as f64 + 0.5) * step))
        .filter(|q| band(*q) && w.sky_ground(*q).is_some() && !w.near_map(*q) && !w.wet(*q))
        .count() as f64
        * step
        * step;
    if around.len() < 4 || ground <= 0.0 {
        plan.skipped.extend(only.iter().map(|o| (Some(*o), SkyFixSkip::NothingToCopy)));
        return;
    }
    let dense = around.len() as f64 / ground;
    let limit = SkyAlignOptions::default().prop_slope - 10.0;
    let mut taken: Vec<DVec2> = bodies.iter().map(|(_, b)| at(b)).collect();
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    for r in &rects {
        let size = r.hi - r.lo;
        let there = taken.iter().filter(|q| q.cmpge(r.lo).all() && q.cmplt(r.hi).all()).count();
        let want = ((dense * size.x * size.y).round() as usize).min(256).saturating_sub(there);
        for _ in 0..want {
            for _ in 0..6 {
                let q = r.lo + size * DVec2::new(random(), random());
                let (i, b) = around[((random() * around.len() as f64) as usize).min(around.len() - 1)];
                let yaw = (random() * 360.0).round();
                let from = scene.space.to_world(scene.props[i].origin);
                let turn = DVec2::from_angle(yaw.to_radians());
                let feet: Vec<DVec3> = b
                    .base
                    .iter()
                    .map(|v| (q + turn.rotate((*v - from).truncate())).extend(v.z))
                    .collect();
                let thick = b.bounds.size().truncate().max_element();
                let free = taken.iter().all(|t| t.distance(q) > (thick * 0.55).clamp(64.0, 512.0));
                let good = free
                    && feet.iter().all(|v| {
                        let v = v.truncate();
                        !w.near_map(v) && w.sky_ground(v).is_some() && w.bad_ground(v, limit).is_none()
                    });
                if !good {
                    continue;
                }
                let down = feet
                    .iter()
                    .filter_map(|v| w.floor(v.truncate()).map(|z| v.z - z))
                    .fold(f64::NEG_INFINITY, f64::max);
                let d = (q - from.truncate()).extend(-down) / scene.space.scale;
                let foot = scene.props[i].origin + d;
                plan.plant.push((scene.props[i].obj, d, yaw));
                plan.preview.push([foot, foot + DVec3::Z * b.bounds.size().z / scene.space.scale]);
                taken.push(q);
                break;
            }
        }
    }
}

/// How far aside a prop has to go to stand on dry, walkable ground outside the map: zero when it is fine where it
/// is, None when there is none within reach.
fn beside(w: &Work, b: &Body, limit: f64, taken: &[DVec2]) -> Option<DVec2> {
    if misplaced(w, b, limit).is_none() {
        return Some(DVec2::ZERO);
    }
    let mid = b.bounds.center().truncate();
    let wide = b.bounds.size().truncate().max_element();
    let dry = |q: DVec2| {
        !w.wet(q)
            && (0..8).all(|k| {
                !w.wet(q + DVec2::from_angle(f64::from(k) * std::f64::consts::TAU / 8.0) * (WATERSIDE + 16.0))
            })
    };
    let cluster = b.base.iter().any(|v| v.truncate().distance(mid) > 256.0);
    for ring in 1..=if cluster { 40 } else { 24 } {
        let r = f64::from(ring) * 64.0;
        let n = 8 + ring * 4;
        let spot =
            (0..n).map(|k| DVec2::from_angle(f64::from(k) * std::f64::consts::TAU / f64::from(n)) * r).find(|d| {
                let feet = || b.base.iter().map(|v| v.truncate() + *d);
                if cluster {
                    // Many trees: all of them dry and outside the map, most of them on ground that is not steep.
                    let steep = feet().filter(|q| w.slope(*q).is_none_or(|s| s > limit - 10.0)).count();
                    return feet().all(|q| !w.near_map(q) && w.sky_ground(q).is_some() && dry(q))
                        && steep * 4 <= b.base.len();
                }
                // A little drier and flatter than the limit, and clear of the bank.
                feet().all(|q| !w.near_map(q) && w.sky_ground(q).is_some() && w.bad_ground(q, limit - 10.0).is_none())
                    && feet().all(dry)
                    && taken.iter().all(|t| t.distance(mid + *d) > (wide * 0.3).clamp(48.0, 400.0))
            });
        if spot.is_some() {
            return spot;
        }
    }
    None
}

/// The faulty edges where the sky ground is a brush or a model: said, not touched.
pub(super) fn brush_notes(scene: &SkyScene, w: &Work, report: &SkyAlignReport, plan: &mut SkyFixPlan) {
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
pub(super) fn tile_with(doc: &Document, t: &Tile, v: &[DVec3]) -> Option<hp_vmf::DispInfo> {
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
            ((p.x - lo.x).abs() < 0.1 || (p.x - hi.x).abs() < 0.1)
                && ((p.y - lo.y).abs() < 0.1 || (p.y - hi.y).abs() < 0.1)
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
    // Height and blend (0..1) at tile vertices, for the borders of the new tiles.
    let key = |p: DVec2| ((p.x * 8.0).round() as i64, (p.y * 8.0).round() as i64);
    let mut heights: HashMap<(i64, i64), [f64; 2]> = HashMap::new();
    for t in &scene.sky.tiles {
        for (p, a) in t.mesh.positions.iter().zip(&t.mesh.alphas) {
            heights.insert(key(p.truncate()), [p.z, *a]);
        }
    }
    let world = |q: DVec2| scene.space.to_world(q.extend(0.0)).truncate();
    let wants = |q: DVec2, tile: f64| {
        let p = world(q);
        if w.sky_ground(p).is_some() || w.grid.is_inside(p) {
            return false;
        }
        holes
            .iter()
            .any(|f| p.x >= f.extent.min.x && p.y >= f.extent.min.y && p.x <= f.extent.max.x && p.y <= f.extent.max.y)
            || gaps.iter().any(|s| s.world_pos.truncate().distance(p) <= tile * scene.space.scale * 0.75)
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
            let Some((solid, pts, alphas)) = new_tile(doc, scene, w, t, shift, &heights, &key) else {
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
            for (p, a) in pts.iter().zip(&alphas) {
                heights.entry(key(p.truncate())).or_insert([p.z, *a]);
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
    heights: &HashMap<(i64, i64), [f64; 2]>,
    key: &dyn Fn(DVec2) -> (i64, i64),
) -> Option<(hp_vmf::Solid, Vec<DVec3>, Vec<f64>)> {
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
    let fixed: Vec<Option<[f64; 2]>> = base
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
    let known: Vec<[f64; 2]> = fixed.iter().flatten().copied().collect();
    if known.len() < 2 {
        return None;
    }
    // A smooth sheet between what is known on the border, for the height and for the blend.
    let sheet = |c: usize| {
        let mean = known.iter().map(|k| k[c]).sum::<f64>() / known.len() as f64;
        let mut z: Vec<f64> = fixed.iter().map(|f| f.map_or(mean, |f| f[c])).collect();
        for _ in 0..400 {
            for i in (0..n * n).filter(|i| fixed[*i].is_none()) {
                let (r, c) = (i / n, i % n);
                let near =
                    [(r > 0, i.wrapping_sub(n)), (r + 1 < n, i + n), (c > 0, i.wrapping_sub(1)), (c + 1 < n, i + 1)];
                let (sum, count) = near.iter().filter(|x| x.0).fold((0.0, 0.0), |a, x| (a.0 + z[x.1], a.1 + 1.0));
                z[i] = sum / count;
            }
        }
        z
    };
    let (z, alphas) = (sheet(0), sheet(1));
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
    if d.alphas.len() == alphas.len() {
        d.alphas = alphas.iter().map(|a| (a * 255.0).round()).collect();
    }
    hp_geom::update_disp_tags(d, &face);
    Some((solid, pts, alphas))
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
            let mut planted: Vec<ObjRef> = Vec::new();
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
            for (o, d, yaw) in &plan.plant {
                let ObjRef::Entity(id) = *o else { continue };
                let Some(at) = doc.scene().entity(id).and_then(|n| n.entity.origin()) else { continue };
                let new = doc.duplicate(&[*o], *d)?;
                doc.rotate_axis(&new, at + *d, DVec3::Z, *yaw)?;
                done += new.len();
                planted.extend(new);
            }
            if !planted.is_empty() {
                if let Some(v) = visgroup.map(str::trim).filter(|v| !v.is_empty()) {
                    doc.add_to_named_visgroup(v, &planted)?;
                }
                let keep: Vec<ObjRef> =
                    selection.objects.iter().copied().filter(|o| doc.scene().contains(*o)).collect();
                doc.select(&keep, crate::SelectOp::Replace);
            }
            if !plan.create.is_empty() {
                let sides = plan.create.iter().map(|s| s.sides.clone()).collect();
                let ids = doc.create_solids(sides, Owner::World)?;
                done += ids.len();
                let objs: Vec<ObjRef> = ids.into_iter().map(ObjRef::Solid).collect();
                if let Some(v) = visgroup.map(str::trim).filter(|v| !v.is_empty()) {
                    doc.add_to_named_visgroup(v, &objs)?;
                }
                let keep: Vec<ObjRef> =
                    selection.objects.iter().copied().filter(|o| doc.scene().contains(*o)).collect();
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
