//! The sewing pipeline (stale vertices_plus refresh, base-corner snap, structure, sew), planned on a working
//! copy of the displacement brushes, re-parsed and checked after every stage, and applied as one undo step.

use std::collections::{HashMap, HashSet};

use glam::DVec3;
use hp_vmf::Solid;

use super::model::{Join, JoinClass, Patch, Survey, equal_vertex_tris, hazards, patch_from, survey, unlinked_join};
use super::sew::{Graph, compile_snap, distributed_sew, plain_sew, predict_join};
use super::snap::{SnapReport, plan_snap, prism_info, rebuild_prism, vp_order};
use super::structure::{Op, OpKind, new_patch_sides, plan_structure};
use super::{SMART_SEW_LABEL, SewConfig};
use crate::document::Document;
use crate::scene::Owner;
use crate::selection::ObjRef;
use crate::{EditResult, Id};

/// How a join was (or would be) resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Resolver {
    Plain,
    Distributed,
    Hold,
    TStitch,
    Snap,
    Repatch,
    Filler,
    Unsewable,
}

impl Resolver {
    pub fn name(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Distributed => "distributed",
            Self::Hold => "hold",
            Self::TStitch => "tstitch",
            Self::Snap => "snap",
            Self::Repatch => "repatch",
            Self::Filler => "filler",
            Self::Unsewable => "unsewable",
        }
    }
}

/// A join left for the mapper, with a concealment suggestion.
#[derive(Clone, Debug, PartialEq)]
pub struct FlaggedJoin {
    pub solid_a: Id,
    pub solid_b: Id,
    pub class: JoinClass,
    pub gap: f64,
    pub at: DVec3,
    pub note: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SurveyReport {
    pub displacements: usize,
    pub counts: Vec<(String, usize)>,
    /// Joins vbsp links (full, mixed power, half T).
    pub linkable: usize,
    /// Joins meant to meet that vbsp will not link.
    pub unlinked: usize,
    /// Linkable joins whose displaced edges are apart (cracks a sew closes).
    pub open_linkable: usize,
    pub holes: usize,
    pub hazards: Vec<(String, usize)>,
    pub flagged: Vec<FlaggedJoin>,
}

#[derive(Clone, Debug, Default)]
pub struct SewReport {
    pub before: SurveyReport,
    pub after: SurveyReport,
    pub snap: SnapReport,
    pub refreshed_vertices_plus: usize,
    /// (kind, note, removed solids, added solids)
    pub ops: Vec<(String, String, Vec<Id>, Vec<Id>)>,
    pub resolvers: Vec<(Resolver, usize)>,
    pub solids_changed: Vec<Id>,
    pub solids_added: Vec<Id>,
    pub solids_removed: Vec<Id>,
    /// Stages undone because the re-parse found stacked sheets or empty cells.
    pub reverted: Vec<String>,
    pub applied: bool,
}

impl SewReport {
    pub fn needs_confirmation(&self) -> bool {
        !self.snap.needs_confirmation.is_empty()
    }

    pub fn largest_base_move(&self) -> f64 {
        self.snap.needs_confirmation.iter().map(|x| x.1).fold(0.0, f64::max)
    }
}

pub(crate) fn conceal(class: JoinClass, ledge: f64) -> String {
    match class {
        JoinClass::Partial => "base edges overlap without sharing end corners and no clean re-cut exists: lower one edge 1-2 units under the other (skirt) and hide the line with a rock or cliff prop, a retaining brush or foliage".to_owned(),
        JoinClass::TUneven => "one edge against 3 or more (or off-midpoint) edges and no legal re-cut was found: hide it with an overlap skirt or a rock or log prop, or rebuild the row by hand".to_owned(),
        JoinClass::Offset => "base edges are parallel but apart and the snap was refused: overlap one patch under the other, or cover the line with a wall or kerb brush or rock props".to_owned(),
        JoinClass::Rotated => "base edges are not parallel: overlap and cover (rock props, cliff brush); a filler would be a sliver".to_owned(),
        JoinClass::NearMiss => "a base corner is off by under 1 unit: snap the brush corner with the vertex tool so vbsp links the two".to_owned(),
        _ => format!("the two edges are a real height step (more than {ledge} cells apart): sewing would build a stretched wall. Keep it as a ledge and face it with a cliff or rock prop or a retaining brush"),
    }
}

pub(crate) fn survey_report(patches: &[Patch], sv: &Survey, cfg: &SewConfig) -> SurveyReport {
    let mut flagged = Vec::new();
    for j in &sv.joins {
        let (pa, pb) = (&patches[j.a], &patches[j.b]);
        let ledge = j.class.linkable() && !j.sewn && j.gap_max > cfg.ledge * pa.spacing().min(pb.spacing());
        if unlinked_join(j, patches) || ledge {
            let (a, b) = (pa.corners[j.ea], pa.corners[(j.ea + 1) % 4]);
            flagged.push(FlaggedJoin {
                solid_a: pa.solid,
                solid_b: pb.solid,
                class: j.class,
                gap: j.gap_max,
                at: a + (b - a) * ((j.t0 + j.t1) / 2.0),
                note: conceal(if ledge { JoinClass::Full } else { j.class }, cfg.ledge),
            });
        }
    }
    SurveyReport {
        displacements: patches.len(),
        counts: sv.counts(),
        linkable: sv.linkable(),
        unlinked: sv.unlinked(patches),
        open_linkable: sv.open_linkable(),
        holes: sv.holes.len(),
        hazards: hazards(patches).into_iter().map(|(k, v)| (k.to_owned(), v.len())).collect(),
        flagged,
    }
}

#[derive(Clone)]
struct WSolid {
    solid: Solid,
    owner: Owner,
    orig: bool,
    removed: bool,
    changed: bool,
}

/// Working copy of every displacement brush.
#[derive(Clone)]
pub struct Work {
    list: Vec<WSolid>,
    next_temp: Id,
}

impl Work {
    pub fn of(doc: &Document) -> Self {
        let list = doc
            .scene
            .solids
            .values()
            .filter(|n| n.solid.sides.iter().any(|s| s.disp.is_some()))
            .map(|n| WSolid { solid: n.solid.clone(), owner: n.owner, orig: true, removed: false, changed: false })
            .collect();
        Self { list, next_temp: Id::MAX }
    }

    /// Patches of the live solids, and the solid list index of each.
    pub fn patches(&self) -> (Vec<Patch>, Vec<usize>) {
        let mut out = Vec::new();
        let mut at = Vec::new();
        for (k, w) in self.list.iter().enumerate() {
            if w.removed {
                continue;
            }
            let geom = hp_geom::build_solid(&w.solid.sides);
            for (i, s) in w.solid.sides.iter().enumerate() {
                if s.disp.is_none() {
                    continue;
                }
                if let Some(f) = geom.face_for_side(i)
                    && let Some(p) = patch_from(&w.solid, i, &f.vertices, w.owner != Owner::World)
                {
                    out.push(p);
                    at.push(k);
                }
            }
        }
        (out, at)
    }

    fn disp_sides(&self, k: usize) -> usize {
        self.list[k].solid.sides.iter().filter(|s| s.disp.is_some()).count()
    }
}

fn stacked_of(sv: &Survey, patches: &[Patch], ids: &HashSet<Id>) -> usize {
    sv.joins
        .iter()
        .filter(|j| j.class == JoinClass::Stacked && (ids.contains(&patches[j.a].solid) || ids.contains(&patches[j.b].solid)))
        .count()
}

fn empty_cells(patches: &[Patch], ids: &HashSet<Id>) -> usize {
    patches.iter().filter(|p| ids.contains(&p.solid)).map(|p| equal_vertex_tris(&p.v, p.n)).sum()
}

/// Re-parses the working copy and checks the solids a stage touched: no more stacked sheets and no more empty
/// cells than before.
fn stage_ok(before: &Work, after: &Work, touched: &HashSet<Id>, cfg: &SewConfig) -> bool {
    let (p0, _) = before.patches();
    let (p1, _) = after.patches();
    // Every touched solid must still build its displacement.
    let present: HashSet<Id> = p1.iter().map(|p| p.solid).collect();
    if after.list.iter().any(|w| !w.removed && touched.contains(&w.solid.id) && !present.contains(&w.solid.id)) {
        return false;
    }
    let s0 = survey(&p0, cfg);
    let s1 = survey(&p1, cfg);
    stacked_of(&s1, &p1, touched) <= stacked_of(&s0, &p0, touched) && empty_cells(&p1, touched) <= empty_cells(&p0, touched)
}

fn refresh_stale_vp(work: &mut Work) -> usize {
    let mut n = 0;
    for w in &mut work.list {
        if w.removed {
            continue;
        }
        let geom = hp_geom::build_solid(&w.solid.sides);
        if !geom.valid {
            continue;
        }
        let mut stale = false;
        for (i, s) in w.solid.sides.iter().enumerate() {
            let (Some(vp), Some(f)) = (&s.vertices_plus, geom.face_for_side(i)) else { continue };
            if vp.len() != f.vertices.len()
                || vp.iter().any(|v| f.vertices.iter().map(|x| x.distance(*v)).fold(f64::INFINITY, f64::min) > 0.05)
            {
                stale = true;
            }
        }
        if !stale {
            continue;
        }
        for (i, s) in w.solid.sides.iter_mut().enumerate() {
            if s.vertices_plus.is_some()
                && let Some(f) = geom.face_for_side(i)
            {
                s.vertices_plus = Some(vp_order(&f.vertices, s.normal()));
            }
        }
        w.changed = true;
        n += 1;
    }
    n
}

fn editable_set(work: &Work, patches: &[Patch], at: &[usize], cfg: &SewConfig) -> HashSet<usize> {
    let hold: HashSet<Id> = cfg.hold.iter().copied().collect();
    let only: Option<HashSet<Id>> = cfg.only.as_ref().map(|v| v.iter().copied().collect());
    (0..patches.len())
        .filter(|&i| {
            let w = &work.list[at[i]];
            w.owner == Owner::World
                && !hold.contains(&patches[i].solid)
                && only.as_ref().is_none_or(|o| o.contains(&patches[i].solid))
                && work.disp_sides(at[i]) == 1
        })
        .collect()
}

fn stage_snap(work: &mut Work, cfg: &SewConfig, rep: &mut SewReport) {
    let (patches, at) = work.patches();
    let sv = survey(&patches, cfg);
    let editable: HashSet<usize> = editable_set(work, &patches, &at, cfg)
        .into_iter()
        .filter(|&i| prism_info(&work.list[at[i]].solid, &patches[i]).is_some())
        .collect();
    let hold: HashSet<Id> = cfg.hold.iter().copied().collect();
    let (newc, srep) = plan_snap(&patches, &sv, &editable, &hold, cfg);
    rep.snap = srep;
    if newc.is_empty() {
        return;
    }
    let before = work.clone();
    let mut touched = HashSet::new();
    for (i, c) in &newc {
        let k = at[*i];
        let Some(info) = prism_info(&work.list[k].solid, &patches[*i]) else { continue };
        let s = rebuild_prism(&work.list[k].solid, &patches[*i], &info, *c, cfg.snap_thick);
        work.list[k].solid = s;
        work.list[k].changed = true;
        touched.insert(patches[*i].solid);
    }
    if !stage_ok(&before, work, &touched, cfg) {
        *work = before;
        rep.reverted.push("snap".to_owned());
        rep.snap.changed = 0;
    }
}

fn stage_structure(work: &mut Work, cfg: &SewConfig, rep: &mut SewReport) -> HashSet<Id> {
    let mut new_ids = HashSet::new();
    let (patches, at) = work.patches();
    let sv = survey(&patches, cfg);
    let editable = editable_set(work, &patches, &at, cfg);
    let only: Option<HashSet<Id>> = cfg.only.as_ref().map(|v| v.iter().copied().collect());
    let ops: Vec<Op> = plan_structure(&patches, &sv, &editable, only.as_ref(), cfg);
    for op in ops {
        // Check the op on its own: every new brush builds and gives back the planned patch.
        let mut sides_ok = true;
        let mut new_solids = Vec::new();
        for np in &op.add {
            let sides = new_patch_sides(np, 16.0);
            let geom = hp_geom::build_solid(&sides);
            let solid = Solid { id: work.next_temp, sides, ..Solid::default() };
            let ok = geom.valid
                && geom.face_for_side(0).is_some_and(|f| {
                    f.vertices.len() == 4
                        && patch_from(&solid, 0, &f.vertices, false).is_some_and(|p| {
                            p.corners.iter().zip(&np.corners).all(|(a, b)| a.distance(*b) < 0.01)
                                && equal_vertex_tris(&p.v, p.n) == 0
                        })
                });
            if !ok {
                sides_ok = false;
                break;
            }
            work.next_temp -= 1;
            new_solids.push(solid);
        }
        if !sides_ok {
            rep.reverted.push(format!("{} ({})", op.note, "a new brush did not rebuild"));
            continue;
        }
        let before = work.clone();
        let removed: Vec<Id> = op.remove.iter().map(|&i| patches[i].solid).collect();
        for &i in &op.remove {
            work.list[at[i]].removed = true;
        }
        let added: Vec<Id> = new_solids.iter().map(|s| s.id).collect();
        for s in new_solids {
            work.list.push(WSolid { solid: s, owner: Owner::World, orig: false, removed: false, changed: true });
        }
        let touched: HashSet<Id> = added.iter().copied().collect();
        if !stage_ok(&before, work, &touched, cfg) {
            *work = before;
            rep.reverted.push(op.note.clone());
            continue;
        }
        new_ids.extend(added.iter().copied());
        let kind = if op.kind == OpKind::Repatch { "repatch" } else { "filler" };
        rep.ops.push((kind.to_owned(), op.note.clone(), removed, added));
    }
    new_ids
}

fn stage_sew(work: &mut Work, cfg: &SewConfig, new_ids: &HashSet<Id>, counts: &mut HashMap<Resolver, usize>) -> bool {
    let (patches, at) = work.patches();
    let sv = survey(&patches, cfg);
    let g = Graph::new(&patches, &sv);
    let hold: HashSet<Id> = cfg.hold.iter().copied().collect();
    let only: Option<HashSet<Id>> = cfg.only.as_ref().map(|v| v.iter().copied().collect());
    let weights: Vec<f64> = patches
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if hold.contains(&p.solid) || work.list[at[i]].owner != Owner::World {
                f64::INFINITY
            } else if new_ids.contains(&p.solid) {
                1e-3
            } else {
                1.0
            }
        })
        .collect();
    let open: Vec<&Join> = sv.joins.iter().filter(|j| j.class.linkable() && !j.sewn).collect();
    let plain = plain_sew(&g, &patches, &open);
    let p1 = g.positions(&patches);
    let mut act: Vec<&Join> = Vec::new();
    let mut bands: HashMap<usize, usize> = HashMap::new();
    for j in open {
        let (sa, sb) = (patches[j.a].solid, patches[j.b].solid);
        if only.as_ref().is_some_and(|o| !(o.contains(&sa) || o.contains(&sb) || new_ids.contains(&sa) || new_ids.contains(&sb))) {
            continue;
        }
        let (ha, hb) = (weights[j.a].is_infinite(), weights[j.b].is_infinite());
        if ha && hb {
            continue;
        }
        // Gap at the vertices both sides really share.
        let (va, vb) = &g.join_verts[&j.jid];
        let mut nb_of: HashMap<usize, usize> = HashMap::new();
        for &v in vb {
            if !g.slaves.contains_key(&v) {
                nb_of.insert(g.node[v], v);
            }
        }
        let mg = va
            .iter()
            .filter(|v| !g.slaves.contains_key(v))
            .filter_map(|&v| nb_of.get(&g.node[v]).map(|&w| p1[v].distance(p1[w])))
            .fold(0.0, f64::max);
        if mg <= cfg.sewn && !ha && !hb {
            bands.insert(j.jid, 0);
            act.push(j);
            *counts.entry(Resolver::TStitch).or_default() += 1;
            continue;
        }
        let (ratio, lvl, _why) = predict_join(&g, &patches, &plain, j, cfg);
        if ratio * 2.0 > cfg.ledge {
            *counts.entry(Resolver::Unsewable).or_default() += 1;
            let _ = compile_snap(&g, &patches, j);
            continue;
        }
        let base = if ha || hb {
            Resolver::Hold
        } else if matches!(j.class, JoinClass::MixedPower | JoinClass::THalf) {
            Resolver::TStitch
        } else {
            Resolver::Plain
        };
        let is_new = new_ids.contains(&sa) || new_ids.contains(&sb);
        if lvl == 0 || (is_new && ratio < 0.05) {
            bands.insert(j.jid, 0);
            *counts.entry(base).or_default() += 1;
        } else {
            let nmin = patches[j.a].n.min(patches[j.b].n) - 1;
            let mv = ratio * if base == Resolver::Hold { 2.0 } else { 1.0 };
            let k = ((mv / cfg.row_move).ceil().max(2.0) as usize).min(cfg.band_max.clamp(2, 6)).min(nmin.saturating_sub(2).max(1));
            bands.insert(j.jid, k);
            *counts.entry(if base == Resolver::Plain { Resolver::Distributed } else { base }).or_default() += 1;
        }
        act.push(j);
    }
    if act.is_empty() {
        return false;
    }
    let (q, a2, changed) = distributed_sew(&g, &patches, &act, &bands, &weights, cfg.sweeps);
    let mut any = false;
    for i in changed {
        let p = &patches[i];
        let w = &mut work.list[at[i]];
        let Some(side) = w.solid.sides.get_mut(p.side) else { continue };
        let Some(d) = side.disp.as_mut() else { continue };
        let n = p.n;
        if d.normals.len() != n * n || d.distances.len() != n * n {
            continue;
        }
        if d.alphas.len() != n * n {
            d.alphas = vec![0.0; n * n];
        }
        let o0 = g.off[i];
        for k in 0..n * n {
            let v = q[o0 + k];
            if (v - p.v[k]).abs().max_element() > 1e-7 {
                let off = d.offsets.get(k).copied().unwrap_or(DVec3::ZERO);
                let vec = v - p.carrier[k] - p.normal * p.elevation - off;
                let l = vec.length();
                let n0 = d.normals[k];
                if l < 1e-9 {
                    d.distances[k] = 0.0;
                } else if (n0.length() - 1.0).abs() < 1e-6 && n0.cross(vec).length() < 1e-7 * l.max(1.0) {
                    d.distances[k] = vec.dot(n0);
                } else {
                    d.normals[k] = vec / l;
                    d.distances[k] = l;
                }
            }
            if (a2[o0 + k] - p.a[k]).abs() > 1e-6 {
                d.alphas[k] = (a2[o0 + k] * 100.0).round() / 100.0;
            }
        }
        w.changed = true;
        any = true;
    }
    any
}

impl Document {
    /// Read-only survey of every displacement join (vbsp neighbour rules).
    pub fn seamless_survey(&self, cfg: &SewConfig) -> SurveyReport {
        let (patches, _) = Work::of(self).patches();
        let sv = survey(&patches, cfg);
        survey_report(&patches, &sv, cfg)
    }

    /// Plans the smart sew on a copy: (the working copy, the report). Nothing in the document changes.
    pub fn smart_sew_plan(&self, cfg: &SewConfig) -> (Work, SewReport) {
        let mut work = Work::of(self);
        let mut rep = SewReport::default();
        {
            let (p, _) = work.patches();
            rep.before = survey_report(&p, &survey(&p, cfg), cfg);
        }
        rep.refreshed_vertices_plus = refresh_stale_vp(&mut work);
        if cfg.do_snap {
            stage_snap(&mut work, cfg, &mut rep);
        }
        let new_ids = if cfg.do_repatch || cfg.do_filler { stage_structure(&mut work, cfg, &mut rep) } else { HashSet::new() };
        let mut counts: HashMap<Resolver, usize> = HashMap::new();
        if rep.snap.snapped_joins > 0 && rep.snap.changed > 0 {
            counts.insert(Resolver::Snap, rep.snap.snapped_joins);
        }
        for (k, _, _, _) in &rep.ops {
            *counts.entry(if k == "repatch" { Resolver::Repatch } else { Resolver::Filler }).or_default() += 1;
        }
        if cfg.do_sew {
            let before = work.clone();
            let changed_before: HashSet<Id> = work.list.iter().filter(|w| w.changed).map(|w| w.solid.id).collect();
            if stage_sew(&mut work, cfg, &new_ids, &mut counts) {
                let touched: HashSet<Id> =
                    work.list.iter().filter(|w| w.changed && !changed_before.contains(&w.solid.id)).map(|w| w.solid.id).collect();
                if !stage_ok(&before, &work, &touched, cfg) {
                    work = before;
                    rep.reverted.push("sew".to_owned());
                }
            }
        }
        let (p, _) = work.patches();
        rep.after = survey_report(&p, &survey(&p, cfg), cfg);
        let mut res: Vec<(Resolver, usize)> = counts.into_iter().collect();
        res.sort();
        rep.resolvers = res;
        rep.solids_changed = work.list.iter().filter(|w| w.orig && w.changed && !w.removed).map(|w| w.solid.id).collect();
        rep.solids_removed = work.list.iter().filter(|w| w.orig && w.removed).map(|w| w.solid.id).collect();
        rep.solids_added = work.list.iter().filter(|w| !w.orig && !w.removed).map(|w| w.solid.id).collect();
        (work, rep)
    }

    /// Smart sew of the map in one undo step ("Smart sew"); changed and new solids go into `cfg.visgroup`.
    /// New solids get fresh ids (the report lists the real ones).
    pub fn smart_sew(&mut self, cfg: &SewConfig) -> EditResult<SewReport> {
        let (work, mut rep) = self.smart_sew_plan(cfg);
        if rep.solids_changed.is_empty() && rep.solids_added.is_empty() && rep.solids_removed.is_empty() {
            return Ok(rep);
        }
        let mut id_map: HashMap<Id, Id> = HashMap::new();
        self.tx(SMART_SEW_LABEL, |doc| {
            let updates: Vec<(Id, Solid)> =
                work.list.iter().filter(|w| w.orig && w.changed && !w.removed).map(|w| (w.solid.id, w.solid.clone())).collect();
            if !updates.is_empty() {
                doc.update_solids(updates);
            }
            let removed: Vec<ObjRef> = work.list.iter().filter(|w| w.orig && w.removed).map(|w| ObjRef::Solid(w.solid.id)).collect();
            if !removed.is_empty() {
                doc.delete(&removed)?;
            }
            let mut fresh = Vec::new();
            let mut temps = Vec::new();
            for w in work.list.iter().filter(|w| !w.orig && !w.removed) {
                let mut sides = w.solid.sides.clone();
                for s in &mut sides {
                    s.id = 0;
                }
                let s = doc.new_solid(sides);
                temps.push(w.solid.id);
                fresh.push((s, Owner::World));
            }
            if !fresh.is_empty() {
                let ids = doc.add_solids(fresh);
                for (t, id) in temps.into_iter().zip(ids) {
                    id_map.insert(t, id);
                }
            }
            if let Some(vg) = cfg.visgroup.as_deref().filter(|v| !v.trim().is_empty()) {
                let mut objs: Vec<ObjRef> = rep.solids_changed.iter().map(|id| ObjRef::Solid(*id)).collect();
                objs.extend(id_map.values().map(|id| ObjRef::Solid(*id)));
                if !objs.is_empty() {
                    doc.add_to_named_visgroup(vg, &objs)?;
                }
            }
            doc.deselect_missing();
            Ok(())
        })?;
        let remap = |v: &mut Vec<Id>| {
            for x in v.iter_mut() {
                if let Some(r) = id_map.get(x) {
                    *x = *r;
                }
            }
        };
        remap(&mut rep.solids_added);
        for op in &mut rep.ops {
            remap(&mut op.3);
        }
        for f in &mut rep.after.flagged {
            if let Some(r) = id_map.get(&f.solid_a) {
                f.solid_a = *r;
            }
            if let Some(r) = id_map.get(&f.solid_b) {
                f.solid_b = *r;
            }
        }
        rep.applied = true;
        Ok(rep)
    }
}
