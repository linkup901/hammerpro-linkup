//! Structure work (re-patch N into M on straight strips, lossless quadrant splits, fillers for holes) and the
//! new displacement brushes it makes.

use std::collections::{HashMap, HashSet};

use glam::DVec3;
use hp_vmf::{DispInfo, Side, TexAxis};

use super::SewConfig;
use super::model::{Hole, Join, JoinClass, Patch, Survey, carrier_grid, quad_normal, sample_poly, survey, tri_rc};
use super::snap::{min_change, orient3, planar_row, vp_order};

/// Most displacements a map may hold.
pub const DISP_LIMIT: usize = 2048;

#[derive(Clone, Debug)]
pub struct NewPatch {
    pub corners: [DVec3; 4],
    pub power: u32,
    pub v: Vec<DVec3>,
    pub a: Vec<f64>,
    pub tags: Vec<i32>,
    pub material: String,
    pub uaxis: TexAxis,
    pub vaxis: TexAxis,
    pub lightmap_scale: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpKind {
    Repatch,
    Filler,
}

#[derive(Clone, Debug)]
pub struct Op {
    pub kind: OpKind,
    pub remove: Vec<usize>,
    pub add: Vec<NewPatch>,
    pub note: String,
    pub joins: Vec<usize>,
    pub left_bad: usize,
}

fn basis(n: DVec3) -> (DVec3, DVec3) {
    let a = if n.x.abs() < 0.9 { DVec3::X } else { DVec3::Y };
    let e1 = n.cross(a).normalize();
    (e1, n.cross(e1))
}

/// (r, c) with lerp(lerp(q0, q1, r), lerp(q3, q2, r), c) == pt, in 2D (Newton).
fn inv_bilinear(q: &[(f64, f64); 4], pt: (f64, f64)) -> (f64, f64) {
    let (mut r, mut c) = (0.5, 0.5);
    for _ in 0..12 {
        let a = (q[0].0 + (q[1].0 - q[0].0) * r, q[0].1 + (q[1].1 - q[0].1) * r);
        let b = (q[3].0 + (q[2].0 - q[3].0) * r, q[3].1 + (q[2].1 - q[3].1) * r);
        let f = (a.0 + (b.0 - a.0) * c - pt.0, a.1 + (b.1 - a.1) * c - pt.1);
        let dr = (
            (q[1].0 - q[0].0) * (1.0 - c) + (q[2].0 - q[3].0) * c,
            (q[1].1 - q[0].1) * (1.0 - c) + (q[2].1 - q[3].1) * c,
        );
        let dc = (b.0 - a.0, b.1 - a.1);
        let mut det = dr.0 * dc.1 - dr.1 * dc.0;
        if det.abs() < 1e-12 {
            det = 1e-12;
        }
        r -= (f.0 * dc.1 - f.1 * dc.0) / det;
        c -= (dr.0 * f.1 - dr.1 * f.0) / det;
    }
    (r, c)
}

/// Surface position, alpha and triangle tag of a patch at grid parameters (r, c) in 0..1, on Valve's triangles.
fn eval_patch(d: &Patch, r: f64, c: f64) -> (DVec3, f64, i32) {
    let m = d.n - 1;
    let x = r.clamp(0.0, 1.0) * m as f64;
    let y = c.clamp(0.0, 1.0) * m as f64;
    let i = (x as usize).min(m - 1);
    let j = (y as usize).min(m - 1);
    let (fx, fy) = (x - i as f64, y - j as f64);
    let odd = (i + j) % 2 == 1;
    let (mut wa, mut wb, mut wc, mut wd, mut k) = (0.0, 0.0, 0.0, 0.0, 0usize);
    if odd {
        if fx + fy <= 1.0 {
            wa = 1.0 - fx - fy;
            wb = fx;
            wc = fy;
        } else {
            wd = fx + fy - 1.0;
            wb = 1.0 - fy;
            wc = 1.0 - fx;
            k = 1;
        }
    } else if fx >= fy {
        wa = 1.0 - fx;
        wb = fx - fy;
        wd = fy;
    } else {
        wa = 1.0 - fy;
        wd = fx;
        wc = fy - fx;
        k = 1;
    }
    let n = d.n;
    let ix = |a: usize, b: usize| a * n + b;
    let ids = [ix(i, j), ix(i + 1, j), ix(i, j + 1), ix(i + 1, j + 1)];
    let w = [wa, wb, wc, wd];
    let pos = ids.iter().zip(&w).map(|(&q, &w)| d.v[q] * w).sum();
    let alp = ids.iter().zip(&w).map(|(&q, &w)| d.a[q] * w).sum();
    let tag = d.tags.get(i * 2 * m + 2 * j + k).copied().unwrap_or(0);
    (pos, alp, tag)
}

/// The old surface under the flat points `pts`, looking along `nrm`: (positions, alphas, tags).
fn resample(olds: &[&Patch], pts: &[DVec3], nrm: DVec3) -> (Vec<DVec3>, Vec<f64>, Vec<i32>) {
    let (e1, e2) = basis(nrm);
    let n = pts.len();
    let mut acc = vec![DVec3::ZERO; n];
    let mut aacc = vec![0.0; n];
    let mut w = vec![0.0; n];
    let mut tag = vec![0i32; n];
    let mut best = vec![f64::INFINITY; n];
    let mut npos = vec![DVec3::ZERO; n];
    let mut nalp = vec![0.0; n];
    let mut ntag = vec![0i32; n];
    for d in olds {
        let q: [(f64, f64); 4] = d.corners.map(|c| (c.dot(e1), c.dot(e2)));
        for (k, p) in pts.iter().enumerate() {
            let f2 = (p.dot(e1), p.dot(e2));
            let (r, c) = inv_bilinear(&q, f2);
            let tol = 1e-6;
            let inside = (-tol..=1.0 + tol).contains(&r) && (-tol..=1.0 + tol).contains(&c);
            let (rc, cc) = (r.clamp(0.0, 1.0), c.clamp(0.0, 1.0));
            let (pos, alp, tg) = eval_patch(d, rc, cc);
            let a = (q[0].0 + (q[1].0 - q[0].0) * rc, q[0].1 + (q[1].1 - q[0].1) * rc);
            let b = (q[3].0 + (q[2].0 - q[3].0) * rc, q[3].1 + (q[2].1 - q[3].1) * rc);
            let dist = ((a.0 + (b.0 - a.0) * cc - f2.0).powi(2) + (a.1 + (b.1 - a.1) * cc - f2.1).powi(2)).sqrt();
            if inside {
                acc[k] += pos;
                aacc[k] += alp;
                w[k] += 1.0;
                if r > 1e-4 && r < 1.0 - 1e-4 && c > 1e-4 && c < 1.0 - 1e-4 {
                    tag[k] = tg;
                }
            }
            if dist < best[k] {
                best[k] = dist;
                npos[k] = pos;
                nalp[k] = alp;
                ntag[k] = tg;
            }
        }
    }
    for k in 0..n {
        if w[k] > 0.0 {
            npos[k] = acc[k] / w[k];
            nalp[k] = aacc[k] / w[k];
            if tag[k] > 0 {
                ntag[k] = tag[k];
            }
        }
    }
    (npos, nalp, ntag)
}

/// Resamples `olds` onto a new base quad.
pub fn new_patch_from(olds: &[&Patch], corners: [DVec3; 4], power: u32, src: &Patch) -> NewPatch {
    let n = (1usize << power) + 1;
    let car = carrier_grid(&corners, n);
    let nrm = quad_normal(&corners);
    let (v, a, _) = resample(olds, &car, nrm);
    let a = a.iter().map(|x| x.round().clamp(0.0, 255.0)).collect();
    let cent: Vec<DVec3> = tri_rc(n).iter().map(|t| t.iter().map(|&(r, c)| car[r * n + c]).sum::<DVec3>() / 3.0).collect();
    let (_, _, tags) = resample(olds, &cent, nrm);
    NewPatch {
        corners,
        power,
        v,
        a,
        tags,
        material: src.material.clone(),
        uaxis: src.uaxis,
        vaxis: src.vaxis,
        lightmap_scale: src.lightmap_scale,
    }
}

/// A flat patch for classification of a planned quad.
pub fn flat_patch(c: [DVec3; 4], power: u32, material: &str) -> Patch {
    let n = (1usize << power) + 1;
    let car = carrier_grid(&c, n);
    Patch {
        solid: 0,
        side: 0,
        power,
        n,
        corners: c,
        normal: quad_normal(&c),
        elevation: 0.0,
        material: material.to_owned(),
        uaxis: TexAxis::default(),
        vaxis: TexAxis::default(),
        lightmap_scale: 16,
        in_entity: false,
        v: car.clone(),
        carrier: car,
        a: vec![0.0; n * n],
        tags: vec![0; 2 * (n - 1) * (n - 1)],
    }
}

pub fn patch_of_new(p: &NewPatch) -> Patch {
    let mut f = flat_patch(p.corners, p.power, &p.material);
    f.v = p.v.clone();
    f.a = p.a.clone();
    f.tags = p.tags.clone();
    f
}

fn pick_power(c: &[DVec3; 4], spacing: f64, cfg: &SewConfig) -> u32 {
    let l = (0..4).map(|i| c[(i + 1) % 4].distance(c[i])).fold(0.0, f64::max);
    let p = ((l / spacing.max(1e-6)).max(1.0).log2() - 0.05).ceil() as i64;
    p.clamp(2, i64::from(cfg.max_power)) as u32
}

fn aspect(c: &[DVec3; 4]) -> f64 {
    let e: Vec<f64> = (0..4).map(|i| c[(i + 1) % 4].distance(c[i])).collect();
    let (x, y) = (e[0] + e[2], e[1] + e[3]);
    x.max(y) / x.min(y).max(1e-9)
}

fn quadrants(d: &Patch) -> Vec<[DVec3; 4]> {
    let c = d.corners;
    let p = |r: f64, cc: f64| (c[0] + (c[1] - c[0]) * r) * (1.0 - cc) + (c[3] + (c[2] - c[3]) * r) * cc;
    let mut out = Vec::new();
    for a in 0..2 {
        for b in 0..2 {
            let (r0, r1, c0, c1) = (a as f64 / 2.0, (a + 1) as f64 / 2.0, b as f64 / 2.0, (b + 1) as f64 / 2.0);
            out.push([p(r0, c0), p(r1, c0), p(r1, c1), p(r0, c1)]);
        }
    }
    out
}

/// members: (patch, edge on the line) sorted along the line. (near points, far points) when they chain into
/// one strip whose far side is straight.
fn strip(patches: &[Patch], members: &[(usize, usize)]) -> Option<(Vec<DVec3>, Vec<DVec3>)> {
    let (mut near, mut far) = (Vec::new(), Vec::new());
    for (k, &(i, e)) in members.iter().enumerate() {
        let c = patches[i].corners;
        let (n0, n1, f1, f0) = (c[e], c[(e + 1) % 4], c[(e + 2) % 4], c[(e + 3) % 4]);
        if k > 0 && (n0.distance(near[near.len() - 1]) > 0.01 || f0.distance(far[far.len() - 1]) > 0.01) {
            return None;
        }
        if k == 0 {
            near.push(n0);
            far.push(f0);
        }
        near.push(n1);
        far.push(f1);
    }
    let u = far[far.len() - 1] - far[0];
    let l = u.length();
    if l < 1e-6 {
        return None;
    }
    let dev = far.iter().map(|f| {
        let o = *f - far[0];
        (o - u / l * o.dot(u / l)).length()
    });
    let dev = dev.fold(0.0, f64::max);
    if dev > 0.01 {
        let e = patches[members[0].0].normal;
        let ul = u - e * u.dot(e);
        let lat_dev = far
            .iter()
            .map(|f| {
                let o = *f - far[0];
                let ol = o - e * o.dot(e);
                (ol - ul * (ol.dot(ul) / ul.length_squared())).length()
            })
            .fold(0.0, f64::max);
        if lat_dev > 0.01 || dev > 0.05 * l {
            return None;
        }
    }
    Some((near, far))
}

fn roll(q: [DVec3; 4], e: usize) -> [DVec3; 4] {
    // numpy roll by e: out[i] = q[(i - e) mod 4]
    std::array::from_fn(|i| q[(i + 4 - e % 4) % 4])
}

fn cut_strip(patches: &[Patch], members: &[(usize, usize)], cuts: &[f64]) -> Option<Vec<[DVec3; 4]>> {
    let (near, far) = strip(patches, members)?;
    let e = members[0].1;
    let nl = near[near.len() - 1] - near[0];
    let fl = far[far.len() - 1] - far[0];
    let np = |u: f64| near[0] + nl * u;
    let fp = |u: f64| far[0] + fl * u;
    Some(cuts.windows(2).map(|w| roll([np(w[0]), np(w[1]), fp(w[1]), fp(w[0])], e)).collect())
}

fn far_rows(sv: &Survey, members: &[(usize, usize)], max_rows: usize) -> Option<Vec<Vec<(usize, usize)>>> {
    let mut part: HashMap<(usize, usize), (usize, usize)> = HashMap::new();
    let mut other: HashSet<(usize, usize)> = HashSet::new();
    for j in &sv.joins {
        if matches!(j.class, JoinClass::Full | JoinClass::MixedPower) {
            part.insert((j.a, j.ea), (j.b, j.eb));
            part.insert((j.b, j.eb), (j.a, j.ea));
        }
        if j.class != JoinClass::Stacked {
            other.insert((j.a, j.ea));
            other.insert((j.b, j.eb));
        }
    }
    let mut rows = vec![members.to_vec()];
    let mut seen: HashSet<usize> = members.iter().map(|x| x.0).collect();
    while rows.len() < max_rows {
        let cur = &rows[rows.len() - 1];
        let mut nxt: Vec<Option<(usize, usize)>> = Vec::new();
        for &(i, e) in cur {
            let fe = (e + 2) % 4;
            match part.get(&(i, fe)) {
                Some(&p) => nxt.push(Some(p)),
                None => {
                    if other.contains(&(i, fe)) {
                        return None;
                    }
                    nxt.push(None);
                }
            }
        }
        if nxt.iter().all(Option::is_none) {
            return Some(rows);
        }
        if nxt.iter().any(|x| x.is_none_or(|p| seen.contains(&p.0))) {
            return None;
        }
        let row: Vec<(usize, usize)> = nxt.into_iter().flatten().collect();
        seen.extend(row.iter().map(|x| x.0));
        rows.push(row);
    }
    None
}

#[allow(clippy::type_complexity)]
fn cut_field(
    patches: &[Patch],
    sv: &Survey,
    members: &[(usize, usize)],
    cuts: &[f64],
) -> Option<(Vec<[DVec3; 4]>, Vec<usize>, usize)> {
    let rows = far_rows(sv, members, 64)?;
    let mut quads = Vec::new();
    let mut rem = Vec::new();
    let mut pts: Option<Vec<DVec3>> = None;
    for row in &rows {
        let mut r = row.clone();
        let st = match strip(patches, &r) {
            Some(s) => s,
            None => {
                r.reverse();
                strip(patches, &r)?
            }
        };
        let (near, far) = st;
        let nl = near[near.len() - 1] - near[0];
        let l2 = nl.length_squared();
        let cc: Vec<f64> = match &pts {
            None => cuts.to_vec(),
            Some(ps) => {
                let mut v: Vec<f64> =
                    ps.iter().map(|p| ((((*p - near[0]).dot(nl) / l2).clamp(0.0, 1.0)) * 1e9).round() / 1e9).collect();
                v.sort_by(f64::total_cmp);
                v.dedup();
                v
            }
        };
        let q = cut_strip(patches, &r, &cc)?;
        let fl = far[far.len() - 1] - far[0];
        pts = Some(cc.iter().map(|u| far[0] + fl * *u).collect());
        quads.extend(q);
        rem.extend(row.iter().map(|x| x.0));
    }
    Some((quads, rem, rows.len()))
}

fn near_patches<'a>(patches: &'a [Patch], quads: &[[DVec3; 4]], rem: &HashSet<usize>) -> Vec<&'a Patch> {
    let cen: Vec<DVec3> = quads.iter().map(|q| q.iter().copied().sum::<DVec3>() / 4.0).collect();
    let rad = quads
        .iter()
        .map(|q| {
            let c = q.iter().copied().sum::<DVec3>() / 4.0;
            q.iter().map(|p| p.distance(c)).fold(0.0, f64::max)
        })
        .fold(0.0, f64::max)
        * 2.0
        + 128.0;
    patches
        .iter()
        .enumerate()
        .filter(|(i, d)| {
            !rem.contains(i) && {
                let dc = d.center();
                let reach = rad + d.corners[0].distance(d.corners[2]);
                cen.iter().any(|c| c.distance(dc) < reach)
            }
        })
        .map(|(_, d)| d)
        .collect()
}

fn split_cascade(patches: &[Patch], bi: usize, cfg: &SewConfig) -> Option<Vec<usize>> {
    let limit = 4;
    let mut s = vec![bi];
    for _ in 0..limit {
        let news: Vec<Patch> =
            s.iter().flat_map(|&i| quadrants(&patches[i]).into_iter().map(move |q| (i, q))).map(|(i, q)| flat_patch(q, patches[i].power - 1, &patches[i].material)).collect();
        let span = s.iter().map(|&i| patches[i].corners[0].distance(patches[i].corners[2])).fold(0.0, f64::max);
        let near: Vec<(usize, &Patch)> = patches
            .iter()
            .enumerate()
            .filter(|(i, d)| {
                !s.contains(i) && {
                    let lim = 2.0 * span.max(d.corners[0].distance(d.corners[2]));
                    news.iter().any(|n| n.center().distance(d.center()) < lim)
                }
            })
            .collect();
        let mut all = news.clone();
        all.extend(near.iter().map(|x| x.1.clone()));
        let ts = survey(&all, cfg);
        let nn = news.len();
        let bad: Vec<&Join> = ts
            .joins
            .iter()
            .filter(|j| (j.a < nn) != (j.b < nn) && !j.class.linkable() && j.class != JoinClass::Stacked)
            .collect();
        if bad.is_empty() {
            return Some(s);
        }
        let mut add: HashSet<usize> = HashSet::new();
        for j in bad {
            let (oi, en, eo) = if j.a < nn { (j.b, all[j.a].edge_len(j.ea), j.eb) } else { (j.a, all[j.b].edge_len(j.eb), j.ea) };
            let (gi, o) = near[oi - nn];
            if o.edge_len(eo) > en * 2.5 && o.power >= 3 {
                add.insert(gi);
            } else {
                return None;
            }
        }
        let mut a: Vec<usize> = add.into_iter().collect();
        a.sort_unstable();
        s.extend(a);
        if s.len() > limit {
            return None;
        }
    }
    None
}

#[derive(Clone)]
struct Cand {
    remove: Vec<usize>,
    quads: Vec<[DVec3; 4]>,
    olds: Vec<usize>,
    power: Option<u32>,
    powers: Option<Vec<u32>>,
    spacing: f64,
    note: String,
    lossless: bool,
}

fn planarize(quads: &[[DVec3; 4]], near: &[&Patch], e: DVec3, tol: f64) -> Option<Vec<[DVec3; 4]>> {
    let lat = |p: DVec3| p - e * p.dot(e);
    let mut pts: Vec<DVec3> = Vec::new();
    let mut idx: Vec<[usize; 4]> = Vec::new();
    for q in quads {
        let mut row = [0usize; 4];
        for (k, p) in q.iter().enumerate() {
            let hit = pts.iter().position(|r| lat(*r).distance(lat(*p)) < 1e-3);
            row[k] = hit.unwrap_or_else(|| {
                pts.push(*p);
                pts.len() - 1
            });
        }
        idx.push(row);
    }
    let h0: Vec<f64> = pts.iter().map(|p| p.dot(e)).collect();
    let mut rows: Vec<(Vec<(usize, f64)>, f64)> = Vec::new();
    for (k, p) in pts.iter().enumerate() {
        'outer: for d in near {
            if d.normal.dot(e).abs() < 0.99999 {
                continue;
            }
            for c in d.corners {
                if lat(c).distance(lat(*p)) < tol {
                    rows.push((vec![(k, 1.0)], c.dot(e)));
                    break 'outer;
                }
            }
            for ee in 0..4 {
                let (a, b) = (d.corners[ee], d.corners[(ee + 1) % 4]);
                let v = lat(b) - lat(a);
                let f = (lat(*p) - lat(a)).dot(v) / v.length_squared().max(1e-12);
                if 1e-4 < f && f < 1.0 - 1e-4 && (lat(a) + v * f).distance(lat(*p)) < tol {
                    rows.push((vec![(k, 1.0)], a.dot(e) + (b.dot(e) - a.dot(e)) * f));
                    break 'outer;
                }
            }
        }
    }
    for row in &idx {
        let l4 = row.map(|k| lat(pts[k]));
        rows.push((planar_row(l4, e, *row)?, 0.0));
    }
    let h = min_change(&h0, &rows, 2e-4)?;
    let newp: Vec<DVec3> = pts.iter().enumerate().map(|(k, p)| lat(*p) + e * h[k]).collect();
    Some(idx.iter().map(|r| r.map(|k| newp[k])).collect())
}

fn is_planar(q: &[DVec3; 4]) -> bool {
    let m = glam::DMat3::from_cols(q[1] - q[0], q[2] - q[0], q[3] - q[0]);
    m.determinant().abs() / q[2].distance_squared(q[0]).max(1e-9) <= 1e-7
}

fn choose(patches: &[Patch], sv: &Survey, cands: Vec<Cand>, cfg: &SewConfig, total: usize) -> Option<(Cand, usize)> {
    let mut best: Option<(Cand, usize)> = None;
    let mut bkey: Option<(usize, i64, u8)> = None;
    for mut cd in cands {
        let rem: HashSet<usize> = cd.remove.iter().copied().collect();
        if cd.quads.iter().any(|q| aspect(q) > 2.01) {
            continue;
        }
        let near = near_patches(patches, &cd.quads, &rem);
        let mat = patches[cd.olds[0]].material.clone();
        let e = patches[cd.olds[0]].normal;
        if cd.quads.iter().any(|q| !is_planar(q)) {
            let Some(pq) = planarize(&cd.quads, &near, e, 0.05) else { continue };
            cd.quads = pq;
            cd.note.push_str(" (corner heights re-solved so every new base is planar)");
        }
        let news: Vec<Patch> = cd
            .quads
            .iter()
            .enumerate()
            .map(|(k, q)| {
                let p = cd.powers.as_ref().map(|v| v[k]).or(cd.power).unwrap_or_else(|| pick_power(q, cd.spacing, cfg));
                flat_patch(*q, p, &mat)
            })
            .collect();
        let nn = news.len();
        let mut all = news;
        all.extend(near.iter().map(|p| (*p).clone()));
        let ts = survey(&all, cfg);
        let bad = ts
            .joins
            .iter()
            .filter(|j| (j.a < nn || j.b < nn) && !j.class.linkable() && j.class != JoinClass::Stacked)
            .count();
        let old_bad = sv
            .joins
            .iter()
            .filter(|j| (rem.contains(&j.a) || rem.contains(&j.b)) && !j.class.linkable() && j.class != JoinClass::Stacked)
            .count();
        if bad >= old_bad || (bad > 0 && !cfg.partial_fix) {
            continue;
        }
        let delta = cd.quads.len() as i64 - rem.len() as i64;
        if total as i64 + delta > DISP_LIMIT as i64 {
            continue;
        }
        let key = (bad, delta, u8::from(!cd.lossless));
        if bkey.is_none_or(|b| key < b) {
            bkey = Some(key);
            best = Some((cd, bad));
        }
    }
    best
}

fn build(patches: &[Patch], cd: &Cand, cfg: &SewConfig) -> Vec<NewPatch> {
    let olds: Vec<&Patch> = cd.olds.iter().map(|&i| &patches[i]).collect();
    cd.quads
        .iter()
        .enumerate()
        .map(|(k, q)| {
            let cen = q.iter().copied().sum::<DVec3>() / 4.0;
            let src = olds
                .iter()
                .copied()
                .min_by(|a, b| a.center().distance(cen).total_cmp(&b.center().distance(cen)))
                .unwrap_or(olds[0]);
            let p = cd.powers.as_ref().map(|v| v[k]).or(cd.power).unwrap_or_else(|| pick_power(q, cd.spacing, cfg));
            new_patch_from(&olds, *q, p, src)
        })
        .collect()
}

fn candidates(
    patches: &[Patch],
    sv: &Survey,
    bi: usize,
    members: &[(usize, usize)],
    cfg: &SewConfig,
    tiled: bool,
) -> Vec<Cand> {
    let big = &patches[bi];
    let mut out = Vec::new();
    let mut members = members.to_vec();
    let olds_m: Vec<usize> = members.iter().map(|x| x.0).collect();
    let sp_m = olds_m.iter().map(|&i| patches[i].spacing()).fold(f64::INFINITY, f64::min);
    if tiled && strip(patches, &members).is_none() {
        let mut r = members.clone();
        r.reverse();
        if strip(patches, &r).is_some() {
            members = r;
        }
    }
    if big.power >= 3 {
        out.push(Cand {
            remove: vec![bi],
            quads: quadrants(big),
            olds: vec![bi],
            power: Some(big.power - 1),
            powers: None,
            spacing: big.spacing(),
            note: format!("quadrant split of solid {} (lossless, power {} -> 4 x power {})", big.solid, big.power, big.power - 1),
            lossless: true,
        });
        if let Some(cas) = split_cascade(patches, bi, cfg)
            && cas.len() > 1
        {
            let quads: Vec<[DVec3; 4]> = cas.iter().flat_map(|&i| quadrants(&patches[i])).collect();
            let powers: Vec<u32> = cas.iter().flat_map(|&i| [patches[i].power - 1; 4]).collect();
            let ids: Vec<String> = cas.iter().map(|&i| patches[i].solid.to_string()).collect();
            out.push(Cand {
                remove: cas.clone(),
                quads,
                olds: cas.clone(),
                power: None,
                powers: Some(powers),
                spacing: cas.iter().map(|&i| patches[i].spacing()).fold(f64::INFINITY, f64::min),
                note: format!("quadrant-split cascade of solids {} (lossless)", ids.join(",")),
                lossless: true,
            });
        }
    }
    let ids: Vec<String> = olds_m.iter().map(|&i| patches[i].solid.to_string()).collect();
    for (cuts, label) in [(vec![0.0, 0.5, 1.0], "two halves"), (vec![0.0, 1.0], "one patch")] {
        let q = if tiled { cut_strip(patches, &members, &cuts) } else { None };
        let Some(q) = q else { continue };
        if q.len() >= members.len() {
            continue;
        }
        let ql = q.len();
        out.push(Cand {
            remove: olds_m.clone(),
            quads: q,
            olds: olds_m.clone(),
            power: None,
            powers: None,
            spacing: cfg.target_spacing.unwrap_or(sp_m),
            note: format!(
                "{} patches (solids {}) re-cut into {ql} ({label}) on the edge of solid {}",
                members.len(),
                ids.join(","),
                big.solid
            ),
            lossless: false,
        });
        if tiled && let Some((qf, remf, nr)) = cut_field(patches, sv, &members, &cuts) && nr > 1 {
            out.push(Cand {
                remove: remf.clone(),
                quads: qf,
                olds: remf,
                power: None,
                powers: None,
                spacing: cfg.target_spacing.unwrap_or(sp_m),
                note: format!(
                    "{}-patch rows (solids {} ...) re-cut into {ql} ({label}) on the edge of solid {}, carried through {nr} rows",
                    members.len(),
                    ids.join(","),
                    big.solid
                ),
                lossless: false,
            });
        }
    }
    out
}

fn plan_rows(
    patches: &[Patch],
    sv: &Survey,
    used: &HashSet<usize>,
    allowed: &dyn Fn(&[usize]) -> bool,
    cfg: &SewConfig,
    total: usize,
) -> Vec<Op> {
    let mut adj: HashMap<(usize, usize), HashSet<(usize, usize)>> = HashMap::new();
    for j in &sv.joins {
        if matches!(j.class, JoinClass::Partial | JoinClass::TUneven) {
            adj.entry((j.a, j.ea)).or_default().insert((j.b, j.eb));
            adj.entry((j.b, j.eb)).or_default().insert((j.a, j.ea));
        }
    }
    let mut keys: Vec<(usize, usize)> = adj.keys().copied().collect();
    keys.sort_unstable();
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    let mut ops = Vec::new();
    let mut used = used.clone();
    for start in keys {
        if seen.contains(&start) {
            continue;
        }
        let mut comp = Vec::new();
        let mut stack = vec![start];
        let mut side: HashMap<(usize, usize), u8> = HashMap::new();
        side.insert(start, 0);
        while let Some(x) = stack.pop() {
            if !seen.insert(x) {
                continue;
            }
            comp.push(x);
            let sx = side[&x];
            let mut ys: Vec<(usize, usize)> = adj[&x].iter().copied().collect();
            ys.sort_unstable();
            for y in ys {
                side.entry(y).or_insert(1 - sx);
                stack.push(y);
            }
        }
        let mut rows: [Vec<(usize, usize)>; 2] =
            [comp.iter().copied().filter(|x| side[x] == 0).collect(), comp.iter().copied().filter(|x| side[x] == 1).collect()];
        if rows[0].len().min(rows[1].len()) < 2 {
            continue;
        }
        let idxs: Vec<usize> = comp.iter().map(|x| x.0).collect();
        if idxs.iter().any(|i| used.contains(i)) || !allowed(&idxs) {
            continue;
        }
        let mut strips = Vec::new();
        for r in &mut rows {
            let (i0, e0) = r[0];
            let u = patches[i0].corners[(e0 + 1) % 4] - patches[i0].corners[e0];
            r.sort_by(|a, b| patches[a.0].corners[a.1].dot(u).total_cmp(&patches[b.0].corners[b.1].dot(u)));
            strips.push(strip(patches, r));
        }
        let (Some(s0), Some(s1)) = (&strips[0], &strips[1]) else { continue };
        let ext = [(s0.0[0], s0.0[s0.0.len() - 1]), (s1.0[0], s1.0[s1.0.len() - 1])];
        if ext[0].0.distance(ext[1].1) > 0.01 || ext[0].1.distance(ext[1].0) > 0.01 {
            continue;
        }
        let mut cands = Vec::new();
        for (x, y) in [(0usize, 1usize), (1, 0)] {
            if rows[x].len() < rows[y].len() {
                continue;
            }
            let (near_x, near_y) = (&[s0, s1][x].0, &[s0, s1][y].0);
            let l = near_x[near_x.len() - 1].distance(near_x[0]);
            let mut cuts: Vec<f64> = near_y.iter().map(|p| ((p.distance(near_x[0]) / l) * 1e9).round() / 1e9).collect();
            cuts.sort_by(f64::total_cmp);
            cuts.dedup();
            let Some(q) = cut_strip(patches, &rows[x], &cuts) else { continue };
            let olds: Vec<usize> = rows[x].iter().map(|v| v.0).collect();
            if q.len() >= olds.len() + usize::from(x == 1 && rows[0].len() == rows[1].len()) {
                continue;
            }
            let ids = |r: &[(usize, usize)]| r.iter().map(|v| patches[v.0].solid.to_string()).collect::<Vec<_>>().join(",");
            cands.push(Cand {
                remove: olds.clone(),
                quads: q.clone(),
                olds: olds.clone(),
                power: None,
                powers: None,
                spacing: cfg.target_spacing.unwrap_or_else(|| olds.iter().map(|&i| patches[i].spacing()).fold(f64::INFINITY, f64::min)),
                note: format!("{} into {}: solids {} re-cut at the endpoints of solids {}", olds.len(), q.len(), ids(&rows[x]), ids(&rows[y])),
                lossless: false,
            });
        }
        if let Some((best, bad)) = choose(patches, sv, cands, cfg, total) {
            let joins = sv
                .joins
                .iter()
                .filter(|j| side.contains_key(&(j.a, j.ea)) && side.contains_key(&(j.b, j.eb)))
                .map(|j| j.jid)
                .collect();
            used.extend(best.remove.iter().copied());
            ops.push(Op { kind: OpKind::Repatch, add: build(patches, &best, cfg), remove: best.remove, note: best.note, joins, left_bad: bad });
        }
    }
    ops
}

/// Re-patch and filler operations for the whole map.
pub fn plan_structure(
    patches: &[Patch],
    sv: &Survey,
    editable: &HashSet<usize>,
    only: Option<&HashSet<crate::Id>>,
    cfg: &SewConfig,
) -> Vec<Op> {
    let mut ops: Vec<Op> = Vec::new();
    let mut used: HashSet<usize> = HashSet::new();
    let allowed = |idxs: &[usize]| -> bool {
        idxs.iter().all(|i| editable.contains(i)) && only.is_none_or(|o| idxs.iter().any(|i| o.contains(&patches[*i].solid)))
    };
    let total = patches.len();
    if cfg.do_repatch {
        for op in plan_rows(patches, sv, &used, &allowed, cfg, total) {
            used.extend(op.remove.iter().copied());
            ops.push(op);
        }
        let mut per_edge: HashMap<(usize, usize), Vec<(usize, usize, usize, f64, f64, JoinClass)>> = HashMap::new();
        for j in &sv.joins {
            if matches!(j.class, JoinClass::TUneven | JoinClass::Partial) {
                per_edge.entry((j.a, j.ea)).or_default().push((j.jid, j.b, j.eb, j.t0, j.t1, j.class));
                per_edge.entry((j.b, j.eb)).or_default().push((j.jid, j.a, j.ea, j.lo_s(), j.hi_s(), j.class));
            }
        }
        let mut pe: Vec<((usize, usize), Vec<(usize, usize, usize, f64, f64, JoinClass)>)> = per_edge.into_iter().collect();
        pe.sort_by_key(|(k, l)| (std::cmp::Reverse(l.len()), *k));
        for ((bi, _be), mut lst) in pe {
            if lst.len() < 2 && !lst.iter().any(|x| x.5 == JoinClass::TUneven && x.4 - x.3 < 0.999) {
                continue;
            }
            lst.sort_by(|a, b| a.3.total_cmp(&b.3));
            let mut members: Vec<(usize, usize)> = lst.iter().map(|x| (x.1, x.2)).collect();
            members.reverse();
            let mut idxs = vec![bi];
            idxs.extend(members.iter().map(|m| m.0));
            if idxs.iter().any(|i| used.contains(i)) || !allowed(&idxs) {
                continue;
            }
            let tiled = !(lst[0].3.abs() > 1e-4
                || (lst[lst.len() - 1].4 - 1.0).abs() > 1e-4
                || lst.windows(2).any(|w| (w[0].4 - w[1].3).abs() > 1e-4));
            let cands = candidates(patches, sv, bi, &members, cfg, tiled);
            if let Some((best, bad)) = choose(patches, sv, cands, cfg, total + ops.iter().map(|o| o.add.len()).sum::<usize>() - used.len()) {
                used.extend(best.remove.iter().copied());
                ops.push(Op {
                    kind: OpKind::Repatch,
                    add: build(patches, &best, cfg),
                    remove: best.remove,
                    note: best.note,
                    joins: lst.iter().map(|x| x.0).collect(),
                    left_bad: bad,
                });
            }
        }
    }
    if cfg.do_filler {
        for h in &sv.holes {
            let idxs: Vec<usize> = h.edges.iter().map(|x| x.0).collect();
            if only.is_some_and(|o| !idxs.iter().any(|i| o.contains(&patches[*i].solid))) {
                continue;
            }
            if let Some(op) = plan_filler(patches, h, cfg) {
                ops.push(op);
            }
        }
    }
    ops
}

fn coons<T>(b0: &[T], b1: &[T], l0: &[T], l1: &[T]) -> Vec<T>
where
    T: Copy + std::ops::Mul<f64, Output = T> + std::ops::Add<Output = T> + std::ops::Sub<Output = T>,
{
    let n = b0.len();
    let mut out = Vec::with_capacity(n * n);
    for r in 0..n {
        let v = r as f64 / (n - 1) as f64;
        for c in 0..n {
            let u = c as f64 / (n - 1) as f64;
            let s = b0[c] * (1.0 - v) + b1[c] * v + l0[r] * (1.0 - u) + l1[r] * u;
            let corr = b0[0] * ((1.0 - u) * (1.0 - v)) + b0[n - 1] * (u * (1.0 - v)) + b1[0] * ((1.0 - u) * v) + b1[n - 1] * (u * v);
            out.push(s - corr);
        }
    }
    out
}

fn edge_curve(p: &Patch, e: usize, p0: DVec3, p1: DVec3, m: usize) -> (Vec<DVec3>, Vec<f64>) {
    let (a, b) = (p.corners[e], p.corners[(e + 1) % 4]);
    let l2 = (b - a).length_squared();
    let t0 = (p0 - a).dot(b - a) / l2;
    let t1 = (p1 - a).dot(b - a) / l2;
    let pts = p.edge_points(e);
    let al = p.edge_alpha(e);
    let ts: Vec<f64> = (0..=m).map(|k| t0 + (t1 - t0) * k as f64 / m as f64).collect();
    (ts.iter().map(|t| sample_poly(&pts, *t)).collect(), ts.iter().map(|t| sample_poly(&al, *t)).collect())
}

/// A filler for a hole: 4 coplanar corners give one Coons patch, 3 sides three quads through the centroid,
/// a twisted 4-sided gap two triangles (six quads).
pub fn plan_filler(patches: &[Patch], h: &Hole, cfg: &SewConfig) -> Option<Op> {
    let nb: Vec<&Patch> = h.edges.iter().map(|x| &patches[x.0]).collect();
    let nrm = (nb.iter().map(|d| d.normal).sum::<DVec3>()).normalize_or_zero();
    let mut c = h.corners.clone();
    let k = c.len();
    if (c[k - 1] - c[0]).cross(c[1] - c[0]).dot(nrm) < 0.0 {
        c.reverse();
    }
    let src = *nb.iter().max_by(|a, b| {
        let ar = |d: &Patch| {
            let q = d.corners;
            (q[1] - q[0]).cross(q[3] - q[0]).length() + (q[1] - q[2]).cross(q[3] - q[2]).length()
        };
        ar(a).total_cmp(&ar(b))
    })?;
    let pw = nb.iter().map(|d| d.power).max()?;
    let walk = cfg.walk_nz;
    let border = |p0: DVec3, p1: DVec3| -> Option<(usize, usize)> {
        h.edges.iter().copied().find(|&(i, e)| {
            let d = &patches[i];
            let (a, b) = (d.corners[e], d.corners[(e + 1) % 4]);
            (a.distance(p0) < 0.02 && b.distance(p1) < 0.02) || (a.distance(p1) < 0.02 && b.distance(p0) < 0.02)
        })
    };
    let curve = |p0: DVec3, p1: DVec3, m: usize| border(p0, p1).map(|(i, e)| edge_curve(&patches[i], e, p0, p1, m));
    let finish = |cq: [DVec3; 4], p: u32, v: Vec<DVec3>, a: Vec<f64>| -> NewPatch {
        let n = (1usize << p) + 1;
        let tags = tri_rc(n)
            .iter()
            .map(|t| {
                let [x, y, z] = t.map(|(r, k)| v[r * n + k]);
                let nn = (z - x).cross(y - x).normalize_or_zero();
                if nn.z.abs() >= walk { 9 } else { 0 }
            })
            .collect();
        NewPatch {
            corners: cq,
            power: p,
            v,
            a: a.iter().map(|x| x.round().clamp(0.0, 255.0)).collect(),
            tags,
            material: src.material.clone(),
            uaxis: src.uaxis,
            vaxis: src.vaxis,
            lightmap_scale: src.lightmap_scale,
        }
    };
    let mut inner: Option<(DVec3, DVec3, Vec<DVec3>, Vec<f64>)> = None;
    let curve_any = |p0: DVec3, p1: DVec3, m: usize, inner: &Option<(DVec3, DVec3, Vec<DVec3>, Vec<f64>)>| {
        if let Some(cu) = curve(p0, p1, m) {
            return Some(cu);
        }
        let (a, b, pp, aa) = inner.as_ref()?;
        let fwd = a.distance(p0) < 0.02 && b.distance(p1) < 0.02;
        let bwd = a.distance(p1) < 0.02 && b.distance(p0) < 0.02;
        if !fwd && !bwd {
            return None;
        }
        let (mut pp, mut aa) = (pp.clone(), aa.clone());
        if bwd {
            pp.reverse();
            aa.reverse();
        }
        let ts: Vec<f64> = (0..=m).map(|k| k as f64 / m as f64).collect();
        Some((ts.iter().map(|t| sample_poly(&pp, *t)).collect(), ts.iter().map(|t| sample_poly(&aa, *t)).collect()))
    };
    let tri_fill = |t3: [DVec3; 3], inner: &Option<(DVec3, DVec3, Vec<DVec3>, Vec<f64>)>| -> Option<Vec<NewPatch>> {
        let p = pw.saturating_sub(1).max(2);
        let m = 1usize << p;
        let mut sides = Vec::new();
        for a in 0..3 {
            sides.push(curve_any(t3[a], t3[(a + 1) % 3], 2 * m, inner)?);
        }
        let cp: Vec<DVec3> = sides.iter().map(|s| s.0[0]).collect();
        let mp: Vec<DVec3> = sides.iter().map(|s| s.0[m]).collect();
        let ca: Vec<f64> = sides.iter().map(|s| s.1[0]).collect();
        let ma: Vec<f64> = sides.iter().map(|s| s.1[m]).collect();
        let g = (mp.iter().copied().sum::<DVec3>() * 4.0 - cp.iter().copied().sum::<DVec3>()) / 9.0;
        let ga = ((4.0 * ma.iter().sum::<f64>() - ca.iter().sum::<f64>()) / 9.0).clamp(0.0, 255.0);
        let gb = (t3[0] + t3[1] + t3[2]) / 3.0;
        let mb: Vec<DVec3> = (0..3).map(|a| (t3[a] + t3[(a + 1) % 3]) / 2.0).collect();
        let mut out = Vec::new();
        for a in 0..3 {
            let pr = (a + 2) % 3;
            let cq = [t3[a], mb[a], gb, mb[pr]];
            let l0: Vec<DVec3> = sides[a].0[..=m].to_vec();
            let l0a: Vec<f64> = sides[a].1[..=m].to_vec();
            let b0: Vec<DVec3> = sides[pr].0[m..].iter().rev().copied().collect();
            let b0a: Vec<f64> = sides[pr].1[m..].iter().rev().copied().collect();
            let t: Vec<f64> = (0..=m).map(|k| k as f64 / m as f64).collect();
            let b1: Vec<DVec3> = t.iter().map(|x| mp[a] + (g - mp[a]) * *x).collect();
            let b1a: Vec<f64> = t.iter().map(|x| ma[a] + (ga - ma[a]) * x).collect();
            let l1: Vec<DVec3> = t.iter().map(|x| mp[pr] + (g - mp[pr]) * *x).collect();
            let l1a: Vec<f64> = t.iter().map(|x| ma[pr] + (ga - ma[pr]) * x).collect();
            out.push(finish(cq, p, coons(&b0, &b1, &l0, &l1), coons(&b0a, &b1a, &l0a, &l1a)));
        }
        Some(out)
    };
    if k == 3 {
        let add = tri_fill([c[0], c[1], c[2]], &inner)?;
        return Some(Op {
            kind: OpKind::Filler,
            remove: vec![],
            add,
            note: "3-sided gap filled with 3 patches".to_owned(),
            joins: vec![],
            left_bad: 0,
        });
    }
    let c4 = [c[0], c[1], c[2], c[3]];
    let fn4 = quad_normal(&c4);
    if (c[2] - c[0]).dot(fn4).abs() <= 0.05 {
        let m = 1usize << pw;
        let mut cs = Vec::new();
        for a in 0..4 {
            cs.push(curve(c[a], c[(a + 1) % 4], m)?);
        }
        let (l0, l0a) = cs[0].clone();
        let (b1, b1a) = cs[1].clone();
        let l1: Vec<DVec3> = cs[2].0.iter().rev().copied().collect();
        let l1a: Vec<f64> = cs[2].1.iter().rev().copied().collect();
        let b0: Vec<DVec3> = cs[3].0.iter().rev().copied().collect();
        let b0a: Vec<f64> = cs[3].1.iter().rev().copied().collect();
        // coons() rows run along `l` (corner 0 -> 1) and columns along `b` (corner 0 -> 3).
        let v = coons(&b0, &b1, &l0, &l1);
        let a = coons(&b0a, &b1a, &l0a, &l1a);
        return Some(Op {
            kind: OpKind::Filler,
            remove: vec![],
            add: vec![finish(c4, pw, v, a)],
            note: "4-sided gap filled with 1 patch".to_owned(),
            joins: vec![],
            left_bad: 0,
        });
    }
    let m2 = 2 * (1usize << pw.saturating_sub(1).max(2));
    let a0 = curve(c[0], c[1], 2)?;
    let a2 = curve(c[2], c[3], 2)?;
    let t: Vec<f64> = (0..=m2).map(|k| k as f64 / m2 as f64).collect();
    inner = Some((
        c[0],
        c[2],
        t.iter().map(|x| a0.0[0] + (a2.0[0] - a0.0[0]) * *x).collect(),
        t.iter().map(|x| a0.1[0] + (a2.1[0] - a0.1[0]) * x).collect(),
    ));
    let mut add = tri_fill([c[0], c[1], c[2]], &inner)?;
    add.extend(tri_fill([c[0], c[2], c[3]], &inner)?);
    Some(Op { kind: OpKind::Filler, remove: vec![], add, note: "twisted 4-sided gap filled with 6 patches".to_owned(), joins: vec![], left_bad: 0 })
}

fn axes_for(nrm: DVec3) -> (TexAxis, TexAxis) {
    let a = nrm.abs();
    let k = if a.x >= a.y && a.x >= a.z { 0 } else if a.y >= a.z { 1 } else { 2 };
    let t = |x: DVec3| TexAxis { axis: x, shift: 0.0, scale: 0.25 };
    match k {
        0 => (t(DVec3::Y), t(DVec3::NEG_Z)),
        1 => (t(DVec3::X), t(DVec3::NEG_Z)),
        _ => (t(DVec3::X), t(DVec3::NEG_Y)),
    }
}

/// The six sides of a new displacement brush: the displaced top on the patch corners (clockwise seen from
/// outside) and a nodraw prism `thick` units deep. Side ids are left 0 (the document gives fresh ones).
pub fn new_patch_sides(p: &NewPatch, thick: f64) -> Vec<Side> {
    let c = p.corners;
    let fn_ = quad_normal(&c);
    let b: Vec<DVec3> = c.iter().map(|x| *x - fn_ * thick).collect();
    let n = (1usize << p.power) + 1;
    let car = carrier_grid(&c, n);
    let mut normals = Vec::with_capacity(n * n);
    let mut dist = Vec::with_capacity(n * n);
    for k in 0..n * n {
        let v = p.v[k] - car[k];
        let l = v.length();
        if l > 1e-9 {
            normals.push(v / l);
            dist.push(l);
        } else {
            normals.push(fn_);
            dist.push(0.0);
        }
    }
    let mut d = DispInfo::new_flat(p.power, c[0], fn_);
    d.normals = normals;
    d.distances = dist;
    d.offsets = vec![DVec3::ZERO; n * n];
    d.offset_normals = vec![fn_; n * n];
    d.alphas = p.a.clone();
    d.triangle_tags = p.tags.clone();
    let mk = |poly: Vec<DVec3>, out: DVec3, mat: &str, axes: (TexAxis, TexAxis)| Side {
        plane: orient3(&poly, out),
        vertices_plus: Some(vp_order(&poly, out)),
        material: mat.to_owned(),
        uaxis: axes.0,
        vaxis: axes.1,
        lightmap_scale: p.lightmap_scale,
        ..Side::default()
    };
    let mut top = mk(c.to_vec(), fn_, &p.material, (p.uaxis, p.vaxis));
    top.disp = Some(Box::new(d));
    let mut sides = vec![top, mk(vec![b[0], b[3], b[2], b[1]], -fn_, "TOOLS/TOOLSNODRAW", axes_for(-fn_))];
    let cen = c.iter().copied().sum::<DVec3>() / 4.0;
    for i in 0..4 {
        let k = (i + 1) % 4;
        let mut o = fn_.cross(c[k] - c[i]).normalize_or_zero();
        if (cen - c[i]).dot(o) > 0.0 {
            o = -o;
        }
        sides.push(mk(vec![b[i], b[k], c[k], c[i]], o, "TOOLS/TOOLSNODRAW", axes_for(o)));
    }
    sides
}
