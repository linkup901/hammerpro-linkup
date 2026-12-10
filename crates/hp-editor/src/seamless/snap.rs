//! Base-corner snap (sewing 2): joins whose displaced surfaces already meet but whose base corners do not
//! coincide (so vbsp records no neighbour) get their base corners merged. The visible surface is kept by
//! rewriting the displacement vectors; the brushes stay convex prisms.

use std::collections::{HashMap, HashSet};

use glam::DVec3;
use hp_vmf::{Side, Solid};

use super::SewConfig;
use super::model::{Join, JoinClass, Patch, carrier_grid, quad_normal, survey};
use crate::Id;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Top,
    Bottom,
    Side(usize),
}

#[derive(Clone, Debug)]
pub struct PrismInfo {
    pub roles: Vec<Role>,
    pub depth: f64,
}

/// Some when the brush of `p` is a simple prism along -normal: the displacement face on top, a parallel
/// bottom and four sides that each hold one top edge.
pub fn prism_info(solid: &Solid, p: &Patch) -> Option<PrismInfo> {
    if solid.sides.len() != 6 || solid.sides.iter().filter(|s| s.disp.is_some()).count() != 1 || p.in_entity {
        return None;
    }
    let geom = hp_geom::build_solid(&solid.sides);
    if !geom.valid {
        return None;
    }
    let mut roles = Vec::new();
    let mut depth = None;
    for (k, s) in solid.sides.iter().enumerate() {
        let f = geom.face_for_side(k)?;
        if f.vertices.len() != 4 {
            return None;
        }
        if s.disp.is_some() {
            roles.push(Role::Top);
            continue;
        }
        let nrm = s.normal();
        if nrm.dot(p.normal) < -0.99999 {
            let c = f.vertices.iter().copied().sum::<DVec3>() / 4.0;
            let h: Vec<f64> = p.corners.iter().map(|x| (*x - c).dot(p.normal)).collect();
            let (mn, mx) = h.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, &x| (a.0.min(x), a.1.max(x)));
            if mx - mn > 0.01 {
                return None;
            }
            depth = Some(h.iter().sum::<f64>() / 4.0);
            roles.push(Role::Bottom);
            continue;
        }
        if nrm.dot(p.normal).abs() > 1e-5 {
            return None;
        }
        let p0 = s.plane[0];
        let mut hit = None;
        for e in 0..4 {
            let (a, b) = (p.corners[e], p.corners[(e + 1) % 4]);
            if (a - p0).dot(nrm).abs() < 0.01 && (b - p0).dot(nrm).abs() < 0.01 {
                hit = Some(e);
            }
        }
        roles.push(Role::Side(hit?));
    }
    let depth = depth?;
    let mut es: Vec<usize> = roles.iter().filter_map(|r| if let Role::Side(e) = r { Some(*e) } else { None }).collect();
    es.sort_unstable();
    (depth > 0.0 && es == [0, 1, 2, 3]).then_some(PrismInfo { roles, depth })
}

/// Three points of a polygon whose Source plane normal (cross(p2 - p0, p1 - p0)) points outward.
pub fn orient3(pts: &[DVec3], outward: DVec3) -> [DVec3; 3] {
    let n = pts.len();
    let mut best = (f64::NEG_INFINITY, 0, 1, 2);
    for i in 0..n {
        for j in i + 1..n {
            for k in j + 1..n {
                let a = (pts[j] - pts[i]).cross(pts[k] - pts[i]).length();
                if a > best.0 {
                    best = (a, i, j, k);
                }
            }
        }
    }
    let (p0, mut p1, mut p2) = (pts[best.1], pts[best.2], pts[best.3]);
    if (p2 - p0).cross(p1 - p0).dot(outward) < 0.0 {
        std::mem::swap(&mut p1, &mut p2);
    }
    [p0, p1, p2]
}

/// Hammer's `vertices_plus` order: clockwise seen from outside.
pub fn vp_order(poly: &[DVec3], outward: DVec3) -> Vec<DVec3> {
    let a = (poly[1] - poly[0]).cross(poly[2] - poly[0]);
    if a.dot(outward) > 0.0 { poly.iter().rev().copied().collect() } else { poly.to_vec() }
}

/// Writes the displacement vectors of `side` so that the displaced surface is `v` over base corners `c`
/// (start position at `c[0]`). Offsets and elevation are kept.
pub fn write_disp_surface(side: &mut Side, c: &[DVec3; 4], v: &[DVec3]) {
    let Some(d) = side.disp.as_mut() else { return };
    let n = d.row_len();
    let fn2 = quad_normal(c);
    let car = carrier_grid(c, n);
    d.start_position = c[0];
    d.normals.resize(n * n, fn2);
    d.distances.resize(n * n, 0.0);
    for k in 0..n * n {
        let o = d.offsets.get(k).copied().unwrap_or(DVec3::ZERO);
        let vec = v[k] - car[k] - fn2 * d.elevation - o;
        let l = vec.length();
        if l > 1e-9 {
            d.normals[k] = vec / l;
            d.distances[k] = l;
        } else {
            d.normals[k] = fn2;
            d.distances[k] = 0.0;
        }
    }
}

/// The solid of `p` with its top face on `newc` (start corner first), the sides re-planed, the bottom
/// kept (lowered when a new corner comes within `thick` of it) and the displaced surface unchanged.
pub fn rebuild_prism(solid: &Solid, p: &Patch, info: &PrismInfo, newc: [DVec3; 4], thick: f64) -> Solid {
    let e = p.normal;
    let fn2 = quad_normal(&newc);
    let old_bot = p.corners.iter().map(|c| c.dot(e)).sum::<f64>() / 4.0 - info.depth;
    let bot = old_bot.min(newc.iter().map(|c| c.dot(e)).fold(f64::INFINITY, f64::min) - thick);
    let b: Vec<DVec3> = newc.iter().map(|c| *c - e * (c.dot(e) - bot)).collect();
    let cen = newc.iter().copied().sum::<DVec3>() / 4.0;
    let mut out = solid.clone();
    for (s, role) in out.sides.iter_mut().zip(&info.roles) {
        let (poly, outward): (Vec<DVec3>, DVec3) = match *role {
            Role::Top => (newc.to_vec(), fn2),
            Role::Bottom => (b.clone(), -e),
            Role::Side(k) => {
                let (a, bb) = (k, (k + 1) % 4);
                let mut o = e.cross(newc[bb] - newc[a]).normalize_or_zero();
                if (cen - newc[a]).dot(o) > 0.0 {
                    o = -o;
                }
                (vec![b[a], b[bb], newc[bb], newc[a]], o)
            }
        };
        s.plane = orient3(&poly, outward);
        if s.vertices_plus.is_some() {
            s.vertices_plus = Some(vp_order(&poly, outward));
        }
        if *role == Role::Top {
            write_disp_surface(s, &newc, &p.v);
        }
    }
    out
}

#[derive(Clone, Debug, Default)]
pub struct SnapReport {
    pub candidates: usize,
    pub snapped_joins: usize,
    pub offset_fixed: usize,
    pub refused: Vec<(Id, Id, String)>,
    pub rebased_fields: Vec<(usize, f64)>,
    pub links_before: usize,
    pub links_after: usize,
    pub lost_links_dropped: usize,
    /// Units left out because their bases would move further than `max_base_move` (solids, largest move).
    pub needs_confirmation: Vec<(Vec<Id>, f64)>,
    pub changed: usize,
    pub kept_axial: usize,
}

struct Uf(Vec<usize>);
impl Uf {
    fn new(n: usize) -> Self {
        Self((0..n).collect())
    }
    fn find(&mut self, mut x: usize) -> usize {
        while self.0[x] != x {
            self.0[x] = self.0[self.0[x]];
            x = self.0[x];
        }
        x
    }
    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[a.max(b)] = a.min(b);
        }
    }
}

/// Least change: the `h` closest to `t` with `rows` satisfied (conjugate gradients on C C^T). None when
/// the constraints conflict (residual above `tol`).
pub fn min_change(t: &[f64], rows: &[(Vec<(usize, f64)>, f64)], tol: f64) -> Option<Vec<f64>> {
    let m = t.len();
    if rows.is_empty() {
        return Some(t.to_vec());
    }
    let k = rows.len();
    let ct = |lam: &[f64]| -> Vec<f64> {
        let mut out = vec![0.0; m];
        for (r, l) in rows.iter().zip(lam) {
            for &(j, v) in &r.0 {
                out[j] += v * l;
            }
        }
        out
    };
    let c = |h: &[f64]| -> Vec<f64> { rows.iter().map(|r| r.0.iter().map(|&(j, v)| v * h[j]).sum()).collect() };
    let apply = |lam: &[f64]| c(&ct(lam));
    let ctv = c(t);
    let b: Vec<f64> = ctv.iter().zip(rows).map(|(x, r)| x - r.1).collect();
    let mut lam = vec![0.0; k];
    let mut r = b.clone();
    let mut p = r.clone();
    let mut rr: f64 = r.iter().map(|x| x * x).sum();
    let bn = rr.sqrt().max(1e-30);
    for _ in 0..(4 * k + 200).min(20000) {
        if rr.sqrt() <= 1e-13 * bn.max(1.0) {
            break;
        }
        let ap = apply(&p);
        let pap: f64 = p.iter().zip(&ap).map(|(a, b)| a * b).sum();
        if pap.abs() < 1e-300 {
            break;
        }
        let alpha = rr / pap;
        for i in 0..k {
            lam[i] += alpha * p[i];
            r[i] -= alpha * ap[i];
        }
        let rn: f64 = r.iter().map(|x| x * x).sum();
        let beta = rn / rr;
        rr = rn;
        for i in 0..k {
            p[i] = r[i] + beta * p[i];
        }
    }
    let ctl = ct(&lam);
    let h: Vec<f64> = t.iter().zip(&ctl).map(|(a, b)| a - b).collect();
    let resid = c(&h).iter().zip(rows).map(|(x, r)| (x - r.1).abs()).fold(0.0, f64::max);
    (resid <= tol && resid.is_finite()).then_some(h)
}

fn basis(n: DVec3) -> (DVec3, DVec3) {
    let a = if n.x.abs() < 0.9 { DVec3::X } else { DVec3::Y };
    let e1 = n.cross(a).normalize();
    (e1, n.cross(e1))
}

/// Planarity row: corner 3 on the plane of corners 0, 1, 2 (laterals fixed), heights along `e`.
pub fn planar_row(lat: [DVec3; 4], e: DVec3, ids: [usize; 4]) -> Option<Vec<(usize, f64)>> {
    let (b1, b2) = basis(e);
    let p: Vec<(f64, f64)> = lat.iter().map(|x| (x.dot(b1), x.dot(b2))).collect();
    let (m00, m10, m01, m11) = (p[1].0 - p[0].0, p[1].1 - p[0].1, p[2].0 - p[0].0, p[2].1 - p[0].1);
    let det = m00 * m11 - m01 * m10;
    if det.abs() < 1e-9 {
        return None;
    }
    let (rx, ry) = (p[3].0 - p[0].0, p[3].1 - p[0].1);
    let al = (rx * m11 - m01 * ry) / det;
    let be = (m00 * ry - rx * m10) / det;
    let mut r: Vec<(usize, f64)> = Vec::new();
    for (k, c) in [(3, 1.0), (0, -1.0 + al + be), (1, -al), (2, -be)] {
        match r.iter_mut().find(|x| x.0 == ids[k]) {
            Some(x) => x.1 += c,
            None => r.push((ids[k], c)),
        }
    }
    Some(r)
}

type Key4 = (usize, usize, usize, usize);
fn jkey(j: &Join) -> Key4 {
    if j.a < j.b { (j.a, j.b, j.ea, j.eb) } else { (j.b, j.a, j.eb, j.ea) }
}

struct CoreOpts {
    frozen: HashSet<usize>,
    nolat: HashSet<usize>,
    skip_terraced: bool,
}

fn axial_dir(d: DVec3) -> bool {
    let mut a = [d.x.abs(), d.y.abs(), d.z.abs()];
    a.sort_by(f64::total_cmp);
    a[1] < 1e-6
}

fn plan_core(
    patches: &[Patch],
    sv: &super::model::Survey,
    editable0: &HashSet<usize>,
    cfg: &SewConfig,
    opts: &CoreOpts,
    rep: &mut SnapReport,
) -> HashMap<usize, [DVec3; 4]> {
    let nc = 4 * patches.len();
    let mut uf = Uf::new(nc);
    let pos: Vec<DVec3> = patches.iter().flat_map(|p| p.corners).collect();
    let mut key: HashMap<(i64, i64, i64), usize> = HashMap::new();
    for (i, p) in pos.iter().enumerate() {
        let k = ((p.x / 0.01).round() as i64, (p.y / 0.01).round() as i64, (p.z / 0.01).round() as i64);
        let mut hit = None;
        'o: for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(&h) = key.get(&(k.0 + dx, k.1 + dy, k.2 + dz))
                        && (pos[h] - *p).abs().max_element() <= 0.01
                    {
                        hit = Some(h);
                        break 'o;
                    }
                }
            }
        }
        match hit {
            Some(h) => uf.union(h, i),
            None => {
                key.insert(k, i);
            }
        }
    }
    let editable: HashSet<usize> = editable0.iter().copied().filter(|i| !opts.frozen.contains(i)).collect();
    let (lat_max, step_max) = (cfg.snap_lat, cfg.snap_step);
    let mut colin: Vec<(usize, usize, usize)> = Vec::new();
    let mut lat_proj: Vec<(usize, usize, usize)> = Vec::new();
    let flat: Vec<Patch> = patches
        .iter()
        .map(|p| {
            let mut f = p.clone();
            f.corners = p.corners.map(|c| c - p.normal * c.dot(p.normal));
            f.carrier = carrier_grid(&f.corners, p.n);
            f
        })
        .collect();
    let fsv = survey(&flat, cfg);
    let real: HashMap<Key4, &Join> = sv.joins.iter().map(|j| (jkey(j), j)).collect();
    let mut snapped = 0;
    for fj in &fsv.joins {
        if matches!(fj.class, JoinClass::Stacked | JoinClass::Rotated) {
            continue;
        }
        let (da, db) = (&patches[fj.a], &patches[fj.b]);
        if da.normal.dot(db.normal).abs() < 0.99999 {
            continue;
        }
        let e = da.normal;
        let rj = real.get(&jkey(fj)).copied();
        if opts.skip_terraced
            && let Some(r) = rj
            && matches!(r.class, JoinClass::Offset | JoinClass::NearMiss)
            && r.step.abs() > lat_max
            && r.lateral.abs() <= lat_max
        {
            continue;
        }
        let already = rj.is_some_and(|r| r.class.linkable());
        let j: &Join = if already { rj.unwrap_or(fj) } else { fj };
        let (a0, a1) = (da.corners[j.ea], da.corners[(j.ea + 1) % 4]);
        let (b0, b1) = (db.corners[j.eb], db.corners[(j.eb + 1) % 4]);
        let (ia0, ia1) = (4 * j.a + j.ea, 4 * j.a + (j.ea + 1) % 4);
        let (ib0, ib1) = (4 * j.b + j.eb, 4 * j.b + (j.eb + 1) % 4);
        let is_snap = !already
            && j.angle.abs() < cfg.rot_deg
            && (j.class.linkable()
                || matches!(j.class, JoinClass::Offset | JoinClass::NearMiss | JoinClass::TUneven | JoinClass::Partial));
        if is_snap {
            rep.candidates += 1;
            let sp = da.spacing().min(db.spacing());
            let step = ((a0 + a1).dot(e) - (b0 + b1).dot(e)) / 2.0;
            let why = if j.gap_max > cfg.snap_gap_cells * sp {
                Some(format!(
                    "displaced edges {:.1} u apart (more than {} cells): separate surfaces or a ledge, not a seam",
                    j.gap_max, cfg.snap_gap_cells
                ))
            } else if j.lateral.abs() > lat_max {
                Some(format!("bases {:.1} u apart sideways (more than {lat_max})", j.lateral.abs()))
            } else if step.abs() > step_max {
                Some(format!("base height step {step:.0} u (more than {step_max})"))
            } else if !editable.contains(&j.a) && !editable.contains(&j.b) {
                Some("neither base brush is a simple prism (or both are held)".to_owned())
            } else {
                None
            };
            if let Some(w) = why {
                if let Some(r) = rj
                    && matches!(r.class, JoinClass::Offset | JoinClass::NearMiss)
                {
                    rep.refused.push((da.solid, db.solid, w));
                }
                continue;
            }
            if rj.is_some_and(|r| matches!(r.class, JoinClass::Offset | JoinClass::NearMiss)) {
                rep.offset_fixed += 1;
            }
        }
        let lat = |p: DVec3| p - e * p.dot(e);
        let (la0, la1, lb0, lb1) = (lat(a0), lat(a1), lat(b0), lat(b1));
        if (la1 - la0).length() < 1e-6 || (lb0 - lb1).length() < 1e-6 {
            continue;
        }
        let tol = if is_snap && !opts.nolat.contains(&j.a) && !opts.nolat.contains(&j.b) { lat_max } else { 0.01 };
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        let mut rel = |p: DVec3, ip: usize, q0: DVec3, q1: DVec3, iq0: usize, iq1: usize| {
            let v = q1 - q0;
            let l2 = v.length_squared();
            let f = (p - q0).dot(v) / l2;
            let off = (p - (q0 + v * f)).length();
            if (p - q0).length() <= tol {
                if is_snap {
                    pairs.push((ip, iq0));
                }
            } else if (p - q1).length() <= tol {
                if is_snap {
                    pairs.push((ip, iq1));
                }
            } else if 1e-4 < f && f < 1.0 - 1e-4 && off <= (if is_snap { tol } else { 0.01 }).max(0.01) {
                if off > 1e-6 {
                    lat_proj.push((ip, iq0, iq1));
                }
                colin.push((ip, iq0, iq1));
            }
        };
        rel(lb0, ib0, la0, la1, ia0, ia1);
        rel(lb1, ib1, la0, la1, ia0, ia1);
        rel(la0, ia0, lb1, lb0, ib1, ib0);
        rel(la1, ia1, lb1, lb0, ib1, ib0);
        for &(a, b) in &pairs {
            uf.union(a, b);
        }
        if is_snap && !pairs.is_empty() {
            snapped += 1;
        }
    }
    rep.snapped_joins = snapped;
    // Nodes.
    let mut roots: Vec<usize> = (0..nc).map(|i| uf.find(i)).collect::<HashSet<_>>().into_iter().collect();
    roots.sort_unstable();
    let nid: HashMap<usize, usize> = roots.iter().enumerate().map(|(k, r)| (*r, k)).collect();
    let node: Vec<usize> = (0..nc).map(|i| nid[&uf.find(i)]).collect();
    let nn = roots.len();
    let enorm: Vec<DVec3> = (0..nc).map(|i| patches[i / 4].normal).collect();
    let mut ne = vec![DVec3::ZERO; nn];
    for i in 0..nc {
        ne[node[i]] = enorm[i];
    }
    let mut bad_node = vec![false; nn];
    let mut fixed = vec![false; nn];
    for i in 0..nc {
        if enorm[i].dot(ne[node[i]]).abs() < 0.99999 {
            bad_node[node[i]] = true;
        }
        if !editable.contains(&(i / 4)) {
            fixed[node[i]] = true;
        }
    }
    let mut latp = vec![DVec3::ZERO; nn];
    let mut cnt = vec![0.0; nn];
    let mut fixh: HashMap<usize, Vec<f64>> = HashMap::new();
    let mut fixlat: HashMap<usize, DVec3> = HashMap::new();
    let mut cur_h: HashMap<usize, Vec<f64>> = HashMap::new();
    let mut memb: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..nc {
        let e = enorm[i];
        let p = pos[i];
        if !editable.contains(&(i / 4)) {
            fixlat.entry(node[i]).or_insert(p - e * p.dot(e));
            fixh.entry(node[i]).or_default().push(p.dot(e));
        }
        latp[node[i]] += p - e * p.dot(e);
        cnt[node[i]] += 1.0;
        cur_h.entry(node[i]).or_default().push(p.dot(e));
        memb.entry(node[i]).or_default().push(i);
    }
    for k in 0..nn {
        latp[k] /= cnt[k];
    }
    if cfg.snap_pick_axial {
        let roundness = |p: DVec3| (p * 8.0 - (p * 8.0).round()).abs().element_sum();
        for (&nd, ms) in &memb {
            if ms.len() < 2 {
                continue;
            }
            let ls: Vec<DVec3> = ms.iter().map(|&i| pos[i] - enorm[i] * pos[i].dot(enorm[i])).collect();
            if ls.iter().all(|l| (*l - ls[0]).length() < 1e-6) {
                continue;
            }
            let slanted = |l: DVec3| -> usize {
                let mut c = 0;
                for &i in ms {
                    let (t, k) = (i / 4, i % 4);
                    for kk in [(k + 1) % 4, (k + 3) % 4] {
                        let q = pos[4 * t + kk];
                        if !axial_dir((q - enorm[i] * q.dot(enorm[i])) - l) {
                            c += 1;
                        }
                    }
                }
                c
            };
            let best = ls
                .iter()
                .copied()
                .min_by(|a, b| (slanted(*a), roundness(*a)).partial_cmp(&(slanted(*b), roundness(*b))).unwrap_or(std::cmp::Ordering::Equal));
            if let Some(b) = best {
                latp[nd] = b;
            }
        }
    }
    for (&nd, &p) in &fixlat {
        latp[nd] = p;
    }
    for _ in 0..3 {
        for &(ip, iq0, iq1) in &lat_proj {
            let nd = node[ip];
            if fixed[nd] {
                continue;
            }
            let (q0, q1) = (latp[node[iq0]], latp[node[iq1]]);
            let v = q1 - q0;
            let l2 = v.length_squared();
            if l2 > 1e-12 {
                latp[nd] = q0 + v * ((latp[nd] - q0).dot(v) / l2);
            }
        }
    }
    let mut moved_nodes: Vec<usize> = Vec::new();
    for i in 0..nc {
        let nd = node[i];
        let e = ne[nd];
        let h = &cur_h[&nd];
        let spread = h.iter().copied().fold(f64::NEG_INFINITY, f64::max) - h.iter().copied().fold(f64::INFINITY, f64::min);
        if ((pos[i] - e * pos[i].dot(e)) - latp[nd]).length() > 1e-6 || spread > 1e-6 {
            moved_nodes.push(nd);
        }
    }
    moved_nodes.sort_unstable();
    moved_nodes.dedup();
    let mut out: HashMap<usize, [DVec3; 4]> = HashMap::new();
    if moved_nodes.is_empty() {
        return out;
    }
    let mut by_node: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..nc {
        by_node.entry(node[i]).or_default().push(i / 4);
    }
    let mut comp_of: HashMap<usize, usize> = HashMap::new();
    let mut comps: Vec<Vec<usize>> = Vec::new();
    for nd0 in moved_nodes {
        let di0 = by_node[&nd0][0];
        if comp_of.contains_key(&di0) {
            continue;
        }
        let mut stack = vec![di0];
        let mut comp: HashSet<usize> = HashSet::new();
        while let Some(x) = stack.pop() {
            if !comp.insert(x) {
                continue;
            }
            for k in 0..4 {
                for &y in &by_node[&node[4 * x + k]] {
                    if !comp.contains(&y) {
                        stack.push(y);
                    }
                }
            }
        }
        let idx = comps.len();
        let mut cv: Vec<usize> = comp.into_iter().collect();
        cv.sort_unstable();
        for &x in &cv {
            comp_of.insert(x, idx);
        }
        comps.push(cv);
    }
    for comp in comps {
        let compset: HashSet<usize> = comp.iter().copied().collect();
        let ed: Vec<usize> = comp.iter().copied().filter(|i| editable.contains(i)).collect();
        let mut nodes: Vec<usize> = comp.iter().flat_map(|&i| (0..4).map(move |k| 4 * i + k)).map(|c| node[c]).collect();
        nodes.sort_unstable();
        nodes.dedup();
        if ed.is_empty() || nodes.iter().any(|&n| bad_node[n]) {
            continue;
        }
        let loc: HashMap<usize, usize> = nodes.iter().enumerate().map(|(k, n)| (*n, k)).collect();
        let es: Vec<DVec3> = ed.iter().map(|&i| patches[i].normal).collect();
        let axial =
            es.iter().all(|e| (e.abs().max_element() - 1.0).abs() < 1e-9 && (*e - es[0]).abs().max_element() < 1e-9);
        let fixed_h: Vec<f64> = nodes
            .iter()
            .filter(|n| fixed[**n])
            .map(|n| fixh.get(n).map_or(0.0, |v| v.iter().sum::<f64>() / v.len() as f64))
            .collect();
        let fixed_spread = fixed_h.iter().copied().fold(f64::NEG_INFINITY, f64::max)
            - fixed_h.iter().copied().fold(f64::INFINITY, f64::min);
        if cfg.snap_flat_first && axial && (fixed_h.is_empty() || fixed_spread < 1e-6) && ed.len() == comp.len() {
            let e = patches[ed[0]].normal;
            let hh = if let Some(h) = fixed_h.first() {
                *h
            } else {
                let mut all: Vec<f64> = nodes.iter().flat_map(|n| cur_h[n].iter().copied()).collect();
                all.sort_by(f64::total_cmp);
                let m = all.len();
                let med = if m % 2 == 1 { all[m / 2] } else { (all[m / 2 - 1] + all[m / 2]) / 2.0 };
                med.round()
            };
            for &i in &ed {
                let nc4: [DVec3; 4] = std::array::from_fn(|k| latp[node[4 * i + k]] + e * hh);
                if nc4.iter().zip(&patches[i].corners).any(|(a, b)| (*a - *b).abs().max_element() > 1e-6) {
                    out.insert(i, nc4);
                }
            }
            continue;
        }
        let mut rows: Vec<(Vec<(usize, f64)>, f64)> = Vec::new();
        for &n in &nodes {
            if fixed[n] {
                let h = &fixh[&n];
                rows.push((vec![(loc[&n], 1.0)], h.iter().sum::<f64>() / h.len() as f64));
            }
        }
        for &i in &ed {
            let ns: [usize; 4] = std::array::from_fn(|k| node[4 * i + k]);
            let lat4 = ns.map(|n| latp[n]);
            if let Some(r) = planar_row(lat4, patches[i].normal, ns.map(|n| loc[&n])) {
                rows.push((r, 0.0));
            }
        }
        for &(ip, iq0, iq1) in &colin {
            if !compset.contains(&(ip / 4)) {
                continue;
            }
            let (a, b, c) = (node[ip], node[iq0], node[iq1]);
            if loc.contains_key(&a) && loc.contains_key(&b) && loc.contains_key(&c) && a != b && b != c && a != c {
                let v = latp[c] - latp[b];
                let f = (latp[a] - latp[b]).dot(v) / v.length_squared().max(1e-12);
                rows.push((vec![(loc[&a], 1.0), (loc[&b], -(1.0 - f)), (loc[&c], -f)], 0.0));
            }
        }
        let t: Vec<f64> = nodes.iter().map(|n| cur_h[n].iter().sum::<f64>() / cur_h[n].len() as f64).collect();
        let Some(h) = min_change(&t, &rows, cfg.snap_resid) else { continue };
        for &i in &ed {
            let e = patches[i].normal;
            let nc4: [DVec3; 4] = std::array::from_fn(|k| {
                let n = node[4 * i + k];
                latp[n] + e * h[loc[&n]]
            });
            if nc4.iter().zip(&patches[i].corners).any(|(a, b)| (*a - *b).abs().max_element() > 1e-6) {
                out.insert(i, nc4);
            }
        }
    }
    out
}

fn slanting(patches: &[Patch], out: &HashMap<usize, [DVec3; 4]>, slant: f64) -> HashSet<usize> {
    let mut sl = HashSet::new();
    for (&i, nc) in out {
        let p = &patches[i];
        let f = p.normal;
        for k in 0..4 {
            let da = p.corners[(k + 1) % 4] - p.corners[k];
            let db = nc[(k + 1) % 4] - nc[k];
            let la = da - f * da.dot(f);
            let lb = db - f * db.dot(f);
            let mut sa = [la.x.abs(), la.y.abs(), la.z.abs()];
            let mut sb = [lb.x.abs(), lb.y.abs(), lb.z.abs()];
            sa.sort_by(f64::total_cmp);
            sb.sort_by(f64::total_cmp);
            if sa[1] < 1e-6 && sb[1] > slant {
                sl.insert(i);
            }
        }
    }
    sl
}

/// Fields: patches joined by linkable joins with parallel base normals.
fn fields(patches: &[Patch], sv: &super::model::Survey) -> (Vec<usize>, HashMap<usize, Vec<usize>>) {
    let mut uf = Uf::new(patches.len());
    for j in &sv.joins {
        if j.class.linkable() && patches[j.a].normal.dot(patches[j.b].normal) > 0.99999 {
            uf.union(j.a, j.b);
        }
    }
    let root: Vec<usize> = (0..patches.len()).map(|i| uf.find(i)).collect();
    let mut f: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, r) in root.iter().enumerate() {
        f.entry(*r).or_default().push(i);
    }
    (root, f)
}

fn field_rebase(
    patches: &[Patch],
    sv: &super::model::Survey,
    editable: &HashSet<usize>,
    hold: &HashSet<Id>,
    cfg: &SewConfig,
    rep: &mut SnapReport,
) -> (HashMap<usize, [DVec3; 4]>, Vec<Vec<usize>>) {
    let (root, f) = fields(patches, sv);
    let mut anchored: HashSet<usize> = HashSet::new();
    for j in &sv.joins {
        if j.class.linkable() && patches[j.a].normal.dot(patches[j.b].normal) <= 0.99999 {
            anchored.insert(root[j.a]);
            anchored.insert(root[j.b]);
        }
    }
    let plane = |r: usize| -> (DVec3, Option<f64>) {
        let fl = &f[&r];
        let e = patches[*fl.iter().min().unwrap_or(&r)].normal;
        let hs: Vec<f64> = fl.iter().flat_map(|&i| patches[i].corners.map(|c| c.dot(e))).collect();
        let (mn, mx) = hs.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, &x| (a.0.min(x), a.1.max(x)));
        let ok = fl.iter().all(|&i| patches[i].normal.dot(e) > 0.99999) && mx - mn < 1e-3;
        (e, ok.then(|| hs.iter().sum::<f64>() / hs.len() as f64))
    };
    let mut pairs: HashMap<(usize, usize), usize> = HashMap::new();
    for j in &sv.joins {
        if !matches!(j.class, JoinClass::Offset | JoinClass::NearMiss)
            || j.step.abs() <= cfg.snap_lat
            || j.lateral.abs() > cfg.snap_lat
        {
            continue;
        }
        if patches[j.a].normal.dot(patches[j.b].normal) < 0.99999 {
            continue;
        }
        if j.gap_max > cfg.snap_gap_cells * patches[j.a].spacing().min(patches[j.b].spacing()) {
            continue;
        }
        let (ra, rb) = (root[j.a], root[j.b]);
        if ra != rb {
            *pairs.entry((ra.min(rb), ra.max(rb))).or_default() += 1;
        }
    }
    let mut pl: Vec<((usize, usize), usize)> = pairs.into_iter().collect();
    pl.sort_by_key(|&(k, n)| (std::cmp::Reverse(n), k));
    let mut out = HashMap::new();
    let mut units = Vec::new();
    let mut newh: HashMap<usize, f64> = HashMap::new();
    for ((ra, rb), _) in pl {
        let mut order = [(ra, rb), (rb, ra)];
        order.sort_by_key(|x| (f[&x.0].len(), x.0));
        for (r, o) in order {
            let fl = &f[&r];
            if newh.contains_key(&r)
                || fl.iter().any(|i| hold.contains(&patches[*i].solid))
                || anchored.contains(&r)
                || fl.iter().any(|i| !editable.contains(i))
            {
                continue;
            }
            let (e, h) = plane(r);
            let (_, h2) = plane(o);
            let (Some(h), Some(h2)) = (h, h2) else { continue };
            let dz = newh.get(&o).copied().unwrap_or(h2) - h;
            for &i in fl {
                out.insert(i, patches[i].corners.map(|c| c + e * dz));
            }
            units.push(fl.clone());
            newh.insert(r, h + dz);
            rep.rebased_fields.push((fl.len(), dz));
            break;
        }
    }
    (out, units)
}

fn linkset(patches: &[Patch], sv: &super::model::Survey) -> HashSet<(Id, usize, Id, usize)> {
    sv.joins
        .iter()
        .filter(|j| j.class.linkable())
        .map(|j| {
            let (a, b) = ((patches[j.a].solid, j.ea), (patches[j.b].solid, j.eb));
            if a < b { (a.0, a.1, b.0, b.1) } else { (b.0, b.1, a.0, a.1) }
        })
        .collect()
}

/// The patches with planned base corners (displaced surface unchanged): for scoring a plan.
pub fn moved_patches(patches: &[Patch], newc: &HashMap<usize, [DVec3; 4]>) -> Vec<Patch> {
    patches
        .iter()
        .enumerate()
        .map(|(i, p)| match newc.get(&i) {
            Some(c) => {
                let mut f = p.clone();
                f.corners = *c;
                let n2 = quad_normal(c);
                f.normal = if n2.dot(p.normal) > 0.0 { n2 } else { -n2 };
                f.carrier = carrier_grid(c, p.n);
                f
            }
            None => p.clone(),
        })
        .collect()
}

fn units_of(patches: &[Patch], out: &HashMap<usize, [DVec3; 4]>) -> Vec<Vec<usize>> {
    let mut idx: Vec<usize> = out.keys().copied().collect();
    idx.sort_unstable();
    let mut uf = Uf::new(idx.len());
    let mut keys: HashMap<(i64, i64, i64), usize> = HashMap::new();
    for (k, &i) in idx.iter().enumerate() {
        for c in patches[i].corners {
            let key = ((c.x * 100.0).round() as i64, (c.y * 100.0).round() as i64, (c.z * 100.0).round() as i64);
            match keys.get(&key) {
                Some(&o) => uf.union(o, k),
                None => {
                    keys.insert(key, k);
                }
            }
        }
    }
    let mut g: HashMap<usize, Vec<usize>> = HashMap::new();
    for k in 0..idx.len() {
        let r = uf.find(k);
        g.entry(r).or_default().push(idx[k]);
    }
    g.into_values().collect()
}

/// The base-corner snap plan: new corners per patch index.
pub fn plan_snap(
    patches: &[Patch],
    sv: &super::model::Survey,
    editable: &HashSet<usize>,
    hold: &HashSet<Id>,
    cfg: &SewConfig,
) -> (HashMap<usize, [DVec3; 4]>, SnapReport) {
    let mut rep = SnapReport::default();
    let (reb, mut units) =
        if cfg.snap_rebase { field_rebase(patches, sv, editable, hold, cfg, &mut rep) } else { (HashMap::new(), Vec::new()) };
    let mut opts = CoreOpts { frozen: reb.keys().copied().collect(), nolat: HashSet::new(), skip_terraced: cfg.snap_rebase };
    let mut out = plan_core(patches, sv, editable, cfg, &opts, &mut rep);
    // An axial brush side must stay axial: vbsp clips slanted planes inexactly and then misses its 0.01 match.
    let mut sl = slanting(patches, &out, cfg.snap_slant);
    let mut rounds = 0;
    while !sl.is_empty() && rounds < 5 {
        opts.nolat.extend(sl.iter().copied());
        let mut r2 = SnapReport::default();
        out = plan_core(patches, sv, editable, cfg, &opts, &mut r2);
        rep.candidates = r2.candidates;
        rep.snapped_joins = r2.snapped_joins;
        rep.offset_fixed = r2.offset_fixed;
        rep.refused = r2.refused;
        let more: HashSet<usize> = slanting(patches, &out, cfg.snap_slant).difference(&opts.nolat).copied().collect();
        sl = more;
        rounds += 1;
    }
    rep.kept_axial = opts.nolat.len();
    out.retain(|i, _| !reb.contains_key(i));
    units.extend(units_of(patches, &out));
    let mut all = out;
    all.extend(reb);
    // Large base moves need the user's go-ahead.
    if !cfg.allow_large_base_moves && cfg.max_base_move > 0.0 {
        let mut keep_units = Vec::new();
        for u in units {
            let mv = u
                .iter()
                .filter_map(|i| all.get(i).map(|c| (i, c)))
                .flat_map(|(i, c)| (0..4).map(move |k| (c[k] - patches[*i].corners[k]).dot(patches[*i].normal).abs()))
                .fold(0.0, f64::max);
            if mv > cfg.max_base_move {
                let mut ids: Vec<Id> = u.iter().map(|i| patches[*i].solid).collect();
                ids.sort_unstable();
                rep.needs_confirmation.push((ids, mv));
                for i in &u {
                    all.remove(i);
                }
            } else {
                keep_units.push(u);
            }
        }
        units = keep_units;
    }
    // Link guard: re-survey with the plan and drop units that would lose a link.
    let l0 = linkset(patches, sv);
    rep.links_before = l0.len();
    rep.links_after = l0.len();
    let sid: HashMap<Id, usize> = patches.iter().enumerate().map(|(i, p)| (p.solid, i)).collect();
    for _ in 0..64 {
        if all.is_empty() {
            break;
        }
        let mp = moved_patches(patches, &all);
        let l1 = linkset(&mp, &survey(&mp, cfg));
        rep.links_after = l1.len();
        let lost: Vec<_> = l0.difference(&l1).collect();
        if lost.is_empty() {
            break;
        }
        let bad: HashSet<usize> = lost.iter().flat_map(|k| [sid[&k.0], sid[&k.2]]).collect();
        let mut drop: Vec<usize> =
            units.iter().filter(|u| u.iter().any(|i| bad.contains(i) && all.contains_key(i))).flatten().copied().collect();
        if drop.is_empty() {
            drop = all.keys().copied().collect();
        }
        rep.lost_links_dropped += lost.len();
        for i in drop {
            all.remove(&i);
        }
    }
    if all.is_empty() {
        rep.links_after = rep.links_before;
    }
    rep.changed = all.len();
    (all, rep)
}
