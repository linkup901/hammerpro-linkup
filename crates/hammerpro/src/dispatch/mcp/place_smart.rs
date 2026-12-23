//! CSEET: Smart ground on the real meshes. The rule itself is `hp_editor::smart_ground`; this measures each
//! model's base on its mesh, samples the ground (brushes, displacements and models of the placement world) with
//! straight-down rays, and applies, previews or reports the result. Nothing depends on a game or a mod.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use glam::{DMat4, DVec2, DVec3};
use hp_app::AppState;
use hp_editor::smart_ground::{self as sg, BaseKind, ModelBase, SmartMode, SmartParams};
use hp_editor::{ObjRef, Problem, Severity};
use hp_geom::Aabb;
use hp_shape::TriMesh;

use super::place_scan::{self, Class, MapScan, ScanOpts};
use super::place_ui::{self, SettleReport};
use super::place_world::{Key, MeshChoice, World};
use super::tools_place as tp;

/// Visgroup the props Smart ground moved go into (when that option is on).
pub(crate) const SMART_VISGROUP: &str = "Smart grounded";

/// One prop Smart ground moves.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SmartMove {
    pub(crate) id: u32,
    pub(crate) model: String,
    pub(crate) kind: BaseKind,
    pub(crate) from: DVec3,
    pub(crate) to: DVec3,
    pub(crate) angles_from: DVec3,
    pub(crate) angles_to: DVec3,
    pub(crate) radius: f64,
    pub(crate) height: f64,
    pub(crate) slope: f64,
    pub(crate) lean: f64,
}

impl SmartMove {
    /// True when the prop takes the slope rule (tall or wide-based), false for a flat drop.
    pub(crate) fn smart(&self) -> bool {
        self.kind != BaseKind::Small
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SmartReport {
    pub(crate) checked: usize,
    pub(crate) moves: Vec<SmartMove>,
    /// Props left alone, by reason (off_surface, already_leaning, no_ground, in_sky, no_mesh).
    pub(crate) skipped: BTreeMap<&'static str, usize>,
    pub(crate) flat: SettleReport,
}

impl SmartReport {
    pub(crate) fn smart_moves(&self) -> usize {
        self.moves.iter().filter(|m| m.smart()).count()
    }
    pub(crate) fn leaned(&self) -> usize {
        self.moves.iter().filter(|m| m.lean > 0.0).count()
    }
}

/// The smart ground settings of the app.
pub(crate) fn params(state: &AppState) -> SmartParams {
    #[allow(unused_mut)]
    let mut p = SmartParams { tall_ratio: state.settings.placement.smart_tall_ratio(), ..SmartParams::default() };
    #[cfg(test)]
    if let Some(b) = std::env::var("CSEET_SG_BAND").ok().and_then(|b| b.parse().ok()) {
        p.base_band = b;
    }
    p
}

/// The model base of world object `i`, measured on its first model's mesh, scaled like the entity.
pub(super) fn base_of(world: &World, i: usize, band: f64, cache: &mut HashMap<usize, Option<ModelBase>>) -> Option<ModelBase> {
    let (shape, m) = world.resolved.get(i)?.shapes.first()?;
    let key = Arc::as_ptr(shape) as usize;
    let b = *cache.entry(key).or_insert_with(|| sg::model_base(&shape.render.used_vertices(), band));
    let scale = m.x_axis.truncate().length();
    b.map(|b| b.scaled(if scale.is_finite() && scale > 0.0 { scale } else { 1.0 }))
}

/// Height of the highest surface under `xy` between `top` and `top - depth`, leaving out `skip`.
pub(super) fn ground_at(world: &World, skip: &HashSet<usize>, xy: DVec2, top: f64, depth: f64) -> Option<f64> {
    let region = Aabb::new(DVec3::new(xy.x - 0.5, xy.y - 0.5, top - depth), DVec3::new(xy.x + 0.5, xy.y + 0.5, top));
    let meshes: Vec<&TriMesh> =
        world.near(&region).into_iter().filter(|(_, o)| !skip.contains(o)).map(|(m, _)| m).collect();
    hp_shape::ray_cast(&meshes, DVec3::new(xy.x, xy.y, top), DVec3::NEG_Z, depth).map(|h| h.point.z)
}

fn model_name(world: &World, i: usize) -> String {
    world.objs[i].model_path().unwrap_or_default().to_owned()
}

struct Sized {
    idx: usize,
    base: ModelBase,
    kind: BaseKind,
}

fn measure(world: &World, cands: &[usize], p: &SmartParams, skipped: &mut BTreeMap<&'static str, usize>) -> Vec<Sized> {
    let mut cache = HashMap::new();
    let mut out = Vec::new();
    for &i in cands {
        match base_of(world, i, p.base_band, &mut cache) {
            Some(base) => out.push(Sized { idx: i, base, kind: sg::base_kind(&base, p) }),
            None => *skipped.entry("no_mesh").or_default() += 1,
        }
    }
    out
}

/// Plans Smart ground for the props `cands` of `world` (indices). The slope rule for tall and wide-based
/// props; with `flat_small` the small ones (and all of them in Flat mode) get the plain drop.
pub(super) fn analyze(
    world: &mut World,
    cands: &[usize],
    mode: SmartMode,
    p: &SmartParams,
    tol: f64,
    flat_small: bool,
    cancel: Option<&AtomicBool>,
) -> SmartReport {
    let mut rep = SmartReport { checked: cands.len(), ..SmartReport::default() };
    let sized = measure(world, cands, p, &mut rep.skipped);
    // Other trees and poles are not ground: their trunks and crowns would catch the rays.
    let tall: HashSet<usize> = sized.iter().filter(|s| s.kind == BaseKind::Tall).map(|s| s.idx).collect();
    let mut small: Vec<usize> = Vec::new();
    for s in &sized {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return SmartReport::default();
        }
        if mode == SmartMode::Flat || s.kind == BaseKind::Small {
            small.push(s.idx);
            continue;
        }
        let o = &world.objs[s.idx];
        let Some(origin) = o.origin else { continue };
        let Key::Entity(id) = o.key else { continue };
        let mut skip = tall.clone();
        skip.insert(s.idx);
        let r = s.base.radius;
        let top = origin.z + p.max_off_surface + 2.0 * r + 8.0;
        let depth = 2.0 * p.max_off_surface + 4.0 * r + 256.0;
        let ground = |xy: DVec2| ground_at(world, &skip, xy, top, depth);
        match sg::plan(origin, o.angles, r, mode, p, ground) {
            Ok(Some(plan)) => {
                let moved = (plan.origin - origin).length() > 0.05 || plan.angles != o.angles;
                if moved {
                    rep.moves.push(SmartMove {
                        id,
                        model: model_name(world, s.idx),
                        kind: s.kind,
                        from: origin,
                        to: plan.origin,
                        angles_from: o.angles,
                        angles_to: plan.angles,
                        radius: r,
                        height: s.base.height,
                        slope: plan.slope_deg,
                        lean: plan.lean_deg,
                    });
                }
            }
            Ok(None) => small.push(s.idx),
            Err(why) => *rep.skipped.entry(why.name()).or_default() += 1,
        }
    }
    if flat_small && !small.is_empty() {
        let opts = ScanOpts { tol, overlaps: false, skip_hanging: false, ..ScanOpts::default() };
        let findings = place_scan::scan(world, &small, &opts, cancel);
        for f in &findings {
            if f.chain == DVec3::ZERO {
                continue;
            }
            match f.class {
                Class::Floating(_) => rep.flat.floating += 1,
                Class::Sunk(_) => rep.flat.sunk += 1,
                _ => continue,
            }
            let o = &world.objs[f.idx];
            let (Some(origin), Key::Entity(id)) = (o.origin, o.key) else { continue };
            let base = sized.iter().find(|s| s.idx == f.idx).map(|s| s.base);
            rep.moves.push(SmartMove {
                id,
                model: model_name(world, f.idx),
                kind: BaseKind::Small,
                from: origin,
                to: origin + f.chain,
                angles_from: o.angles,
                angles_to: o.angles,
                radius: base.map_or(0.0, |b| b.radius),
                height: base.map_or(0.0, |b| b.height),
                slope: 0.0,
                lean: 0.0,
            });
        }
    }
    rep.moves.sort_by_key(|m| m.id);
    rep
}

fn num(v: f64) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    let s = format!("{r:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() { "0".to_owned() } else { s.to_owned() }
}

pub(crate) fn vec_text(v: DVec3) -> String {
    format!("{} {} {}", num(v.x), num(v.y), num(v.z))
}

/// Writes `moves` (origin and angles) in one undo step `label`, and puts the moved props in `visgroup`.
pub(crate) fn apply_moves(
    state: &mut AppState,
    moves: &[SmartMove],
    label: &str,
    visgroup: Option<&str>,
) -> Result<usize, String> {
    if moves.is_empty() {
        return Ok(0);
    }
    let objs: Vec<ObjRef> = moves.iter().map(|m| ObjRef::Entity(m.id)).collect();
    place_ui::apply(state, label, |doc| {
        for m in moves {
            if doc.scene().entity(m.id).is_none() {
                continue;
            }
            doc.set_entity_key(&[m.id], "origin", &vec_text(m.to))?;
            if m.angles_to != m.angles_from {
                doc.set_entity_key(&[m.id], "angles", &vec_text(m.angles_to))?;
            }
        }
        if let Some(v) = visgroup.map(str::trim).filter(|v| !v.is_empty()) {
            doc.add_to_named_visgroup(v, &objs)?;
        }
        Ok(())
    })?;
    Ok(moves.len())
}

/// Smart ground on the prop entities among `objs` (others are left alone): plans the moves on the real
/// meshes, and unless `dry_run` applies them in one undo step `label` (with the moved props in `visgroup`).
pub(crate) fn smart_ground(
    state: &mut AppState,
    objs: &[ObjRef],
    mode: SmartMode,
    tol: f64,
    dry_run: bool,
    visgroup: Option<&str>,
    label: &str,
) -> Result<SmartReport, String> {
    let props: Vec<ObjRef> = objs
        .iter()
        .copied()
        .filter(|o| matches!(o, ObjRef::Entity(id) if place_scan::prop_entity(state, *id)))
        .collect();
    if props.is_empty() {
        return Ok(SmartReport::default());
    }
    let units = tp::units_from(state, Vec::new(), props, false, true);
    let (mut world, cands) = place_ui::settle_world(state, units);
    let rooms = place_scan::sky_rooms(&world, &place_scan::sky_cameras(state));
    let outside = place_scan::outside_sky(&world, cands.clone(), &rooms);
    let in_sky = cands.len() - outside.len();
    let tol = if tol.is_finite() { tol.clamp(0.0, 64.0) } else { place_scan::FLOAT_TOLERANCE };
    let mut rep = analyze(&mut world, &outside, mode, &params(state), tol, true, None);
    rep.checked = cands.len();
    if in_sky > 0 {
        *rep.skipped.entry("in_sky").or_default() += in_sky;
    }
    if !dry_run {
        apply_moves(state, &rep.moves, label, visgroup)?;
    }
    Ok(rep)
}

/// What "Drop to ground" did on a selection: the props (Smart ground or flat) and the other objects.
#[derive(Clone, Debug, Default)]
pub(crate) struct DropReport {
    pub props: SmartReport,
    pub others: SettleReport,
}

impl DropReport {
    pub(crate) fn moved(&self) -> usize {
        self.props.moves.len() + self.others.moved()
    }
}

/// The one "Drop to ground" on a selection, in one undo step `label`: the prop entities among `objs` go
/// through [`smart_ground`] in `mode` (Flat: the plain drop with the tolerance), every other object (brushes,
/// brush entities, groups) through the upstream settle (`place_ui::settle`). Nothing moves on an error.
pub(crate) fn drop_selection(
    state: &mut AppState,
    objs: &[ObjRef],
    mode: SmartMode,
    tol: f64,
    visgroup: Option<&str>,
    label: &str,
) -> Result<DropReport, String> {
    let others: Vec<ObjRef> = objs
        .iter()
        .copied()
        .filter(|o| !matches!(o, ObjRef::Entity(id) if place_scan::prop_entity(state, *id)))
        .collect();
    let open = !state.doc.in_transaction();
    if open {
        state.doc.begin(label.to_owned());
    }
    let run = drop_both(state, objs, &others, mode, tol, visgroup, label);
    if open {
        match &run {
            Ok(_) => {
                state.doc.commit();
            }
            Err(_) => state.doc.cancel(),
        }
    }
    run
}

fn drop_both(
    state: &mut AppState,
    objs: &[ObjRef],
    others: &[ObjRef],
    mode: SmartMode,
    tol: f64,
    visgroup: Option<&str>,
    label: &str,
) -> Result<DropReport, String> {
    let props = smart_ground(state, objs, mode, tol, false, visgroup, label)?;
    let others = if others.is_empty() { SettleReport::default() } else { place_ui::settle(state, Some(others), label)? };
    Ok(DropReport { props, others })
}

/// The whole-map analysis of the background suggestion, on a worker: only the tall and wide-based props
/// that the slope rule would move (small props are the floating check's business).
pub(crate) fn run_smart_scan(
    job: MapScan,
    fs: Option<&hp_fs::GameFs>,
    mode: SmartMode,
    p: SmartParams,
    cancel: &AtomicBool,
) -> Option<Vec<SmartMove>> {
    if mode == SmartMode::Flat {
        return Some(Vec::new());
    }
    let (env, cands, skies, tol) = job.into_parts();
    if cands.is_empty() {
        return Some(Vec::new());
    }
    let mut world = World::build_chunked(env, fs, MeshChoice::Render);
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let keys: HashSet<Key> = cands.into_iter().collect();
    let idx: Vec<usize> = (0..world.objs.len())
        .filter(|i| keys.contains(&world.objs[*i].key) && world.resolved[*i].notes.is_empty())
        .collect();
    let rooms = place_scan::sky_rooms(&world, &skies);
    let idx = place_scan::outside_sky(&world, idx, &rooms);
    let rep = analyze(&mut world, &idx, mode, &p, tol, false, Some(cancel));
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    Some(rep.moves.into_iter().filter(SmartMove::smart).collect())
}

/// The `prop_base_overhang` check: tall and wide-based props (not small ones) whose base ring touches the
/// ground on one side and hangs more than `tol` units above it on the other (a flat drop on a slope).
pub(super) fn overhang_problems(world: &World, idx: &[usize], tol: f64) -> Vec<Problem> {
    let p = SmartParams::default();
    let mut skipped = BTreeMap::new();
    let sized = measure(world, idx, &p, &mut skipped);
    let tall: HashSet<usize> = sized.iter().filter(|s| s.kind == BaseKind::Tall).map(|s| s.idx).collect();
    let mut out = Vec::new();
    for s in sized.iter().filter(|s| s.kind != BaseKind::Small) {
        let o = &world.objs[s.idx];
        let Some(origin) = o.origin else { continue };
        let Some(me) = place_scan::key_ref(world, s.idx) else { continue };
        let mut skip = tall.clone();
        skip.insert(s.idx);
        let r = s.base.radius;
        let top = origin.z + p.max_off_surface + 2.0 * r + 8.0;
        let depth = 2.0 * p.max_off_surface + 4.0 * r + 256.0;
        let rot = o.rotation();
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for k in 0..sg::RING_SAMPLES {
            let a = k as f64 * std::f64::consts::TAU / sg::RING_SAMPLES as f64;
            let w = origin + rot * DVec3::new(r * a.cos(), r * a.sin(), s.base.bottom);
            if let Some(g) = ground_at(world, &skip, w.truncate(), top, depth) {
                lo = lo.min(w.z - g);
                hi = hi.max(w.z - g);
            }
        }
        if !(hi > tol && lo <= tol && hi <= p.max_off_surface) {
            continue;
        }
        let what = place_scan::label(o);
        let gap = (hi * 10.0).round() / 10.0;
        let message = format!("{what}: its base hangs {gap} units off the slope (Smart ground seats it)");
        out.push(
            Problem::new(Severity::Info, "prop_base_overhang", message, vec![me], false)
                .with_args(vec![what, num(gap), num(r)]),
        );
    }
    out
}

/// Ghost of a planned move for the preview: the base ring before and after, and the up axis after.
pub(crate) fn ghost_lines(m: &SmartMove) -> (Vec<[DVec3; 2]>, Vec<[DVec3; 2]>) {
    let ring = |o: DVec3, angles: DVec3| -> Vec<[DVec3; 2]> {
        let rot = glam::DMat3::from_quat(hp_geom::angles_to_quat(angles));
        let r = m.radius.max(4.0);
        let pt = |k: usize| {
            let a = k as f64 * std::f64::consts::TAU / 24.0;
            o + rot * DVec3::new(r * a.cos(), r * a.sin(), 0.0)
        };
        let mut v: Vec<[DVec3; 2]> = (0..24).map(|k| [pt(k), pt(k + 1)]).collect();
        let h = m.height.clamp(16.0, 256.0);
        v.push([o, o + rot * DVec3::new(0.0, 0.0, h)]);
        v
    };
    (ring(m.from, m.angles_from), ring(m.to, m.angles_to))
}

/// Translation-only moves of the plan (for callers that move props in a [`tp::Moves`] list).
#[allow(dead_code)]
pub(crate) fn as_translations(moves: &[SmartMove]) -> tp::Moves {
    moves
        .iter()
        .filter(|m| m.angles_to == m.angles_from)
        .map(|m| (vec![ObjRef::Entity(m.id)], DMat4::from_translation(m.to - m.from)))
        .collect()
}
