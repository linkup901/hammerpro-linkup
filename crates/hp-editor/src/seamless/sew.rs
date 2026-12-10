//! Sewing: the weld graph of linkable joins, Hammer's plain sew, the distributed (harmonic) sew, and the
//! scoring that decides which one a join gets.

use std::collections::{HashMap, HashSet};

use glam::DVec3;

use super::SewConfig;
use super::model::{Join, JoinClass, Patch, Survey, join_samples, sample_poly, tri_rc};

/// Global vertex ids `off[p] + r * n + c`; `node[v]` is the weld group, `slaves` the fine edge vertices that
/// ride on a coarser chord.
pub struct Graph {
    pub off: Vec<usize>,
    pub owner: Vec<usize>,
    pub node: Vec<usize>,
    pub slaves: HashMap<usize, (usize, usize, f64, usize)>,
    pub join_verts: HashMap<usize, (Vec<usize>, Vec<usize>)>,
    pub sewn: HashSet<usize>,
    pub members: HashMap<usize, Vec<usize>>,
    pub nv: usize,
}

fn find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

impl Graph {
    pub fn new(patches: &[Patch], sv: &Survey) -> Self {
        let mut off = vec![0usize];
        for p in patches {
            off.push(off[off.len() - 1] + p.n * p.n);
        }
        let nv = off[off.len() - 1];
        let mut owner = Vec::with_capacity(nv);
        for (i, p) in patches.iter().enumerate() {
            owner.extend(std::iter::repeat_n(i, p.n * p.n));
        }
        let mut parent: Vec<usize> = (0..nv).collect();
        let mut slaves = HashMap::new();
        let mut join_verts = HashMap::new();
        let sewn = sv.joins.iter().filter(|j| j.sewn).map(|j| j.jid).collect();
        for j in &sv.joins {
            if !j.class.linkable() {
                continue;
            }
            let (pa, pb) = (&patches[j.a], &patches[j.b]);
            let va: Vec<usize> = (0..pa.n).map(|m| off[j.a] + pa.eidx(j.ea, 0, m)).collect();
            let vb: Vec<usize> = (0..pb.n).map(|m| off[j.b] + pb.eidx(j.eb, 0, m)).collect();
            let (na, nb) = ((pa.n - 1) as f64, (pb.n - 1) as f64);
            let ka: Vec<usize> =
                (0..pa.n).filter(|&k| j.t0 - 1e-6 <= k as f64 / na && k as f64 / na <= j.t1 + 1e-6).collect();
            let (lo, hi) = (j.lo_s(), j.hi_s());
            let kb: Vec<usize> =
                (0..pb.n).filter(|&k| lo - 1e-6 <= k as f64 / nb && k as f64 / nb <= hi + 1e-6).collect();
            join_verts.insert(j.jid, (ka.iter().map(|&k| va[k]).collect(), kb.iter().map(|&k| vb[k]).collect()));
            for &k in &kb {
                let x = (j.t0 + (k as f64 / nb - j.s0) / (j.s1 - j.s0) * (j.t1 - j.t0)) * na;
                let r = x.round();
                if (x - r).abs() < 1e-4 && r >= 0.0 && r <= na {
                    let (a_, b_) = (find(&mut parent, va[r as usize]), find(&mut parent, vb[k]));
                    if a_ != b_ {
                        parent[a_.max(b_)] = a_.min(b_);
                    }
                } else {
                    let i0 = x.floor();
                    if i0 >= 0.0 && (i0 as usize) < pa.n - 1 {
                        slaves.insert(vb[k], (va[i0 as usize], va[i0 as usize + 1], x - i0, j.jid));
                    }
                }
            }
            for &k in &ka {
                let x = (j.s0 + (k as f64 / na - j.t0) / (j.t1 - j.t0) * (j.s1 - j.s0)) * nb;
                let r = x.round();
                if !((x - r).abs() < 1e-4 && r >= 0.0 && r <= nb) {
                    let i0 = x.floor();
                    if i0 >= 0.0 && (i0 as usize) < pb.n - 1 {
                        slaves.insert(va[k], (vb[i0 as usize], vb[i0 as usize + 1], x - i0, j.jid));
                    }
                }
            }
        }
        let node: Vec<usize> = (0..nv).map(|i| find(&mut parent, i)).collect();
        let mut members: HashMap<usize, Vec<usize>> = HashMap::new();
        for (v, &nd) in node.iter().enumerate() {
            members.entry(nd).or_default().push(v);
        }
        members.retain(|_, m| m.len() > 1);
        Self { off, owner, node, slaves, join_verts, sewn, members, nv }
    }

    pub fn positions(&self, patches: &[Patch]) -> Vec<DVec3> {
        patches.iter().flat_map(|p| p.v.iter().copied()).collect()
    }

    pub fn group(&self, v: usize) -> &[usize] {
        self.members.get(&self.node[v]).map_or(std::slice::from_ref(&self.node[v]), Vec::as_slice)
    }
}

/// Dirichlet targets of the active joins: every weld group goes to the weighted mean of its members, then
/// the slaves go onto their masters' chord.
pub fn sew_targets(
    g: &Graph,
    patches: &[Patch],
    p: &[DVec3],
    active: &[&Join],
    weights: &[f64],
    alpha: Option<&[f64]>,
) -> (HashMap<usize, DVec3>, HashMap<usize, f64>) {
    let mut act_nodes: HashSet<usize> = HashSet::new();
    for j in active {
        if let Some((va, vb)) = g.join_verts.get(&j.jid) {
            for &v in va.iter().chain(vb) {
                if !g.slaves.contains_key(&v) {
                    act_nodes.insert(g.node[v]);
                }
            }
        }
    }
    let mut tgt: HashMap<usize, DVec3> = HashMap::new();
    let mut atgt: HashMap<usize, f64> = HashMap::new();
    for nd in act_nodes {
        let Some(ms) = g.members.get(&nd) else { continue };
        let ms: Vec<usize> = ms.iter().copied().filter(|m| !g.slaves.contains_key(m)).collect();
        if ms.len() < 2 {
            continue;
        }
        let mut w: Vec<f64> = ms.iter().map(|&m| weights[g.owner[m]]).collect();
        if w.iter().any(|x| x.is_infinite()) {
            w = w.iter().map(|x| if x.is_infinite() { 1.0 } else { 0.0 }).collect();
        }
        let sum: f64 = w.iter().sum();
        let t = ms.iter().zip(&w).map(|(&m, &wi)| p[m] * (wi / sum)).sum::<DVec3>();
        for &m in &ms {
            tgt.insert(m, t);
        }
        if let Some(al) = alpha {
            let first = &patches[g.owner[ms[0]]].material;
            if ms.iter().all(|&m| patches[g.owner[m]].material.eq_ignore_ascii_case(first)) {
                let a = ms.iter().zip(&w).map(|(&m, &wi)| al[m] * wi / sum).sum::<f64>();
                for &m in &ms {
                    atgt.insert(m, a);
                }
            }
        }
    }
    let active_ids: HashSet<usize> = active.iter().map(|j| j.jid).collect();
    let mut slave_list: Vec<(&usize, &(usize, usize, f64, usize))> = g.slaves.iter().collect();
    slave_list.sort_by_key(|x| *x.0);
    for (&v, &(m0, m1, f, jid)) in slave_list {
        if active_ids.contains(&jid) || (g.sewn.contains(&jid) && (tgt.contains_key(&m0) || tgt.contains_key(&m1))) {
            if weights[g.owner[v]].is_infinite() && !weights[g.owner[m0]].is_infinite() {
                continue;
            }
            let p0 = tgt.get(&m0).copied().unwrap_or(p[m0]);
            let p1 = tgt.get(&m1).copied().unwrap_or(p[m1]);
            tgt.insert(v, p0 * (1.0 - f) + p1 * f);
            if let Some(al) = alpha
                && patches[g.owner[v]].material.eq_ignore_ascii_case(&patches[g.owner[m0]].material)
            {
                let a0 = atgt.get(&m0).copied().unwrap_or(al[m0]);
                let a1 = atgt.get(&m1).copied().unwrap_or(al[m1]);
                atgt.insert(v, a0 * (1.0 - f) + a1 * f);
            }
        }
    }
    (tgt, atgt)
}

/// Hammer's plain sew of the given joins: positions of every vertex after it.
pub fn plain_sew(g: &Graph, patches: &[Patch], joins: &[&Join]) -> Vec<DVec3> {
    let p = g.positions(patches);
    let w = vec![1.0; patches.len()];
    let (tgt, _) = sew_targets(g, patches, &p, joins, &w, None);
    let mut q = p;
    for (v, t) in tgt {
        q[v] = t;
    }
    q
}

/// The smart sew: seams to their targets, the move spread inward over `bands[jid]` rows by a pinned harmonic
/// solve over the weld graph (sewn neighbours stay sewn; single-patch vertices move along the base normal only).
/// Returns (new positions, new alphas, changed patch indices).
pub fn distributed_sew(
    g: &Graph,
    patches: &[Patch],
    joins: &[&Join],
    bands: &HashMap<usize, usize>,
    weights: &[f64],
    sweeps: usize,
) -> (Vec<DVec3>, Vec<f64>, HashSet<usize>) {
    let p = g.positions(patches);
    let a: Vec<f64> = patches.iter().flat_map(|x| x.a.iter().copied()).collect();
    let (tgt, atgt) = sew_targets(g, patches, &p, joins, weights, Some(&a));
    let nv = g.nv;
    let mut dv = vec![DVec3::ZERO; nv];
    for (&v, &t) in &tgt {
        dv[v] = t - p[v];
    }
    // Grid neighbours.
    let neighbours = |v: usize| -> Vec<usize> {
        let i = g.owner[v];
        let n = patches[i].n;
        let l = v - g.off[i];
        let (r, c) = (l / n, l % n);
        let mut out = Vec::with_capacity(4);
        if r > 0 {
            out.push(v - n);
        }
        if r + 1 < n {
            out.push(v + n);
        }
        if c > 0 {
            out.push(v - 1);
        }
        if c + 1 < n {
            out.push(v + 1);
        }
        out
    };
    let mut depth: HashMap<usize, usize> = HashMap::new();
    let mut frontier: Vec<usize> = Vec::new();
    for j in joins {
        let k = bands.get(&j.jid).copied().unwrap_or(0);
        if k == 0 {
            continue;
        }
        if let Some((va, vb)) = g.join_verts.get(&j.jid) {
            for &v in va.iter().chain(vb) {
                if depth.get(&v).is_none_or(|&d| d < k) {
                    depth.insert(v, k);
                    frontier.push(v);
                }
            }
        }
    }
    if !frontier.is_empty() {
        while !frontier.is_empty() {
            let mut next = Vec::new();
            for v in frontier {
                let k = depth[&v];
                for &m in g.group(v) {
                    if depth.get(&m).is_none_or(|&d| d < k) {
                        depth.insert(m, k);
                        next.push(m);
                    }
                }
                if k == 0 {
                    continue;
                }
                for u in neighbours(v) {
                    if depth.get(&u).is_none_or(|&d| d + 1 < k) {
                        depth.insert(u, k - 1);
                        next.push(u);
                    }
                }
            }
            frontier = next;
        }
        let mut free: HashSet<usize> = depth
            .iter()
            .filter(|&(&v, &k)| {
                k > 0 && !tgt.contains_key(&v) && !g.slaves.contains_key(&v) && weights[g.owner[v]].is_finite()
            })
            .map(|(&v, _)| v)
            .collect();
        let snapshot: Vec<usize> = free.iter().copied().collect();
        for v in snapshot {
            let grp = g.group(v);
            if grp.len() > 1 && !grp.iter().all(|m| free.contains(m)) {
                for m in grp {
                    free.remove(m);
                }
            }
        }
        if !free.is_empty() {
            let mut fl: Vec<usize> = free.iter().copied().collect();
            fl.sort_unstable();
            // One unknown per weld node.
            let mut node_ix: HashMap<usize, usize> = HashMap::new();
            for &v in &fl {
                let len = node_ix.len();
                node_ix.entry(g.node[v]).or_insert(len);
            }
            let nn = node_ix.len();
            let mut x = vec![DVec3::ZERO; nn];
            // Edges from free vertices: (unknown, dst vertex).
            let mut edges: Vec<(usize, usize)> = Vec::new();
            let mut cnt = vec![0.0f64; nn];
            for &v in &fl {
                let ui = node_ix[&g.node[v]];
                for u in neighbours(v) {
                    edges.push((ui, u));
                    cnt[ui] += 1.0;
                }
            }
            let slaves: Vec<(usize, usize, usize, f64)> = g
                .slaves
                .iter()
                .filter(|&(&v, &(m0, m1, _, jid))| {
                    (g.sewn.contains(&jid) || tgt.contains_key(&v))
                        && (free.contains(&m0) || free.contains(&m1) || tgt.contains_key(&m0) || tgt.contains_key(&m1))
                        && weights[g.owner[v]].is_finite()
                })
                .map(|(&v, &(m0, m1, f, _))| (v, m0, m1, f))
                .collect();
            let val = |x: &[DVec3], dv: &[DVec3], u: usize| -> DVec3 {
                if free.contains(&u) { x[node_ix[&g.node[u]]] } else { dv[u] }
            };
            for it in 0..sweeps {
                let mut acc = vec![DVec3::ZERO; nn];
                for &(ui, u) in &edges {
                    acc[ui] += val(&x, &dv, u);
                }
                let xn: Vec<DVec3> = acc.iter().zip(&cnt).map(|(a, c)| *a / c.max(1.0)).collect();
                let diff = xn.iter().zip(&x).map(|(a, b)| (*a - *b).abs().max_element()).fold(0.0, f64::max);
                x = xn;
                for &(v, m0, m1, f) in &slaves {
                    let d0 = val(&x, &dv, m0);
                    let d1 = val(&x, &dv, m1);
                    dv[v] = (p[m0] + d0) * (1.0 - f) + (p[m1] + d1) * f - p[v];
                }
                if it % 20 == 19 && diff < 1e-4 {
                    break;
                }
            }
            for &v in &fl {
                dv[v] = x[node_ix[&g.node[v]]];
                if g.group(v).len() <= 1 {
                    let nrm = patches[g.owner[v]].normal;
                    dv[v] = nrm * dv[v].dot(nrm);
                }
            }
            for &(v, m0, m1, f) in &slaves {
                dv[v] = (p[m0] + dv[m0]) * (1.0 - f) + (p[m1] + dv[m1]) * f - p[v];
            }
        }
    }
    let q: Vec<DVec3> = p.iter().zip(&dv).map(|(a, b)| *a + *b).collect();
    let mut a2 = a.clone();
    for (&v, &x) in &atgt {
        a2[v] = x;
    }
    let mut changed = HashSet::new();
    for v in 0..nv {
        if dv[v].abs().max_element() > 1e-6 || (a2[v] - a[v]).abs() > 1e-6 {
            changed.insert(g.owner[v]);
        }
    }
    (q, a2, changed)
}

fn ang(a: DVec3, b: DVec3) -> f64 {
    let c = a.dot(b) / (a.length() * b.length()).max(1e-12);
    c.clamp(-1.0, 1.0).acos().to_degrees()
}

#[derive(Clone, Debug, Default)]
struct SideM {
    cell_n: Vec<DVec3>,
    stretch: f64,
    aspect: f64,
    texstretch: f64,
    inverted: usize,
    degenerate: usize,
    nz: Vec<f64>,
    spike: f64,
}

fn side_metrics(p: &Patch, e: usize, v: &[DVec3]) -> SideM {
    let n = p.n;
    let r = |k: usize, m: usize| v[p.eidx(e, k, m)];
    let c = |k: usize, m: usize| p.carrier[p.eidx(e, k, m)];
    let mut out = SideM::default();
    let mut cn: Vec<DVec3> = (0..n - 1)
        .map(|m| {
            let (a, b, cc, dd) = (r(0, m), r(0, m + 1), r(1, m), r(1, m + 1));
            (b - a).cross(cc - a) + (cc - dd).cross(b - dd)
        })
        .collect();
    if cn.iter().copied().sum::<DVec3>().dot(p.normal) < 0.0 {
        cn.iter_mut().for_each(|x| *x = -*x);
    }
    out.cell_n = cn.into_iter().map(|x| x / x.length().max(1e-12)).collect();
    let rows = 3.min(n);
    let mut st = 0.0f64;
    for k in 0..rows {
        for m in 0..n - 1 {
            st = st.max(r(k, m + 1).distance(r(k, m)) / c(k, m + 1).distance(c(k, m)).max(1e-9));
        }
    }
    for k in 0..rows - 1 {
        for m in 0..n {
            st = st.max(r(k + 1, m).distance(r(k, m)) / c(k + 1, m).distance(c(k, m)).max(1e-9));
        }
    }
    out.stretch = st;
    let (mut asp, mut tex) = (0.0f64, 0.0f64);
    for k in 0..rows - 1 {
        for m in 0..n - 1 {
            for (p0, p1, p2, q0, q1, q2) in [
                (r(k, m), r(k, m + 1), r(k + 1, m), c(k, m), c(k, m + 1), c(k + 1, m)),
                (r(k + 1, m + 1), r(k + 1, m), r(k, m + 1), c(k + 1, m + 1), c(k + 1, m), c(k, m + 1)),
            ] {
                let cr = (p1 - p0).cross(p2 - p0);
                let ar = cr.length();
                let cq = (q1 - q0).cross(q2 - q0);
                let aq = cq.length();
                let s = cq.dot(p.normal).signum();
                let nn = cr / ar.max(1e-12) * s;
                if nn.dot(p.normal) < -1e-6 {
                    out.inverted += 1;
                }
                if ar < 1e-3 * aq {
                    out.degenerate += 1;
                }
                let e3 = [p1.distance(p0), p2.distance(p1), p0.distance(p2)];
                let mx = e3.iter().copied().fold(0.0, f64::max);
                let mn = e3.iter().copied().fold(f64::INFINITY, f64::min);
                asp = asp.max(mx / mn.max(1e-9));
                tex = tex.max(ar / aq.max(1e-9));
                out.nz.push(nn.z);
            }
        }
    }
    out.aspect = asp;
    out.texstretch = tex;
    if n > 2 {
        out.spike = (0..n)
            .map(|m| (r(0, m) - r(1, m) * 2.0 + r(2, m)).length() / c(1, m).distance(c(0, m)).max(1e-9))
            .fold(0.0, f64::max);
    }
    out
}

#[derive(Clone, Debug, Default)]
pub struct JoinMetrics {
    pub crease: f64,
    pub spike: f64,
    pub stretch: f64,
    pub aspect: f64,
    pub texstretch: f64,
    pub inverted: usize,
    pub degenerate: usize,
    pub nz: Vec<f64>,
    pub alpha: f64,
}

pub fn join_metrics(patches: &[Patch], j: &Join, va: &[DVec3], vb: &[DVec3]) -> JoinMetrics {
    let (pa, pb) = (&patches[j.a], &patches[j.b]);
    let ma = side_metrics(pa, j.ea, va);
    let mb = side_metrics(pb, j.eb, vb);
    let (ta, sb) = join_samples(pa, j, pb);
    let mut crease = 0.0f64;
    for k in 0..ta.len().saturating_sub(1) {
        let tm = (ta[k] + ta[k + 1]) / 2.0;
        let sm = (sb[k] + sb[k + 1]) / 2.0;
        let ia = ((tm * (pa.n - 1) as f64) as usize).min(pa.n - 2);
        let ib = ((sm * (pb.n - 1) as f64) as usize).min(pb.n - 2);
        crease = crease.max(ang(ma.cell_n[ia], mb.cell_n[ib]));
    }
    let aa: Vec<f64> = (0..pa.n).map(|m| pa.a[pa.eidx(j.ea, 0, m)]).collect();
    let ab: Vec<f64> = (0..pb.n).map(|m| pb.a[pb.eidx(j.eb, 0, m)]).collect();
    let alpha = ta.iter().zip(&sb).map(|(t, s)| (sample_poly(&aa, *t) - sample_poly(&ab, *s)).abs()).fold(0.0, f64::max);
    let mut nz = ma.nz.clone();
    nz.extend(&mb.nz);
    JoinMetrics {
        crease,
        spike: ma.spike.max(mb.spike),
        stretch: ma.stretch.max(mb.stretch),
        aspect: ma.aspect.max(mb.aspect),
        texstretch: ma.texstretch.max(mb.texstretch),
        inverted: ma.inverted + mb.inverted,
        degenerate: ma.degenerate + mb.degenerate,
        nz,
        alpha,
    }
}

/// (level 0 ok / 1 warn / 2 bad, reasons) of a simulated sew.
pub fn score(before: &JoinMetrics, after: &JoinMetrics, move_ratio: f64, j: &Join, cfg: &SewConfig) -> (u8, Vec<String>) {
    let mut lvl = 0u8;
    let mut why: Vec<String> = Vec::new();
    fn chk_into(lvl: &mut u8, why: &mut Vec<String>, name: &str, val: f64, (w, b): (f64, f64)) {
        if val >= b {
            *lvl = 2;
            why.push(format!("{name} {val:.2} >= {b} (bad)"));
        } else if val >= w {
            *lvl = (*lvl).max(1);
            why.push(format!("{name} {val:.2} >= {w} (warn)"));
        }
    }
    macro_rules! chk {
        ($n:expr, $v:expr, $l:expr) => {
            chk_into(&mut lvl, &mut why, $n, $v, $l)
        };
    }
    chk!("move", move_ratio, cfg.move_limits);
    let gain = after.crease - before.crease;
    if after.crease >= cfg.crease.0 {
        chk!("crease_gain", gain, cfg.crease_gain);
        if gain >= cfg.crease_gain.0 {
            chk!("crease", after.crease, cfg.crease);
        }
    }
    if after.spike > before.spike * 1.1 + 0.02 {
        chk!("spike", after.spike, cfg.spike);
    }
    if after.stretch > before.stretch * 1.02 {
        chk!("stretch", after.stretch, cfg.stretch);
        chk!("stretch_gain", after.stretch / before.stretch.max(1e-9), cfg.stretch_gain);
    }
    if after.aspect > before.aspect * 1.05 {
        chk!("aspect", after.aspect, cfg.aspect);
    }
    if after.texstretch > before.texstretch * 1.05 {
        chk!("texstretch", after.texstretch, cfg.texstretch);
    }
    if after.inverted > before.inverted {
        lvl = 2;
        why.push(format!("{} folded triangles", after.inverted - before.inverted));
    }
    if after.degenerate > before.degenerate {
        lvl = 2;
        why.push(format!("{} collapsed triangles", after.degenerate - before.degenerate));
    }
    let walk = cfg.walk_nz;
    let mut sg = 0.0f64;
    let mut lost = 0;
    for (nb, na) in before.nz.iter().zip(&after.nz) {
        if *nb >= walk {
            sg = sg.max((na.clamp(-1.0, 1.0).acos() - nb.clamp(-1.0, 1.0).acos()).abs().to_degrees());
            if *na < walk {
                lost += 1;
            }
        }
    }
    if sg > 0.0 {
        chk!("slope_gain", sg, cfg.slope_gain);
    }
    if lost > 0 {
        lvl = 2;
        why.push(format!("{lost} walkable triangles become too steep to stand on"));
    }
    if j.same_material {
        chk!("alpha", after.alpha, cfg.alpha);
    } else {
        lvl = lvl.max(1);
        why.push("different materials across the seam".to_owned());
    }
    (lvl, why)
}

/// Plain-sew prediction of one open linkable join: (move ratio, level, reasons).
pub fn predict_join(g: &Graph, patches: &[Patch], plain: &[DVec3], j: &Join, cfg: &SewConfig) -> (f64, u8, Vec<String>) {
    let (pa, pb) = (&patches[j.a], &patches[j.b]);
    let sl = |i: usize, q: &[DVec3]| -> Vec<DVec3> { q[g.off[i]..g.off[i + 1]].to_vec() };
    let (qa, qb) = (sl(j.a, plain), sl(j.b, plain));
    let mut mv = 0.0f64;
    if let Some((va, vb)) = g.join_verts.get(&j.jid) {
        for &v in va.iter().chain(vb) {
            let i = g.owner[v];
            mv = mv.max(plain[v].distance(patches[i].v[v - g.off[i]]));
        }
    }
    let sp = pa.edge_spacing((j.ea + 1) % 4).min(pb.edge_spacing((j.eb + 1) % 4)).max(1e-9);
    let before = join_metrics(patches, j, &pa.v, &pb.v);
    let after = join_metrics(patches, j, &qa, &qb);
    let (lvl, why) = score(&before, &after, mv / sp, j, cfg);
    (mv / sp, lvl, why)
}

/// Largest distance vbsp will move a fine side's in-between edge vertex onto the coarse chord.
pub fn compile_snap(g: &Graph, patches: &[Patch], j: &Join) -> f64 {
    let mut snap = 0.0f64;
    if !j.class.linkable() {
        return 0.0;
    }
    if let Some((va, vb)) = g.join_verts.get(&j.jid) {
        for vs in [va, vb] {
            for k in 1..vs.len().saturating_sub(1) {
                if g.slaves.get(&vs[k]).is_some_and(|s| s.3 == j.jid) {
                    let i = g.owner[vs[k]];
                    let o = g.off[i];
                    let pv = &patches[i].v;
                    snap = snap.max(pv[vs[k] - o].distance((pv[vs[k - 1] - o] + pv[vs[k + 1] - o]) / 2.0));
                }
            }
        }
    }
    snap
}

/// Jaggedness: largest angle between the normals of two triangles that share an edge inside one patch.
pub fn patch_jag(p: &Patch) -> f64 {
    let n = p.n;
    let tris = tri_rc(n);
    let nrm: Vec<DVec3> = tris
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|(r, k)| p.v[r * n + k]);
            (c - a).cross(b - a).normalize_or_zero()
        })
        .collect();
    let mut m = 0.0f64;
    for k in (0..nrm.len()).step_by(2) {
        m = m.max(ang(nrm[k], nrm[k + 1]));
    }
    m
}

pub fn is_linkable(c: JoinClass) -> bool {
    c.linkable()
}
