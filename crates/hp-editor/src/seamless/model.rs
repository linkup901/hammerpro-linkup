//! Displacement patches rebuilt from the brush planes (never from a possibly stale `vertices_plus`), and the
//! survey of every join between two displacement edges, classified with vbsp's own neighbour rules.

use std::collections::{HashMap, HashSet};

use glam::DVec3;
use hp_vmf::Solid;

use super::SewConfig;
use crate::Id;

/// Corners closer than this are one point for vbsp (disp_common.cpp compares base corners per axis at 0.01).
pub const WELD: f64 = 0.01;

/// How two displacement edges meet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum JoinClass {
    /// Same two end corners, same power: vbsp links them.
    Full,
    /// Same two end corners, different power: vbsp links them and chords the fine side.
    MixedPower,
    /// One edge is exactly half of the other (corner to midpoint): vbsp links them.
    THalf,
    /// One edge lies inside the other but not as a half (1:3, 1:4, off the midpoint): no link.
    TUneven,
    /// The edges overlap on one line without sharing end corners (3 against 2 ...): no link.
    Partial,
    /// The base edges miss each other by less than a unit: no link.
    NearMiss,
    /// The base edges are parallel but apart (a gap, an overlap or a height step): no link.
    Offset,
    /// The base edges are not parallel: no link.
    Rotated,
    /// Both patches lie on the same side of the edge (duplicate or back-to-back sheets).
    Stacked,
}

impl JoinClass {
    pub fn linkable(self) -> bool {
        matches!(self, Self::Full | Self::MixedPower | Self::THalf)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::MixedPower => "mixed_power",
            Self::THalf => "t_half",
            Self::TUneven => "t_uneven",
            Self::Partial => "partial",
            Self::NearMiss => "near_miss",
            Self::Offset => "offset",
            Self::Rotated => "rotated",
            Self::Stacked => "stacked",
        }
    }

    /// Joins that are meant to meet but that vbsp will not link (when the displaced edges are close).
    pub fn unlinked_kind(self) -> bool {
        matches!(self, Self::Offset | Self::NearMiss | Self::TUneven | Self::Partial)
    }
}

/// One displacement face in world space. Vertex `[r][c]` is `v[r * n + c]`, `r` running from corner 0 to
/// corner 1 and `c` from corner 0 to corner 3 (Valve's builddisp convention, the same as Hammer).
#[derive(Clone, Debug)]
pub struct Patch {
    pub solid: Id,
    pub side: usize,
    pub power: u32,
    pub n: usize,
    /// Base corners, corner 0 at the start position, clockwise seen from outside.
    pub corners: [DVec3; 4],
    /// Outward base normal.
    pub normal: DVec3,
    pub elevation: f64,
    pub material: String,
    pub uaxis: hp_vmf::TexAxis,
    pub vaxis: hp_vmf::TexAxis,
    pub lightmap_scale: i32,
    pub in_entity: bool,
    pub carrier: Vec<DVec3>,
    pub v: Vec<DVec3>,
    /// Alphas 0..255.
    pub a: Vec<f64>,
    pub tags: Vec<i32>,
}

pub fn edge_rc(n: usize, e: usize, k: usize, m: usize) -> (usize, usize) {
    match e {
        0 => (m, k),
        1 => (n - 1 - k, m),
        2 => (n - 1 - m, n - 1 - k),
        _ => (k, n - 1 - m),
    }
}

impl Patch {
    pub fn spacing(&self) -> f64 {
        (0..4).map(|e| self.edge_len(e)).sum::<f64>() / 4.0 / (self.n - 1) as f64
    }

    pub fn edge_len(&self, e: usize) -> f64 {
        self.corners[(e + 1) % 4].distance(self.corners[e])
    }

    pub fn edge_spacing(&self, e: usize) -> f64 {
        self.edge_len(e) / (self.n - 1) as f64
    }

    /// Grid index of row `k` (0 = the edge itself) and position `m` along edge `e`.
    pub fn eidx(&self, e: usize, k: usize, m: usize) -> usize {
        let (r, c) = edge_rc(self.n, e, k, m);
        r * self.n + c
    }

    pub fn edge_points(&self, e: usize) -> Vec<DVec3> {
        (0..self.n).map(|m| self.v[self.eidx(e, 0, m)]).collect()
    }

    pub fn edge_alpha(&self, e: usize) -> Vec<f64> {
        (0..self.n).map(|m| self.a.get(self.eidx(e, 0, m)).copied().unwrap_or(0.0)).collect()
    }

    pub fn center(&self) -> DVec3 {
        self.corners.iter().copied().sum::<DVec3>() / 4.0
    }

    /// The displaced corner positions in corner order.
    pub fn corner_vertex(&self, k: usize) -> DVec3 {
        let n = self.n;
        match k {
            0 => self.v[0],
            1 => self.v[(n - 1) * n],
            2 => self.v[n * n - 1],
            _ => self.v[n - 1],
        }
    }
}

/// Bilinear base grid of a quad (row `r` from corner 0 to 1, column `c` from corner 0 to 3).
pub fn carrier_grid(c: &[DVec3; 4], n: usize) -> Vec<DVec3> {
    let mut out = Vec::with_capacity(n * n);
    let inv = 1.0 / (n - 1) as f64;
    for r in 0..n {
        let t = r as f64 * inv;
        let a = c[0].lerp(c[1], t);
        let b = c[3].lerp(c[2], t);
        for k in 0..n {
            out.push(a.lerp(b, k as f64 * inv));
        }
    }
    out
}

pub fn quad_normal(c: &[DVec3; 4]) -> DVec3 {
    (c[3] - c[0]).cross(c[1] - c[0]).normalize_or_zero()
}

/// The displacement patch of side `side` of `solid`, built from the brush planes (`face_vertices` from
/// `hp_geom::build_solid`), or None when the face is not a usable quad.
pub fn patch_from(solid: &Solid, side: usize, face_vertices: &[DVec3], in_entity: bool) -> Option<Patch> {
    let s = solid.sides.get(side)?;
    let d = s.disp.as_ref()?;
    if face_vertices.len() != 4 || !(1..=4).contains(&d.power) {
        return None;
    }
    let mesh = hp_geom::build_disp(face_vertices, d)?;
    let mut p = patch_from_mesh(solid.id, side, d.power, &s.material, &mesh, in_entity)?;
    let n = p.n;
    if d.alphas.len() == n * n {
        p.a.clone_from(&d.alphas);
    }
    let tris = 2 * (n - 1) * (n - 1);
    if d.triangle_tags.len() == tris {
        p.tags.clone_from(&d.triangle_tags);
    }
    p.elevation = if d.elevation.is_finite() { d.elevation } else { 0.0 };
    p.uaxis = s.uaxis;
    p.vaxis = s.vaxis;
    p.lightmap_scale = s.lightmap_scale;
    Some(p)
}

/// A patch from an already built displacement mesh (the live checks use the scene's meshes).
pub fn patch_from_mesh(solid: Id, side: usize, power: u32, material: &str, mesh: &hp_geom::DispMesh, in_entity: bool) -> Option<Patch> {
    let n = mesh.row_len;
    if n < 2 || mesh.base_positions.len() != n * n || mesh.positions.len() != n * n {
        return None;
    }
    let bp = &mesh.base_positions;
    let corners = [bp[0], bp[(n - 1) * n], bp[n * n - 1], bp[n - 1]];
    let normal = quad_normal(&corners);
    if normal == DVec3::ZERO {
        return None;
    }
    Some(Patch {
        solid,
        side,
        power,
        n,
        corners,
        normal,
        elevation: 0.0,
        material: material.to_owned(),
        uaxis: hp_vmf::TexAxis::default(),
        vaxis: hp_vmf::TexAxis::default(),
        lightmap_scale: 16,
        in_entity,
        carrier: mesh.base_positions.clone(),
        v: mesh.positions.clone(),
        a: mesh.alphas.iter().map(|x| x * 255.0).collect(),
        tags: vec![0; 2 * (n - 1) * (n - 1)],
    })
}

/// Every displacement patch of the given solids, in order.
pub fn patches_of<'a>(solids: impl Iterator<Item = (&'a Solid, bool)>) -> Vec<Patch> {
    let mut out = Vec::new();
    for (solid, in_entity) in solids {
        if !solid.sides.iter().any(|s| s.disp.is_some()) {
            continue;
        }
        let geom = hp_geom::build_solid(&solid.sides);
        for (i, s) in solid.sides.iter().enumerate() {
            if s.disp.is_none() {
                continue;
            }
            if let Some(f) = geom.face_for_side(i)
                && let Some(p) = patch_from(solid, i, &f.vertices, in_entity)
            {
                out.push(p);
            }
        }
    }
    out
}

/// Triangles of a grid of `n` x `n` vertices as (row, col) triples, Valve's alternating diagonals, in
/// `triangle_tags` order.
pub fn tri_rc(n: usize) -> Vec<[(usize, usize); 3]> {
    let mut out = Vec::with_capacity(2 * (n - 1) * (n - 1));
    for r in 0..n - 1 {
        for c in 0..n - 1 {
            let (a, b, cc, d) = ((r, c), (r + 1, c), (r, c + 1), (r + 1, c + 1));
            if (r + c) % 2 == 1 {
                out.push([a, b, cc]);
                out.push([cc, b, d]);
            } else {
                out.push([a, b, d]);
                out.push([a, d, cc]);
            }
        }
    }
    out
}

/// Triangles with two equal vertices ("empty cells"): vbsp stops on them.
pub fn equal_vertex_tris(v: &[DVec3], n: usize) -> usize {
    tri_rc(n)
        .iter()
        .filter(|t| {
            let p: Vec<[f32; 3]> = t.iter().map(|&(r, c)| v[r * n + c].as_vec3().to_array()).collect();
            p[0] == p[1] || p[1] == p[2] || p[0] == p[2]
        })
        .count()
}

/// Folded triangles (facing against the base normal) and collapsed ones.
pub fn folded_tris(p: &Patch) -> usize {
    let n = p.n;
    tri_rc(n)
        .iter()
        .filter(|t| {
            let [a, b, c] = t.map(|(r, k)| p.v[r * n + k]);
            let cr = (c - a).cross(b - a);
            cr.length() < 1e-6 || cr.dot(p.normal) < -1e-6
        })
        .count()
}

#[derive(Clone, Debug)]
pub struct Join {
    pub jid: usize,
    pub a: usize,
    pub ea: usize,
    pub b: usize,
    pub eb: usize,
    pub class: JoinClass,
    /// Overlap on a's edge, 0..1.
    pub t0: f64,
    pub t1: f64,
    /// The same span on b's edge (s0 pairs with t0).
    pub s0: f64,
    pub s1: f64,
    pub base_gap: f64,
    pub gap_max: f64,
    pub gap_mean: f64,
    pub alpha_max: f64,
    pub same_material: bool,
    /// Already closed (displaced edges within `sewn` everywhere).
    pub sewn: bool,
    /// Signed in-plane base separation (+ gap, - overlap) for offset / rotated joins.
    pub lateral: f64,
    /// Out-of-plane base separation.
    pub step: f64,
    pub angle: f64,
}

impl Join {
    pub fn lo_s(&self) -> f64 {
        self.s0.min(self.s1)
    }

    pub fn hi_s(&self) -> f64 {
        self.s0.max(self.s1)
    }
}

#[derive(Clone, Debug)]
pub struct Hole {
    pub corners: Vec<DVec3>,
    pub edges: Vec<(usize, usize)>,
}

#[derive(Clone, Debug, Default)]
pub struct Survey {
    pub joins: Vec<Join>,
    pub holes: Vec<Hole>,
    pub open_edges: Vec<(usize, usize)>,
    pub crowded: usize,
}

impl Survey {
    pub fn linkable(&self) -> usize {
        self.joins.iter().filter(|j| j.class.linkable()).count()
    }

    /// Joins meant to meet (displaced edges within 2 cells) that vbsp will not link.
    pub fn unlinked(&self, patches: &[Patch]) -> usize {
        self.joins.iter().filter(|j| unlinked_join(j, patches)).count()
    }

    pub fn open_linkable(&self) -> usize {
        self.joins.iter().filter(|j| j.class.linkable() && !j.sewn).count()
    }

    pub fn counts(&self) -> Vec<(String, usize)> {
        let mut m: HashMap<String, usize> = HashMap::new();
        for j in &self.joins {
            let k = if j.class == JoinClass::Stacked {
                "stacked".to_owned()
            } else {
                format!("{}:{}", j.class.name(), if j.sewn { "sewn" } else { "open" })
            };
            *m.entry(k).or_default() += 1;
        }
        for h in &self.holes {
            *m.entry(if h.corners.len() == 3 { "hole_tri" } else { "hole_quad" }.to_owned()).or_default() += 1;
        }
        if self.crowded > 0 {
            m.insert("crowded_edges".to_owned(), self.crowded);
        }
        m.insert("open_edges".to_owned(), self.open_edges.len());
        let mut v: Vec<(String, usize)> = m.into_iter().collect();
        v.sort();
        v
    }
}

pub fn unlinked_join(j: &Join, patches: &[Patch]) -> bool {
    j.class.unlinked_kind() && j.gap_max <= 2.0 * patches[j.a].spacing().min(patches[j.b].spacing())
}

/// Piecewise linear sample of a polyline at parameter t in 0..1.
pub fn sample_poly<T>(p: &[T], t: f64) -> T
where
    T: Copy + std::ops::Mul<f64, Output = T> + std::ops::Add<Output = T>,
{
    let m = p.len() - 1;
    let x = t.clamp(0.0, 1.0) * m as f64;
    let i = (x as usize).min(m - 1);
    let f = x - i as f64;
    p[i] * (1.0 - f) + p[i + 1] * f
}

/// Parameters on a (ta) and b (sb) covering the overlap at the union of both vertex sets.
pub fn join_samples(pa: &Patch, j: &Join, pb: &Patch) -> (Vec<f64>, Vec<f64>) {
    let (na, nb) = ((pa.n - 1) as f64, (pb.n - 1) as f64);
    let mut ta: Vec<f64> =
        (0..pa.n).map(|k| k as f64 / na).filter(|&t| j.t0 - 1e-9 <= t && t <= j.t1 + 1e-9).collect();
    let (lo, hi) = (j.lo_s(), j.hi_s());
    if (j.s1 - j.s0).abs() > 1e-12 {
        for k in 0..pb.n {
            let s = k as f64 / nb;
            if lo - 1e-9 <= s && s <= hi + 1e-9 {
                ta.push(j.t0 + (s - j.s0) / (j.s1 - j.s0) * (j.t1 - j.t0));
            }
        }
    }
    ta.push(j.t0);
    ta.push(j.t1);
    let mut ta: Vec<f64> = ta.into_iter().map(|t| (t * 1e9).round() / 1e9).collect();
    ta.sort_by(f64::total_cmp);
    ta.dedup();
    let span = (j.t1 - j.t0).max(1e-12);
    let sb = ta.iter().map(|t| j.s0 + (t - j.t0) / span * (j.s1 - j.s0)).collect();
    (ta, sb)
}

/// (gap max, gap mean, alpha difference max) of the displaced edges of a join.
pub fn measure_join(patches: &[Patch], j: &Join, va: Option<&[DVec3]>, vb: Option<&[DVec3]>) -> (f64, f64, f64) {
    let (pa, pb) = (&patches[j.a], &patches[j.b]);
    let (ta, sb) = join_samples(pa, j, pb);
    let ea: Vec<DVec3> = match va {
        Some(v) => (0..pa.n).map(|m| v[pa.eidx(j.ea, 0, m)]).collect(),
        None => pa.edge_points(j.ea),
    };
    let eb: Vec<DVec3> = match vb {
        Some(v) => (0..pb.n).map(|m| v[pb.eidx(j.eb, 0, m)]).collect(),
        None => pb.edge_points(j.eb),
    };
    let (aa, ab) = (pa.edge_alpha(j.ea), pb.edge_alpha(j.eb));
    let (mut gmax, mut gsum, mut amax) = (0.0f64, 0.0, 0.0f64);
    for (t, s) in ta.iter().zip(&sb) {
        let g = sample_poly(&ea, *t).distance(sample_poly(&eb, *s));
        gmax = gmax.max(g);
        gsum += g;
        amax = amax.max((sample_poly(&aa, *t) - sample_poly(&ab, *s)).abs());
    }
    (gmax, gsum / ta.len().max(1) as f64, amax)
}

struct EdgeRec {
    patch: usize,
    e: usize,
    p0: DVec3,
    p1: DVec3,
    len: f64,
    u: DVec3,
    spacing: f64,
    lo: DVec3,
    hi: DVec3,
}

/// Classifies every pair of displacement edges that lie on one line and overlap.
pub fn survey(patches: &[Patch], cfg: &SewConfig) -> Survey {
    let mut edges = Vec::with_capacity(patches.len() * 4);
    for (i, p) in patches.iter().enumerate() {
        for e in 0..4 {
            let (p0, p1) = (p.corners[e], p.corners[(e + 1) % 4]);
            let len = p0.distance(p1);
            let mut lo = p0.min(p1);
            let mut hi = p0.max(p1);
            if cfg.terrace_survey {
                for q in p.edge_points(e) {
                    lo = lo.min(q);
                    hi = hi.max(q);
                }
            }
            edges.push(EdgeRec {
                patch: i,
                e,
                p0,
                p1,
                len,
                u: if len > 0.0 { (p1 - p0) / len } else { DVec3::X },
                spacing: p.edge_spacing(e),
                lo,
                hi,
            });
        }
    }
    let mut joins: Vec<Join> = Vec::new();
    // Grid hash of the edge boxes grown by the largest reach.
    let reach_max = cfg.near_max + 1.0;
    let cell = 512.0;
    let key = |x: f64| (x / cell).floor() as i64;
    let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::new();
    for (k, r) in edges.iter().enumerate() {
        let (lo, hi) = (r.lo - DVec3::splat(reach_max), r.hi + DVec3::splat(reach_max));
        for x in key(lo.x)..=key(hi.x) {
            for y in key(lo.y)..=key(hi.y) {
                for z in key(lo.z)..=key(hi.z) {
                    grid.entry((x, y, z)).or_default().push(k);
                }
            }
        }
    }
    let mut cands: Vec<usize> = Vec::new();
    for ai in 0..edges.len() {
        let ra = &edges[ai];
        if ra.len < 1e-6 {
            continue;
        }
        let reach = cfg.near_max.min(cfg.near_frac * ra.spacing) + 1.0;
        cands.clear();
        for x in key(ra.lo.x)..=key(ra.hi.x) {
            for y in key(ra.lo.y)..=key(ra.hi.y) {
                for z in key(ra.lo.z)..=key(ra.hi.z) {
                    if let Some(v) = grid.get(&(x, y, z)) {
                        cands.extend(v.iter().copied().filter(|&b| b > ai));
                    }
                }
            }
        }
        cands.sort_unstable();
        cands.dedup();
        for &bi in &cands {
            let rb = &edges[bi];
            if rb.patch == ra.patch || rb.len < 1e-6 {
                continue;
            }
            if (0..3).any(|k| rb.hi[k] < ra.lo[k] - reach || rb.lo[k] > ra.hi[k] + reach) {
                continue;
            }
            let (u, a0, la) = (ra.u, ra.p0, ra.len);
            let (r0, r1) = (rb.p0 - a0, rb.p1 - a0);
            let (t0, t1) = (r0.dot(u), r1.dot(u));
            let (o0, o1) = (r0 - u * t0, r1 - u * t1);
            let dt = t1 - t0;
            if dt.abs() <= 1e-6 {
                continue;
            }
            let ta = t0.min(t1).clamp(0.0, la);
            let tb = t0.max(t1).clamp(0.0, la);
            if tb - ta <= cfg.min_overlap.min(0.25 * la.min(rb.len)) {
                continue;
            }
            let (f_a, f_b) = ((ta - t0) / dt, (tb - t0) / dt);
            let oa = o0 + (o1 - o0) * f_a;
            let ob = o0 + (o1 - o0) * f_b;
            let bg = oa.length().max(ob.length());
            let tol = cfg.near_max.min(cfg.near_frac * ra.spacing.min(rb.spacing));
            let (pa, pb) = (&patches[ra.patch], &patches[rb.patch]);
            let mut terraced = false;
            if bg > tol {
                if !cfg.terrace_survey || pa.normal.dot(pb.normal).abs() < 0.99999 || bg > cfg.snap_step {
                    continue;
                }
                let nrm = pa.normal;
                if (oa - nrm * oa.dot(nrm)).length().max((ob - nrm * ob.dot(nrm)).length()) > tol {
                    continue;
                }
                terraced = true;
            }
            let ang = rb.u.dot(u).abs().min(1.0).acos().to_degrees();
            if ang > 20.0 {
                continue;
            }
            let (tt0, tt1) = (ta / la, tb / la);
            let mut j = Join {
                jid: joins.len(),
                a: ra.patch,
                ea: ra.e,
                b: rb.patch,
                eb: rb.e,
                class: JoinClass::Offset,
                t0: tt0,
                t1: tt1,
                s0: f_a,
                s1: f_b,
                base_gap: bg,
                gap_max: 0.0,
                gap_mean: 0.0,
                alpha_max: 0.0,
                same_material: true,
                sewn: false,
                lateral: 0.0,
                step: 0.0,
                angle: ang,
            };
            if terraced && measure_join(patches, &j, None, None).0 > cfg.snap_gap_cells * ra.spacing.min(rb.spacing)
            {
                continue;
            }
            let (ca, cb) = (pa.center(), pb.center());
            let ina = ca - (a0 + u * (ca - a0).dot(u));
            let inb = cb - (a0 + u * (cb - a0).dot(u));
            let same_side = ina.dot(inb) > 0.0 && pa.normal.dot(pb.normal).abs() > 0.7;
            let full_a = tt0 < WELD / la && tt1 > 1.0 - WELD / la;
            let full_b = f_a.min(f_b) < WELD / rb.len && f_a.max(f_b) > 1.0 - WELD / rb.len;
            if same_side {
                j.class = JoinClass::Stacked;
            } else if bg <= WELD {
                if full_a && full_b {
                    j.class = if pa.power == pb.power { JoinClass::Full } else { JoinClass::MixedPower };
                } else if full_a || full_b {
                    let (lo, hi) = if full_a { (f_a.min(f_b), f_a.max(f_b)) } else { (tt0, tt1) };
                    let lbig = if full_a { rb.len } else { la };
                    let w = WELD / lbig;
                    let half = (lo.abs() < w && (hi - 0.5).abs() < w) || ((lo - 0.5).abs() < w && (hi - 1.0).abs() < w);
                    j.class = if half { JoinClass::THalf } else { JoinClass::TUneven };
                } else {
                    j.class = JoinClass::Partial;
                }
            } else {
                j.class = if bg <= cfg.snap {
                    JoinClass::NearMiss
                } else if ang > cfg.rot_deg {
                    JoinClass::Rotated
                } else {
                    JoinClass::Offset
                };
                let nrm = pa.normal;
                let inward = ina / (ina.length() + 1e-12);
                let om = (oa + ob) * 0.5;
                j.step = om.dot(nrm);
                j.lateral = -om.dot(inward);
            }
            j.same_material = pa.material.eq_ignore_ascii_case(&pb.material);
            let (g, gm, am) = measure_join(patches, &j, None, None);
            j.gap_max = g;
            j.gap_mean = gm;
            j.alpha_max = am;
            j.sewn = g <= cfg.sewn;
            joins.push(j);
        }
    }
    let mut covered: HashMap<(usize, usize), Vec<(f64, f64)>> = HashMap::new();
    for j in &joins {
        if j.class == JoinClass::Stacked {
            continue;
        }
        covered.entry((j.a, j.ea)).or_default().push((j.t0, j.t1));
        covered.entry((j.b, j.eb)).or_default().push((j.lo_s(), j.hi_s()));
    }
    let mut open_edges = Vec::new();
    for i in 0..patches.len() {
        for e in 0..4 {
            if !covered.contains_key(&(i, e)) {
                open_edges.push((i, e));
            }
        }
    }
    let mut crowded = 0;
    for iv in covered.values_mut() {
        iv.sort_by(|x, y| x.0.total_cmp(&y.0));
        for w in iv.windows(2) {
            if w[1].0 < w[0].1 - 1e-4 {
                crowded += 1;
            }
        }
    }
    let holes = find_holes(patches, &open_edges);
    Survey { joins, holes, open_edges, crowded }
}

fn qkey(p: DVec3, q: f64) -> (i64, i64, i64) {
    ((p.x / q).round() as i64, (p.y / q).round() as i64, (p.z / q).round() as i64)
}

/// 3- and 4-loops of unpartnered edges, each from a different patch: a hole a filler can close.
pub fn find_holes(patches: &[Patch], open_edges: &[(usize, usize)]) -> Vec<Hole> {
    let q = (WELD * 4.0).max(0.25);
    let mut ends: HashMap<(i64, i64, i64), Vec<(usize, usize)>> = HashMap::new();
    for &(i, e) in open_edges {
        ends.entry(qkey(patches[i].corners[(e + 1) % 4], q)).or_default().push((i, e));
    }
    let nexts = |i: usize, e: usize| -> Vec<(usize, usize)> {
        ends.get(&qkey(patches[i].corners[e], q)).map_or(Vec::new(), |v| v.iter().copied().filter(|x| x.0 != i).collect())
    };
    let mut holes = Vec::new();
    let mut seen: HashSet<Vec<(usize, usize)>> = HashSet::new();
    for &start in open_edges {
        let mut stack: Vec<Vec<(usize, usize)>> = vec![vec![start]];
        while let Some(path) = stack.pop() {
            if path.len() > 4 {
                continue;
            }
            let last = path[path.len() - 1];
            for nx in nexts(last.0, last.1) {
                if nx == path[0] && path.len() >= 3 {
                    let mut ids = path.clone();
                    ids.sort_unstable();
                    let distinct: HashSet<usize> = path.iter().map(|p| p.0).collect();
                    if seen.contains(&ids) || distinct.len() != path.len() {
                        continue;
                    }
                    seen.insert(ids);
                    let cs: Vec<DVec3> = path.iter().map(|&(i, e)| patches[i].corners[(e + 1) % 4]).collect();
                    let k = cs.len();
                    if (0..k).any(|a| cs[a].distance(cs[(a + k - 1) % k]) > 2048.0) {
                        continue;
                    }
                    holes.push(Hole { corners: cs, edges: path.clone() });
                } else if !path.contains(&nx) && path.len() < 4 {
                    let mut p2 = path.clone();
                    p2.push(nx);
                    stack.push(p2);
                }
            }
        }
    }
    holes
}

/// Things vbsp treats as fatal or differently from Hammer: (kind, solid ids).
pub fn hazards(patches: &[Patch]) -> Vec<(&'static str, Vec<Id>)> {
    let mut out: Vec<(&'static str, Vec<Id>)> = Vec::new();
    let mut push = |k: &'static str, id: Id| match out.iter_mut().find(|x| x.0 == k) {
        Some(x) => x.1.push(id),
        None => out.push((k, vec![id])),
    };
    for p in patches {
        if p.elevation != 0.0 {
            push("elevation_nonzero", p.solid);
        }
        if p.in_entity {
            push("on_entity", p.solid);
        }
        if p.power < 2 || p.power > 4 {
            push("bad_power", p.solid);
        }
        if equal_vertex_tris(&p.v, p.n) > 0 {
            push("equal_vertices", p.solid);
        }
    }
    out
}
