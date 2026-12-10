//! CSEET: live problem checks ported from the Map Audit Tool (luxel audit, texture seams, displacement
//! sewing, level transitions). Every rule here is generic: it reads only the map itself, no game assets.

use std::collections::{HashMap, HashSet};

use glam::DVec3;
use hp_vmf::TexAxis;

use super::checks::{Materials, face_problem, problem};
use super::snapshot::MapSnapshot;
use crate::problems::{Problem, Severity};
use crate::selection::{FaceRef, ObjRef};

/// Faces at least this big (square units) with a lightmap scale finer than `FINE_SCALE` are reported.
pub const FINE_FACE_AREA: f64 = 256.0 * 256.0;
/// Lightmap scales below this are "very fine" (the Map Audit Tool's luxel optimiser never assigns them).
pub const FINE_SCALE: i32 = 8;
const SNAP: f64 = 0.05;
/// Texture seams along a shared edge shorter than this (units) are not reported: on such a strip the
/// texture break is a few texels at most and hard to see.
pub const MIN_SEAM_EDGE: f64 = 16.0;

fn poly_area(p: &[DVec3]) -> f64 {
    let mut s = DVec3::ZERO;
    for i in 1..p.len().saturating_sub(1) {
        s += (p[i] - p[0]).cross(p[i + 1] - p[0]);
    }
    s.length() * 0.5
}

fn key(p: DVec3) -> (i64, i64, i64) {
    ((p.x / SNAP).round() as i64, (p.y / SNAP).round() as i64, (p.z / SNAP).round() as i64)
}

fn edge_key(a: DVec3, b: DVec3) -> ((i64, i64, i64), (i64, i64, i64)) {
    let (a, b) = (key(a), key(b));
    if a <= b { (a, b) } else { (b, a) }
}

/// Lightmap cost offenders (Map Audit Tool luxel audit): a big lightmapped face with a very fine lightmap
/// scale costs many luxels (lightmap memory, compile time). The Lightmaps limit lists the biggest faces by
/// luxels; this names the ones whose scale was set finer than 8 on a face of at least 256x256 units.
pub(crate) fn check_lightmap_scales(snap: &MapSnapshot, mats: &mut Materials<'_>, out: &mut Vec<Problem>) {
    let mut hits: Vec<(u32, FaceRef)> = Vec::new();
    for s in &snap.solids {
        if !s.geom.valid || !snap.is_visible(ObjRef::Solid(s.id)) {
            continue;
        }
        for f in &s.geom.faces {
            let Some(side) = s.sides.get(f.side_index) else { continue };
            if side.lightmap_scale <= 0 || side.lightmap_scale >= FINE_SCALE || !mats.facts(side.material).lightmapped()
            {
                continue;
            }
            if poly_area(&f.vertices) >= FINE_FACE_AREA {
                hits.push((side.luxels, FaceRef { solid: s.id, side: f.side_index }));
            }
        }
    }
    if hits.is_empty() {
        return;
    }
    hits.sort_by_key(|h| std::cmp::Reverse(h.0));
    let n = hits.len();
    let luxels: u64 = hits.iter().map(|h| u64::from(h.0)).sum();
    out.push(
        face_problem(
            Severity::Warning,
            "lightmap_fine_large",
            format!(
                "{n} large faces (256x256 units or more) use a lightmap scale finer than {FINE_SCALE}: about {luxels} luxels. \
                 Use 16 or coarser unless the shadow detail is needed"
            ),
            hits.into_iter().map(|h| h.1).collect(),
            false,
        )
        .with_args(vec![n.to_string(), luxels.to_string()]),
    );
}

fn same_axis(a: &TexAxis, b: &TexAxis) -> bool {
    match (a.axis.try_normalize(), b.axis.try_normalize()) {
        (Some(x), Some(y)) => x.dot(y) > 0.9999 && (a.scale - b.scale).abs() <= 1e-4 * a.scale.abs().max(1e-6),
        _ => false,
    }
}

/// Texture coordinate (texels) of `p` along one axis.
fn texel(p: DVec3, a: &TexAxis) -> f64 {
    let n = a.axis.try_normalize().unwrap_or(DVec3::X);
    if a.scale.abs() < 1e-9 { 0.0 } else { p.dot(n) / a.scale + a.shift }
}

/// Off by more than half a texel from any multiple of 16 texels: misaligned whatever the texture size
/// (textures are at least 16 texels and a power of two, so a seamless shift differs by a multiple of 16).
fn misaligned(d: f64) -> bool {
    let r = d / 16.0;
    (r - r.round()).abs() * 16.0 > 0.5
}

/// Texture seams (Map Audit Tool seam audit, brush part): two coplanar faces with the same material that
/// share an edge, but whose texture does not continue across it (other rotation/scale, or a shift that
/// is not a whole number of texture repeats). Displacements are left out (their blends need the VMTs).
pub(crate) fn check_texture_seams(snap: &MapSnapshot, mats: &mut Materials<'_>, out: &mut Vec<Problem>) {
    struct F {
        solid: u32,
        side: usize,
        normal: DVec3,
        verts: Vec<DVec3>,
    }
    let mut faces: Vec<F> = Vec::new();
    let mut edges: HashMap<(u32, u64, ((i64, i64, i64), (i64, i64, i64))), Vec<usize>> = HashMap::new();
    for s in &snap.solids {
        if !s.geom.valid || !snap.is_visible(ObjRef::Solid(s.id)) {
            continue;
        }
        for f in &s.geom.faces {
            let Some(side) = s.sides.get(f.side_index) else { continue };
            if side.disp || f.vertices.len() < 3 {
                continue;
            }
            let facts = mats.facts(side.material);
            if facts.tool.is_some() || facts.water || facts.missing || facts.sky() {
                continue;
            }
            let i = faces.len();
            let n = f.vertices.len();
            for j in 0..n {
                let k = edge_key(f.vertices[j], f.vertices[(j + 1) % n]);
                edges.entry((side.material, side.plane, k)).or_default().push(i);
            }
            faces.push(F { solid: s.id, side: f.side_index, normal: f.plane.normal, verts: f.vertices.clone() });
        }
    }
    let by_id: HashMap<u32, usize> = snap.solids.iter().enumerate().map(|(i, s)| (s.id, i)).collect();
    let side_of = |f: &F| by_id.get(&f.solid).and_then(|&i| snap.solids[i].sides.get(f.side)).expect("side");
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    let mut bad: Vec<FaceRef> = Vec::new();
    let mut flagged: HashSet<usize> = HashSet::new();
    let mut pairs = 0usize;
    for ((_, _, (ka, kb)), list) in &edges {
        let d = DVec3::new((ka.0 - kb.0) as f64, (ka.1 - kb.1) as f64, (ka.2 - kb.2) as f64) * SNAP;
        if list.len() < 2 || d.length() < MIN_SEAM_EDGE {
            continue;
        }
        for a in 0..list.len() {
            for b in a + 1..list.len() {
                let (i, j) = (list[a].min(list[b]), list[a].max(list[b]));
                if i == j || faces[i].solid == faces[j].solid || !seen.insert((i, j)) {
                    continue;
                }
                let (fa, fb) = (&faces[i], &faces[j]);
                if fa.normal.dot(fb.normal) < 0.9999 {
                    continue;
                }
                let (sa, sb) = (side_of(fa), side_of(fb));
                let ok = same_axis(&sa.uaxis, &sb.uaxis)
                    && same_axis(&sa.vaxis, &sb.vaxis)
                    && fa.verts.iter().chain(&fb.verts).take(1).all(|p| {
                        !misaligned(texel(*p, &sa.uaxis) - texel(*p, &sb.uaxis))
                            && !misaligned(texel(*p, &sa.vaxis) - texel(*p, &sb.vaxis))
                    });
                if ok {
                    continue;
                }
                pairs += 1;
                for (k, f) in [(i, fa), (j, fb)] {
                    if flagged.insert(k) {
                        bad.push(FaceRef { solid: f.solid, side: f.side });
                    }
                }
            }
        }
    }
    if pairs > 0 {
        out.push(
            face_problem(
                Severity::Info,
                "texture_seam",
                format!(
                    "{pairs} pairs of side-by-side faces with the same material on the same plane do not continue the texture \
                     across their shared edge (different rotation/scale or offset). Fix with Texture Lock or Align"
                ),
                bad,
                false,
            )
            .with_args(vec![pairs.to_string()]),
        );
    }
}

/// Displacement sewing (Map Audit Tool seam tools, "mixed powers"): VBSP can only sew displacements that
/// share a full edge when both have the same power; otherwise the shared edge can show cracks/light seams.
pub(crate) fn check_disp_power_seams(snap: &MapSnapshot, out: &mut Vec<Problem>) {
    let mut edges: HashMap<((i64, i64, i64), (i64, i64, i64)), Vec<(u8, FaceRef)>> = HashMap::new();
    for s in &snap.solids {
        if !s.geom.valid || !snap.is_visible(ObjRef::Solid(s.id)) {
            continue;
        }
        for f in &s.geom.faces {
            let Some(side) = s.sides.get(f.side_index) else { continue };
            if !side.disp || f.vertices.len() != 4 {
                continue;
            }
            for j in 0..4 {
                edges
                    .entry(edge_key(f.vertices[j], f.vertices[(j + 1) % 4]))
                    .or_default()
                    .push((side.disp_power, FaceRef { solid: s.id, side: f.side_index }));
            }
        }
    }
    let mut faces: Vec<FaceRef> = Vec::new();
    let mut seen = HashSet::new();
    let mut pairs = 0usize;
    for list in edges.values() {
        if list.len() < 2 || list.iter().all(|x| x.0 == list[0].0) {
            continue;
        }
        pairs += 1;
        for (_, f) in list {
            if seen.insert(*f) {
                faces.push(*f);
            }
        }
    }
    if pairs > 0 {
        out.push(
            face_problem(
                Severity::Warning,
                "disp_power_seam",
                format!(
                    "{pairs} shared displacement edges join displacements of different power: they cannot be sewn and may \
                     show cracks or lighting seams. Give touching displacements the same power"
                ),
                faces,
                false,
            )
            .with_args(vec![pairs.to_string()]),
        );
    }
}

/// Level transitions (Map Audit Tool transition audit, single-map part): a trigger_changelevel needs a
/// target map and a landmark naming exactly one info_landmark in this map.
pub(crate) fn check_changelevels(snap: &MapSnapshot, out: &mut Vec<Problem>) {
    let visible = |e: &hp_vmf::Entity| !snap.hidden_entities.contains(&e.id);
    let mut landmarks: HashMap<String, Vec<u32>> = HashMap::new();
    for r in &snap.entities {
        let e = &r.entity;
        if e.classname.eq_ignore_ascii_case("info_landmark") && visible(e) {
            if let Some(n) = e.get("targetname").map(str::trim).filter(|n| !n.is_empty()) {
                landmarks.entry(n.to_ascii_lowercase()).or_default().push(e.id);
            }
        }
    }
    for r in &snap.entities {
        let e = &r.entity;
        if !e.classname.eq_ignore_ascii_case("trigger_changelevel") || !visible(e) {
            continue;
        }
        let map = e.get("map").map(str::trim).unwrap_or("");
        let lm = e.get("landmark").map(str::trim).unwrap_or("");
        if map.is_empty() {
            out.push(problem(
                Severity::Warning,
                "changelevel_no_map",
                format!("trigger_changelevel {} has no next map (map keyvalue)", e.id),
                vec![ObjRef::Entity(e.id)],
                false,
            ));
        }
        if lm.is_empty() {
            out.push(problem(
                Severity::Warning,
                "changelevel_no_landmark",
                format!("trigger_changelevel {} has no landmark: the player and entities are not carried across", e.id),
                vec![ObjRef::Entity(e.id)],
                false,
            ));
            continue;
        }
        match landmarks.get(&lm.to_ascii_lowercase()) {
            None => out.push(
                problem(
                    Severity::Warning,
                    "changelevel_landmark_missing",
                    format!(
                        "trigger_changelevel {} uses landmark \"{lm}\" but there is no info_landmark with that name",
                        e.id
                    ),
                    vec![ObjRef::Entity(e.id)],
                    false,
                )
                .with_args(vec![lm.to_owned()]),
            ),
            Some(ids) if ids.len() > 1 => out.push(
                problem(
                    Severity::Warning,
                    "changelevel_landmark_ambiguous",
                    format!(
                        "trigger_changelevel {} uses landmark \"{lm}\", but {} info_landmarks have that name",
                        e.id,
                        ids.len()
                    ),
                    std::iter::once(e.id).chain(ids.iter().copied()).map(ObjRef::Entity).collect(),
                    false,
                )
                .with_args(vec![lm.to_owned()]),
            ),
            _ => {}
        }
    }
}

/// Transition sync, paired part: a changelevel whose next map (a confirmed neighbour in the map order) is
/// missing, has no landmark of that name, has no changelevel back, or turns the landmark.
pub(crate) fn check_changelevel_pairs(
    snap: &MapSnapshot,
    k: &dyn super::checks::CheckKnowledge,
    out: &mut Vec<Problem>,
) {
    let Some(this) = k.transition_map() else { return };
    let here = crate::transition::MapSummary::from_entities(
        snap.entities.iter().map(|r| &r.entity).filter(|e| !snap.hidden_entities.contains(&e.id)),
    );
    for i in crate::transition::pair_issues(Some(this), &here, &|m| k.paired_map(m)) {
        let (sev, msg) = match i.code {
            "changelevel_target_missing" => (
                Severity::Warning,
                format!(
                    "trigger_changelevel {} leads to \"{}\", but there is no {}.vmf in the folder of this map",
                    i.changelevel,
                    i.map,
                    crate::transition::map_key(&i.map)
                ),
            ),
            "changelevel_target_no_landmark" => (
                Severity::Warning,
                format!(
                    "trigger_changelevel {}: the next map \"{}\" has no info_landmark named \"{}\"",
                    i.changelevel, i.map, i.landmark
                ),
            ),
            "changelevel_no_reverse" => (
                Severity::Info,
                format!(
                    "\"{}\" has no trigger_changelevel back to this map with the landmark \"{}\" (fine for a one-way transition)",
                    i.map, i.landmark
                ),
            ),
            _ => (
                Severity::Info,
                format!("The info_landmark \"{}\" has other angles in \"{}\"", i.landmark, i.map),
            ),
        };
        let mut objs = vec![ObjRef::Entity(i.changelevel)];
        objs.extend(i.landmark_id.map(ObjRef::Entity));
        out.push(
            problem(sev, i.code, msg, objs, false)
                .with_args(vec![i.changelevel.to_string(), i.map.clone(), i.landmark.clone()]),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;
    use crate::limits::checks::{CheckOptions, NoKnowledge, check_snapshot};
    use crate::scene::Owner;
    use crate::tests::box_sides;

    fn run(doc: &Document) -> Vec<Problem> {
        check_snapshot(&MapSnapshot::capture(doc), &NoKnowledge, &CheckOptions::default())
    }

    fn base() -> Document {
        let mut doc = Document::new_empty();
        doc.create_solid(
            box_sides(DVec3::splat(-2048.0), DVec3::new(2048.0, 2048.0, -2016.0), "BRICK/WALL"),
            Owner::World,
        )
        .expect("floor");
        doc.create_point_entity("info_player_start", DVec3::new(0.0, 0.0, -1900.0), &[]).expect("spawn");
        doc
    }

    #[test]
    fn fine_lightmap_on_large_face() {
        let mut doc = base();
        let mut sides = box_sides(DVec3::new(0.0, 0.0, 0.0), DVec3::new(512.0, 512.0, 16.0), "BRICK/WALL");
        for s in &mut sides {
            s.lightmap_scale = 4;
        }
        doc.create_solid(sides, Owner::World).expect("slab");
        let mut small = box_sides(DVec3::new(600.0, 0.0, 0.0), DVec3::new(632.0, 32.0, 32.0), "BRICK/WALL");
        for s in &mut small {
            s.lightmap_scale = 2;
        }
        doc.create_solid(small, Owner::World).expect("small");
        let p = run(&doc);
        let f = p.iter().find(|x| x.code == "lightmap_fine_large").expect("fine");
        assert_eq!(f.faces.len(), 2, "top and bottom of the slab only");
        assert!(!run(&base()).iter().any(|x| x.code == "lightmap_fine_large"));
    }

    #[test]
    fn texture_seam_offset_and_aligned() {
        let make = |shift: f64| {
            let mut doc = base();
            doc.create_solid(
                box_sides(DVec3::new(0.0, 0.0, 0.0), DVec3::new(64.0, 64.0, 64.0), "CONCRETE/A"),
                Owner::World,
            )
            .expect("a");
            let mut b = box_sides(DVec3::new(64.0, 0.0, 0.0), DVec3::new(128.0, 64.0, 64.0), "CONCRETE/A");
            for s in &mut b {
                s.uaxis.shift += shift;
            }
            doc.create_solid(b, Owner::World).expect("b");
            run(&doc)
        };
        let p = make(7.0);
        let s = p.iter().find(|x| x.code == "texture_seam").expect("seam");
        assert!(s.faces.len() >= 4);
        assert!(!make(0.0).iter().any(|x| x.code == "texture_seam"));
        assert!(!make(256.0).iter().any(|x| x.code == "texture_seam"), "a whole repeat is seamless");
        // A shared edge shorter than MIN_SEAM_EDGE is not reported.
        let mut doc = base();
        doc.create_solid(box_sides(DVec3::new(0.0, 0.0, 0.0), DVec3::new(64.0, 8.0, 8.0), "CONCRETE/A"), Owner::World)
            .expect("a");
        let mut b = box_sides(DVec3::new(64.0, 0.0, 0.0), DVec3::new(128.0, 8.0, 8.0), "CONCRETE/A");
        for s in &mut b {
            s.uaxis.shift += 7.0;
        }
        doc.create_solid(b, Owner::World).expect("b");
        assert!(!run(&doc).iter().any(|x| x.code == "texture_seam"), "8-unit edges only");
    }

    #[test]
    fn displacement_power_mismatch() {
        let make = |pb: u32| {
            let mut doc = base();
            let a = doc
                .create_solid(
                    box_sides(DVec3::new(0.0, 0.0, 0.0), DVec3::new(256.0, 256.0, 16.0), "GRASS/A"),
                    Owner::World,
                )
                .expect("a");
            let b = doc
                .create_solid(
                    box_sides(DVec3::new(256.0, 0.0, 0.0), DVec3::new(512.0, 256.0, 16.0), "GRASS/A"),
                    Owner::World,
                )
                .expect("b");
            let snap = MapSnapshot::capture(&doc);
            let top = |id: u32| {
                let s = snap.solids.iter().find(|s| s.id == id).expect("solid");
                let f = s.geom.faces.iter().find(|f| f.plane.normal.z > 0.9).expect("top");
                FaceRef { solid: id, side: f.side_index }
            };
            let (ta, tb) = (top(a), top(b));
            doc.create_displacements(&[ta], 3).expect("disp a");
            doc.create_displacements(&[tb], pb).expect("disp b");
            run(&doc)
        };
        let p = make(2);
        assert_eq!(p.iter().find(|x| x.code == "disp_power_seam").expect("seam").faces.len(), 2);
        assert!(!make(3).iter().any(|x| x.code == "disp_power_seam"));
    }

    #[test]
    fn changelevel_landmarks() {
        let kv = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        let mut doc = base();
        doc.create_point_entity("trigger_changelevel", DVec3::ZERO, &[kv("map", "next"), kv("landmark", "lm_a")])
            .expect("cl");
        doc.create_point_entity("trigger_changelevel", DVec3::splat(32.0), &[]).expect("cl2");
        let p = run(&doc);
        let c: Vec<&str> = p.iter().map(|x| x.code).collect();
        assert!(c.contains(&"changelevel_landmark_missing"));
        assert!(c.contains(&"changelevel_no_landmark"));
        assert!(c.contains(&"changelevel_no_map"));
        let mut doc = base();
        doc.create_point_entity("trigger_changelevel", DVec3::ZERO, &[kv("map", "next"), kv("landmark", "LM_A")])
            .expect("cl");
        doc.create_point_entity("info_landmark", DVec3::splat(8.0), &[kv("targetname", "lm_a")]).expect("lm");
        assert!(!run(&doc).iter().any(|x| x.code.starts_with("changelevel_")));
        doc.create_point_entity("info_landmark", DVec3::splat(16.0), &[kv("targetname", "lm_a")]).expect("lm2");
        assert!(run(&doc).iter().any(|x| x.code == "changelevel_landmark_ambiguous"));
    }
}
