//! CSEET: map integrity and terrain checks ported from the Map Audit Tool.
//!
//! These add to the checks Hammer Pro already had (duplicate object and face ids, invalid solids,
//! `disp_not_quad`, missing output and parent targets): broken `dispinfo` data, side planes that build no
//! face, parent loops and ambiguous parents, and terrain where one material tiles the same way across many
//! neighbouring displacements with the texture lined up on the displacement grid.

use std::collections::{HashMap, HashSet};

use glam::DVec3;
use hp_geom::FaceGeom;
use hp_vmf::Side;

use super::checks::{Materials, face_problem, problem};
use super::snapshot::MapSnapshot;
use crate::Id;
use crate::problems::{Problem, Severity, parent_name};
use crate::scene::Owner;
use crate::selection::{FaceRef, ObjRef};

/// How far (units) a displacement's `startposition` may be from the nearest corner of its face.
pub const DISP_START_TOLERANCE: f64 = 1.0;
/// Fewest neighbouring displacements with the same material and texture alignment reported as tiling.
pub const TILING_MIN_FACES: usize = 8;
/// Smallest total face area (square units) reported as tiling: 2048 x 2048.
pub const TILING_MIN_AREA: f64 = 2048.0 * 2048.0;

/// What is wrong with the `dispinfo` of a displacement face whose face and power are otherwise usable
/// (faces without 4 corners or with a bad power are `disp_not_quad`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DispMismatch {
    /// A row array does not hold `(2^power + 1)^2` values (or the triangle tags `2 * (2^power)^2`).
    Rows,
    /// A value is NaN or infinite.
    NotFinite,
    /// `startposition` is not on a corner of the face.
    Start,
}

pub fn disp_mismatch(side: &Side, face: Option<&FaceGeom>) -> Option<DispMismatch> {
    let d = side.disp.as_ref()?;
    if !(1..=4).contains(&d.power) {
        return None;
    }
    let face = face.filter(|f| f.vertices.len() == 4)?;
    let n = d.row_len();
    let count = n * n;
    let tris = 2 * (n - 1) * (n - 1);
    let bad_len = |len: usize, want: usize| len != 0 && len != want;
    if bad_len(d.normals.len(), count)
        || bad_len(d.distances.len(), count)
        || bad_len(d.offsets.len(), count)
        || bad_len(d.offset_normals.len(), count)
        || bad_len(d.alphas.len(), count)
        || bad_len(d.triangle_tags.len(), tris)
    {
        return Some(DispMismatch::Rows);
    }
    let finite = d.start_position.is_finite()
        && d.elevation.is_finite()
        && d.normals.iter().all(|v| v.is_finite())
        && d.distances.iter().all(|x| x.is_finite())
        && d.offsets.iter().all(|v| v.is_finite())
        && d.offset_normals.iter().all(|v| v.is_finite())
        && d.alphas.iter().all(|x| x.is_finite());
    if !finite {
        return Some(DispMismatch::NotFinite);
    }
    let near = face.vertices.iter().map(|v| v.distance(d.start_position)).fold(f64::INFINITY, f64::min);
    (near > DISP_START_TOLERANCE).then_some(DispMismatch::Start)
}

pub(crate) fn check_integrity(snap: &MapSnapshot, mats: &mut Materials<'_>, out: &mut Vec<Problem>) {
    check_disp_mismatch(snap, out);
    check_unused_planes(snap, out);
    check_parents(snap, out);
    check_terrain_tiling(snap, mats, out);
    check_disp_joins(snap, out);
}

/// Most `disp_unlinked_join` problems listed (one per cluster of joins).
const MAX_JOIN_PROBLEMS: usize = 200;

/// CSEET: displacement joins meant to meet that vbsp will not link (offset bases, uneven T-junctions,
/// partial rows, near misses), and open cracks on linked joins, grouped by connected cluster.
fn check_disp_joins(snap: &MapSnapshot, out: &mut Vec<Problem>) {
    use crate::seamless::SewConfig;
    use crate::seamless::model::{patch_from_mesh, survey, unlinked_join};
    let mut patches = Vec::new();
    for s in &snap.solids {
        for (i, x) in s.sides.iter().enumerate() {
            if !x.disp {
                continue;
            }
            let Some(Some(mesh)) = s.disp_meshes.get(i) else { continue };
            if let Some(p) = patch_from_mesh(
                s.id,
                i,
                u32::from(x.disp_power),
                snap.material_display(x.material),
                mesh,
                s.owner != Owner::World,
            ) {
                patches.push(p);
            }
        }
    }
    if patches.len() < 2 {
        return;
    }
    let cfg = SewConfig::default();
    let sv = survey(&patches, &cfg);
    let mut parent: Vec<usize> = (0..patches.len()).collect();
    let mut flagged: Vec<(usize, &'static str, f64)> = Vec::new();
    for (k, j) in sv.joins.iter().enumerate() {
        let sp = patches[j.a].spacing().min(patches[j.b].spacing());
        let crack = j.class.linkable() && !j.sewn && j.gap_max <= cfg.ledge * sp;
        if unlinked_join(j, &patches) || crack {
            flagged.push((k, if crack { "open" } else { j.class.name() }, j.gap_max));
            let (a, b) = (find_root(&mut parent, j.a), find_root(&mut parent, j.b));
            if a != b {
                parent[b] = a;
            }
        }
    }
    let mut clusters: HashMap<usize, Vec<(usize, &'static str, f64)>> = HashMap::new();
    for f in flagged {
        let r = find_root(&mut parent, sv.joins[f.0].a);
        clusters.entry(r).or_default().push(f);
    }
    let mut list: Vec<Vec<(usize, &'static str, f64)>> = clusters.into_values().collect();
    list.sort_by_key(|c| (std::cmp::Reverse(c.len()), c[0].0));
    for c in list.into_iter().take(MAX_JOIN_PROBLEMS) {
        let mut faces: Vec<FaceRef> = Vec::new();
        let mut kinds: Vec<&str> = Vec::new();
        let mut gap = 0.0f64;
        for &(k, kind, g) in &c {
            let j = &sv.joins[k];
            for p in [&patches[j.a], &patches[j.b]] {
                let f = FaceRef::new(p.solid, p.side);
                if !faces.contains(&f) {
                    faces.push(f);
                }
            }
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
            gap = gap.max(g);
        }
        kinds.sort_unstable();
        let kinds = kinds.join(", ");
        let n = c.len();
        out.push(
            face_problem(
                Severity::Warning,
                "disp_unlinked_join",
                format!(
                    "{n} displacement joins meant to meet are not linked by vbsp or are open ({kinds}, gap up to {gap:.1} units): lighting breaks and cracks can show; Smart Seamless can snap, re-patch or sew them"
                ),
                faces,
                true,
            )
            .with_args(vec![n.to_string(), kinds, format!("{gap:.1}")]),
        );
    }
}

fn check_disp_mismatch(snap: &MapSnapshot, out: &mut Vec<Problem>) {
    let mut broken = Vec::new();
    let mut start = Vec::new();
    for s in &snap.solids {
        for &(i, m) in &*s.disp_mismatch {
            let f = FaceRef::new(s.id, i as usize);
            if m == DispMismatch::Start {
                start.push(f);
            } else {
                broken.push(f);
            }
        }
    }
    if !broken.is_empty() {
        out.push(face_problem(
            Severity::Error,
            "disp_info_mismatch",
            format!(
                "{} displacements have dispinfo data that does not match their power (wrong row count, or values that are not numbers)",
                broken.len()
            ),
            broken,
            false,
        ));
    }
    if !start.is_empty() {
        out.push(face_problem(
            Severity::Warning,
            "disp_start_mismatch",
            format!(
                "{} displacements have a start position that is not a corner of their face: the compiler picks the nearest corner, which can turn the displacement",
                start.len()
            ),
            start,
            true,
        ));
    }
}

fn check_unused_planes(snap: &MapSnapshot, out: &mut Vec<Problem>) {
    let mut faces = Vec::new();
    for s in &snap.solids {
        if !s.geom.valid {
            continue;
        }
        for i in 0..s.sides.len() {
            if s.dup_planes.contains(&(i as u16)) || s.disp_bad.contains(&(i as u16)) {
                continue;
            }
            if s.geom.face_for_side(i).is_none() {
                faces.push(FaceRef::new(s.id, i));
            }
        }
    }
    if !faces.is_empty() {
        out.push(face_problem(
            Severity::Warning,
            "solid_unused_plane",
            format!(
                "{} faces lie outside their solid and build no polygon: the solid is not the convex shape its planes describe",
                faces.len()
            ),
            faces,
            true,
        ));
    }
}

fn check_parents(snap: &MapSnapshot, out: &mut Vec<Problem>) {
    let mut by_name: HashMap<String, Vec<Id>> = HashMap::new();
    let mut parent_of: HashMap<Id, String> = HashMap::new();
    let mut names_of: HashMap<Id, String> = HashMap::new();
    let mut class_of: HashMap<Id, &str> = HashMap::new();
    for r in &snap.entities {
        let e = &r.entity;
        class_of.insert(e.id, e.classname.as_str());
        if let Some(n) = e.get("targetname").map(str::trim).filter(|n| !n.is_empty()) {
            by_name.entry(n.to_ascii_lowercase()).or_default().push(e.id);
            names_of.insert(e.id, n.to_owned());
        }
        if let Some(p) = e.get("parentname").map(parent_name).filter(|p| !p.is_empty() && !p.starts_with('!')) {
            parent_of.insert(e.id, p.to_ascii_lowercase());
        }
    }
    let mut ids: Vec<Id> = parent_of.keys().copied().collect();
    ids.sort_unstable();
    let mut reported: HashSet<Id> = HashSet::new();
    let mut ambiguous: Vec<(Id, String, usize)> = Vec::new();
    for &start in &ids {
        if let Some(name) = parent_of.get(&start)
            && let Some(list) = by_name.get(name)
            && list.len() > 1
        {
            ambiguous.push((start, name.clone(), list.len()));
        }
        if reported.contains(&start) {
            continue;
        }
        // Follow the first entity of each name, as the engine does.
        let mut path: Vec<Id> = vec![start];
        let mut cur = start;
        while let Some(next) = parent_of.get(&cur).and_then(|n| by_name.get(n)).and_then(|l| l.first().copied()) {
            if let Some(pos) = path.iter().position(|&x| x == next) {
                let cycle: Vec<Id> = path[pos..].to_vec();
                if cycle.iter().all(|c| !reported.contains(c)) {
                    reported.extend(cycle.iter().copied());
                    let names: Vec<String> =
                        cycle.iter().map(|c| names_of.get(c).cloned().unwrap_or_else(|| c.to_string())).collect();
                    let chain = format!("{} -> {}", names.join(" -> "), names[0]);
                    out.push(
                        problem(
                            Severity::Error,
                            "parent_cycle",
                            format!("Entities are parented in a loop: {chain}"),
                            cycle.iter().map(|&c| ObjRef::Entity(c)).collect(),
                            true,
                        )
                        .with_args(vec![chain]),
                    );
                }
                break;
            }
            if path.len() > 4096 {
                break;
            }
            path.push(next);
            cur = next;
        }
    }
    for (id, name, n) in ambiguous {
        let class = class_of.get(&id).copied().unwrap_or("");
        out.push(
            problem(
                Severity::Warning,
                "parent_ambiguous",
                format!(
                    "Entity {id} ({class}) is parented to \"{name}\", a name {n} entities share: the game uses only one"
                ),
                vec![ObjRef::Entity(id)],
                false,
            )
            .with_args(vec![id.to_string(), class.to_owned(), name, n.to_string()]),
        );
    }
}

/// The texture settings that must match for neighbouring displacements to tile as one surface.
pub(crate) fn tiling_key(material: &str, u: &hp_vmf::TexAxis, v: &hp_vmf::TexAxis) -> String {
    let q = |x: f64, k: f64| (x * k).round() as i64;
    let ax = |a: &hp_vmf::TexAxis| {
        format!(
            "{} {} {} {} {}",
            q(a.axis.x, 1e3),
            q(a.axis.y, 1e3),
            q(a.axis.z, 1e3),
            q(a.scale, 1e4),
            q(a.shift, 10.0)
        )
    };
    format!("{}|{}|{}", material.to_ascii_lowercase(), ax(u), ax(v))
}

/// Whether the texture's U axis runs along an edge of the face: the texture repeats in step with the
/// displacement grid, which is what makes tiling read as a pattern. A rotated texture does not.
pub(crate) fn grid_aligned(corners: &[DVec3], u: DVec3) -> bool {
    let u = u.normalize_or_zero();
    (0..corners.len()).any(|i| {
        let e = (corners[(i + 1) % corners.len()] - corners[i]).normalize_or_zero();
        e.dot(u).abs() > 0.999
    })
}

/// CSEET: a blend that varies this much inside one displacement (standard deviation of its alphas, 0 to 1) breaks
/// the repeat: the two textures of the material mix differently everywhere.
const BLEND_VARIES: f64 = 10.0 / 255.0;

pub(crate) fn blend_varies(alphas: &[f64]) -> bool {
    if alphas.is_empty() {
        return false;
    }
    let n = alphas.len() as f64;
    let mean = alphas.iter().sum::<f64>() / n;
    alphas.iter().map(|a| (a - mean) * (a - mean)).sum::<f64>() / n > BLEND_VARIES * BLEND_VARIES
}

fn find_root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

fn check_terrain_tiling(snap: &MapSnapshot, mats: &mut Materials<'_>, out: &mut Vec<Problem>) {
    struct Disp {
        face: FaceRef,
        area: f64,
        material: u32,
        lo: DVec3,
        hi: DVec3,
        aligned: bool,
    }
    let mut disps: Vec<Disp> = Vec::new();
    let mut corners: HashMap<(String, [i64; 3]), Vec<usize>> = HashMap::new();
    for s in snap.solids.iter().filter(|s| s.owner == Owner::World) {
        for (i, x) in s.sides.iter().enumerate() {
            if !x.disp {
                continue;
            }
            let facts = mats.facts(x.material);
            if facts.missing || facts.tool.is_some() || facts.water {
                continue;
            }
            let Some(face) = s.geom.face_for_side(i).filter(|f| f.vertices.len() == 4) else { continue };
            let key = tiling_key(snap.material_key(x.material), &x.uaxis, &x.vaxis);
            let idx = disps.len();
            let (mut lo, mut hi) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
            for v in &face.vertices {
                lo = lo.min(*v);
                hi = hi.max(*v);
                let c = [v.x.round() as i64, v.y.round() as i64, v.z.round() as i64];
                corners.entry((key.clone(), c)).or_default().push(idx);
            }
            // CSEET: painted alpha only shows on a material that really blends.
            let varied = facts.blends(snap.material_key(x.material))
                && s.disp_meshes.get(i).and_then(|m| m.as_ref()).is_some_and(|m| blend_varies(&m.alphas));
            let aligned = !varied && grid_aligned(&face.vertices, x.uaxis.axis);
            disps.push(Disp { face: FaceRef::new(s.id, i), area: face.area(), material: x.material, lo, hi, aligned });
        }
    }
    if disps.len() < TILING_MIN_FACES {
        return;
    }
    let mut parent: Vec<usize> = (0..disps.len()).collect();
    for list in corners.values() {
        for w in list.windows(2) {
            let (a, b) = (find_root(&mut parent, w[0]), find_root(&mut parent, w[1]));
            if a != b {
                parent[b] = a;
            }
        }
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..disps.len() {
        let r = find_root(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }
    let mut found: Vec<Vec<usize>> = groups
        .into_values()
        .filter(|g| {
            g.len() >= TILING_MIN_FACES
                && g.iter().map(|&i| disps[i].area).sum::<f64>() >= TILING_MIN_AREA
                && g.iter().filter(|&&i| disps[i].aligned).count() * 2 >= g.len()
        })
        .collect();
    for g in &mut found {
        g.sort_by_key(|&i| (disps[i].face.solid, disps[i].face.side));
    }
    found.sort_by_key(|g| (std::cmp::Reverse(g.len()), disps[g[0]].face.solid));
    for g in found {
        let faces: Vec<FaceRef> = g.iter().map(|&i| disps[i].face).collect();
        let (mut lo, mut hi) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
        for &i in &g {
            lo = lo.min(disps[i].lo);
            hi = hi.max(disps[i].hi);
        }
        let size = hi - lo;
        let material = snap.material_display(disps[g[0]].material).to_owned();
        let extent = format!("{:.0} x {:.0}", size.x, size.y);
        let count = faces.len();
        out.push(
            face_problem(
                Severity::Info,
                "terrain_tiling",
                format!(
                    "{count} neighbouring displacements ({extent} units) use {material} with the same texture scale and alignment, so its tiling repeats in plain view: rotate or offset the texture, or add blend variation"
                ),
                faces,
                true,
            )
            .with_args(vec![material, count.to_string(), extent]),
        );
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn disp_mismatch_reasons() {
        let face = FaceGeom {
            side_index: 0,
            plane: hp_geom::Plane { normal: DVec3::Z, dist: 0.0 },
            vertices: vec![
                DVec3::ZERO,
                DVec3::new(0.0, 64.0, 0.0),
                DVec3::new(64.0, 64.0, 0.0),
                DVec3::new(64.0, 0.0, 0.0),
            ],
        };
        let mut side =
            Side { disp: Some(Box::new(hp_vmf::DispInfo::new_flat(2, DVec3::ZERO, DVec3::Z))), ..Side::default() };
        assert_eq!(disp_mismatch(&side, Some(&face)), None);
        assert_eq!(disp_mismatch(&side, None), None);
        side.disp.as_mut().unwrap().start_position = DVec3::new(32.0, 32.0, 0.0);
        assert_eq!(disp_mismatch(&side, Some(&face)), Some(DispMismatch::Start));
        side.disp.as_mut().unwrap().start_position = DVec3::new(64.0, 0.0, 0.5);
        assert_eq!(disp_mismatch(&side, Some(&face)), None);
        side.disp.as_mut().unwrap().alphas[3] = f64::NAN;
        assert_eq!(disp_mismatch(&side, Some(&face)), Some(DispMismatch::NotFinite));
        side.disp.as_mut().unwrap().distances.pop();
        assert_eq!(disp_mismatch(&side, Some(&face)), Some(DispMismatch::Rows));
        side.disp = None;
        assert_eq!(disp_mismatch(&side, Some(&face)), None);
    }

    #[test]
    fn a_blend_varies_in_mesh_alphas_of_0_to_1() {
        let mesh = |a: &[f64]| a.iter().map(|x| x / 255.0).collect::<Vec<f64>>();
        assert!(blend_varies(&mesh(&[0.0, 60.0, 20.0, 80.0])));
        assert!(!blend_varies(&mesh(&[100.0, 104.0, 98.0, 101.0])));
        assert!(!blend_varies(&[]));
    }

    #[test]
    fn tiling_keys() {
        let u = hp_vmf::TexAxis { axis: DVec3::X, shift: 0.0, scale: 0.25 };
        let v = hp_vmf::TexAxis { axis: DVec3::NEG_Y, shift: 0.0, scale: 0.25 };
        assert_eq!(tiling_key("Nature/Grass", &u, &v), tiling_key("nature/grass", &u, &v));
        let v2 = hp_vmf::TexAxis { shift: 12.0, ..v };
        assert_ne!(tiling_key("nature/grass", &u, &v), tiling_key("nature/grass", &u, &v2));
    }
}
