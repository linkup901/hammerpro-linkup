//! Smart tiling with stock shaders only: matched-edge texture variants for hillsides (t1), the road chain
//! solver with variant sequencing (t5) and seeded road / ground overlays (t6). The variant tables are the
//! user's own (no materials ship with the editor). A custom shader (the reference's t3) is not part of
//! this: [`TilingFix`] is the hook a shader add-on can extend.

use std::collections::{HashMap, HashSet};

use glam::DVec3;
use hp_vmf::{Solid, TexAxis};

use crate::document::Document;
use crate::problems::Problem;
use crate::scene::Owner;
use crate::selection::{FaceRef, ObjRef};
use crate::{EditError, EditResult, Id};

pub const ROAD_SOLVER_LABEL: &str = "Road texture solver";
pub const VARIANT_TILING_LABEL: &str = "Variant tiling";
pub const TILING_OVERLAYS_LABEL: &str = "Tiling overlays";
pub const BLEND_NOISE_LABEL: &str = "Vary texture blend";
/// Most overlays a map may hold (vbsp MAX_MAP_OVERLAYS).
pub const MAX_MAP_OVERLAYS: usize = 512;

/// The fixes offered for visible terrain tiling (`terrain_tiling`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TilingFix {
    /// Matched-edge texture variants (and blend variation) from the user's variant table.
    Variants,
    /// The road chain solver with variant sequencing.
    Roads,
    /// Seeded overlays that break the repeat.
    Overlays,
    /// The quick fix: one random rotation and offset for the group.
    Quick,
    /// CSEET: smooth noise in the texture blend; plain materials are swapped for a blend of the same texture.
    Blend,
}

impl TilingFix {
    pub const ALL: [Self; 5] = [Self::Blend, Self::Variants, Self::Roads, Self::Overlays, Self::Quick];

    pub fn name(self) -> &'static str {
        match self {
            Self::Variants => "variants",
            Self::Roads => "roads",
            Self::Overlays => "overlays",
            Self::Quick => "quick",
            Self::Blend => "blend",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.name().eq_ignore_ascii_case(s.trim()))
    }
}

/// Interchangeable versions of one material whose texture borders (`band` texels) are identical, so a switch
/// on a tile line does not show.
#[derive(Clone, Debug, PartialEq)]
pub struct VariantFamily {
    pub material: String,
    pub variants: Vec<String>,
    pub size: (u32, u32),
    /// Texels at each border that every variant shares.
    pub band: f64,
    /// The variants also share a band across the middle rows (roads: half-tile anchors).
    pub mid: bool,
    /// A WorldVertexTransition material of this texture and a variant: displacements become this blend with
    /// alpha from world noise (works without tile alignment).
    pub blend: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct VariantTable {
    pub families: Vec<VariantFamily>,
}

fn norm_mat(m: &str) -> String {
    m.trim().replace('\\', "/").to_ascii_uppercase()
}

impl VariantTable {
    /// One family per line: `material => variant, variant [; size=WxH] [; band=N] [; mid] [; blend=material]`.
    /// Empty lines and lines starting with `#` or `//` are skipped.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut families = Vec::new();
        for (no, line) in text.lines().enumerate() {
            let l = line.trim();
            if l.is_empty() || l.starts_with('#') || l.starts_with("//") {
                continue;
            }
            let mut parts = l.split(';');
            let head = parts.next().unwrap_or("");
            let Some((m, vs)) = head.split_once("=>") else {
                return Err(format!("line {}: expected \"material => variant, variant\"", no + 1));
            };
            let variants: Vec<String> = vs.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect();
            let mut f = VariantFamily {
                material: m.trim().to_owned(),
                variants,
                size: (512, 512),
                band: 16.0,
                mid: false,
                blend: None,
            };
            if f.material.is_empty() {
                return Err(format!("line {}: no material", no + 1));
            }
            for p in parts {
                let p = p.trim();
                if p.eq_ignore_ascii_case("mid") {
                    f.mid = true;
                } else if let Some(v) = p.strip_prefix("size=") {
                    let (w, h) = v.split_once(['x', 'X']).ok_or_else(|| format!("line {}: size=WxH", no + 1))?;
                    f.size = (
                        w.trim().parse().map_err(|_| format!("line {}: bad size", no + 1))?,
                        h.trim().parse().map_err(|_| format!("line {}: bad size", no + 1))?,
                    );
                } else if let Some(v) = p.strip_prefix("band=") {
                    f.band = v.trim().parse().map_err(|_| format!("line {}: bad band", no + 1))?;
                } else if let Some(v) = p.strip_prefix("blend=") {
                    f.blend = Some(v.trim().to_owned()).filter(|s| !s.is_empty());
                } else if !p.is_empty() {
                    return Err(format!("line {}: unknown option \"{p}\"", no + 1));
                }
            }
            if f.variants.is_empty() && f.blend.is_none() {
                return Err(format!("line {}: no variant and no blend", no + 1));
            }
            families.push(f);
        }
        Ok(Self { families })
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for f in &self.families {
            out.push_str(&format!("{} => {}", f.material, f.variants.join(", ")));
            if f.size != (512, 512) {
                out.push_str(&format!("; size={}x{}", f.size.0, f.size.1));
            }
            if (f.band - 16.0).abs() > 1e-9 {
                out.push_str(&format!("; band={}", f.band));
            }
            if f.mid {
                out.push_str("; mid");
            }
            if let Some(b) = &f.blend {
                out.push_str(&format!("; blend={b}"));
            }
            out.push('\n');
        }
        out
    }

    pub fn get(&self, material: &str) -> Option<&VariantFamily> {
        let k = norm_mat(material);
        self.families.iter().find(|f| norm_mat(&f.material) == k)
    }

    /// The family a material belongs to, as its base material or one of its variants.
    pub fn family_of(&self, material: &str) -> Option<&VariantFamily> {
        let k = norm_mat(material);
        self.families.iter().find(|f| norm_mat(&f.material) == k || f.variants.iter().any(|v| norm_mat(v) == k))
    }
}

// ------------------------------------------------------------------------------------------------ noise
fn hash3(ix: i64, iy: i64, iz: i64, seed: u64) -> f64 {
    let mut h = (ix as u64).wrapping_mul(73_856_093)
        ^ (iy as u64).wrapping_mul(19_349_663)
        ^ (iz as u64).wrapping_mul(83_492_791)
        ^ (seed.wrapping_mul(2_654_435_761) % (1 << 32));
    h &= 0xFFFF_FFFF;
    h ^= h >> 13;
    h = h.wrapping_mul(0x5BD1_E995) & 0xFFFF_FFFF;
    h ^= h >> 15;
    h = h.wrapping_mul(0x27D4_EB2F) & 0xFFFF_FFFF;
    h ^= h >> 16;
    (h & 0xFF_FFFF) as f64 / f64::from(0xFF_FFFF)
}

fn vnoise3(p: DVec3, seed: u64) -> f64 {
    let i = p.floor();
    let f = p - i;
    let u = f * f * (DVec3::splat(3.0) - f * 2.0);
    let (x, y, z) = (i.x as i64, i.y as i64, i.z as i64);
    let c = |dx: i64, dy: i64, dz: i64| hash3(x + dx, y + dy, z + dz, seed);
    let x00 = c(0, 0, 0) * (1.0 - u.x) + c(1, 0, 0) * u.x;
    let x10 = c(0, 1, 0) * (1.0 - u.x) + c(1, 1, 0) * u.x;
    let x01 = c(0, 0, 1) * (1.0 - u.x) + c(1, 0, 1) * u.x;
    let x11 = c(0, 1, 1) * (1.0 - u.x) + c(1, 1, 1) * u.x;
    let y0 = x00 * (1.0 - u.y) + x10 * u.y;
    let y1 = x01 * (1.0 - u.y) + x11 * u.y;
    y0 * (1.0 - u.z) + y1 * u.z
}

/// Low-frequency fbm in world space (0..1) with a little domain warp.
pub fn world_noise(pos: DVec3, wavelength: f64, seed: u64) -> f64 {
    let p = pos / wavelength;
    let warp = DVec3::new(
        vnoise3(p * 0.9 + DVec3::splat(11.3), seed + 5),
        vnoise3(p * 0.9 + DVec3::splat(47.1), seed + 6),
        vnoise3(p * 0.9 + DVec3::splat(83.7), seed + 7),
    ) - DVec3::splat(0.5);
    let q = p + warp * 0.9;
    let v = vnoise3(q, seed) + 0.5 * vnoise3(q * 2.03 + DVec3::splat(5.1), seed + 1) + 0.25 * vnoise3(q * 4.01 + DVec3::splat(9.7), seed + 2);
    v / 1.75
}

/// Vertex alpha 0..255 from world noise, kept between `lo` and `hi` so the blend mixes both versions at about
/// tile size (that removes the repeat); the noise only shifts the proportion from place to place.
pub fn noise_alpha(pos: DVec3, wavelength: f64, seed: u64, lo: f64, hi: f64) -> f64 {
    let sharp = 0.16;
    let v = world_noise(pos, wavelength, seed);
    let t = ((v - (0.5 - sharp)) / (2.0 * sharp)).clamp(0.0, 1.0);
    (255.0 * (lo + (hi - lo) * t * t * (3.0 - 2.0 * t))).round()
}

fn uv_tiles(u: &TexAxis, v: &TexAxis, p: DVec3, size: (u32, u32)) -> (f64, f64) {
    let su = if u.scale.abs() > 1e-9 { u.scale } else { 0.25 };
    let sv = if v.scale.abs() > 1e-9 { v.scale } else { 0.25 };
    ((p.dot(u.axis) / su + u.shift) / f64::from(size.0), (p.dot(v.axis) / sv + v.shift) / f64::from(size.1))
}

/// For each polygon edge: does it run along a texture tile line (within the shared border band)?
pub fn edges_on_tile_lines(u: &TexAxis, v: &TexAxis, poly: &[DVec3], size: (u32, u32), band: f64) -> Vec<bool> {
    let uv: Vec<(f64, f64)> = poly.iter().map(|p| uv_tiles(u, v, *p, size)).collect();
    let eps = ((band - 2.0).max(1.0) / f64::from(size.0), (band - 2.0).max(1.0) / f64::from(size.1));
    (0..poly.len())
        .map(|a| {
            let b = (a + 1) % poly.len();
            let on = |x: f64, y: f64, e: f64| (x - x.round()).abs() <= e && (y - y.round()).abs() <= e && x.round() == y.round();
            on(uv[a].0, uv[b].0, eps.0) || on(uv[a].1, uv[b].1, eps.1)
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct VariantReport {
    pub disp_blended: usize,
    pub disp_variant: usize,
    pub disp_kept_unaligned: usize,
    pub faces_variant: usize,
    pub faces_kept_unaligned: usize,
    pub kept_original: usize,
    pub materials_used: Vec<(String, usize)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TilingConfig {
    pub variants: VariantTable,
    pub road: RoadConfig,
    pub overlays: OverlayProfile,
    pub seed: u64,
    /// Wavelength (units) of the blend noise.
    pub wavelength: f64,
    pub alpha_range: (f64, f64),
    pub visgroup: Option<String>,
    /// CSEET: which ground materials blend, and the swap of the plain ones (the blend fix).
    pub blend: BlendContent,
}

impl Default for TilingConfig {
    fn default() -> Self {
        Self {
            variants: VariantTable::default(),
            road: RoadConfig::default(),
            overlays: OverlayProfile::default(),
            seed: 1,
            wavelength: 512.0,
            alpha_range: (0.35, 0.65),
            visgroup: Some(super::SEAMLESS_VISGROUP.to_owned()),
            blend: BlendContent::default(),
        }
    }
}

fn face_poly(solid: &Solid, side: usize) -> Option<Vec<DVec3>> {
    let g = hp_geom::build_solid(&solid.sides);
    g.face_for_side(side).map(|f| f.vertices.clone())
}

/// Plans hillside / face variants (t1). `only`: limit to these faces. Returns the solid updates and a report.
fn plan_variants(doc: &Document, cfg: &TilingConfig, only: Option<&HashSet<FaceRef>>) -> (Vec<(Id, Solid)>, VariantReport) {
    let mut rep = VariantReport::default();
    let mut updates: HashMap<Id, Solid> = HashMap::new();
    let mut used: HashMap<String, usize> = HashMap::new();
    // Corner keys -> picks, to avoid giving a neighbour the same version.
    let mut picks: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::new();
    let mut ids: Vec<Id> = doc.scene.solids.keys().copied().collect();
    ids.sort_unstable();
    for id in ids {
        let Some(n) = doc.scene.solids.get(&id) else { continue };
        if n.owner != Owner::World {
            continue;
        }
        for (i, s) in n.solid.sides.iter().enumerate() {
            if only.is_some_and(|o| !o.contains(&FaceRef::new(id, i))) {
                continue;
            }
            let Some(fam) = cfg.variants.get(&s.material) else { continue };
            let Some(poly) = n.geom.face_for_side(i).map(|f| f.vertices.clone()).or_else(|| face_poly(&n.solid, i)) else {
                continue;
            };
            let aligned = edges_on_tile_lines(&s.uaxis, &s.vaxis, &poly, fam.size, fam.band).iter().all(|x| *x);
            let center = poly.iter().copied().sum::<DVec3>() / poly.len() as f64;
            let keys: Vec<(i64, i64, i64)> =
                poly.iter().map(|p| (p.x.round() as i64, p.y.round() as i64, p.z.round() as i64)).collect();
            if s.disp.is_some() && fam.blend.is_some() {
                let Some(mesh) = n.disp.get(i).and_then(|m| m.clone()) else { continue };
                let blend = fam.blend.clone().unwrap_or_default();
                let sol = updates.entry(id).or_insert_with(|| n.solid.clone());
                let side = &mut sol.sides[i];
                side.material = blend.clone();
                if let Some(d) = side.disp.as_mut() {
                    d.alphas = mesh
                        .positions
                        .iter()
                        .map(|p| noise_alpha(*p, cfg.wavelength, cfg.seed, cfg.alpha_range.0, cfg.alpha_range.1))
                        .collect();
                }
                *used.entry(blend).or_default() += 1;
                rep.disp_blended += 1;
                continue;
            }
            if fam.variants.is_empty() {
                continue;
            }
            if !aligned {
                if s.disp.is_some() {
                    rep.disp_kept_unaligned += 1;
                } else {
                    rep.faces_kept_unaligned += 1;
                }
                continue;
            }
            let nvar = fam.variants.len();
            let grid = if s.disp.is_some() { 64.0 } else { 8.0 };
            let mut order: Vec<(f64, usize)> = (0..=nvar)
                .map(|k| {
                    let h = hash3(
                        (center.x / grid).round() as i64,
                        (center.y / grid).round() as i64,
                        (center.z / grid).round() as i64 + 977 * k as i64,
                        cfg.seed + 3,
                    );
                    (h, k)
                })
                .collect();
            order.sort_by(|a, b| a.0.total_cmp(&b.0));
            let near: HashSet<usize> = keys.iter().flat_map(|k| picks.get(k).cloned().unwrap_or_default()).collect();
            let pick = order.iter().map(|x| x.1).find(|k| !near.contains(k)).unwrap_or(order[0].1);
            for k in &keys {
                picks.entry(*k).or_default().push(pick);
            }
            if pick == 0 {
                rep.kept_original += 1;
                continue;
            }
            let mat = fam.variants[pick - 1].clone();
            let sol = updates.entry(id).or_insert_with(|| n.solid.clone());
            sol.sides[i].material = mat.clone();
            *used.entry(mat).or_default() += 1;
            if s.disp.is_some() {
                rep.disp_variant += 1;
            } else {
                rep.faces_variant += 1;
            }
        }
    }
    let mut mu: Vec<(String, usize)> = used.into_iter().collect();
    mu.sort();
    rep.materials_used = mu;
    let mut ups: Vec<(Id, Solid)> = updates.into_iter().collect();
    ups.sort_by_key(|x| x.0);
    (ups, rep)
}

// ------------------------------------------------------------------------------------------------ roads
#[derive(Clone, Debug, PartialEq)]
pub struct RoadConfig {
    /// A face is a road when its material contains one of these (case ignored).
    pub keywords: Vec<String>,
    /// Materials starting with one of these are never roads.
    pub exclude: Vec<String>,
    pub min_up: f64,
    /// Most the V scale of a run may stretch to land a variant change on a tile line.
    pub max_stretch: f64,
    /// Chains are cut where the road turns more than this at one join.
    pub max_turn_deg: f64,
    /// Texture size when the variant table does not give one.
    pub default_size: (u32, u32),
    pub sequence: bool,
    pub seed: u64,
}

impl Default for RoadConfig {
    fn default() -> Self {
        Self {
            keywords: vec!["ASPHALT".to_owned(), "TARMAC".to_owned(), "ROAD".to_owned()],
            exclude: vec!["TOOLS/".to_owned()],
            min_up: 0.7,
            max_stretch: 0.08,
            max_turn_deg: 30.0,
            default_size: (512, 512),
            sequence: true,
            seed: 7,
        }
    }
}

impl RoadConfig {
    pub fn is_road(&self, material: &str) -> bool {
        let m = norm_mat(material);
        !self.exclude.iter().any(|x| !x.is_empty() && m.starts_with(&norm_mat(x)))
            && self.keywords.iter().any(|k| !k.trim().is_empty() && m.contains(&norm_mat(k)))
    }
}

#[derive(Clone, Debug)]
struct RoadFace {
    face: FaceRef,
    material: String,
    verts: Vec<DVec3>,
    normal: DVec3,
    uaxis: TexAxis,
    vaxis: TexAxis,
    links: Vec<Link>,
    ends: Vec<Link>,
}

#[derive(Clone, Copy, Debug)]
struct Link {
    edge: usize,
    other: usize,
    other_edge: usize,
    a: DVec3,
    b: DVec3,
    length: f64,
}

impl RoadFace {
    fn centroid(&self) -> DVec3 {
        self.verts.iter().copied().sum::<DVec3>() / self.verts.len() as f64
    }
    fn uv_old(&self, p: DVec3) -> (f64, f64) {
        (p.dot(self.uaxis.axis) / self.uaxis.scale + self.uaxis.shift, p.dot(self.vaxis.axis) / self.vaxis.scale + self.vaxis.shift)
    }
    fn hint(&self) -> Option<DVec3> {
        let v = self.vaxis.axis;
        let p = v - self.normal * v.dot(self.normal);
        (p.length() > 0.3).then(|| p.normalize())
    }
}

fn road_faces(doc: &Document, cfg: &RoadConfig, only: Option<&HashSet<FaceRef>>) -> Vec<RoadFace> {
    let mut out = Vec::new();
    let mut ids: Vec<Id> = doc.scene.solids.keys().copied().collect();
    ids.sort_unstable();
    for id in ids {
        let Some(n) = doc.scene.solids.get(&id) else { continue };
        for (i, s) in n.solid.sides.iter().enumerate() {
            if !cfg.is_road(&s.material) || only.is_some_and(|o| !o.contains(&FaceRef::new(id, i))) {
                continue;
            }
            let Some(f) = n.geom.face_for_side(i) else { continue };
            let nrm = f.plane.normal;
            if nrm.z < cfg.min_up || f.vertices.len() < 3 || s.uaxis.scale == 0.0 || s.vaxis.scale == 0.0 {
                continue;
            }
            let mut verts = f.vertices.clone();
            let mut area = DVec3::ZERO;
            for k in 0..verts.len() {
                area += verts[k].cross(verts[(k + 1) % verts.len()]);
            }
            if area.dot(nrm) < 0.0 {
                verts.reverse();
            }
            out.push(RoadFace {
                face: FaceRef::new(id, i),
                material: s.material.clone(),
                verts,
                normal: nrm,
                uaxis: s.uaxis,
                vaxis: s.vaxis,
                links: Vec::new(),
                ends: Vec::new(),
            });
        }
    }
    out
}

fn link_faces(faces: &mut [RoadFace]) {
    let (tol, min_ov, cell) = (1.0, 8.0, 512.0);
    let mut edges: Vec<(usize, usize, DVec3, DVec3)> = Vec::new();
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (fi, f) in faces.iter().enumerate() {
        for ei in 0..f.verts.len() {
            let (a, b) = (f.verts[ei], f.verts[(ei + 1) % f.verts.len()]);
            if a.distance(b) < 1e-3 {
                continue;
            }
            let k = edges.len();
            edges.push((fi, ei, a, b));
            let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
            let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
            for cx in ((x0 - tol) / cell).floor() as i64..=((x1 + tol) / cell).floor() as i64 {
                for cy in ((y0 - tol) / cell).floor() as i64..=((y1 + tol) / cell).floor() as i64 {
                    grid.entry((cx, cy)).or_default().push(k);
                }
            }
        }
    }
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    let mut cells: Vec<&Vec<usize>> = grid.values().collect();
    cells.sort();
    for ks in cells {
        for i in 0..ks.len() {
            for j in i + 1..ks.len() {
                let (k1, k2) = (ks[i], ks[j]);
                if !seen.insert((k1, k2)) {
                    continue;
                }
                let (f1, e1, a1, b1) = edges[k1];
                let (f2, e2, a2, b2) = edges[k2];
                if f1 == f2 {
                    continue;
                }
                let d = b1 - a1;
                let l = d.length();
                let dn = d / l;
                let off = |p: DVec3| {
                    let w = p - a1;
                    let t = w.dot(dn);
                    (t, (w - dn * t).length())
                };
                let ((t2a, o2a), (t2b, o2b)) = (off(a2), off(b2));
                if o2a > tol || o2b > tol {
                    continue;
                }
                let (lo, hi) = (t2a.min(t2b).max(0.0), t2a.max(t2b).min(l));
                if hi - lo < min_ov {
                    continue;
                }
                let (pa, pb) = (a1 + dn * lo, a1 + dn * hi);
                faces[f1].links.push(Link { edge: e1, other: f2, other_edge: e2, a: pa, b: pb, length: hi - lo });
                faces[f2].links.push(Link { edge: e2, other: f1, other_edge: e1, a: pa, b: pb, length: hi - lo });
            }
        }
    }
}

fn choose_ends(faces: &mut [RoadFace]) {
    let mut picks: Vec<Vec<Link>> = Vec::new();
    for f in faces.iter() {
        let nv = f.verts.len();
        let mut best: HashMap<usize, Link> = HashMap::new();
        for l in &f.links {
            if best.get(&l.edge).is_none_or(|b| l.length > b.length) {
                best.insert(l.edge, *l);
            }
        }
        let mut el: Vec<usize> = best.keys().copied().collect();
        el.sort_unstable();
        let adjacent = |a: usize, b: usize| nv > 3 && ((a + nv - b) % nv == 1 || (a + nv - b) % nv == nv - 1);
        let edir = |e: usize| (f.verts[(e + 1) % nv] - f.verts[e]).normalize_or_zero();
        let trans: Vec<usize> = if el.len() <= 1 || (el.len() == 2 && !adjacent(el[0], el[1])) {
            el.clone()
        } else if let Some(h) = f.hint() {
            let mut t: Vec<usize> = el.iter().copied().filter(|&e| edir(e).dot(h).abs() < 0.6).collect();
            if t.len() > 2 {
                let c = f.centroid();
                t.sort_by(|a, b| {
                    let pa = ((best[a].a + best[a].b) / 2.0 - c).dot(h);
                    let pb = ((best[b].a + best[b].b) / 2.0 - c).dot(h);
                    pa.total_cmp(&pb)
                });
                t = vec![t[0], t[t.len() - 1]];
            }
            t
        } else {
            let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
            for &a in &el {
                for &b in &el {
                    if a < b && !adjacent(a, b) {
                        pairs.push((best[&a].length + best[&b].length, a, b));
                    }
                }
            }
            pairs.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
            pairs.last().map_or_else(|| el.iter().take(2).copied().collect(), |p| vec![p.1, p.2])
        };
        picks.push(trans.iter().map(|e| best[e]).collect());
    }
    for (fi, f) in faces.iter_mut().enumerate() {
        f.ends = picks[fi]
            .iter()
            .copied()
            .filter(|l| picks[l.other].iter().any(|m| m.other == fi && m.other_edge == l.edge && m.edge == l.other_edge))
            .collect();
    }
}

#[derive(Clone, Debug)]
struct Chain {
    faces: Vec<usize>,
    joins: Vec<Link>,
    is_loop: bool,
}

fn build_chains(faces: &[RoadFace]) -> Vec<Chain> {
    let mut done: HashSet<usize> = HashSet::new();
    let mut chains = Vec::new();
    let walk = |start: usize, done: &mut HashSet<usize>| -> Chain {
        let mut order = vec![start];
        let mut joins = Vec::new();
        done.insert(start);
        let (mut cur, mut prev): (usize, Option<usize>) = (start, None);
        let mut is_loop = false;
        loop {
            let nxt: Vec<Link> = faces[cur].ends.iter().copied().filter(|l| Some(l.other) != prev).collect();
            let Some(l) = nxt.first().copied() else { break };
            if done.contains(&l.other) {
                if l.other == start && order.len() > 2 {
                    joins.push(l);
                    is_loop = true;
                }
                break;
            }
            joins.push(l);
            prev = Some(cur);
            cur = l.other;
            order.push(cur);
            done.insert(cur);
        }
        Chain { faces: order, joins, is_loop }
    };
    let mut starts: Vec<usize> = (0..faces.len()).filter(|&i| faces[i].ends.len() <= 1).collect();
    starts.sort_by_key(|&i| (faces[i].face.solid, faces[i].face.side));
    let mut rest: Vec<usize> = (0..faces.len()).collect();
    rest.sort_by_key(|&i| (faces[i].face.solid, faces[i].face.side));
    starts.extend(rest);
    for s in starts {
        if !done.contains(&s) {
            chains.push(walk(s, &mut done));
        }
    }
    chains
}

fn far_point(f: &RoadFace, edge: usize, a: DVec3, b: DVec3) -> DVec3 {
    let nv = f.verts.len();
    if nv == 4 {
        let e = (edge + 2) % 4;
        return (f.verts[e] + f.verts[(e + 1) % 4]) / 2.0;
    }
    let ed = (b - a).normalize_or_zero();
    let mut inward = f.normal.cross(ed);
    let m = (a + b) / 2.0;
    if (f.centroid() - m).dot(inward) < 0.0 {
        inward = -inward;
    }
    let proj: Vec<f64> = f.verts.iter().map(|v| (*v - m).dot(inward)).collect();
    let mx = proj.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let far: Vec<DVec3> = f.verts.iter().zip(&proj).filter(|(_, p)| **p > mx - 1.0).map(|(v, _)| *v).collect();
    far.iter().copied().sum::<DVec3>() / far.len() as f64
}

/// Entry / exit points of every face of the chain, in walking order (reversed to follow the authored V).
fn chain_geometry(faces: &[RoadFace], ch: &Chain) -> (Vec<usize>, Vec<(DVec3, DVec3)>, Vec<Link>) {
    let ids = ch.faces.clone();
    let n = ids.len();
    let mut pts = Vec::with_capacity(n);
    for (k, &fi) in ids.iter().enumerate() {
        let f = &faces[fi];
        let jin = if k > 0 { Some(ch.joins[k - 1]) } else if ch.is_loop { ch.joins.last().copied() } else { None };
        let jout = ch.joins.get(k).copied();
        if jin.is_none() && jout.is_none() {
            let h = f.hint().unwrap_or_else(|| {
                let nv = f.verts.len();
                let e = (0..nv).max_by(|&a, &b| {
                    f.verts[(a + 1) % nv].distance(f.verts[a]).total_cmp(&f.verts[(b + 1) % nv].distance(f.verts[b]))
                });
                let e = e.unwrap_or(0);
                (f.verts[(e + 1) % nv] - f.verts[e]).normalize_or_zero()
            });
            let c = f.centroid();
            let pr: Vec<f64> = f.verts.iter().map(|v| (*v - c).dot(h)).collect();
            let (mn, mx) = pr.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, &x| (a.0.min(x), a.1.max(x)));
            pts.push((c + h * mn, c + h * mx));
            continue;
        }
        let x = jout.map(|j| (j.a + j.b) / 2.0);
        let e = jin.map(|j| (j.a + j.b) / 2.0);
        let e = e.unwrap_or_else(|| {
            let j = jout.unwrap_or(ch.joins[0]);
            far_point(f, if j.other == fi { j.other_edge } else { j.edge }, j.a, j.b)
        });
        let x = x.unwrap_or_else(|| {
            let j = jin.unwrap_or(ch.joins[0]);
            far_point(f, if j.other == fi { j.other_edge } else { j.edge }, j.a, j.b)
        });
        pts.push((e, x));
    }
    let mut score = 0.0;
    for (fi, (e, x)) in ids.iter().zip(&pts) {
        if let Some(h) = faces[*fi].hint() {
            score += (*x - *e).dot(h);
        }
    }
    if score < 0.0 {
        let ids2: Vec<usize> = ids.iter().rev().copied().collect();
        let pts2: Vec<(DVec3, DVec3)> = pts.iter().rev().map(|(e, x)| (*x, *e)).collect();
        let joins = if ch.is_loop && !ch.joins.is_empty() {
            let mut j: Vec<Link> = ch.joins[..ch.joins.len() - 1].iter().rev().copied().collect();
            j.push(ch.joins[ch.joins.len() - 1]);
            j
        } else {
            ch.joins.iter().rev().copied().collect()
        };
        return (ids2, pts2, joins);
    }
    (ids, pts, ch.joins.clone())
}

fn split_sharp(faces: &[RoadFace], chains: Vec<Chain>, max_deg: f64) -> Vec<Chain> {
    let lim = max_deg.to_radians().cos();
    let mut out = Vec::new();
    let mut work: std::collections::VecDeque<Chain> = chains.into();
    while let Some(ch) = work.pop_front() {
        if ch.faces.len() < 2 {
            out.push(ch);
            continue;
        }
        let (ids, pts, joins) = chain_geometry(faces, &ch);
        let d: Vec<DVec3> = pts.iter().map(|(e, x)| (*x - *e).normalize_or_zero()).collect();
        let cut = (0..ids.len() - 1).find(|&k| d[k].dot(d[k + 1]) < lim);
        let Some(cut) = cut else {
            if ch.is_loop && d[d.len() - 1].dot(d[0]) < lim {
                work.push_back(Chain { faces: ids, joins: joins[..joins.len() - 1].to_vec(), is_loop: false });
            } else {
                out.push(ch);
            }
            continue;
        };
        if ch.is_loop {
            let mut f = ids[cut + 1..].to_vec();
            f.extend(&ids[..=cut]);
            let mut j = joins[cut + 1..].to_vec();
            j.extend(&joins[..cut]);
            work.push_back(Chain { faces: f, joins: j, is_loop: false });
            continue;
        }
        work.push_back(Chain { faces: ids[..=cut].to_vec(), joins: joins[..cut].to_vec(), is_loop: false });
        work.push_back(Chain { faces: ids[cut + 1..].to_vec(), joins: joins[cut + 1..].to_vec(), is_loop: false });
    }
    out
}

fn wrap(x: f64, period: f64) -> f64 {
    (x + period / 2.0).rem_euclid(period) - period / 2.0
}

fn circ_median(vals: &[f64], period: f64) -> f64 {
    let mut best: Option<(f64, f64)> = None;
    for &c in vals {
        let s: f64 = vals.iter().map(|v| wrap(v - c, period).abs()).sum();
        if best.is_none_or(|b| s < b.0) {
            best = Some((s, c));
        }
    }
    best.map_or(0.0, |b| b.1.rem_euclid(period))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub i: usize,
    pub j: usize,
    pub tiles: f64,
    pub stretch: f64,
    pub kind: &'static str,
}

/// Anchors (boundaries where v is a whole number of anchor units) by dynamic programming: S[j] is the
/// distance along the centreline of boundary j.
pub fn plan_sequence(s: &[f64], anchor_ok: &[bool], tile: f64, max_stretch: f64, is_loop: bool, fam_break: &HashSet<usize>, units: usize) -> (Vec<usize>, Vec<Run>) {
    let n = s.len() - 1;
    let inf = 1e18;
    let unit = tile / units as f64;
    let pref = units as f64;
    let fit = |l: f64| {
        let k = (l / unit).round().max(1.0);
        (k, l / (k * unit) - 1.0)
    };
    let (w_stretch, w_tiles, w_free, fam_bonus, w_odd) = (1.0, 2.0, 1.0, 0.75, 0.3);
    let mut best = vec![inf; n + 1];
    let mut back: Vec<Option<usize>> = vec![None; n + 1];
    for j in 0..=n {
        if !anchor_ok[j] || (is_loop && j != 0) {
            continue;
        }
        best[j] = w_free * (s[j] / tile).powi(2) - if fam_break.contains(&j) { fam_bonus } else { 0.0 };
    }
    for j in 1..=n {
        if !anchor_ok[j] {
            continue;
        }
        for i in 0..j {
            if best[i] >= inf || !anchor_ok[i] {
                continue;
            }
            let (k, e) = fit(s[j] - s[i]);
            if e.abs() > max_stretch {
                continue;
            }
            let c = best[i] + w_stretch * (e / max_stretch).powi(2) * k / pref + w_tiles * ((k - pref).max(0.0) / pref).powi(2)
                + if (k as usize) % units != 0 { w_odd } else { 0.0 }
                - if fam_break.contains(&j) { fam_bonus } else { 0.0 };
            if c < best[j] {
                best[j] = c;
                back[j] = Some(i);
            }
        }
    }
    let mut end = None;
    let mut endc = inf;
    for j in 0..=n {
        if best[j] >= inf || (is_loop && j != n) {
            continue;
        }
        let c = best[j] + w_free * ((s[n] - s[j]) / tile).powi(2);
        if c < endc {
            endc = c;
            end = Some(j);
        }
    }
    let Some(end) = end else {
        return (vec![], vec![Run { i: 0, j: n, tiles: s[n] / tile, stretch: 0.0, kind: "free" }]);
    };
    let mut anchors = vec![end];
    while let Some(b) = back[anchors[anchors.len() - 1]] {
        anchors.push(b);
    }
    anchors.reverse();
    let mut runs = Vec::new();
    if anchors[0] > 0 {
        runs.push(Run { i: 0, j: anchors[0], tiles: s[anchors[0]] / tile, stretch: 0.0, kind: "lead" });
    }
    for w in anchors.windows(2) {
        let (k, e) = fit(s[w[1]] - s[w[0]]);
        runs.push(Run { i: w[0], j: w[1], tiles: k / pref, stretch: e, kind: "run" });
    }
    let last = anchors[anchors.len() - 1];
    if last < n {
        runs.push(Run { i: last, j: n, tiles: (s[n] - s[last]) / tile, stretch: 0.0, kind: "tail" });
    }
    (anchors, runs)
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.unit()
    }
    fn below(&mut self, n: usize) -> usize {
        ((self.unit() * n as f64) as usize).min(n.saturating_sub(1))
    }
    fn normal(&mut self) -> f64 {
        let (u1, u2) = (self.unit().max(1e-12), self.unit());
        (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()
    }
}

/// Seeded shuffle bag: every variant once per round, never the same one twice in a row.
struct Bag {
    items: Vec<String>,
    queue: Vec<String>,
    last: Option<String>,
}
impl Bag {
    fn draw(&mut self, rng: &mut Rng) -> String {
        if self.queue.is_empty() {
            let mut q = self.items.clone();
            for i in (1..q.len()).rev() {
                let j = rng.below(i + 1);
                q.swap(i, j);
            }
            if q.len() > 1 && Some(&q[0]) == self.last.as_ref() {
                let f = q.remove(0);
                q.push(f);
            }
            q.reverse();
            self.queue = q;
        }
        let x = self.queue.pop().unwrap_or_default();
        self.last = Some(x.clone());
        x
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoadReport {
    pub faces: usize,
    pub chains: usize,
    pub anchors: usize,
    pub variant_changes: usize,
    /// Largest v mismatch (texels) at a join centre, before and after.
    pub centre_dv_before: f64,
    pub centre_dv_after: f64,
    /// Faces longer than 1.5 tiles (optional split candidates).
    pub split_candidates: Vec<FaceRef>,
}

#[derive(Clone, Debug)]
struct FaceEdit {
    face: FaceRef,
    material: String,
    u: TexAxis,
    v: TexAxis,
}

fn plan_roads(doc: &Document, cfg: &TilingConfig, only: Option<&HashSet<FaceRef>>) -> (Vec<FaceEdit>, RoadReport) {
    let rc = &cfg.road;
    let mut faces = road_faces(doc, rc, None);
    link_faces(&mut faces);
    choose_ends(&mut faces);
    let chains = split_sharp(&faces, build_chains(&faces), rc.max_turn_deg);
    let mut rep = RoadReport { faces: 0, ..RoadReport::default() };
    let mut edits = Vec::new();
    for ch in chains {
        if only.is_some_and(|o| !ch.faces.iter().any(|i| o.contains(&faces[*i].face))) {
            continue;
        }
        let (ids, pts, joins) = chain_geometry(&faces, &ch);
        let n = ids.len();
        let fs: Vec<&RoadFace> = ids.iter().map(|i| &faces[*i]).collect();
        let fam0 = cfg.variants.family_of(&fs[0].material);
        let (w, h) = fam0.map_or(rc.default_size, |f| f.size);
        let (w, h) = (f64::from(w), f64::from(h));
        let med = |mut v: Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        let su = med(fs.iter().map(|f| f.uaxis.scale.abs() / f.uaxis.axis.length().max(1e-9)).collect());
        let sv0 = med(fs.iter().map(|f| f.vaxis.scale.abs() / f.vaxis.axis.length().max(1e-9)).collect());
        let tile = h * sv0;
        let lens: Vec<f64> = pts.iter().map(|(e, x)| e.distance(*x)).collect();
        let chords: Vec<DVec3> = pts.iter().map(|(e, x)| (*x - *e).normalize_or_zero()).collect();
        let mut s = vec![0.0];
        for l in &lens {
            s.push(s[s.len() - 1] + l);
        }
        let hand: f64 = fs.iter().zip(&chords).zip(&lens).map(|((f, c), l)| l * if f.uaxis.axis.dot(f.normal.cross(*c)) >= 0.0 { 1.0 } else { -1.0 }).sum();
        let hs = if hand >= 0.0 { 1.0 } else { -1.0 };
        let vhat: Vec<DVec3> = chords.clone();
        let uhat: Vec<DVec3> = fs.iter().zip(&chords).map(|(f, c)| f.normal.cross(*c).normalize_or_zero() * hs).collect();
        let uc = circ_median(&fs.iter().zip(&pts).map(|(f, (e, x))| f.uv_old((*e + *x) / 2.0).0).collect::<Vec<_>>(), w);
        let join_at = |j: usize| -> Option<Link> {
            if (1..n).contains(&j) {
                Some(joins[j - 1])
            } else if ch.is_loop && (j == 0 || j == n) {
                joins.last().copied()
            } else {
                None
            }
        };
        let mut dev = vec![0.0; n + 1];
        for (j, dv) in dev.iter_mut().enumerate() {
            if let Some(jn) = join_at(j) {
                let m = (jn.a + jn.b) / 2.0;
                for k in [(j + n - 1) % n, j % n] {
                    *dv = f64::max(*dv, ((jn.a - m).dot(vhat[k]) / sv0).abs().max(((jn.b - m).dot(vhat[k]) / sv0).abs()));
                }
            }
        }
        let fam: Vec<String> = fs.iter().map(|f| cfg.variants.family_of(&f.material).map_or_else(|| norm_mat(&f.material), |x| norm_mat(&x.material))).collect();
        let has_var: Vec<bool> = fs.iter().map(|f| cfg.variants.family_of(&f.material).is_some_and(|x| !x.variants.is_empty())).collect();
        let fam_break: HashSet<usize> = (1..n).filter(|&j| fam[j - 1] != fam[j]).collect();
        let do_seq = rc.sequence && has_var.iter().any(|x| *x);
        let (anchors, mut runs) = if do_seq {
            let band = fs
                .iter()
                .filter_map(|f| cfg.variants.family_of(&f.material))
                .map(|x| x.band)
                .fold(f64::INFINITY, f64::min);
            let ok: Vec<bool> = dev.iter().map(|d| *d <= band * 0.75).collect();
            let half = fs.iter().filter_map(|f| cfg.variants.family_of(&f.material)).all(|x| x.mid);
            plan_sequence(&s, &ok, tile, rc.max_stretch, ch.is_loop, &fam_break, if half { 2 } else { 1 })
        } else {
            (vec![], vec![Run { i: 0, j: n, tiles: s[n] / tile, stretch: 0.0, kind: "free" }])
        };
        if ch.is_loop && anchors.is_empty() {
            let k = (s[n] / tile).round().max(1.0);
            runs = vec![Run { i: 0, j: n, tiles: k, stretch: s[n] / (k * tile) - 1.0, kind: "loop" }];
        }
        let v0 = if let Some(a) = anchors.first() { (-(s[*a] / sv0)).rem_euclid(h) } else { fs[0].uv_old(pts[0].0).1.rem_euclid(h) };
        let min_side = fs.iter().map(|f| f.face.solid).min().unwrap_or(0);
        let mut rng = Rng(rc.seed ^ (u64::from(min_side) << 20) ^ 0xA5A5);
        let mut bags: HashMap<String, Bag> = HashMap::new();
        let mut v = v0;
        let mut new_axes: Vec<(TexAxis, TexAxis, String)> = Vec::new();
        for r in &runs {
            let svs = sv0 * (1.0 + r.stretch);
            let mut chosen: HashMap<String, String> = HashMap::new();
            for k in r.i..r.j {
                let f = fs[k];
                let (e, x) = pts[k];
                let mut mat = f.material.clone();
                if do_seq && has_var[k] {
                    let fm = cfg.variants.family_of(&f.material);
                    if let Some(fm) = fm {
                        let m = chosen.entry(fam[k].clone()).or_insert_with(|| {
                            let mut items = vec![fm.material.clone()];
                            items.extend(fm.variants.iter().cloned());
                            bags.entry(fam[k].clone()).or_insert(Bag { items, queue: vec![], last: None }).draw(&mut rng)
                        });
                        mat = m.clone();
                    }
                }
                let (uu, vv) = (uhat[k], vhat[k]);
                let shu = uc - ((e + x) / 2.0).dot(uu) / su;
                let shv = v - e.dot(vv) / svs;
                new_axes.push((
                    TexAxis { axis: uu, shift: wrap(shu, w), scale: su },
                    TexAxis { axis: vv, shift: wrap(shv, h), scale: svs },
                    mat,
                ));
                v += lens[k] / svs;
            }
        }
        if new_axes.len() != n {
            continue;
        }
        // Residuals at the joins (texels of v at the centre), before and after.
        for j in 1..n {
            let jn = joins[j - 1];
            let m = (jn.a + jn.b) / 2.0;
            let (fa, fb) = (fs[j - 1], fs[j]);
            rep.centre_dv_before = rep.centre_dv_before.max(wrap(fa.uv_old(m).1 - fb.uv_old(m).1, h).abs());
            let uvn = |ax: &(TexAxis, TexAxis, String), p: DVec3| p.dot(ax.1.axis) / ax.1.scale + ax.1.shift;
            rep.centre_dv_after = rep.centre_dv_after.max(wrap(uvn(&new_axes[j - 1], m) - uvn(&new_axes[j], m), h).abs());
            if !new_axes[j - 1].2.eq_ignore_ascii_case(&new_axes[j].2) {
                rep.variant_changes += 1;
            }
        }
        rep.anchors += anchors.len();
        rep.chains += 1;
        rep.faces += n;
        for (k, f) in fs.iter().enumerate() {
            if lens[k] > 1.5 * tile {
                rep.split_candidates.push(f.face);
            }
            let (u, vv, mat) = new_axes[k].clone();
            edits.push(FaceEdit { face: f.face, material: mat, u, v: vv });
        }
    }
    (edits, rep)
}

// ------------------------------------------------------------------------------------------------ overlays
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayGroup {
    Road,
    Ground,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayAlign {
    Along,
    Across,
    Fall,
    Free,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OverlayType {
    pub name: String,
    pub group: OverlayGroup,
    pub materials: Vec<String>,
    /// Size across texture u on the surface, (min, max) units.
    pub size: (f64, f64),
    /// sv / su, (min, max).
    pub aspect: (f64, f64),
    pub align: OverlayAlign,
    pub min_dist: f64,
    pub fade: (f64, f64),
    pub render_order: u8,
    /// Ground slope range in degrees.
    pub slope: (f64, f64),
    pub share: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OverlayProfile {
    pub types: Vec<OverlayType>,
    /// Share of the overlay budget left in the map that one pass may spend.
    pub share: f64,
    pub max_new: usize,
    pub max_sides: usize,
    pub noise_wavelength: f64,
    pub seed: u64,
}

impl Default for OverlayProfile {
    fn default() -> Self {
        let t = |name: &str, group, size, aspect, align, min_dist, fade, ro, slope, share| OverlayType {
            name: name.to_owned(),
            group,
            materials: Vec::new(),
            size,
            aspect,
            align,
            min_dist,
            fade,
            render_order: ro,
            slope,
            share,
        };
        Self {
            types: vec![
                t("patch", OverlayGroup::Road, (56.0, 78.0), (1.4, 2.8), OverlayAlign::Along, 420.0, (2200.0, 2800.0), 0, (0.0, 90.0), 0.3),
                t("crack", OverlayGroup::Road, (44.0, 70.0), (4.0, 6.5), OverlayAlign::Along, 260.0, (1500.0, 2000.0), 1, (0.0, 90.0), 0.35),
                t("stain", OverlayGroup::Road, (80.0, 118.0), (0.8, 1.25), OverlayAlign::Free, 340.0, (1800.0, 2300.0), 1, (0.0, 90.0), 0.35),
                t("wash", OverlayGroup::Ground, (520.0, 1100.0), (1.0, 1.6), OverlayAlign::Fall, 600.0, (-1.0, 0.0), 0, (2.0, 62.0), 0.5),
                t("moss", OverlayGroup::Ground, (220.0, 480.0), (0.8, 1.25), OverlayAlign::Free, 420.0, (3200.0, 4000.0), 1, (0.0, 40.0), 0.5),
            ],
            share: 0.5,
            max_new: 240,
            max_sides: 6,
            noise_wavelength: 1400.0,
            seed: 1,
        }
    }
}

impl OverlayProfile {
    /// One type per line: `name | road or ground | material, material | size=MIN-MAX | aspect=MIN-MAX |
    /// align=along/across/fall/free | dist=N | slope=MIN-MAX | share=N | order=N`. Lines may give only
    /// `name | materials` for a type of the default profile.
    pub fn parse_types(&mut self, text: &str) -> Result<(), String> {
        let defaults = Self::default().types;
        let mut types = Vec::new();
        for (no, line) in text.lines().enumerate() {
            let l = line.trim();
            if l.is_empty() || l.starts_with('#') || l.starts_with("//") {
                continue;
            }
            let parts: Vec<&str> = l.split('|').map(str::trim).collect();
            let name = parts[0].to_owned();
            let mut t = defaults.iter().find(|d| d.name.eq_ignore_ascii_case(&name)).cloned().unwrap_or(OverlayType {
                name: name.clone(),
                group: OverlayGroup::Ground,
                materials: vec![],
                size: (100.0, 200.0),
                aspect: (0.8, 1.25),
                align: OverlayAlign::Free,
                min_dist: 400.0,
                fade: (-1.0, 0.0),
                render_order: 1,
                slope: (0.0, 90.0),
                share: 0.3,
            });
            let range = |v: &str| -> Result<(f64, f64), String> {
                let (a, b) = v.split_once('-').ok_or_else(|| format!("line {}: MIN-MAX", no + 1))?;
                Ok((
                    a.trim().parse().map_err(|_| format!("line {}: bad number", no + 1))?,
                    b.trim().parse().map_err(|_| format!("line {}: bad number", no + 1))?,
                ))
            };
            for p in &parts[1..] {
                if p.eq_ignore_ascii_case("road") {
                    t.group = OverlayGroup::Road;
                } else if p.eq_ignore_ascii_case("ground") {
                    t.group = OverlayGroup::Ground;
                } else if let Some(v) = p.strip_prefix("size=") {
                    t.size = range(v)?;
                } else if let Some(v) = p.strip_prefix("aspect=") {
                    t.aspect = range(v)?;
                } else if let Some(v) = p.strip_prefix("slope=") {
                    t.slope = range(v)?;
                } else if let Some(v) = p.strip_prefix("dist=") {
                    t.min_dist = v.parse().map_err(|_| format!("line {}: bad dist", no + 1))?;
                } else if let Some(v) = p.strip_prefix("share=") {
                    t.share = v.parse().map_err(|_| format!("line {}: bad share", no + 1))?;
                } else if let Some(v) = p.strip_prefix("order=") {
                    t.render_order = v.parse().map_err(|_| format!("line {}: bad order", no + 1))?;
                } else if let Some(v) = p.strip_prefix("align=") {
                    t.align = match v.trim().to_ascii_lowercase().as_str() {
                        "along" => OverlayAlign::Along,
                        "across" => OverlayAlign::Across,
                        "fall" => OverlayAlign::Fall,
                        "free" => OverlayAlign::Free,
                        _ => return Err(format!("line {}: align is along, across, fall or free", no + 1)),
                    };
                } else if !p.is_empty() {
                    t.materials = p.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect();
                }
            }
            types.push(t);
        }
        self.types = types;
        Ok(())
    }

    pub fn types_text(&self) -> String {
        let mut out = String::new();
        for t in &self.types {
            let g = if t.group == OverlayGroup::Road { "road" } else { "ground" };
            let a = match t.align {
                OverlayAlign::Along => "along",
                OverlayAlign::Across => "across",
                OverlayAlign::Fall => "fall",
                OverlayAlign::Free => "free",
            };
            out.push_str(&format!(
                "{} | {g} | {} | size={}-{} | aspect={}-{} | align={a} | dist={} | slope={}-{} | share={} | order={}\n",
                t.name,
                t.materials.join(", "),
                t.size.0,
                t.size.1,
                t.aspect.0,
                t.aspect.1,
                t.min_dist,
                t.slope.0,
                t.slope.1,
                t.share,
                t.render_order
            ));
        }
        out
    }
}

#[derive(Clone, Debug)]
struct OvFace {
    face: FaceRef,
    side_id: Id,
    group: OverlayGroup,
    poly: Vec<DVec3>,
    normal: DVec3,
    area: f64,
    hint: Option<DVec3>,
    mesh: Option<std::sync::Arc<hp_geom::DispMesh>>,
}

fn poly_area(p: &[DVec3]) -> f64 {
    let mut a = DVec3::ZERO;
    for k in 1..p.len().saturating_sub(1) {
        a += (p[k] - p[0]).cross(p[k + 1] - p[0]);
    }
    a.length() / 2.0
}

fn in_poly(p: &[DVec3], n: DVec3, x: DVec3, tol: f64) -> bool {
    let k = p.len();
    let mut sign = 0.0;
    for i in 0..k {
        let c = (p[(i + 1) % k] - p[i]).cross(x - p[i]).dot(n);
        let len = p[(i + 1) % k].distance(p[i]).max(1e-9);
        if c / len < -tol {
            if sign > 0.0 {
                return false;
            }
            sign = -1.0;
        } else if c / len > tol {
            if sign < 0.0 {
                return false;
            }
            sign = 1.0;
        }
    }
    true
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverlayReport {
    pub existing: usize,
    pub budget: usize,
    pub placed: usize,
    pub per_type: Vec<(String, usize)>,
    pub missing_materials: Vec<String>,
}

#[derive(Clone, Debug)]
struct Placed {
    ty: usize,
    mat: String,
    o: DVec3,
    n: DVec3,
    u: DVec3,
    v: DVec3,
    hu: f64,
    hv: f64,
    sides: Vec<Id>,
    flip: bool,
    r: f64,
}

fn plan_overlays(doc: &Document, cfg: &TilingConfig, only: Option<&HashSet<FaceRef>>) -> (Vec<Placed>, OverlayReport) {
    let prof = &cfg.overlays;
    let mut rep = OverlayReport::default();
    rep.existing = doc
        .scene
        .entities
        .values()
        .filter(|e| e.entity.classname.eq_ignore_ascii_case("info_overlay") || e.entity.classname.eq_ignore_ascii_case("info_overlay_transition"))
        .count();
    let left = MAX_MAP_OVERLAYS.saturating_sub(rep.existing);
    rep.budget = ((left as f64 * prof.share).floor() as usize).min(prof.max_new);
    rep.missing_materials = prof.types.iter().filter(|t| t.materials.is_empty() && t.share > 0.0).map(|t| t.name.clone()).collect();
    let mut faces: Vec<OvFace> = Vec::new();
    let mut ids: Vec<Id> = doc.scene.solids.keys().copied().collect();
    ids.sort_unstable();
    for id in ids {
        let Some(n) = doc.scene.solids.get(&id) else { continue };
        if n.owner != Owner::World {
            continue;
        }
        for (i, s) in n.solid.sides.iter().enumerate() {
            let road = cfg.road.is_road(&s.material);
            let group = if road {
                OverlayGroup::Road
            } else if s.disp.is_some() {
                OverlayGroup::Ground
            } else {
                continue;
            };
            let Some(f) = n.geom.face_for_side(i) else { continue };
            if f.plane.normal.z < 0.3 {
                continue;
            }
            let fr = FaceRef::new(id, i);
            if only.is_some_and(|o| !o.contains(&fr)) && group == OverlayGroup::Ground {
                continue;
            }
            let hint = {
                let v = s.vaxis.axis;
                let p = v - f.plane.normal * v.dot(f.plane.normal);
                (p.length() > 0.3).then(|| p.normalize())
            };
            faces.push(OvFace {
                face: fr,
                side_id: s.id,
                group,
                area: poly_area(&f.vertices),
                poly: f.vertices.clone(),
                normal: f.plane.normal,
                hint,
                mesh: n.disp.get(i).and_then(|m| m.clone()),
            });
        }
    }
    let road_only: Option<HashSet<usize>> = only.map(|o| (0..faces.len()).filter(|i| o.contains(&faces[*i].face)).collect());
    let mut rng = Rng(prof.seed.wrapping_mul(0x2545_F491_4F6C_DD1D) ^ cfg.seed);
    let total_share: f64 = prof.types.iter().filter(|t| !t.materials.is_empty()).map(|t| t.share).sum::<f64>().max(1e-9);
    let mut placed: Vec<Placed> = Vec::new();
    for (ti, t) in prof.types.iter().enumerate() {
        if t.materials.is_empty() || t.share <= 0.0 {
            continue;
        }
        let pool: Vec<usize> = (0..faces.len())
            .filter(|&i| faces[i].group == t.group && road_only.as_ref().is_none_or(|o| o.contains(&i)))
            .collect();
        if pool.is_empty() {
            continue;
        }
        let total_area: f64 = pool.iter().map(|&i| faces[i].area).sum();
        let want = ((rep.budget as f64 * t.share / total_share).round() as usize).max(1);
        let (mut made, mut tries) = (0, 0);
        while made < want && tries < want * 40 && placed.len() < rep.budget {
            tries += 1;
            let mut x = rng.unit() * total_area;
            let mut fi = pool[pool.len() - 1];
            for &i in &pool {
                if x < faces[i].area {
                    fi = i;
                    break;
                }
                x -= faces[i].area;
            }
            let f = &faces[fi];
            // A random point of the face (fan triangles by area).
            let k = f.poly.len();
            let mut pick = rng.unit() * f.area;
            let mut p = f.poly[0];
            for q in 1..k - 1 {
                let a = (f.poly[q] - f.poly[0]).cross(f.poly[q + 1] - f.poly[0]).length() / 2.0;
                if pick <= a || q == k - 2 {
                    let (mut r1, mut r2) = (rng.unit(), rng.unit());
                    if r1 + r2 > 1.0 {
                        r1 = 1.0 - r1;
                        r2 = 1.0 - r2;
                    }
                    p = f.poly[0] + (f.poly[q] - f.poly[0]) * r1 + (f.poly[q + 1] - f.poly[0]) * r2;
                    break;
                }
                pick -= a;
            }
            let nz = world_noise(p, prof.noise_wavelength, prof.seed + ti as u64 * 13);
            if rng.unit() > 0.15 + 0.85 * nz.powf(1.5) {
                continue;
            }
            // Surface slope and fall line (displacements: from the nearest cell of the displaced grid).
            let mut surf_n = f.normal;
            let mut origin = p;
            if let Some(m) = &f.mesh {
                let nn = m.row_len;
                let (mut best, mut bi) = (f64::INFINITY, 0);
                for (q, b) in m.base_positions.iter().enumerate() {
                    let d = b.distance_squared(p);
                    if d < best {
                        best = d;
                        bi = q;
                    }
                }
                surf_n = m.normals.get(bi).copied().unwrap_or(f.normal);
                let disp = m.positions[bi] - m.base_positions[bi];
                origin = p + f.normal * disp.dot(f.normal);
                let _ = nn;
            }
            let slope = surf_n.z.clamp(-1.0, 1.0).acos().to_degrees();
            if t.group == OverlayGroup::Ground && !(t.slope.0 <= slope && slope <= t.slope.1) {
                continue;
            }
            let x_ax = f.normal.cross(if f.normal.x.abs() < 0.9 { DVec3::X } else { DVec3::Y }).normalize();
            let rot = |v: DVec3, deg: f64| {
                let a = deg.to_radians();
                v * a.cos() + f.normal.cross(v) * a.sin()
            };
            let along = f.hint.unwrap_or(x_ax);
            let vdir = match t.align {
                OverlayAlign::Along => rot(along * if rng.unit() < 0.5 { 1.0 } else { -1.0 }, rng.normal() * 4.0),
                OverlayAlign::Across => rot(f.normal.cross(along), rng.normal() * 8.0),
                OverlayAlign::Fall => {
                    let down = -(DVec3::Z - f.normal * f.normal.z);
                    let fall = surf_n - f.normal * surf_n.dot(f.normal);
                    let d = if fall.length() > 0.03 { fall.normalize() } else if down.length() > 0.03 { down.normalize() } else { x_ax };
                    rot(d, rng.normal() * 8.0)
                }
                OverlayAlign::Free => rot(x_ax, rng.range(0.0, 360.0)),
            };
            let udir = vdir.cross(f.normal).normalize_or_zero();
            let sizemul = 0.8 + 0.45 * world_noise(p, prof.noise_wavelength, prof.seed + 999);
            let su = rng.range(t.size.0, t.size.1) * sizemul;
            let sv = su * rng.range(t.aspect.0, t.aspect.1);
            let (hu, hv) = (su / 2.0, sv / 2.0);
            // Footprint: the faces under a 5 x 5 grid of the rectangle.
            let mut sides: Vec<Id> = Vec::new();
            let mut miss = 0;
            for gx in 0..5 {
                for gy in 0..5 {
                    let q = p + udir * (hu * (gx as f64 / 2.0 - 1.0)) + vdir * (hv * (gy as f64 / 2.0 - 1.0));
                    let mut hit = None;
                    for o in &faces {
                        if o.group != t.group {
                            continue;
                        }
                        if o.normal.dot(f.normal) < 0.6 {
                            continue;
                        }
                        let denom = o.normal.dot(f.normal);
                        let tt = (o.poly[0] - q).dot(o.normal) / denom;
                        if tt.abs() > 96.0 {
                            continue;
                        }
                        let xq = q + f.normal * tt;
                        if in_poly(&o.poly, o.normal, xq, 0.1) {
                            hit = Some(o.side_id);
                            break;
                        }
                    }
                    match hit {
                        Some(s) => {
                            if !sides.contains(&s) {
                                sides.push(s);
                            }
                        }
                        None => miss += 1,
                    }
                }
            }
            if sides.is_empty() || sides.len() > prof.max_sides || f64::from(miss) / 25.0 > 0.06 {
                continue;
            }
            let mat = t.materials[rng.below(t.materials.len())].clone();
            let r = (su * su + sv * sv).sqrt() / 2.0;
            let ok = placed.iter().all(|o| {
                let d = o.o.distance(origin);
                !(o.ty == ti && d < t.min_dist) && !(o.mat == mat && d < 128f64.max(1.5 * (o.r + r)))
            });
            if !ok {
                continue;
            }
            placed.push(Placed { ty: ti, mat, o: origin, n: f.normal, u: udir, v: vdir, hu, hv, sides, flip: rng.unit() < 0.5, r });
            made += 1;
        }
        rep.per_type.push((t.name.clone(), made));
    }
    rep.placed = placed.len();
    (placed, rep)
}

fn v3(a: DVec3) -> String {
    let f = |x: f64| {
        if x.abs() < 5e-5 {
            "0".to_owned()
        } else {
            let s = format!("{x:.4}");
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        }
    };
    format!("{} {} {}", f(a.x), f(a.y), f(a.z))
}

// ------------------------------------------------------------------------------------------------ document
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TilingReport {
    pub fix: Option<&'static str>,
    pub changed_faces: usize,
    pub variants: Option<VariantReport>,
    pub roads: Option<RoadReport>,
    pub overlays: Option<OverlayReport>,
    /// CSEET: the blend fix.
    pub blend: Option<BlendReport>,
}

/// CSEET: how far the blend fix moves an alpha at most (of 255): it breaks the repeat and keeps the painting.
const BLEND_SWING: f64 = 70.0;
/// CSEET: how much of the other texture the blend fix mixes into plain ground (least, most).
const SWAP_MIX: (f64, f64) = (0.0, 0.45);
/// CSEET: units over which the mix fades out towards ground that keeps its material.
const SWAP_FADE: f64 = 160.0;

/// CSEET: the blend material a plain ground material is swapped for.
#[derive(Clone, Debug, PartialEq)]
pub struct BlendSwap {
    pub material: String,
    /// The plain texture is $basetexture2 (alpha 255) of the blend, else $basetexture (alpha 0).
    pub second: bool,
    /// Size of the blend's first texture over the size of the plain texture: the mapping counts in its texels.
    pub size_ratio: [f64; 2],
}

/// CSEET: what the mounted content says about one ground material.
#[derive(Clone, Debug, PartialEq)]
pub enum BlendUse {
    /// The shader mixes two textures by displacement alpha.
    Real,
    /// One texture only: painted alpha has no effect. The swap to use, when a blend with its texture is mounted.
    Plain(Option<BlendSwap>),
}

/// CSEET: the ground materials looked up in the content. A material that is not listed is judged by its name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlendContent(HashMap<String, BlendUse>);

impl BlendContent {
    pub fn set(&mut self, material: &str, what: BlendUse) {
        self.0.insert(norm_mat(material), what);
    }

    pub fn get(&self, material: &str) -> Option<&BlendUse> {
        self.0.get(&norm_mat(material))
    }
}

/// CSEET: what the blend fix did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlendReport {
    /// Displacements of real blend materials whose painting got noise.
    pub varied: usize,
    /// Plain material, blend material, displacements.
    pub swapped: Vec<(String, String, usize)>,
    /// Plain materials without a mounted blend of their texture, and their displacements (left alone).
    pub plain: Vec<(String, usize)>,
}

/// CSEET: whether a material mixes two textures by displacement alpha, by its name or by what was painted (only
/// when the content does not tell).
fn blends(material: &str, alphas: &[f64]) -> bool {
    norm_mat(material).contains("BLEND") || alphas.first().is_some_and(|a| alphas.iter().any(|b| (a - b).abs() > 1.0))
}

impl TilingReport {
    /// CSEET: why a tiling fix changed nothing, in plain words (None when it changed something).
    pub fn why_nothing(&self, cfg: &TilingConfig) -> Option<String> {
        if self.changed_faces + self.overlays.as_ref().map_or(0, |o| o.placed) > 0 {
            return None;
        }
        let text = match self.fix {
            Some("variants") if cfg.variants.families.is_empty() => {
                "the variant table is empty: this fix swaps in other versions of a texture, and none are listed \
                 (seamless_settings, variant_table). The blend fix needs no table"
            }
            Some("variants") => "none of these faces uses a material of the variant table (seamless_settings, variant_table)",
            Some("roads") => {
                "none of these faces is a road (road_keywords in seamless_settings), or its texture already follows it"
            }
            Some("overlays") if cfg.overlays.types.iter().all(|t| t.materials.is_empty()) => {
                "no overlay type has a material: list some in seamless_settings, overlay_types"
            }
            Some("overlays") => {
                "no place fits the overlay types (slope, size, distance, or the map's overlay budget is used up)"
            }
            Some("blend") => {
                if let Some(b) = self.blend.as_ref().filter(|b| !b.plain.is_empty()) {
                    let names: Vec<&str> = b.plain.iter().map(|p| p.0.as_str()).collect();
                    return Some(format!(
                        "{}: plain material (one texture, so a painted blend has no effect on it), and no mounted blend \
                         material uses its texture. Add a WorldVertexTransition material with that texture as \
                         $basetexture, or mount content that has one, or use the variants or quick fix",
                        names.join(", ")
                    ));
                }
                "none of these displacements uses a blend material, so there is no second texture to mix in"
            }
            _ => "nothing to change on these faces",
        };
        Some(text.to_owned())
    }
}

/// CSEET: ground that keeps its material next to ground that is swapped: the mix fades out towards it.
#[derive(Default)]
struct Kept(HashMap<[i64; 3], Vec<DVec3>>);

impl Kept {
    fn cell(p: DVec3) -> [i64; 3] {
        let c = (p / SWAP_FADE).floor();
        [c.x as i64, c.y as i64, c.z as i64]
    }

    fn add(&mut self, p: DVec3) {
        self.0.entry(Self::cell(p)).or_default().push(p);
    }

    /// 0 on kept ground, 1 from [`SWAP_FADE`] units away.
    fn fade(&self, p: DVec3) -> f64 {
        let c = Self::cell(p);
        let mut near = SWAP_FADE;
        for i in 0..27 {
            let k = [c[0] + i % 3 - 1, c[1] + i / 3 % 3 - 1, c[2] + i / 9 - 1];
            for q in self.0.get(&k).into_iter().flatten() {
                near = near.min(p.distance(*q));
            }
        }
        let t = near / SWAP_FADE;
        t * t * (3.0 - 2.0 * t)
    }
}

fn border(row: usize, k: usize) -> bool {
    row > 0 && (k < row || k >= row * (row - 1) || k % row == 0 || k % row == row - 1)
}

/// CSEET: how much of the other texture shows at a point of swapped ground.
fn swap_mix(p: DVec3, cfg: &TilingConfig) -> f64 {
    let t = ((world_noise(p, cfg.wavelength, cfg.seed) - 0.28) / 0.44).clamp(0.0, 1.0);
    SWAP_MIX.0 + (SWAP_MIX.1 - SWAP_MIX.0) * t * t * (3.0 - 2.0 * t)
}

/// CSEET: the blend fix. Real blend materials: world noise on top of the painted alphas. Plain materials: the
/// swap from [`TilingConfig::blend`] with smooth noise around the side that shows the old texture. Both are
/// functions of the world position, so neighbours still match along their edges.
fn plan_blend(doc: &Document, cfg: &TilingConfig, only: Option<&HashSet<FaceRef>>) -> (Vec<(Id, Solid)>, BlendReport) {
    let mut rep = BlendReport::default();
    let wanted = |f: FaceRef| only.is_none_or(|o| o.contains(&f));
    let swap_of = |material: &str| match cfg.blend.get(material) {
        Some(BlendUse::Plain(s)) => s.as_ref(),
        _ => None,
    };
    // Edge points of the displacements that are swapped, then those of the others that touch them.
    let key = |p: DVec3| [p.x.round() as i64, p.y.round() as i64, p.z.round() as i64];
    let mut edges: HashSet<[i64; 3]> = HashSet::new();
    let mut kept = Kept::default();
    for pass in 0..2 {
        for node in doc.scene.solids.values() {
            for (i, side) in node.solid.sides.iter().enumerate() {
                let Some(mesh) = node.disp_mesh(i) else { continue };
                let swapped = wanted(FaceRef::new(node.solid.id, i)) && swap_of(&side.material).is_some();
                if swapped != (pass == 0) {
                    continue;
                }
                for (_, p) in mesh.positions.iter().enumerate().filter(|(k, _)| border(mesh.row_len, *k)) {
                    if pass == 0 {
                        edges.insert(key(*p));
                    } else if edges.contains(&key(*p)) {
                        kept.add(*p);
                    }
                }
            }
        }
        if edges.is_empty() {
            break;
        }
    }
    let mut out = Vec::new();
    let mut swapped: HashMap<(String, String), usize> = HashMap::new();
    let mut plain: HashMap<String, usize> = HashMap::new();
    for node in doc.scene.solids.values() {
        let mut solid: Option<Solid> = None;
        for (i, side) in node.solid.sides.iter().enumerate() {
            if !wanted(FaceRef::new(node.solid.id, i)) {
                continue;
            }
            let (Some(d), Some(mesh)) = (side.disp.as_deref(), node.disp_mesh(i)) else { continue };
            if let Some(swap) = swap_of(&side.material) {
                let s = solid.get_or_insert_with(|| node.solid.clone());
                let Some(x) = s.sides.get_mut(i) else { continue };
                x.material.clone_from(&swap.material);
                for (axis, r) in [&mut x.uaxis, &mut x.vaxis].into_iter().zip(swap.size_ratio) {
                    axis.scale /= r;
                    axis.shift *= r;
                }
                if let Some(d) = x.disp.as_mut() {
                    d.alphas = mesh
                        .positions
                        .iter()
                        .map(|p| {
                            let mix = swap_mix(*p, cfg) * kept.fade(*p);
                            (255.0 * if swap.second { 1.0 - mix } else { mix }).round()
                        })
                        .collect();
                }
                *swapped.entry((side.material.clone(), swap.material.clone())).or_default() += 1;
                continue;
            }
            let real = match cfg.blend.get(&side.material) {
                Some(u) => *u == BlendUse::Real,
                None => blends(&side.material, &d.alphas),
            };
            if !real {
                *plain.entry(side.material.clone()).or_default() += 1;
                continue;
            }
            let alphas: Vec<f64> = mesh
                .base_positions
                .iter()
                .enumerate()
                .map(|(k, p)| {
                    let old = d.alphas.get(k).copied().filter(|a| a.is_finite()).unwrap_or(0.0).clamp(0.0, 255.0);
                    let swing = (world_noise(*p, cfg.wavelength, cfg.seed) - 0.5) * 2.0 * BLEND_SWING;
                    (old + swing).round().clamp(0.0, 255.0)
                })
                .collect();
            if alphas == d.alphas {
                continue;
            }
            let s = solid.get_or_insert_with(|| node.solid.clone());
            if let Some(d) = s.sides[i].disp.as_mut() {
                d.alphas = alphas;
                rep.varied += 1;
            }
        }
        out.extend(solid.map(|s| (node.solid.id, s)));
    }
    rep.swapped = swapped.into_iter().map(|((a, b), n)| (a, b, n)).collect();
    rep.swapped.sort();
    rep.plain = plain.into_iter().collect();
    rep.plain.sort();
    (out, rep)
}

impl TilingReport {
    fn of_blend(b: BlendReport) -> Self {
        let n = b.varied + b.swapped.iter().map(|s| s.2).sum::<usize>();
        Self { fix: Some("blend"), changed_faces: n, blend: Some(b), ..Self::default() }
    }
}

impl Document {
    /// CSEET: breaks up visible tiling with smooth noise in the texture blend (one undo step).
    pub fn apply_blend_noise(&mut self, cfg: &TilingConfig, only: Option<&[FaceRef]>) -> EditResult<TilingReport> {
        let only: Option<HashSet<FaceRef>> = only.map(|v| v.iter().copied().collect());
        let (ups, b) = plan_blend(self, cfg, only.as_ref());
        let rep = TilingReport::of_blend(b);
        if ups.is_empty() {
            return Ok(rep);
        }
        self.tx(BLEND_NOISE_LABEL, |doc| {
            let objs: Vec<ObjRef> = ups.iter().map(|(id, _)| ObjRef::Solid(*id)).collect();
            doc.update_solids(ups);
            doc.tiling_visgroup(cfg, &objs)
        })?;
        Ok(rep)
    }

    fn tiling_visgroup(&mut self, cfg: &TilingConfig, objs: &[ObjRef]) -> EditResult<()> {
        if let Some(vg) = cfg.visgroup.as_deref().filter(|v| !v.trim().is_empty())
            && !objs.is_empty()
        {
            self.add_to_named_visgroup(vg, objs)?;
        }
        Ok(())
    }

    /// Matched-edge texture variants and blend variation from the variant table (one undo step).
    pub fn apply_variant_tiling(&mut self, cfg: &TilingConfig, only: Option<&[FaceRef]>) -> EditResult<TilingReport> {
        let only: Option<HashSet<FaceRef>> = only.map(|v| v.iter().copied().collect());
        let (ups, vrep) = plan_variants(self, cfg, only.as_ref());
        let mut rep = TilingReport { fix: Some("variants"), changed_faces: vrep.disp_blended + vrep.disp_variant + vrep.faces_variant, variants: Some(vrep), ..TilingReport::default() };
        if ups.is_empty() {
            rep.changed_faces = 0;
            return Ok(rep);
        }
        self.tx(VARIANT_TILING_LABEL, |doc| {
            let objs: Vec<ObjRef> = ups.iter().map(|(id, _)| ObjRef::Solid(*id)).collect();
            doc.update_solids(ups);
            doc.tiling_visgroup(cfg, &objs)
        })?;
        Ok(rep)
    }

    /// The road chain solver: rigid centreline projections and, with a variant table, variant sequencing on
    /// tile lines. Only material, uaxis and vaxis change (one undo step).
    pub fn apply_road_solver(&mut self, cfg: &TilingConfig, only: Option<&[FaceRef]>) -> EditResult<TilingReport> {
        let only: Option<HashSet<FaceRef>> = only.map(|v| v.iter().copied().collect());
        let (edits, rrep) = plan_roads(self, cfg, only.as_ref());
        let mut by_solid: HashMap<Id, Solid> = HashMap::new();
        let mut n = 0;
        for e in &edits {
            let Some(node) = self.scene.solids.get(&e.face.solid) else { continue };
            let s = by_solid.entry(e.face.solid).or_insert_with(|| node.solid.clone());
            let Some(side) = s.sides.get_mut(e.face.side) else { continue };
            if side.material == e.material && side.uaxis == e.u && side.vaxis == e.v {
                continue;
            }
            side.material.clone_from(&e.material);
            side.uaxis = e.u;
            side.vaxis = e.v;
            side.rotation = 0.0;
            n += 1;
        }
        let rep = TilingReport { fix: Some("roads"), changed_faces: n, roads: Some(rrep), ..TilingReport::default() };
        if n == 0 {
            return Ok(rep);
        }
        self.tx(ROAD_SOLVER_LABEL, |doc| {
            let ups: Vec<(Id, Solid)> = by_solid.into_iter().collect();
            let objs: Vec<ObjRef> = ups.iter().map(|(id, _)| ObjRef::Solid(*id)).collect();
            doc.update_solids(ups);
            doc.tiling_visgroup(cfg, &objs)
        })?;
        Ok(rep)
    }

    /// Seeded info_overlays on roads and slopes within the overlay budget (one undo step).
    pub fn apply_tiling_overlays(&mut self, cfg: &TilingConfig, only: Option<&[FaceRef]>) -> EditResult<TilingReport> {
        let only: Option<HashSet<FaceRef>> = only.map(|v| v.iter().copied().collect());
        let (placed, orep) = plan_overlays(self, cfg, only.as_ref());
        let rep = TilingReport { fix: Some("overlays"), changed_faces: 0, overlays: Some(orep), ..TilingReport::default() };
        if placed.is_empty() {
            return Ok(rep);
        }
        let prof = cfg.overlays.clone();
        self.tx(TILING_OVERLAYS_LABEL, |doc| {
            let mut objs = Vec::new();
            for c in &placed {
                let t = &prof.types[c.ty];
                let (su0, su1) = if c.flip { ("1", "0") } else { ("0", "1") };
                let kv = |k: &str, v: String| (k.to_owned(), v);
                let keys = vec![
                    kv("angles", "0 0 0".to_owned()),
                    kv("BasisNormal", v3(c.n)),
                    kv("BasisOrigin", v3(c.o)),
                    kv("BasisU", v3(c.u)),
                    kv("BasisV", v3(c.v)),
                    kv("StartU", su0.to_owned()),
                    kv("EndU", su1.to_owned()),
                    kv("StartV", "0".to_owned()),
                    kv("EndV", "1".to_owned()),
                    kv("fademindist", format!("{}", t.fade.0)),
                    kv("fademaxdist", format!("{}", t.fade.1)),
                    kv("material", c.mat.clone()),
                    kv("RenderOrder", t.render_order.to_string()),
                    kv("sides", c.sides.iter().map(ToString::to_string).collect::<Vec<_>>().join(" ")),
                    kv("uv0", v3(DVec3::new(-c.hu, -c.hv, 0.0))),
                    kv("uv1", v3(DVec3::new(-c.hu, c.hv, 0.0))),
                    kv("uv2", v3(DVec3::new(c.hu, c.hv, 0.0))),
                    kv("uv3", v3(DVec3::new(c.hu, -c.hv, 0.0))),
                ];
                let id = doc.create_point_entity("info_overlay", c.o, &keys)?;
                objs.push(ObjRef::Entity(id));
            }
            doc.tiling_visgroup(cfg, &objs)
        })?;
        Ok(TilingReport { overlays: rep.overlays.map(|mut o| {
            o.placed = placed.len();
            o
        }), ..rep })
    }

    /// What a tiling fix would do, without changing the map (dry run).
    pub fn tiling_dry_run(&self, fix: TilingFix, cfg: &TilingConfig, only: Option<&[FaceRef]>) -> TilingReport {
        let only: Option<HashSet<FaceRef>> = only.map(|v| v.iter().copied().collect());
        match fix {
            TilingFix::Variants => {
                let (_, v) = plan_variants(self, cfg, only.as_ref());
                TilingReport { fix: Some("variants"), changed_faces: v.disp_blended + v.disp_variant + v.faces_variant, variants: Some(v), ..TilingReport::default() }
            }
            TilingFix::Roads => {
                let (e, r) = plan_roads(self, cfg, only.as_ref());
                TilingReport { fix: Some("roads"), changed_faces: e.len(), roads: Some(r), ..TilingReport::default() }
            }
            TilingFix::Overlays => {
                let (_, o) = plan_overlays(self, cfg, only.as_ref());
                TilingReport { fix: Some("overlays"), overlays: Some(o), ..TilingReport::default() }
            }
            TilingFix::Blend => TilingReport::of_blend(plan_blend(self, cfg, only.as_ref()).1),
            TilingFix::Quick => TilingReport { fix: Some("quick"), changed_faces: only.map_or(0, |o| o.len()), ..TilingReport::default() },
        }
    }

    /// The chooser of the `terrain_tiling` fix: variant tiling, the road solver, overlays, or the quick
    /// rotate / offset of the group.
    pub fn fix_terrain_tiling(&mut self, problem: &Problem, fix: TilingFix, cfg: &TilingConfig) -> EditResult<TilingReport> {
        if problem.code != "terrain_tiling" {
            return Err(EditError::Invalid("not a terrain_tiling problem".to_owned()));
        }
        match fix {
            TilingFix::Variants => self.apply_variant_tiling(cfg, Some(&problem.faces)),
            TilingFix::Roads => self.apply_road_solver(cfg, Some(&problem.faces)),
            TilingFix::Overlays => self.apply_tiling_overlays(cfg, Some(&problem.faces)),
            TilingFix::Blend => self.apply_blend_noise(cfg, Some(&problem.faces)),
            TilingFix::Quick => {
                let n = self.vary_texture_alignment(&problem.faces, crate::repair_ids::clock_seed().wrapping_add(cfg.seed))?;
                Ok(TilingReport { fix: Some("quick"), changed_faces: n, ..TilingReport::default() })
            }
        }
    }
}
